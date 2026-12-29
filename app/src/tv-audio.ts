// Plays a programme's sound as the radio sends it on (store.onTv): AC-3 and E-AC-3 decoded there, MPEG audio and AAC by the
// browser's decoder here. Each frame plays at its presentation time on the clock the picture keeps (TvClock), frames back
// to back while they follow on.
import type { TvAudioChunk, TvCodedChunk } from "./store.ts";
import { MOST_SOUND_MS, type TvClock } from "./tv-video.ts";

/** How far a frame may start from where the one before ends and still follow it on, s; past that it plays at its own
 *  time, and one already due is dropped. */
const SLACK_S = 0.04;
/** How much the time from one encoded frame to the next may change, µs; past that something is missing between them. */
const UNEVEN_US = 5000;
/** Errors of the browser's decoder before any sound came out, after which it counts as unable. */
const TRIES = 4;
/** What the centre and the surround channels add to left and right: 3 dB down. */
const SIDE = Math.SQRT1_2;

export class TvAudio {
  private ctx: AudioContext | null = null;
  private gain: GainNode | null = null;
  /** Where the frame played last ends, on the context's clock (s). */
  private next = 0;
  private muted: boolean;
  private closed = false;
  private decoder: AudioDecoder | null = null;
  private codec = "";
  private failures = 0;
  /** The time of the encoded frame before, and from the one before it to that (µs). */
  private lastPts: number | null = null;
  private step: number | null = null;
  private readonly clock: TvClock;
  private readonly onUnable: () => void;

  /** `onUnable`: the browser does not decode this programme's sound. */
  constructor(clock: TvClock, muted: boolean, onUnable: () => void = () => {}) {
    this.clock = clock;
    this.muted = muted;
    this.onUnable = onUnable;
  }

  /** Sound the radio decoded. */
  push(c: TvAudioChunk) {
    let o = 0;
    for (let i = 0; i + 2 < c.meta.length; i += 3) {
      const [pts, rate, n] = [c.meta[i], c.meta[i + 1], c.meta[i + 2]];
      const pcm = c.samples.subarray(o, o + 2 * n);
      o += 2 * n;
      this.arrived(pts);
      const [l, r] = [new Float32Array(n), new Float32Array(n)];
      for (let k = 0; k < n; k++) {
        l[k] = pcm[2 * k];
        r[k] = pcm[2 * k + 1];
      }
      this.play(pts, rate, l, r);
    }
  }

  /** Sound for the browser's decoder. */
  pushCoded(c: TvCodedChunk) {
    const bytes = new Uint8Array(c.data);
    let o = 0;
    for (let i = 0; i + 1 < c.meta.length; i += 2) {
      const data = bytes.subarray(o, o + c.meta[i]);
      o += c.meta[i];
      const pts = c.meta[i + 1];
      this.arrived(pts);
      if (this.failures >= TRIES || Number.isNaN(pts)) continue;
      const step = this.lastPts === null ? null : pts - this.lastPts;
      // a decoder counts the time by its samples, and knows nothing of what is missing
      const gap = step !== null && this.step !== null && Math.abs(step - this.step) > UNEVEN_US;
      [this.lastPts, this.step] = [pts, gap ? null : step];
      const key = JSON.stringify(c.codec);
      if (gap || key !== this.codec || this.decoder?.state !== "configured") this.open(c.codec, key);
      if (this.decoder?.state === "configured") this.decoder.decode(new EncodedAudioChunk({ type: "key", timestamp: pts, data }));
    }
  }

  /** A decoder for what comes next. The one before it finishes what it has. */
  private open(c: TvCodedChunk["codec"], key: string) {
    const before = this.decoder;
    if (before?.state === "configured") void before.flush().then(() => before.close(), () => {});
    this.decoder = null;
    this.codec = key;
    if (typeof AudioDecoder === "undefined") return this.failed(TRIES);
    const d = new AudioDecoder({
      output: (a) => {
        if (!this.closed) this.output(a);
        a.close();
      },
      error: () => this.decoder === d && this.failed(1),
    });
    this.decoder = d;
    try {
      const description = c.description.length ? { description: Uint8Array.from(c.description) } : {};
      d.configure({ codec: c.codec, sampleRate: c.sample_rate, numberOfChannels: c.channels, ...description });
    } catch {
      this.failed(TRIES);
    }
  }

  /** The decoder gave up: the next frames get a new one, unless it never made a sound. */
  private failed(tries: number) {
    this.decoder = null;
    this.failures += tries;
    if (this.failures >= TRIES) this.onUnable();
  }

  private output(a: AudioData) {
    this.failures = 0;
    const planes = Array.from({ length: a.numberOfChannels }, (_, planeIndex) => {
      const p = new Float32Array(a.numberOfFrames);
      a.copyTo(p, { planeIndex, format: "f32-planar" });
      return p;
    });
    const [l, r = l, centre, , ...around] = planes;
    if (centre) {
      // left, right, centre, low frequencies, then the surround channels
      const scale = 1 / (1 + 2 * SIDE);
      for (let k = 0; k < l.length; k++) {
        l[k] = scale * (l[k] + SIDE * (centre[k] + (around[0]?.[k] ?? 0)));
        r[k] = scale * (r[k] + SIDE * (centre[k] + (around[1]?.[k] ?? 0)));
      }
    }
    this.play(a.timestamp, a.sampleRate, l, r);
  }

  /** The picture goes by the clock of the sound that comes in, whether or not it is heard. */
  private arrived(pts: number) {
    const ctx = this.context();
    if (ctx && !Number.isNaN(pts)) this.clock.sound(pts / 1000, performance.now(), latency(ctx) * 1000);
  }

  /** A frame, at its time (µs) or after the one before it. */
  private play(pts: number, rate: number, l: Float32Array<ArrayBuffer>, r: Float32Array<ArrayBuffer>) {
    const { ctx, gain } = this;
    // not allowed to play yet (no click on the page since it loaded): what comes now would only pile up
    if (!ctx || !gain || ctx.state !== "running") return;
    let start = this.next;
    if (!Number.isNaN(pts)) {
      const until = this.clock.until(pts / 1000, performance.now());
      // from before the stream started over
      if (until > MOST_SOUND_MS + latency(ctx) * 1000) return;
      const at = ctx.currentTime + until / 1000 - latency(ctx);
      if (Math.abs(at - this.next) > SLACK_S) start = at;
    }
    if (start < ctx.currentTime) return;
    const buffer = ctx.createBuffer(2, l.length, rate);
    buffer.copyToChannel(l, 0);
    buffer.copyToChannel(r, 1);
    const src = ctx.createBufferSource();
    src.buffer = buffer;
    src.connect(gain);
    src.start(start);
    this.next = start + l.length / rate;
  }

  setMuted(muted: boolean) {
    this.muted = muted;
    if (this.gain) this.gain.gain.value = muted ? 0 : 1;
    // the click on the key lets a context the browser held back play
    if (!muted) void this.ctx?.resume();
  }

  close() {
    this.closed = true;
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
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

/** What is scheduled now comes out of the speakers that much later, s. */
const latency = (ctx: AudioContext) => ctx.outputLatency || ctx.baseLatency || 0;
