// Shows an analogue picture as the radio sends it on (store.onPicture), field after field, and plays its sound. Both carry
// the time of the stream they were received at, which one clock turns into the time to show them.
import type { PictureChunk } from "./store.ts";

/** How long after it came in a picture is shown and its sound heard: the radio's transfers and the decoder bring them
 *  unevenly. A drone's pilot would want less, a listener doesn't notice. */
export const DELAY_MS = 150;
/** What has less than this left to its time is late: the clock is set back. */
const LEAST_MS = 10;
/** What has more than this left came sooner than the clock was set by: the decoder has caught up. */
const MOST_MS = DELAY_MS + 250;

/** When what was received at `atMs` of the stream is due, by `now` (performance.now(), ms). */
export class PictureClock {
  private offset: number | null = null;

  /** Something for `atMs` came in: how long until it is due. */
  came(atMs: number, now: number): number {
    const left = this.offset === null ? -Infinity : atMs + this.offset - now;
    if (left < LEAST_MS || left > MOST_MS) this.offset = now + DELAY_MS - atMs;
    return this.until(atMs, now);
  }

  until(atMs: number, now: number): number {
    return this.offset === null ? Infinity : atMs + this.offset - now;
  }
}

/** Pictures waiting for their time at most: a quarter of a second of them. A hidden page shows none. */
const QUEUE = 16;
/** How far a piece of sound may be from where the one before ends and still follow it on, s. */
const SLACK_S = 0.05;

type Frame = Extract<PictureChunk, { type: "pictureFrame" }>;
type Sound = Extract<PictureChunk, { type: "pictureSound" }>;

export class PicturePlayer {
  private readonly clock = new PictureClock();
  private readonly canvas: HTMLCanvasElement;
  private queue: Frame[] = [];
  private tick = 0;
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  /** Where the sound played last ends, on the audio's clock (s). */
  private next = 0;
  /** Pieces of sound that have not ended yet. */
  private playing = new Set<AudioBufferSourceNode>();
  private muted: boolean;

  constructor(canvas: HTMLCanvasElement, muted: boolean) {
    this.canvas = canvas;
    this.muted = muted;
    this.tick = requestAnimationFrame(this.draw);
  }

  push(c: PictureChunk) {
    const now = performance.now();
    if (c.type === "pictureSound") return this.play(c, now);
    this.clock.came(c.atS * 1000, now);
    this.queue.push(c);
    if (this.queue.length > QUEUE) this.queue.shift();
  }

  setMuted(muted: boolean) {
    this.muted = muted;
    if (this.gain) this.gain.gain.value = muted ? 0 : 1;
    // the click on the key lets a context the browser held back play
    if (!muted) void this.ctx?.resume();
  }

  close() {
    cancelAnimationFrame(this.tick);
    this.queue = [];
    void this.ctx?.close();
    this.ctx = this.gain = null;
  }

  /** The newest picture that is due. */
  private draw = () => {
    this.tick = requestAnimationFrame(this.draw);
    const now = performance.now();
    let due: Frame | undefined;
    while (this.queue.length && this.clock.until(this.queue[0].atS * 1000, now) <= 0) due = this.queue.shift();
    if (!due) return;
    const { width, height, rgba } = due;
    if (this.canvas.width !== width || this.canvas.height !== height) [this.canvas.width, this.canvas.height] = [width, height];
    this.canvas.getContext("2d")?.putImageData(new ImageData(rgba, width, height), 0, 0);
  };

  private play({ samples, rate, atS }: Sound, now: number) {
    const ctx = this.context();
    const left = this.clock.came(atS * 1000, now) / 1000;
    // not allowed to play yet (no click on the page since it loaded): what comes now would only pile up
    if (!ctx || !this.gain || ctx.state !== "running") return;
    // what is scheduled now comes out of the speakers that much later
    const at = ctx.currentTime + left - (ctx.outputLatency || ctx.baseLatency || 0);
    const start = Math.abs(at - this.next) > SLACK_S ? at : this.next;
    if (start < ctx.currentTime) {
      this.next = 0;
      return;
    }
    // the clock went forward: what was to be heard after this begins is not heard on top of it
    if (start < this.next) for (const s of this.playing) s.stop(start);
    const buffer = ctx.createBuffer(1, samples.length, rate);
    buffer.copyToChannel(samples, 0);
    const src = ctx.createBufferSource();
    src.buffer = buffer;
    src.connect(this.gain);
    this.playing.add(src);
    src.onended = () => this.playing.delete(src);
    src.start(start);
    this.next = start + samples.length / rate;
  }

  private context(): AudioContext | null {
    if (this.ctx) return this.ctx;
    if (typeof AudioContext === "undefined") return null;
    const ctx = new AudioContext();
    const gain = ctx.createGain();
    gain.gain.value = this.muted ? 0 : 1;
    gain.connect(ctx.destination);
    void ctx.resume();
    [this.ctx, this.gain] = [ctx, gain];
    return ctx;
  }
}
