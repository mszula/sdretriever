// Shows a programme's video as the radio sends it on (store.onTv): the browser's decoder (WebCodecs) takes its access
// units from the first key frame on, and its pictures go onto a canvas when their presentation times come. A programme
// sends its picture up to a second ahead of its sound, so the units wait here as they came, and are decoded only shortly
// before their time.
import type { TvVideoChunk } from "./store.ts";

/** Waiting for the codec and a key frame, showing pictures, or not possible in this browser. */
export type TvPicture = "waiting" | "playing" | "unsupported";

/** How long after it came in a sound is played, or without sound a picture shown: a T2-frame brings a tenth of a second
 *  or more at once, and the workers finish frames out of turn. */
export const DELAY_MS = 700;
/** What has less than this left to its time came too late to be played well. */
const LEAST_MS = 50;
/** What has more than this left belongs to a stream that started over. */
const MOST_SOUND_MS = DELAY_MS + 1000;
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

type Unit = { key: boolean; pts: number; data: Uint8Array };

export class TvVideo {
  private decoder: VideoDecoder | null = null;
  private codec = "";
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
    if (c.codec !== this.codec) this.open(c.codec);
    const now = performance.now();
    const bytes = new Uint8Array(c.data);
    let o = 0;
    for (let i = 0; i + 2 < c.meta.length; i += 3) {
      const len = c.meta[i];
      const pts = Number.isNaN(c.meta[i + 2]) ? (this.lastPts ?? 0) + 1 : c.meta[i + 2];
      if (this.lastPts !== null && Math.abs(pts - this.lastPts) > JUMP_US) this.startOver(this.units.length);
      this.lastPts = pts;
      this.clock.picture(pts / 1000, now);
      this.units.push({ key: c.meta[i + 1] === 1, pts, data: bytes.subarray(o, o + len) });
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

  private open(codec: string) {
    this.closeDecoder();
    this.codec = codec;
    if (typeof VideoDecoder === "undefined") return this.set("unsupported");
    const d = new VideoDecoder({ output: (f) => this.output(f), error: () => this.failed(d) });
    this.decoder = d;
    VideoDecoder.isConfigSupported({ codec })
      .then((r) => {
        if (this.decoder !== d) return;
        if (!r.supported) return this.set("unsupported");
        this.configure(d);
        // the key frame the codec was read from has been waiting for this
        this.feed();
      })
      .catch(() => this.set("unsupported"));
  }

  private configure(d: VideoDecoder) {
    d.configure({ codec: this.codec, optimizeForLatency: true });
  }

  /** Gives the decoder what is to be shown next, as much as it may hold. */
  private feed() {
    const d = this.decoder;
    if (d?.state !== "configured") return;
    // far behind (a hidden page draws nothing): straight to the last key frame whose time has come
    const now = performance.now();
    const late = this.units.findLastIndex((u) => u.key && this.clock.until(u.pts / 1000, now) < 0);
    if (late > 0) this.startOver(late);
    while (this.units.length && d.decodeQueueSize + this.frames.length < AHEAD) {
      const u = this.units.shift()!;
      // a delta picture means nothing to a decoder that has not had a key frame
      if (!u.key && !this.keyed) continue;
      this.keyed = true;
      try {
        d.decode(new EncodedVideoChunk({ type: u.key ? "key" : "delta", timestamp: u.pts, data: u.data }));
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
    if (this.decoder?.state !== "configured") return;
    this.decoder.reset();
    this.configure(this.decoder);
  }

  /** The decoder gave up (a picture it could not take): a new one waits for the next key frame. */
  private failed(d: VideoDecoder) {
    if (this.decoder !== d) return;
    this.closeDecoder();
    if (!this.shown && ++this.failures >= TRIES) this.set("unsupported");
  }

  private closeDecoder() {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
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
