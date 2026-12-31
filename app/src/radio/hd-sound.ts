// The sound of an HD Radio programme beside the FM station it belongs to, in the worker that reads HD Radio
// (rds.worker.ts): frames of AAC (dsp/src/hdc.rs) to the browser's own decoder, and out in stereo at the rate of the FM
// sound whose place it takes, so that the player and a recording go on when one follows the other.
import { Resampler } from "../dsp/pkg/sdretriever_dsp.js";
import type { SoundCodec } from "./protocol.ts";

export class HdSound {
  /** Why the browser can't decode it. */
  error: string | null = null;
  private decoder: AudioDecoder | null = null;
  private resampler: Resampler | null = null;
  private channels = 0;
  /** Timestamp of the next frame, µs. */
  private next = 0;
  private readonly rate: number;
  private readonly out: (samples: Float32Array) => void;

  /** `rate`: what is asked for; `out` gets interleaved stereo. */
  constructor(rate: number, out: (samples: Float32Array) => void) {
    this.rate = rate;
    this.out = out;
  }

  /** Frames end to end, told apart by their `lengths`. */
  push(frames: Uint8Array, lengths: Uint32Array, codec: SoundCodec) {
    if (codec.channels !== this.channels) this.close();
    let at = 0;
    for (const n of lengths) {
      this.decode(frames.subarray(at, at + n), codec);
      this.next += (codec.frame_samples / codec.sample_rate) * 1e6;
      at += n;
    }
  }

  private decode(data: Uint8Array, codec: SoundCodec) {
    if (typeof AudioDecoder === "undefined") {
      this.error = "WebCodecs";
      return;
    }
    try {
      if (this.decoder?.state !== "configured") this.open(codec);
      this.decoder!.decode(new EncodedAudioChunk({ type: "key", timestamp: this.next, data }));
    } catch (e) {
      this.fail(e);
    }
  }

  private open(codec: SoundCodec) {
    this.close();
    this.channels = codec.channels;
    this.decoder = new AudioDecoder({
      output: (a) => {
        this.error = null;
        this.output(a);
      },
      error: (e) => this.fail(e),
    });
    this.decoder.configure({
      codec: codec.codec,
      sampleRate: codec.sample_rate,
      numberOfChannels: codec.channels,
      description: Uint8Array.from(codec.description),
    });
  }

  private fail(e: unknown) {
    this.error = e instanceof Error ? e.message : String(e);
    // a broken frame can end the decoder: the next one opens another
    this.close();
  }

  private output(a: AudioData) {
    const { numberOfFrames: n, sampleRate } = a;
    this.resampler ??= new Resampler(sampleRate, this.rate);
    const side = (planeIndex: number) => {
      const s = new Float32Array(n);
      a.copyTo(s, { planeIndex, format: "f32-planar" });
      return s;
    };
    const left = side(0);
    const right = a.numberOfChannels > 1 ? side(1) : left;
    a.close();
    const s = this.resampler.push_f32(Float32Array.from({ length: 2 * n }, (_, i) => (i % 2 ? right : left)[i >> 1]));
    if (s.length) this.out(s);
  }

  close() {
    if (this.decoder && this.decoder.state !== "closed") this.decoder.close();
    this.decoder = null;
    this.resampler?.free();
    this.resampler = null;
    this.channels = 0;
  }
}
