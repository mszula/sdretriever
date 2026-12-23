// Shows a programme's video as the radio sends it on (store.onTv): the browser's decoder (WebCodecs) takes its access
// units from the first key frame on, and its pictures go onto a canvas at the pace of their presentation times, a
// little behind them, since the frames of a multiplex come in bursts. The sound (tv-audio.ts) keeps the same clock.
import type { TvVideoChunk } from "./store.ts";

/** Waiting for the codec and a key frame, showing pictures, or not possible in this browser. */
export type TvPicture = "waiting" | "playing" | "unsupported";

/** How far behind its presentation time a picture is shown, or a sound played: a T2-frame brings a tenth of a second
 *  or more at once, and the workers finish frames out of turn. */
export const DELAY_MS = 700;

/** The programme's clock, which its picture and sound share: when a presentation time comes, as performance.now()
 *  minus it (ms), set by whichever comes first, and again when the picture is far off it or loses it. */
export class TvClock {
  offset: number | null = null;
}
/** Pictures kept decoded at most: a decoder has only so many, and stalls while all are held. */
const KEEP = 24;
/** Errors of the decoder before any picture came out, after which it counts as unable. */
const TRIES = 4;

export class TvVideo {
  private decoder: VideoDecoder | null = null;
  private codec = "";
  private keyed = false;
  private lastPts = 0;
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
    const d = this.decoder;
    if (!d || d.state !== "configured") return;
    const bytes = new Uint8Array(c.data);
    let o = 0;
    for (let i = 0; i + 2 < c.meta.length; i += 3) {
      const len = c.meta[i];
      const key = c.meta[i + 1] === 1;
      const pts = Number.isNaN(c.meta[i + 2]) ? this.lastPts + 1 : c.meta[i + 2];
      const unit = bytes.subarray(o, o + len);
      o += len;
      // a delta picture means nothing to a decoder that has not had a key frame
      if (!key && !this.keyed) continue;
      this.keyed = true;
      this.lastPts = pts;
      try {
        d.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: pts, data: unit }));
      } catch {
        return this.failed(d);
      }
    }
  }

  close() {
    cancelAnimationFrame(this.raf);
    this.closeDecoder();
    for (const f of this.frames) f.close();
    this.frames = [];
  }

  private open(codec: string) {
    this.closeDecoder();
    this.codec = codec;
    this.keyed = false;
    if (typeof VideoDecoder === "undefined") return this.set("unsupported");
    const d = new VideoDecoder({ output: (f) => this.output(f), error: () => this.failed(d) });
    this.decoder = d;
    VideoDecoder.isConfigSupported({ codec })
      .then((r) => {
        if (this.decoder !== d) return;
        if (!r.supported) return this.set("unsupported");
        d.configure({ codec, optimizeForLatency: true });
      })
      .catch(() => this.set("unsupported"));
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
  }

  private output(f: VideoFrame) {
    this.frames.push(f);
    while (this.frames.length > KEEP) {
      const old = this.frames.shift()!;
      // gone before its time: the pace is further behind than the pictures kept, and starts again
      const { clock } = this;
      if (clock.offset !== null && old.timestamp / 1000 + clock.offset > performance.now()) clock.offset = null;
      old.close();
    }
  }

  private set(s: TvPicture) {
    if (s === this.state) return;
    this.state = s;
    this.onState(s);
  }

  private draw = () => {
    this.raf = requestAnimationFrame(this.draw);
    const last = this.frames.at(-1);
    if (!last) return;
    const now = performance.now();
    const clock = this.clock;
    const due = (f: VideoFrame) => f.timestamp / 1000 + (clock.offset ?? 0);
    // the first pictures, a pace lost, or pictures far off it (the stream started over): the pace starts again from
    // the newest, since the older ones may be gone before a pace set by them comes to them (the first drawing came
    // late, the page was hidden)
    if (clock.offset === null || due(last) < now - 1000 || due(last) > now + 5000) clock.offset = now + DELAY_MS - last.timestamp / 1000;
    let show: VideoFrame | null = null;
    while (this.frames.length && due(this.frames[0]) <= now) {
      show?.close();
      show = this.frames.shift()!;
    }
    if (!show) return;
    const { canvas } = this;
    if (canvas.width !== show.displayWidth || canvas.height !== show.displayHeight) {
      canvas.width = show.displayWidth;
      canvas.height = show.displayHeight;
    }
    canvas.getContext("2d")?.drawImage(show, 0, 0, canvas.width, canvas.height);
    show.close();
    this.shown = true;
    this.set("playing");
  };
}
