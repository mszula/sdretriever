// Recording what the receiver plays, as a WAV file: 16-bit samples at the rate and in the channels the sound comes in,
// so nothing is resampled. The squelch's silence is in it, so the time in the file is the time on the air.

/** Samples gathered before they go to the browser's own storage (a Blob may live on the disk), a second or more. */
const PART_SAMPLES = 1 << 20;
/** Where a file is full and the next one begins, bytes: a WAV holds its size in 32 bits, which some programs read as
 *  signed. An hour and a half in stereo, three hours of a narrow channel. */
const MAX_BYTES = 1e9;
const HEADER_BYTES = 44;

export class SoundTape {
  readonly rate: number;
  readonly channels: number;
  private readonly maxBytes: number;
  private parts: Blob[] = [];
  private part = new Int16Array(PART_SAMPLES);
  private filled = 0;
  private samples = 0;

  constructor(rate: number, channels: number, maxBytes = MAX_BYTES) {
    this.rate = rate;
    this.channels = channels;
    this.maxBytes = maxBytes;
  }

  get bytes(): number {
    return HEADER_BYTES + 2 * this.samples;
  }

  get seconds(): number {
    return this.samples / this.channels / this.rate;
  }

  /** Whether this sound can go on in the same file. */
  takes(samples: Float32Array, rate: number, channels: number): boolean {
    return rate === this.rate && channels === this.channels && this.bytes + 2 * samples.length <= this.maxBytes;
  }

  push(samples: Float32Array) {
    for (const v of samples) {
      if (this.filled === this.part.length) this.store();
      this.part[this.filled++] = Math.round(Math.min(1, Math.max(-1, v)) * 32767);
    }
    this.samples += samples.length;
  }

  private store() {
    this.parts.push(new Blob([this.part.subarray(0, this.filled)]));
    this.filled = 0;
  }

  /** The file, with all there is so far. */
  wav(): Blob {
    this.store();
    return new Blob([wavHeader(Math.round(this.rate), this.channels, 2 * this.samples), ...this.parts], { type: "audio/wav" });
  }
}

/** The header of a WAV with 16-bit samples. */
function wavHeader(rate: number, channels: number, dataBytes: number): ArrayBuffer {
  const v = new DataView(new ArrayBuffer(HEADER_BYTES));
  const tag = (at: number, s: string) => [...s].forEach((c, i) => v.setUint8(at + i, c.charCodeAt(0)));
  tag(0, "RIFF");
  v.setUint32(4, HEADER_BYTES - 8 + dataBytes, true);
  tag(8, "WAVE");
  tag(12, "fmt ");
  v.setUint32(16, 16, true);
  v.setUint16(20, 1, true); // PCM
  v.setUint16(22, channels, true);
  v.setUint32(24, rate, true);
  v.setUint32(28, rate * channels * 2, true);
  v.setUint16(32, channels * 2, true);
  v.setUint16(34, 16, true);
  tag(36, "data");
  v.setUint32(40, dataBytes, true);
  return v.buffer;
}

/** A length as minutes and seconds, with hours when there are any: 0:07, 12:30, 1:02:03. */
export function lasting(seconds: number): string {
  const s = Math.floor(seconds);
  const two = (v: number) => String(v).padStart(2, "0");
  const min = Math.floor(s / 60);
  return min < 60 ? `${min}:${two(s % 60)}` : `${Math.floor(min / 60)}:${two(min % 60)}:${two(s % 60)}`;
}
