// What the worker of any radio does: takes the app's messages, makes the captures for recognition, runs the sessions
// (sessions.ts). How the radio sweeps, and how it takes turns between the sweep and the rest, is left to the two kinds
// of worker built on this: software-radio.ts (the sweep retunes step by step) and hardware-radio.ts (the radio sweeps on
// its own); recording-radio.ts plays a file. A new message is handled here.
import init, { NarrowCapture, PulseCapture } from "../dsp/pkg/sdretriever_dsp.js";
import { LiveSpectrum } from "./live.ts";
import { findDevice, type FromRadio, type Grid, type ScanSettings, type ToRadio } from "./protocol.ts";
import { RdsClient } from "./rds-client.ts";
import { Recent } from "./recent.ts";
import { TARGET_RMS, type Band, type Level, type OnData, type Place, type Rates, type Tuning } from "./reception.ts";
import { scope } from "./scope.ts";
import { asksSession, Ism, sessionFor, STOPS, type Kind, type Kit, type Session } from "./sessions.ts";

export type Open = Extract<ToRadio, { type: "open" }>;
export type NewGains = Extract<ToRadio, { type: "gains" }>;
export type Capture = Extract<ToRadio, { type: "capture" }>;
type KeepLast = Extract<ToRadio, { type: "keepLast" }>;

/** Where the radio is tuned for a stream (on the true scale), at what gain, dB as the app counts it, and with what
 *  clock correction, ppm (clock.ts). */
export type Tuned = Place & { gainDb: number; ppm: number; filterHz?: number };

/** A sweep that keeps failing is tried again after these pauses, with the radio reopened, before it gives up: a radio
 *  that a hub or the computer's power saving cut off for a while comes back. */
export const SWEEP_RETRY_S = [2, 5, 15, 30, 60];

/** The share of clipped samples past which a capture is taken again. */
const CLIPPED = 0.005;

export function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

export const textOf = (err: unknown): string => (err instanceof Error ? err.message : String(err));

/** What a capture says of the clock correction it was tuned with: nothing for none, so that what goes to the app stays
 *  as it was until a radio's clock is known (hackrf-worker.test.ts and rtlsdr-worker.test.ts record it). */
const corrected = ({ ppm }: Tuned) => (ppm ? { ppm } : {});

/** `T`: what a worker keeps of a tuned radio. */
export abstract class RadioWorker<T extends Tuned> {
  protected readonly ready = init();
  /** What the radio receives outside the sweep, for the map and the waterfall (on the grid last sent). */
  protected readonly live = new LiveSpectrum(post);
  /** The session that holds the radio. */
  protected session: Session | null = null;
  protected readonly ism = new Ism(post);
  /** The last seconds of its stream; null when no session is on. */
  protected recent: Recent | null = null;
  private rdsClient: RdsClient | null = null;
  private readonly kit: Kit;
  /** How far the radio's clock is off, ppm (clock.ts): each tuning from now on makes up for it, and says so. */
  protected clock = 0;

  constructor(rates: Rates) {
    this.kit = { rates, place: (hz, b) => this.place(hz, b), post, ism: this.ism, rds: () => (this.rdsClient ??= new RdsClient()) };
  }

  // ---------- messages ----------

  /** A message from the app, for `handle` in its turn. */
  abstract message(m: ToRadio): void;

  protected async handle(m: ToRadio): Promise<void> {
    // the app tells each radio it opens its own clock (ToRadio "clock"), the one from before is not its
    if (m.type === "open") {
      this.setClock(0);
      await this.open(m);
    }
    else if (m.type === "scan") await this.sweepOver(m.settings);
    else if (m.type === "gains") await this.changeGains(m);
    else if (m.type === "hold") await this.holdSweep(m.on);
    else if (m.type === "capture") await this.take(m);
    else if (m.type === "stop") await this.stop();
    else if (m.type === "close") await this.close();
    else if (m.type === "antennaPower") await this.antennaPower(m.on);
    else if (m.type === "clock") this.setClock(m.ppm);
    else if (m.type === "keepLast") this.keepLast(m);
    else if (asksSession(m)) await this.run(sessionFor(m, this.kit));
    else await this.end(STOPS[m.type]);
  }

  /** Opens the radio and says what it is. */
  protected abstract open(m: Open): Promise<void>;
  protected abstract sweepOver(s: ScanSettings): void | Promise<void>;
  protected abstract changeGains(g: NewGains): void | Promise<void>;
  protected abstract holdSweep(on: boolean): void;
  /** `capture` in its turn; says so if it fails. */
  protected abstract take(c: Capture): void | Promise<void>;
  /** `s` in the place of the session before it. */
  protected abstract run(s: Session): void | Promise<void>;
  /** Ends the session if it is of this kind: a stop that crossed a newer one of another kind leaves that one on. */
  protected abstract end(kind: Kind): void | Promise<void>;
  protected abstract stop(): void | Promise<void>;
  protected abstract close(): Promise<void>;
  /** DC on the antenna socket (RadioSpec.antennaPower). A radio opens with it off and keeps what it was given through
   *  whatever it does. Answers with the state the socket is in, also when the request fails. */
  protected abstract antennaPower(on: boolean): Promise<void>;
  /** Sends nothing: the next tuning asks the radio for another frequency. */
  protected setClock(ppm: number) {
    this.clock = ppm;
  }

  /** The USB device a message names. */
  protected async find({ vendorId, productId, serial, nth }: Open): Promise<USBDevice> {
    await this.ready;
    return findDevice(vendorId, productId, serial, nth);
  }

  /** The grid the rows and the live spectra are on from now on; `tell`: the app starts a new history on it. */
  protected useGrid(grid: Grid, tell = true) {
    if (tell) post({ type: "grid", grid });
    this.live.setGrid(grid);
  }

  // ---------- receiving ----------

  /** The noise's level in a radar capture: a few steps of the converter, so that the beam's pulses, 30 dB over the
   *  sidelobes, are not cut off. */
  protected abstract readonly radarRms: number;
  /** The rate of `b`, tuned to one side of `hz`. */
  protected abstract place(hz: number, b: Band): Place;
  /** Tunes, and finds the gain for the level asked for. */
  protected abstract tune(t: Tuning): Promise<T>;
  /** Int8 IQ, `bytes` of it past the first 10 ms, and how loud it is. `filterHz`: how wide the baseband filter is to be, on a radio that has
   *  a choice. */
  protected abstract record(at: T, bytes: number, filterHz?: number): Promise<{ cs8: Uint8Array<ArrayBuffer> } & Level>;
  /** Int8 IQ past the first 10 ms, without gaps, until `onData` has enough. */
  protected abstract stream(at: T, onData: OnData): Promise<void>;
  /** After a recording with this share of clipped samples, `tries` of them before it: less gain for another one. False:
   *  it has to do. */
  protected abstract quieter(at: T, clip: number, tries: number): Promise<boolean>;
  /** The gain a capture is said to have. */
  protected vga(at: T): number {
    return at.gainDb;
  }

  // ---------- captures ----------

  protected async capture(c: Capture) {
    if (c.pulses) return this.pulseCapture(c);
    if (c.narrow) return this.narrowCapture(c);
    const at = await this.tune({ fs: c.sampleRate, centerHz: c.centerHz, rms: TARGET_RMS, bursts: false });
    for (let tries = 0; ; tries++) {
      const { cs8, rms, clip } = await this.record(at, Math.round(at.fs * c.seconds) * 2, c.filterHz);
      // clipped (bursts the short probes missed): once more with less gain
      if (clip > CLIPPED && (await this.quieter(at, clip, tries))) continue;
      post({ type: "capture", id: c.id, cs8: cs8.buffer, sampleRate: at.fs, centerHz: at.centerHz, vga: this.vga(at), rms, ...corrected(at) }, [cs8.buffer]);
      return;
    }
  }

  /** A long capture of a narrow band, moved to zero and decimated in WASM as it comes, so 20 s take a few MB instead of
   *  80. At the full level: weak carriers (a VOR 50 km away) must stand above the radio's own spurs, and steady signals
   *  need no headroom for pulses. */
  private async narrowCapture(c: Capture) {
    const at = await this.tune({ ...this.place(c.centerHz, this.kit.rates.narrow), rms: TARGET_RMS, bursts: false });
    const nc = new NarrowCapture(at.fs, c.centerHz - at.centerHz, Math.round(at.fs / c.sampleRate));
    await this.reduced(c, at, nc, c.centerHz);
  }

  /** Several seconds of a radar's band, of which only the pulses are kept (dsp/src/radar.rs): what they repeat, and the
   *  turn of its antenna. Tuned to the target itself: the detector takes out the DC spike. */
  private async pulseCapture(c: Capture) {
    const at = await this.tune({ fs: c.sampleRate, centerHz: c.centerHz, rms: this.radarRms, bursts: true });
    await this.reduced(c, at, new PulseCapture(at.fs), at.centerHz);
  }

  /** A capture that `w` makes smaller as it comes. */
  private async reduced(c: Capture, at: T, w: NarrowCapture | PulseCapture, centerHz: number) {
    try {
      const want = Math.round(c.sampleRate * c.seconds);
      await this.stream(at, (b) => {
        w.push(b);
        return w.samples() < want;
      });
      const cs8 = w.finish().buffer as ArrayBuffer;
      post({ type: "capture", id: c.id, cs8, sampleRate: c.sampleRate, centerHz, vga: this.vga(at), rms: 0, ...corrected(at) }, [cs8]);
    } finally {
      w.free();
    }
  }

  // ---------- sessions ----------

  private keepLast({ id, bytes }: KeepLast) {
    const cs8 = this.recent?.last(bytes);
    if (!this.recent || !cs8?.length) return post({ type: "captureFailed", id, message: "nothing received yet" });
    const { fs, centerHz } = this.recent;
    post({ type: "capture", id, cs8: cs8.buffer, sampleRate: fs, centerHz, vga: 0, rms: 0 }, [cs8.buffer]);
  }

  /** Takes a session's samples, received `at`: they go to its decoder, and what it heard to the app every second. */
  protected feed(s: Session, at: Place): (cs8: Uint8Array) => void {
    const recent = (this.recent = new Recent(at));
    let last = performance.now();
    return (b) => {
      recent.push(b);
      s.push(b);
      const now = performance.now();
      if (now - last < 1000) return;
      last = now;
      s.report?.();
    };
  }
}
