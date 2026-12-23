// Shows a programme's video as the radio sends it on (store.onTvVideo): the browser's decoder (WebCodecs) takes its
// access units from the first key frame on, and its pictures go onto a canvas at the pace of their presentation
// times, a little behind them, since the frames of a multiplex come in bursts.
import type { TvVideoChunk } from "./store.ts";

/** Waiting for the codec and a key frame, showing pictures, or not possible in this browser. */
export type TvPicture = "waiting" | "playing" | "unsupported";

/** How far behind its presentation time a picture is shown: a T2-frame brings a tenth of a second or more at once,
 *  and the workers finish frames out of turn. */
const DELAY_MS = 700;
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
  /** performance.now() minus a picture's presentation time (ms): when it is shown. */
  private offset: number | null = null;
  private failures = 0;
  private shown = false;
  private raf = 0;
  private state: TvPicture = "waiting";
  private readonly canvas: HTMLCanvasElement;
  private readonly onState: (s: TvPicture) => void;

  constructor(canvas: HTMLCanvasElement, onState: (s: TvPicture) => void) {
    this.canvas = canvas;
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
    while (this.frames.length > KEEP) this.frames.shift()!.close();
  }

  private set(s: TvPicture) {
    if (s === this.state) return;
    this.state = s;
    this.onState(s);
  }

  private draw = () => {
    this.raf = requestAnimationFrame(this.draw);
    const first = this.frames[0];
    if (!first) return;
    const now = performance.now();
    const due = (f: VideoFrame) => f.timestamp / 1000 + (this.offset ?? 0);
    // the first picture, or one far off the pace (the stream started over, the page was hidden): the pace starts
    // again from it
    if (this.offset === null || due(first) < now - 1000 || due(first) > now + 5000) this.offset = now + DELAY_MS - first.timestamp / 1000;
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
