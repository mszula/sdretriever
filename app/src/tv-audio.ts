// Plays a programme's sound as the radio sends it on (store.onTv), decoded there from AC-3 or E-AC-3: each frame at
// its presentation time on the clock the picture keeps (TvClock), frames back to back while they follow on.
import type { TvAudioChunk } from "./store.ts";
import type { TvClock } from "./tv-video.ts";

/** How far a frame may start from where the one before ends and still follow it on, s; past that it plays at its own
 *  time, and one already due is dropped. */
const SLACK_S = 0.04;

export class TvAudio {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  /** Where the frame played last ends, on the context's clock (s). */
  private next = 0;
  private muted: boolean;
  private readonly clock: TvClock;

  constructor(clock: TvClock, muted: boolean) {
    this.clock = clock;
    this.muted = muted;
  }

  push(c: TvAudioChunk) {
    const ctx = this.context();
    if (!ctx || !this.gain) return;
    const now = performance.now();
    // what is scheduled now comes out of the speakers that much later
    const latency = ctx.outputLatency || ctx.baseLatency || 0;
    let o = 0;
    for (let i = 0; i + 2 < c.meta.length; i += 3) {
      const [pts, rate, n] = [c.meta[i], c.meta[i + 1], c.meta[i + 2]];
      const pcm = c.samples.subarray(o, o + 2 * n);
      o += 2 * n;
      // the picture goes by the sound's clock whether or not it is heard
      if (!Number.isNaN(pts)) this.clock.sound(pts / 1000, now, latency * 1000);
      // not allowed to play yet (no click on the page since it loaded): what comes now would only pile up
      if (ctx.state !== "running") continue;
      let start = this.next;
      if (!Number.isNaN(pts)) {
        const at = ctx.currentTime + this.clock.until(pts / 1000, now) / 1000 - latency;
        if (Math.abs(at - this.next) > SLACK_S) start = at;
      }
      if (start < ctx.currentTime) continue;
      const buffer = ctx.createBuffer(2, n, rate);
      const [l, r] = [new Float32Array(n), new Float32Array(n)];
      for (let k = 0; k < n; k++) {
        l[k] = pcm[2 * k];
        r[k] = pcm[2 * k + 1];
      }
      buffer.copyToChannel(l, 0);
      buffer.copyToChannel(r, 1);
      const src = ctx.createBufferSource();
      src.buffer = buffer;
      src.connect(this.gain);
      src.start(start);
      this.next = start + n / rate;
    }
  }

  setMuted(muted: boolean) {
    this.muted = muted;
    if (this.gain) this.gain.gain.value = muted ? 0 : 1;
    // the click on the key lets a context the browser held back play
    if (!muted) void this.ctx?.resume();
  }

  close() {
    void this.ctx?.close();
    this.ctx = null;
    this.gain = null;
  }

  /** The audio context, made with the first sound: the click that started watching lets it play. */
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
