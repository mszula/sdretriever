// Runs one radio that sweeps on its own, whichever it is (a HardwareRadio is what it needs of it). Such a radio sends
// what it receives by itself, sweeping or tuned to one place, until it is stopped. So the messages wait in a queue and
// are handled one at a time, each to its end: a capture never overlaps a restart of the sweep. Captures and sessions
// pause the sweep, which goes on after them. A sweep that breaks off, or does not start, is brought back in its turn too
// (`sweepFailed`).
import { radioHz } from "../clock.ts";
import { openRetrying, type FromRadio, type Grid, type ScanSettings, type ToRadio } from "./protocol.ts";
import { post, RadioWorker, SWEEP_RETRY_S, textOf, type Capture, type NewGains, type Open, type Tuned } from "./radio-worker.ts";
import { Recent } from "./recent.ts";
import { filling, settled, settlingBytes, type Band, type Level, type OnData, type Rates, type Tuning } from "./reception.ts";
import { asksSession, STATE, type Kind, type Session } from "./sessions.ts";
import { aside, CannotSweep, type Range } from "./spec.ts";
import { deadline } from "./tuner.ts";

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
  /** Also again, after `close`, when the sweep is in trouble. */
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
  /** Starts, or with `resume` starts again on the same grid without telling the app. Fails with CannotSweep if trying
   *  again is no use. */
  start(r: D, s: ScanSettings, resume: boolean, to: SweepOut): Promise<void>;
  /** What still comes goes nowhere; the caller stops the radio. */
  end(): void;
  /** The grid over the whole range, for what is received before any sweep. */
  wholeGrid(): Grid;
  /** How far something received at `gainDb` is above the scale of the rows a sweep with these settings gives. */
  above(gainDb: number, s: ScanSettings | null): number;
  /** The radio's clock is `ppm` off (clock.ts): the rows go on the true scale from now on. Sends nothing to the radio,
   *  which sweeps on as it was told. */
  setClock(ppm: number): void;
}

/** Where a sweep's results go, and how it gets its turn. */
export type SweepOut = {
  post(m: FromRadio, transfer: Transferable[]): void;
  /** The grid of the rows to come; `tell`: it is new to the app. */
  grid(g: Grid, tell: boolean): void;
  /** Something came from the radio: a sweep of which nothing comes is started again. */
  heard(): void;
  /** Something the sweep has to do with the radio, between the messages. If it fails, the sweep is started again. */
  between(job: () => Promise<void>): void;
};

/** A session's stream, watched: USB transfers have no timeout of their own, and a stream that stops (or a transfer
 *  that fails) would leave the session on with nothing coming in. */
type Watched = { kind: Kind; start: () => Promise<void>; token: object | null; at: number; restarted: number };

const STALL_MS = 3000;
const SILENCE = `no data for ${STALL_MS / 1000} s`;
/** A probe of the level, its unsettled beginning included. */
const PROBE_S = 0.03;

/** Makes this worker the owner of one `radio`. */
export function serve<D extends Driver>(radio: HardwareRadio<D>) {
  const worker = new HardwareWorker(radio);
  onmessage = (e: MessageEvent<ToRadio>) => worker.message(e.data);
}

/** Calls `check` every second. `late`: the worker was held up (a busy page), which says nothing about the radio: the next
 *  check decides. */
function everySecond(check: (now: number, late: boolean) => void) {
  let last = performance.now();
  return setInterval(() => {
    const now = performance.now();
    const late = now - last > 2500;
    last = now;
    check(now, late);
  }, 1000);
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
  private usb: USBDevice | null = null;
  /** The radio is closed after trouble with the sweep: what needs it next opens it again (`device`). */
  private down = false;
  private range: Range = { minHz: 0, maxHz: Infinity };
  /** DC on the antenna socket as last asked for: off when the radio opens, the same again when it is reopened. */
  private antenna = false;
  private queue: Promise<void> = Promise.resolve();

  /** The sweep to come back to after a capture or a session. */
  private lastScan: ScanSettings | null = null;
  /** The app asked for a sweep that has not started yet, as a session holds the radio or it is in trouble: it is to
   *  start afresh, its grid to the app. */
  private deferred = false;
  /** When something of the sweep came last, and what watches that. */
  private sweptAt = 0;
  private sweepWatch: ReturnType<typeof setInterval> | undefined;
  /** How many times the sweep has failed since its last whole row, and the next try, after a pause. */
  private failures = 0;
  private retry: ReturnType<typeof setTimeout> | undefined;
  /** Recognition goes through its list: no sweeping between its captures. */
  private hold = false;
  /** The newest gains asked for: a slider being dragged sends many. */
  private newestGains: ToRadio | null = null;
  /** The latest session asked for: one that failed to start says so only if no other was asked for after it. */
  private newestStart: ToRadio | null = null;

  private watched: Watched | null = null;
  private watchdog: ReturnType<typeof setInterval> | undefined;
  /** The stretch of a session being received, between two searches. */
  private stretch: Promise<Uint8Array | null> | null = null;

  private readonly out: SweepOut = {
    post: (m, transfer) => {
      if (m.type === "row" && !m.partial) this.failures = 0;
      post(m, transfer);
    },
    grid: (g, tell) => this.useGrid(g, tell),
    heard: () => (this.sweptAt = performance.now()),
    between: (job) => this.enqueue(() => job().catch((err) => this.sweepFailed(err))),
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

  /** The radio, opened again if it is down. The app is not told: it is the same radio. */
  private async device(): Promise<D> {
    const r = this.opened();
    if (!this.down) return r;
    const usb = this.usb!;
    const again = async () => {
      const d = await this.radio.open(usb);
      // off is still off
      if (this.antenna) await this.radio.setAntennaPower?.(d, true);
      return d;
    };
    try {
      this.driver = await deadline(again());
      this.down = false;
      return this.driver;
    } catch (err) {
      await usb.close().catch(() => {});
      throw err;
    }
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
    this.usb = usb;
    this.down = false;
    this.forgetTrouble();
    // whatever the program before left
    this.antenna = false;
    await this.radio.setAntennaPower?.(this.driver, false);
    const about = await this.radio.about(this.driver);
    this.range = about;
    post({ type: "opened", ...about });
  }

  protected async close() {
    this.forgetTrouble();
    clearInterval(this.watchdog);
    this.watchdog = undefined;
    this.watched = null;
    await this.driver?.close();
    this.driver = null;
    this.down = false;
    post({ type: "closed" });
  }

  protected async stop() {
    this.lastScan = null;
    this.deferred = false;
    this.hold = false;
    this.forgetTrouble();
    await this.endSession();
    await this.pauseSweep();
    post({ type: "stopped" });
  }

  // ---------- sweep ----------

  /** While a session holds the radio the sweep waits until it ends, as the app says, rather than cut it off. */
  protected async sweepOver(s: ScanSettings) {
    this.opened();
    this.forgetTrouble();
    this.lastScan = s;
    this.deferred = true;
    if (!this.session) await this.backToSweep();
  }

  /** For the sweep under way; captures and sessions set their own and come back to these. */
  protected async changeGains(g: NewGains) {
    if (this.lastScan) this.lastScan = { ...this.lastScan, hackrf: g.hackrf, rtlGain: g.rtlGain };
    if (this.radio.sweep.on && g === this.newestGains) await this.backToSweep();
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

  /** The sweep again: afresh if one was asked for, else where it left off. Between two tries it waits for the next one,
   *  whatever else the radio has done meanwhile. */
  private async backToSweep() {
    if (!this.lastScan || this.retry !== undefined) return;
    this.opened();
    try {
      const started = this.startSweep(this.lastScan);
      // a transfer has no timeout of its own: a try that hangs has failed
      await (this.failures ? deadline(started) : started);
    } catch (err) {
      await this.sweepFailed(err);
    }
  }

  private async startSweep(s: ScanSettings) {
    const r = await this.device();
    const fresh = this.deferred;
    this.deferred = false;
    await this.radio.sweep.start(r, s, !fresh, this.out);
    if (!this.radio.sweep.on) return; // too late: it was given up on
    this.sweptAt = performance.now();
    this.sweepWatch ??= everySecond((now, late) => this.checkSweep(now, late));
  }

  private checkSweep(now: number, late: boolean) {
    if (late) this.sweptAt = now;
    if (now - this.sweptAt < STALL_MS) return;
    this.enqueue(async () => {
      // unless what was asked for before this ended the sweep, or started it again
      if (this.radio.sweep.on && performance.now() - this.sweptAt >= STALL_MS) await this.sweepFailed(new Error(SILENCE));
    });
  }

  /** The sweep did not start, or nothing comes of it. The first time it starts again at once, as a session does. If that
   *  was no help the radio is closed, and tried again after a pause; after the last one it gives up. */
  private async sweepFailed(err: unknown) {
    if (!this.driver) return; // closed meanwhile
    this.endSweep();
    const useless = err instanceof CannotSweep;
    if (this.failures++ === 0 && !useless) return this.backToSweep();
    this.trouble(err);
    const pause = useless ? undefined : SWEEP_RETRY_S[this.failures - 2];
    if (pause === undefined) this.lastScan = null;
    else {
      this.retry = setTimeout(() => {
        this.retry = undefined;
        this.enqueue(() => this.resumeSweep());
      }, pause * 1000);
    }
    if (useless || this.down) return;
    this.down = true;
    const closed = this.driver.close();
    await deadline(closed).catch(async () => {
      // closing the device ends whatever hung in it. The driver goes on from there and closes it once more, which must
      // not happen to a radio opened again
      await this.usb!.close().catch(() => {});
      await deadline(closed).catch(() => {});
    });
  }

  private endSweep() {
    this.unwatchSweep();
    this.radio.sweep.end();
  }

  private unwatchSweep() {
    clearInterval(this.sweepWatch);
    this.sweepWatch = undefined;
  }

  /** For a sweep that begins anew, or is not wanted any more. */
  private forgetTrouble() {
    this.unwatchSweep();
    clearTimeout(this.retry);
    this.retry = undefined;
    this.failures = 0;
  }

  protected async antennaPower(on: boolean) {
    try {
      // a radio that is closed gives none, and is to give none when it opens again, whenever that is
      if (this.down && !on) {
        this.antenna = false;
        return;
      }
      const r = await this.device();
      if (!this.radio.setAntennaPower) throw new Error(`${this.radio.label} can't power an antenna`);
      // a request in the middle of a sweep can stop it, as a gain does: the sweep stops, and starts again with it
      const sweeping = this.radio.sweep.on && this.lastScan !== null;
      try {
        if (sweeping) await this.pauseSweep();
        await this.radio.setAntennaPower(r, on);
        this.antenna = on;
      } finally {
        if (sweeping) await this.backToSweep();
      }
    } finally {
      post({ type: "antennaPower", on: this.antenna });
    }
  }

  private async pauseSweep() {
    this.endSweep();
    await this.driver!.stop();
  }

  // ---------- receiving ----------

  protected place(hz: number, b: Band) {
    return { fs: b.fs, centerHz: aside(this.range, hz, b.offsetHz) };
  }

  protected vga(at: Tuned): number {
    return this.radio.vga(at.gainDb);
  }

  protected async tune({ fs, centerHz, rms, filterHz }: Tuning): Promise<Tuned> {
    const bytes = Math.round(fs * PROBE_S) * 2 - settlingBytes(fs);
    const ppm = this.clock;
    const gainDb = await this.radio.findGain(centerHz, rms, (g) => this.record({ fs, centerHz, gainDb: g, ppm }, bytes, filterHz));
    return { fs, centerHz, gainDb, ppm, filterHz };
  }

  protected setClock(ppm: number) {
    super.setClock(ppm);
    this.radio.sweep.setClock(ppm);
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
    // the radio is asked for where it has to be to land on at.centerHz; the samples are labelled with that
    return this.radio.receive(r, { ...at, centerHz: radioHz(at.centerHz, at.ppm) }, (d) => {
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
    return `${this.radio.label}: ${SILENCE}`;
  }

  // ---------- captures ----------

  protected async take(c: Capture) {
    try {
      await this.device();
      if (this.session) throw new Error(`${this.radio.label} is busy listening`);
      const resume = this.radio.sweep.on;
      try {
        await this.pauseSweep();
        await this.capture(c);
      } finally {
        if (resume && !this.hold) await this.backToSweep();
      }
    } catch (err) {
      post({ type: "captureFailed", id: c.id, message: textOf(err) });
    }
  }

  // ---------- sessions ----------

  protected async run(s: Session) {
    const r = await this.device();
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
    try {
      await this.endSession(announce);
    } finally {
      await this.backToSweep();
    }
  }

  /** `announce`: tells the app that it ended (not when one of the same kind replaces it at once). */
  private async endSession(announce = true) {
    const s = this.session;
    if (!s) return;
    this.session = null;
    // a stretch under way ends by itself in half a second; stopped halfway, it would get in the way of what comes next
    await this.stretch?.catch(() => {});
    await this.driver?.stop();
    this.recent = null;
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
    const feed = this.feed(s, at);
    // a session that moves on (another band, another channel) keeps its count
    const restarted = this.watched?.kind === s.kind ? this.watched.restarted : Number.NEGATIVE_INFINITY;
    const w: Watched = { kind: s.kind, token: null, at: performance.now(), restarted, start: async () => {} };
    w.start = async () => {
      this.recent?.clear();
      await this.start(r, at, (b) => {
        w.at = performance.now();
        if (this.session === s) feed(b);
      }, at.filterHz);
      // a transfer that fails is a stream that stalls
      r.done().catch(() => {});
      w.token = r.streaming;
      w.at = performance.now();
    };
    this.watched = w;
    await w.start();
    this.watchdog ??= everySecond((now, late) => this.checkStream(now, late));
  }

  private checkStream(now: number, late: boolean) {
    const w = this.watched;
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
    await this.read(at, filling(cs8), at.filterHz);
    this.recent = new Recent(at, cs8.length);
    this.recent.push(cs8);
    return cs8;
  }
}
