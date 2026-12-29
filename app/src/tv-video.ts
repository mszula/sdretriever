// Shows a programme's video as the radio sends it on (store.onTv): a decoder (the browser's by WebCodecs, or ours in
// tv-picture.worker.ts) takes its access units from the first key frame on, and its pictures go onto a canvas when their
// presentation times come. A programme
// sends its picture up to a second ahead of its sound, so the units wait here as they came, and are decoded only shortly
// before their time.
import type { TvVideoChunk } from "./store.ts";
import type { FromTvPicture, ToTvPicture } from "./tv-picture.worker.ts";

/** Waiting for the codec and a key frame, showing pictures, or not possible in this browser. */
export type TvPicture = "waiting" | "playing" | "unsupported";

/** How long after it came in a sound is played, or without sound a picture shown: a T2-frame brings a tenth of a second
 *  or more at once, and the workers finish frames out of turn. */
export const DELAY_MS = 700;
/** What has less than this left to its time came too late to be played well. */
const LEAST_MS = 50;
/** What has more than this left belongs to a stream that started over. */
export const MOST_SOUND_MS = DELAY_MS + 2000;
const MOST_PICTURE_MS = 5000;
/** The sound has the clock to itself as long as it comes at least this often. */
const SOUND_EVERY_MS = 1000;

/** The programme's clock, which its picture and sound share: when a presentation time comes (all in ms, `now` by
 *  performance.now()). The sound sets it, since it comes last before its time, and the picture only where there is no
 *  sound. It is set again when something comes too late for it, so that a stream held up on the way goes on whole. */
export class TvClock {
  private offset: number | null = null;
  private soundAt = -Infinity;

  /** How long it is until `pts`. */
  until(pts: number, now: number): number {
    return this.offset === null ? Infinity : pts + this.offset - now;
  }

  /** Sound for `pts` came in; `latency`: what it takes from being played to being heard. */
  sound(pts: number, now: number, latency: number) {
    this.soundAt = now;
    this.keep(pts, now, LEAST_MS + latency, MOST_SOUND_MS + latency);
  }

  /** A picture for `pts` came in. */
  picture(pts: number, now: number) {
    if (now - this.soundAt > SOUND_EVERY_MS) this.keep(pts, now, LEAST_MS, MOST_PICTURE_MS);
  }

  private keep(pts: number, now: number, least: number, most: number) {
    const left = this.until(pts, now);
    if (this.offset === null || left < least || left > most) this.offset = now + DELAY_MS - pts;
  }
}

/** Pictures decoded ahead of their time at most: a decoder has only so many, and stalls while all are held. */
const AHEAD = 10;
/** Presentation times this far apart from one unit to the next, µs: the stream started over, or a long piece is missing. */
const JUMP_US = 1_000_000;
/** Errors of the decoder before any picture came out, after which it counts as unable. */
const TRIES = 4;

/** `timed`: the stream gave its time, instead of the one before it. */
type Unit = { key: boolean; pts: number; timed: boolean; data: Uint8Array };

/** What a decoder's pictures and its giving up go to. */
type Out = { picture: (f: VideoFrame) => void; failed: () => void };

interface Decoder {
  /** Whether it takes units, and how many it has not dealt with yet. */
  readonly ready: boolean;
  readonly waiting: number;
  decode(u: Unit): void;
  /** Forgets everything given to it: a key frame comes next. */
  reset(): void;
  close(): void;
}

/** The browser's own decoder. */
class BrowserDecoder implements Decoder {
  private readonly d: VideoDecoder;
  private readonly codec: string;

  constructor(codec: string, out: Out) {
    this.codec = codec;
    this.d = new VideoDecoder({ output: out.picture, error: out.failed });
    this.configure();
  }

  static async takes(codec: string): Promise<boolean> {
    if (typeof VideoDecoder === "undefined") return false;
    return VideoDecoder.isConfigSupported({ codec }).then((r) => !!r.supported, () => false);
  }

  get ready() {
    return this.d.state === "configured";
  }

  get waiting() {
    return this.d.decodeQueueSize;
  }

  decode(u: Unit) {
    this.d.decode(new EncodedVideoChunk({ type: u.key ? "key" : "delta", timestamp: u.pts, data: u.data as Uint8Array<ArrayBuffer> }));
  }

  reset() {
    this.d.reset();
    this.configure();
  }

  close() {
    if (this.d.state !== "closed") this.d.close();
  }

  private configure() {
    this.d.configure({ codec: this.codec, optimizeForLatency: true });
  }
}

/** Ours, in a worker, for what the browser has no decoder for or does not deinterlace. */
class WorkerDecoder implements Decoder {
  private readonly worker = new Worker(new URL("./tv-picture.worker.ts", import.meta.url), { type: "module" });
  private readonly codec: string;
  /** Pictures of an earlier run are of no use any more. */
  private run = 0;
  readonly ready = true;
  waiting = 0;

  constructor(codec: string, out: Out) {
    this.codec = codec;
    this.worker.onmessage = (e: MessageEvent<FromTvPicture>) => {
      const m = e.data;
      if (m.type === "picture" && m.run !== this.run) m.frame.close();
      if (m.run !== this.run) return;
      if (m.type === "picture") out.picture(m.frame);
      else if (m.type === "done") this.waiting -= m.units;
      else out.failed();
    };
    this.worker.onerror = () => out.failed();
  }

  static async takes(codec: string): Promise<boolean> {
    if (codec === "mpeg2" || codec === "avs") return typeof VideoFrame !== "undefined";
    return BrowserDecoder.takes(codec);
  }

  decode(u: Unit) {
    this.waiting++;
    // the units before it may still be wanted, and share its buffer
    const data = u.data.slice();
    this.post({ type: "unit", run: this.run, codec: this.codec, key: u.key, pts: u.timed || !OURS.has(this.codec) ? u.pts : NaN, data }, [data.buffer]);
  }

  reset() {
    this.waiting = 0;
    this.post({ type: "reset", run: ++this.run });
  }

  close() {
    this.worker.terminate();
  }

  private post(m: ToTvPicture, t: Transferable[] = []) {
    this.worker.postMessage(m, t);
  }
}
/** Codecs decoded by us from beginning to end. */
const OURS = new Set(["mpeg2", "avs"]);

export class TvVideo {
  private decoder: Decoder | null = null;
  private codec = "";
  /** Counts the decoders, as one may be asked for while another is being made. */
  private opened = 0;
  private keyed = false;
  private lastPts: number | null = null;
  /** What came in and is not in the decoder yet, in its order. */
  private units: Unit[] = [];
  /** What came out of the decoder and waits for its time. */
  private frames: VideoFrame[] = [];
  private failures = 0;
  private shown = false;
  private raf = 0;
  private state: TvPicture = "waiting";
  private readonly canvas: HTMLCanvasElement;
  private readonly clock: TvClock;
  private readonly onState: (s: TvPicture) => void;

  constructor(canvas: HTMLCanvasElement, clock: TvClock, onState: (s: TvPicture) => void) {
    this.canvas = canvas;
    this.clock = clock;
    this.onState = onState;
    // the last picture of a programme watched before
    canvas.getContext("2d")?.clearRect(0, 0, canvas.width, canvas.height);
    this.raf = requestAnimationFrame(this.draw);
  }

  push(c: TvVideoChunk) {
    if (!c.codec || this.state === "unsupported") return;
    if (c.codec !== this.codec) this.open(c.codec, c.interlaced);
    const now = performance.now();
    const bytes = new Uint8Array(c.data);
    let o = 0;
    for (let i = 0; i + 2 < c.meta.length; i += 3) {
      const len = c.meta[i];
      const timed = !Number.isNaN(c.meta[i + 2]);
      const pts = timed ? c.meta[i + 2] : (this.lastPts ?? 0) + 1;
      if (this.lastPts !== null && Math.abs(pts - this.lastPts) > JUMP_US) this.startOver(this.units.length);
      this.lastPts = pts;
      if (timed) this.clock.picture(pts / 1000, now);
      this.units.push({ key: c.meta[i + 1] === 1, pts, timed, data: bytes.subarray(o, o + len) });
      o += len;
    }
    this.feed();
  }

  close() {
    cancelAnimationFrame(this.raf);
    this.closeDecoder();
    this.units = [];
    this.dropFrames();
  }

  private open(codec: string, interlaced: boolean) {
    this.closeDecoder();
    this.codec = codec;
    const token = ++this.opened;
    const Kind = interlaced || OURS.has(codec) ? WorkerDecoder : BrowserDecoder;
    void Kind.takes(codec).then((can) => {
      if (this.opened !== token || this.codec !== codec) return;
      if (!can) return this.set("unsupported");
      const d: Decoder = new Kind(codec, { picture: (f) => (this.decoder === d ? this.output(f) : f.close()), failed: () => this.failed(d) });
      this.decoder = d;
      // the key frame the codec was read from has been waiting for this
      this.feed();
    });
  }

  /** Gives the decoder what is to be shown next, as much as it may hold. */
  private feed() {
    const d = this.decoder;
    if (!d?.ready) return;
    // far behind (a hidden page draws nothing): straight to the last key frame whose time has come
    const now = performance.now();
    const late = this.units.findLastIndex((u) => u.key && this.clock.until(u.pts / 1000, now) < 0);
    if (late > 0) this.startOver(late);
    while (this.units.length && d.waiting + this.frames.length < AHEAD) {
      const u = this.units.shift()!;
      // a delta picture means nothing to a decoder that has not had a key frame
      if (!u.key && !this.keyed) continue;
      this.keyed = true;
      try {
        d.decode(u);
      } catch {
        return this.failed(d);
      }
    }
  }

  /** Leaves out the next `n` units and what is decoded, and goes on from the key frame after them. */
  private startOver(n: number) {
    this.units.splice(0, n);
    this.dropFrames();
    this.keyed = false;
    if (this.decoder?.ready) this.decoder.reset();
  }

  /** The decoder gave up (a picture it could not take): a new one waits for the next key frame. */
  private failed(d: Decoder) {
    if (this.decoder !== d) return;
    this.closeDecoder();
    if (!this.shown && ++this.failures >= TRIES) this.set("unsupported");
  }

  private closeDecoder() {
    this.decoder?.close();
    this.decoder = null;
    this.codec = "";
    this.keyed = false;
  }

  private dropFrames() {
    for (const f of this.frames) f.close();
    this.frames = [];
  }

  private output(f: VideoFrame) {
    this.frames.push(f);
    // the first picture stands until its time comes: better than nothing while the sound already plays
    if (!this.shown) this.show(f);
  }

  private set(s: TvPicture) {
    if (s === this.state) return;
    this.state = s;
    this.onState(s);
  }

  private draw = () => {
    this.raf = requestAnimationFrame(this.draw);
    const now = performance.now();
    let due: VideoFrame | null = null;
    while (this.frames.length && this.clock.until(this.frames[0].timestamp / 1000, now) <= 0) {
      due?.close();
      due = this.frames.shift()!;
    }
    if (due) {
      this.show(due);
      due.close();
    }
    this.feed();
  };

  private show(f: VideoFrame) {
    const { canvas } = this;
    if (canvas.width !== f.displayWidth || canvas.height !== f.displayHeight) {
      canvas.width = f.displayWidth;
      canvas.height = f.displayHeight;
    }
    canvas.getContext("2d")?.drawImage(f, 0, 0, canvas.width, canvas.height);
    this.shown = true;
    this.set("playing");
  }
}
