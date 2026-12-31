// Encoded sound to the browser's own decoder (WebCodecs) in a radio worker, and PCM out to the main thread like the
// other listeners. A frame lost to reception errors plays as silence of its length, so the player keeps time.
import type { FromRadio, SoundCodec } from "./protocol.ts";

const CHUNK_S = 0.1;
/** The most silence put in for a gap; more is a restart, not a gap. */
const MAX_GAP_S = 1;

export class CodedSound {
  private decoder: AudioDecoder | null = null;
  private key = "";
  /** Timestamp (µs) of the next frame in and the next sample out. */
  private ts = 0;
  private outNext: number | null = null;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private rate = 0;
  private channels = 1;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  /** Why the browser's decoder refused the sound. */
  error: string | null = null;

  constructor(post: (m: FromRadio, t?: Transferable[]) => void) {
    this.post = post;
  }

  /** Frames end to end, `lens` telling them apart (0: a lost one). */
  decode(bytes: Uint8Array, lens: Uint32Array, c: SoundCodec) {
    const key = `${c.codec}/${c.sample_rate}/${c.channels}/${c.description.join(",")}`;
    if (key !== this.key) {
      this.close();
      this.open(c);
      this.key = key;
    }
    const frameUs = (c.frame_samples / c.sample_rate) * 1e6;
    let o = 0;
    for (const n of lens) {
      // a lost frame is not decoded: the gap it leaves in the timestamps becomes silence on the way out
      if (n > 0 && this.decoder?.state === "configured") {
        try {
          this.decoder.decode(new EncodedAudioChunk({ type: "key", timestamp: this.ts, data: bytes.subarray(o, o + n) }));
        } catch (e) {
          this.fail(e);
        }
      }
      this.ts += frameUs;
      o += n;
    }
  }

  private open(c: SoundCodec) {
    if (typeof AudioDecoder === "undefined") {
      this.error = "This browser has no audio decoder (WebCodecs).";
      return;
    }
    const d = new AudioDecoder({
      output: (a) => this.output(a),
      error: (e) => this.fail(e),
    });
    try {
      d.configure({
        codec: c.codec,
        sampleRate: c.sample_rate,
        numberOfChannels: c.channels,
        ...(c.description.length ? { description: Uint8Array.from(c.description) } : {}),
      });
      this.decoder = d;
      this.error = null;
    } catch (e) {
      this.fail(e);
    }
  }

  private fail(e: unknown) {
    this.error = e instanceof Error ? e.message : String(e);
    // a broken frame can close the decoder: the next frames open a new one
    this.close();
  }

  private output(a: AudioData) {
    const n = a.numberOfFrames;
    const ch = Math.min(2, a.numberOfChannels);
    if (a.sampleRate !== this.rate || ch !== this.channels) {
      this.flush();
      this.rate = a.sampleRate;
      this.channels = ch;
      this.outNext = null;
    }
    if (this.outNext !== null) {
      const gapUs = a.timestamp - this.outNext;
      if (gapUs > 0.5 * (n / a.sampleRate) * 1e6 && gapUs < MAX_GAP_S * 1e6) {
        const len = Math.round((gapUs / 1e6) * a.sampleRate) * ch;
        this.queue(new Float32Array(len));
      }
    }
    this.outNext = a.timestamp + (n / a.sampleRate) * 1e6;
    const planes: Float32Array[] = [];
    for (let c = 0; c < ch; c++) {
      const p = new Float32Array(n);
      a.copyTo(p, { planeIndex: c, format: "f32-planar" });
      planes.push(p);
    }
    a.close();
    if (ch === 1) {
      this.queue(planes[0]);
    } else {
      const out = new Float32Array(2 * n);
      for (let i = 0; i < n; i++) {
        out[2 * i] = planes[0][i];
        out[2 * i + 1] = planes[1][i];
      }
      this.queue(out);
    }
  }

  private queue(s: Float32Array) {
    this.pending.push(s);
    this.pendingLen += s.length;
    if (this.pendingLen >= this.rate * this.channels * CHUNK_S) this.flush();
  }

  private flush() {
    if (!this.pendingLen) return;
    const out = new Float32Array(this.pendingLen);
    let o = 0;
    for (const p of this.pending) {
      out.set(p, o);
      o += p.length;
    }
    this.pending = [];
    this.pendingLen = 0;
    this.post({ type: "audio", samples: out, rate: this.rate, channels: this.channels }, [out.buffer]);
  }

  /** Another station: what is decoded so far still plays. */
  reset() {
    this.close();
    this.flush();
  }

  close() {
    const d = this.decoder;
    this.decoder = null;
    this.key = "";
    this.outNext = null;
    if (d && d.state !== "closed") d.close();
  }
}
