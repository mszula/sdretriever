// DAB listening in a radio worker: the ensemble's samples to DabListener (Rust: sync, FIC, the station's
// sub-channel), its encoded audio to the browser's own decoder (WebCodecs: HE-AAC with 960-sample frames for
// DAB+, MPEG Layer II through the "mp3" decoder for DAB), PCM out to the main thread like the other listeners.
// A frame lost to reception errors plays as silence of its length, so the player keeps time.
import { DabListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { DabCodec, DabStatus, FromRadio, ListenSettings } from "./protocol.ts";

const STATUS_MS = 500;
const CHUNK_S = 0.1;
/** The most silence put in for a gap; more is a restart, not a gap. */
const MAX_GAP_S = 1;

export class DabChain {
  private l: DabListener;
  private decoder: AudioDecoder | null = null;
  private key = "";
  private codec: DabCodec | null = null;
  /** Timestamp (µs) of the next frame in and the next sample out. */
  private ts = 0;
  private outNext: number | null = null;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private rate = 0;
  private channels = 1;
  private lastStatus = 0;
  private error: string | null = null;
  /** Pictures sent ahead of their time (`at`, ms since the epoch). */
  private ahead: { at: number; image: ArrayBuffer; mime: string }[] = [];
  readonly centerHz: number;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  freqHz: number;
  settings: ListenSettings;

  constructor(
    fs: number,
    centerHz: number,
    freqHz: number,
    settings: ListenSettings,
    post: (m: FromRadio, t?: Transferable[]) => void,
  ) {
    this.centerHz = centerHz;
    this.post = post;
    this.freqHz = freqHz;
    this.settings = settings;
    this.l = new DabListener(fs, freqHz - centerHz);
    this.l.select(settings.dabSid ?? null);
  }

  /** Another station of the same ensemble needs no new stream; anything else does. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode !== "dab" || freqHz !== this.freqHz) return false;
    if (settings.dabSid !== this.settings.dabSid) {
      this.l.select(settings.dabSid ?? null);
      this.closeDecoder();
      this.flush();
      this.codec = null;
      this.ahead = [];
    }
    this.settings = settings;
    return true;
  }

  push(cs8: Uint8Array) {
    this.l.push(cs8);
    const bytes = this.l.take_frames();
    const lens = this.l.frame_lengths();
    const now = performance.now();
    const due = now - this.lastStatus > STATUS_MS;
    // the codec comes with the status; asked for only when due or when the first frames need it
    if (due || (lens.length && !this.codec)) {
      const status = this.l.status() as DabStatus;
      this.codec = status.codec;
      if (due) {
        this.lastStatus = now;
        this.post({ type: "dabStatus", status, audioError: this.error });
      }
    }
    if (lens.length && this.codec) this.decode(bytes, lens, this.codec);
    this.pictures();
  }

  /** Sends on the station's pictures, each when the station wants it shown. */
  private pictures() {
    for (let s = this.l.take_slide(); s; s = this.l.take_slide()) {
      this.ahead.push({ at: s.at() * 1000, image: s.image().buffer as ArrayBuffer, mime: s.mime() });
      s.free();
    }
    const now = Date.now();
    const due = this.ahead.filter((p) => p.at <= now);
    if (!due.length) return;
    this.ahead = this.ahead.filter((p) => p.at > now);
    // of several at once the last counts
    const { image, mime } = due[due.length - 1];
    if (this.settings.dabSid) this.post({ type: "dabSlide", sid: this.settings.dabSid, image, mime }, [image]);
  }

  private decode(bytes: Uint8Array, lens: Uint32Array, c: DabCodec) {
    const key = `${c.codec}/${c.sample_rate}/${c.channels}/${c.description.join(",")}`;
    if (key !== this.key) {
      this.closeDecoder();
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

  private open(c: DabCodec) {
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
    this.closeDecoder();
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

  private closeDecoder() {
    const d = this.decoder;
    this.decoder = null;
    this.key = "";
    this.outNext = null;
    if (d && d.state !== "closed") d.close();
  }

  free() {
    this.closeDecoder();
    this.l.free();
  }
}
