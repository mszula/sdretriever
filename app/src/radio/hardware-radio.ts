// Runs one radio that sweeps on its own, whichever it is (a HardwareRadio is what it needs of it). Such a radio sends
// what it receives by itself, sweeping or tuned to one place, until it is stopped. So the messages wait in a queue and
// are handled one at a time, each to its end: a capture never overlaps a restart of the sweep. Captures and sessions
// pause the sweep, which goes on after them.
import { openRetrying, type FromRadio, type Grid, type ScanSettings, type ToRadio } from "./protocol.ts";
import { post, RadioWorker, textOf, type Capture, type NewGains, type Open, type Tuned } from "./radio-worker.ts";
import { filling, settled, settlingBytes, type Band, type Level, type OnData, type Rates, type Tuning } from "./reception.ts";
import { asksSession, STATE, type Kind, type Session } from "./sessions.ts";
import { aside, type Range } from "./spec.ts";

/** What the worker needs of the driver of such a radio. */
export type Driver = {
  /** The reception under way (the sweep or a stream), to tell it from one started after it; null when none. */
  readonly streaming: object | null;
  /** Resolves when the reception stops, fails when a transfer does. */
  done(): Promise<void>;
  stop(): Promise<void>;
  close(): Promise<void>;
};

/** A kind of radio that sweeps on its own. What it learns (gains) is kept while the worker runs. */
export interface HardwareRadio<D extends Driver> {
  /** What it is called in messages about trouble. */
  readonly label: string;
  readonly rates: Rates;
  /** The noise's level in a radar capture (RadioWorker.radarRms). */
  readonly radarRms: number;
  open(usb: USBDevice): Promise<D>;
  /** The model, what else it says about itself, its range, and the steps of its LNA where they are its own. */
  about(r: D): Promise<{ name: string; detail: string; lna?: readonly number[] } & Range>;

  /** Streams int8 IQ from there at that gain. */
  receive(r: D, at: Tuned, onData: (d: DataView) => void, filterHz?: number): Promise<void>;
  /** The gain, dB, that brings what is at `centerHz` to about `rms` without clipping; `probe`: the level at a gain,
   *  from a few hundredths of a second. */
  findGain(centerHz: number, rms: number, probe: (gainDb: number) => Promise<Level>): Promise<number>;
  /** After a capture there with this share of clipped samples, `tries` of them before it: the gain for another one,
   *  or null when it has to do. */
  lowerGain(at: Tuned, clip: number, tries: number): number | null;
  /** The gain a capture is said to have. */
  vga(gainDb: number): number;
  /** DC on the antenna socket, on a radio that has it: kept through every reception until it is told otherwise. Never
   *  sent in the middle of a sweep. */
  setAntennaPower?(r: D, on: boolean): Promise<void>;

  readonly sweep: HardwareSweep<D>;
}

export interface HardwareSweep<D extends Driver> {
  /** It was started and has not been ended. */
  readonly on: boolean;
  /** Starts, or with `resume` starts again on the same grid without telling the app. */
  start(r: D, s: ScanSettings, resume: boolean, to: SweepOut): Promise<void>;
  /** What still comes goes nowhere; the caller stops the radio. */
  end(): void;
  /** The grid over the whole range, for what is received before any sweep. */
  wholeGrid(): Grid;
  /** How far something received at `gainDb` is above the scale of the rows a sweep with these settings gives. */
  above(gainDb: number, s: ScanSettings | null): number;
}

/** Where a sweep's results go, and how it gets its turn. */
export type SweepOut = {
  post(m: FromRadio, transfer: Transferable[]): void;
  /** The grid of the rows to come; `tell`: it is new to the app. */
  grid(g: Grid, tell: boolean): void;
  failed(err: unknown): void;
  /** Something to do with the radio, between the messages. */
  between(job: () => Promise<void>): void;
};

/** A session's stream, watched: USB transfers have no timeout of their own, and a stream that stops (or a transfer
 *  that fails) would leave the session on with nothing coming in. */
type Watched = { kind: Kind; start: () => Promise<void>; token: object | null; at: number; restarted: number };

const STALL_MS = 3000;
/** A probe of the level, its unsettled beginning included. */
const PROBE_S = 0.03;

/** Makes this worker the owner of one `radio`. */
export function serve<D extends Driver>(radio: HardwareRadio<D>) {
  const worker = new HardwareWorker(radio);
  onmessage = (e: MessageEvent<ToRadio>) => worker.message(e.data);
}

/** How loud int8 IQ is. */
function level(cs8: Uint8Array): Level {
  const iq = new Int8Array(cs8.buffer, cs8.byteOffset, cs8.byteLength);
  let sum = 0;
  let clip = 0;
  for (let i = 0; i < iq.length; i++) {
    const v = iq[i];
    sum += v * v;
    if (v >= 127 || v <= -127) clip++;
  }
  const n = Math.max(1, iq.length);
  return { rms: Math.sqrt(sum / n), clip: clip / n };
}

class HardwareWorker<D extends Driver> extends RadioWorker<Tuned> {
  private readonly radio: HardwareRadio<D>;
  private driver: D | null = null;
  private range: Range = { minHz: 0, maxHz: Infinity };
  /** DC on the antenna socket as last asked for: off when the radio opens. */
  private antenna = false;
  private queue: Promise<void> = Promise.resolve();

  /** The sweep to come back to after a capture or a session. */
  private lastScan: ScanSettings | null = null;
  /** A sweep was asked for while a session held the radio: it starts afresh (its grid to the app) when the session
   *  ends. */
  private deferred = false;
  /** Recognition goes through its list: no sweeping between its captures. */
  private hold = false;
  /** The newest gains asked for: a slider being dragged sends many. */
  private newestGains: ToRadio | null = null;
  /** The latest session asked for: one that failed to start says so only if no other was asked for after it. */
  private newestStart: ToRadio | null = null;

  private watched: Watched | null = null;
  private watchdog: ReturnType<typeof setInterval> | undefined;
  private lastCheck = 0;
  /** The stretch of a session being received, between two searches. */
  private stretch: Promise<Uint8Array | null> | null = null;

  private readonly out: SweepOut = {
    post,
    grid: (g, tell) => this.useGrid(g, tell),
    failed: (err) => this.trouble(err),
    between: (job) => this.enqueue(job),
  };

  constructor(radio: HardwareRadio<D>) {
    super(radio.rates);
    this.radio = radio;
  }

  protected get radarRms(): number {
    return this.radio.radarRms;
  }

  private failed(err: unknown) {
    post({ type: "error", message: textOf(err) });
  }

  /** The same for what nobody asked for just now, so with the radio's name. */
  private trouble(err: unknown) {
    this.failed(new Error(`${this.radio.label}: ${textOf(err)}`));
  }

  private enqueue(job: () => Promise<void>) {
    this.queue = this.queue.then(job).catch((err) => this.trouble(err));
  }

  private opened(): D {
    if (!this.driver) throw new Error(`${this.radio.label} is not open`);
    return this.driver;
  }

  // ---------- messages ----------

  message(m: ToRadio) {
    if (m.type === "gains") this.newestGains = m;
    if (asksSession(m)) this.newestStart = m;
    this.enqueue(async () => {
      try {
        await this.handle(m);
      } catch (err) {
        this.failed(err);
        if (asksSession(m) && m === this.newestStart) await this.failedStart(m.type);
      }
    });
  }

  protected async open(m: Open) {
    const usb = await this.find(m);
    this.driver = await openRetrying(usb, () => this.radio.open(usb));
    // whatever the program before left
    this.antenna = false;
    await this.radio.setAntennaPower?.(this.driver, false);
    const about = await this.radio.about(this.driver);
    this.range = about;
    post({ type: "opened", ...about });
  }

  protected async close() {
    await this.driver?.close();
    this.driver = null;
    post({ type: "closed" });
  }

  protected async stop() {
    this.lastScan = null;
    this.deferred = false;
    this.hold = false;
    await this.endSession();
    await this.pauseSweep();
    post({ type: "stopped" });
  }

  // ---------- sweep ----------

  private async scan(s: ScanSettings, resume: boolean) {
    const r = this.opened();
    this.lastScan = s;
    await this.radio.sweep.start(r, s, resume, this.out);
  }

  /** While a session holds the radio the sweep waits until it ends, as the app says, rather than cut it off. */
  protected async sweepOver(s: ScanSettings) {
    if (!this.session) return this.scan(s, false);
    this.lastScan = s;
    this.deferred = true;
  }

  /** For the sweep under way; captures and sessions set their own and come back to these. */
  protected async changeGains(g: NewGains) {
    if (this.lastScan) this.lastScan = { ...this.lastScan, hackrf: g.hackrf, rtlGain: g.rtlGain };
    if (this.radio.sweep.on && this.lastScan && g === this.newestGains) await this.scan(this.lastScan, true);
  }

  protected holdSweep(on: boolean) {
    this.hold = on;
    // the captures left the sweep off. A moment later, as what follows may be a stop or a session
    if (!on) setTimeout(() => this.enqueue(() => this.resumeSweep()), 50);
  }

  /** Back to the sweep after the captures, if nothing else took the radio. */
  private async resumeSweep() {
    if (!this.hold && !this.radio.sweep.on && this.driver && !this.session) await this.backToSweep();
  }

  /** The sweep again: afresh if one was asked for during a session, else where it left off. */
  private async backToSweep() {
    if (!this.lastScan) return;
    const fresh = this.deferred;
    this.deferred = false;
    await this.scan(this.lastScan, !fresh);
  }

  protected async antennaPower(on: boolean) {
    try {
      const r = this.opened();
      if (!this.radio.setAntennaPower) throw new Error(`${this.radio.label} can't power an antenna`);
      // a request in the middle of a sweep can stop it, as a gain does: the sweep stops, and starts again with it
      const sweeping = this.radio.sweep.on && this.lastScan !== null;
      if (sweeping) await this.pauseSweep();
      try {
        await this.radio.setAntennaPower(r, on);
        this.antenna = on;
      } finally {
        if (sweeping && this.lastScan) await this.scan(this.lastScan, true);
      }
    } finally {
      post({ type: "antennaPower", on: this.antenna });
    }
  }

  private async pauseSweep(): Promise<boolean> {
    const { sweep } = this.radio;
    const was = sweep.on;
    sweep.end();
    await this.driver!.stop();
    return was;
  }

  // ---------- receiving ----------

  protected place(hz: number, b: Band) {
    return { fs: b.fs, centerHz: aside(this.range, hz, b.offsetHz) };
  }

  protected vga(at: Tuned): number {
    return this.radio.vga(at.gainDb);
  }

  protected async tune({ fs, centerHz, rms }: Tuning): Promise<Tuned> {
    const bytes = Math.round(fs * PROBE_S) * 2 - settlingBytes(fs);
    const gainDb = await this.radio.findGain(centerHz, rms, (g) => this.record({ fs, centerHz, gainDb: g }, bytes));
    return { fs, centerHz, gainDb };
  }

  protected async quieter(at: Tuned, clip: number, tries: number): Promise<boolean> {
    const gainDb = this.radio.lowerGain(at, clip, tries);
    if (gainDb === null) return false;
    at.gainDb = gainDb;
    return true;
  }

  protected async record(at: Tuned, bytes: number, filterHz?: number) {
    const cs8 = new Uint8Array(bytes);
    await this.read(at, settled(at.fs, filling(cs8)), filterHz);
    return { cs8, ...level(cs8) };
  }

  protected stream(at: Tuned, onData: OnData): Promise<void> {
    return this.read(at, settled(at.fs, onData));
  }

  /** Starts a stream whose samples also go to the map and the waterfall, on the sweep's scale. */
  private start(r: D, at: Tuned, onData: (cs8: Uint8Array) => void, filterHz?: number): Promise<void> {
    const { sweep } = this.radio;
    const offsetDb = sweep.above(at.gainDb, this.lastScan);
    this.live.needGrid(() => sweep.wholeGrid());
    return this.radio.receive(r, at, (d) => {
      const cs8 = new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
      this.live.pushCs8(cs8, at.centerHz, at.fs, offsetDb);
      onData(cs8);
    }, filterHz);
  }

  /** A stream until `onData` has enough. */
  private async read(at: Tuned, onData: OnData, filterHz?: number): Promise<void> {
    const r = this.opened();
    let received = 0;
    let enough = false;
    let done!: () => void;
    const full = new Promise<void>((res) => (done = res));
    await this.start(r, at, (b) => {
      received += b.length;
      if (enough || onData(b)) return;
      enough = true;
      done();
    }, filterHz);
    // a stream that stalls (it happened once at 20 MS/s) must not hold the sweep forever
    let seen = 0;
    let timer: ReturnType<typeof setInterval> | undefined;
    const stalled = new Promise<never>((_, reject) => {
      timer = setInterval(() => {
        if (received === seen) reject(new Error(this.silence()));
        seen = received;
      }, STALL_MS);
    });
    try {
      await Promise.race([full, r.done(), stalled]);
    } finally {
      clearInterval(timer);
      await r.stop();
    }
  }

  private silence(): string {
    return `${this.radio.label}: no data for ${STALL_MS / 1000} s`;
  }

  // ---------- captures ----------

  protected async take(c: Capture) {
    try {
      this.opened();
      if (this.session) throw new Error(`${this.radio.label} is busy listening`);
      const resume = await this.pauseSweep();
      try {
        await this.capture(c);
      } finally {
        if (resume && this.lastScan && !this.hold) await this.scan(this.lastScan, true);
      }
    } catch (err) {
      post({ type: "captureFailed", id: c.id, message: textOf(err) });
    }
  }

  // ---------- sessions ----------

  protected async run(s: Session) {
    const r = this.opened();
    if (this.session?.retune?.(s)) return;
    await this.endSession(this.session?.kind !== s.kind);
    await this.pauseSweep();
    if (s.stretch) {
      const first = s.tuning();
      this.session = s;
      s.begin(first);
      // on its own: the messages (the one that ends it among them) go on being handled
      void this.runStretches(s, s.stretch, first);
      return;
    }
    // the decoders of devices take a while to start: they do while the gain is searched for
    if (s.kind === "sense") this.ism.client();
    const at = await this.tune(s.tuning());
    this.session = s;
    s.begin(at);
    await this.follow(s, r, at);
  }

  /** A stop the app asked for goes unannounced: the app has ended the session already, and a late "ended" would end the
   *  next one of the same kind it may have started on this radio meanwhile. */
  protected end(kind: Kind) {
    return this.leave(kind, false);
  }

  /** From a session of this kind, if one is on, back to the sweep. */
  private async leave(kind: Kind, announce: boolean) {
    if (this.session?.kind !== kind) return;
    await this.endSession(announce);
    await this.backToSweep();
  }

  /** `announce`: tells the app that it ended (not when one of the same kind replaces it at once). */
  private async endSession(announce = true) {
    const s = this.session;
    if (!s) return;
    this.session = null;
    // a stretch under way ends by itself in half a second; stopped halfway, it would get in the way of what comes next
    await this.stretch?.catch(() => {});
    await this.driver?.stop();
    s.free();
    if (announce) post(STATE[s.kind](null));
  }

  /** A session that failed to start (the gain search or the stream): what it took of the radio goes, the app stops
   *  waiting for it, and the sweep goes on. */
  private async failedStart(kind: Kind) {
    if (this.session?.kind === kind) await this.endSession(false).catch(() => {});
    post(STATE[kind](null));
    await this.backToSweep();
  }

  /** The session's stream. One that stalls starts again; one that stalls again within a minute ends the session, and
   *  the sweep goes on. */
  private async follow(s: Session, r: D, at: Tuned) {
    const feed = this.feed(s);
    // a session that moves on (another band, another channel) keeps its count
    const restarted = this.watched?.kind === s.kind ? this.watched.restarted : Number.NEGATIVE_INFINITY;
    const w: Watched = { kind: s.kind, token: null, at: performance.now(), restarted, start: async () => {} };
    w.start = async () => {
      await this.start(r, at, (b) => {
        w.at = performance.now();
        if (this.session === s) feed(b);
      });
      // a transfer that fails is a stream that stalls
      r.done().catch(() => {});
      w.token = r.streaming;
      w.at = performance.now();
    };
    this.watched = w;
    await w.start();
    this.lastCheck = performance.now();
    this.watchdog ??= setInterval(() => this.checkStream(), 1000);
  }

  private checkStream() {
    const w = this.watched;
    const now = performance.now();
    // a worker that was held up (a busy page) says nothing about the radio: the next check decides
    const late = now - this.lastCheck > 2500;
    this.lastCheck = now;
    // ended, or the radio went on to something else: the session's own stop, the sweep
    if (!w || this.driver?.streaming !== w.token) {
      this.watched = null;
      clearInterval(this.watchdog);
      this.watchdog = undefined;
      return;
    }
    if (late) w.at = now;
    if (now - w.at < STALL_MS) return;
    w.at = now;
    this.enqueue(async () => {
      if (this.watched !== w || this.driver?.streaming !== w.token) return;
      if (performance.now() - w.restarted > 60_000) {
        w.restarted = performance.now();
        try {
          await w.start();
          return;
        } catch {
          // a radio that cannot even start a stream: the session ends below
        }
      }
      this.watched = null;
      this.failed(new Error(this.silence()));
      await this.failedStart(w.kind);
    });
  }

  /** Receives a stretch at a time and searches it before the next. */
  private async runStretches(s: Session, { seconds, search }: NonNullable<Session["stretch"]>, first: Tuning) {
    try {
      let failures = 0;
      for (let t = first; this.session === s; t = s.tuning()) {
        this.stretch = this.receiveStretch(s, t, seconds);
        let cs8: Uint8Array | null;
        try {
          cs8 = await this.stretch;
          failures = 0;
        } catch (err) {
          // a stream that stalled once is worth another try
          if (++failures === 3) throw err;
          continue;
        }
        if (!cs8 || this.session !== s) return;
        const found = await search(cs8, t);
        if (this.session === s) post(found);
      }
    } catch (err) {
      if (this.session !== s || !this.driver) return;
      this.failed(err);
      this.enqueue(() => this.leave(s.kind, true).catch((e) => this.failed(e)));
    }
  }

  private async receiveStretch(s: Session, t: Tuning, seconds: number): Promise<Uint8Array | null> {
    const at = await this.tune(t);
    if (this.session !== s) return null;
    const cs8 = new Uint8Array(Math.round(at.fs * seconds) * 2);
    await this.read(at, filling(cs8));
    return cs8;
  }
}
