// Where the listening thread keeps the sound of an HD Radio programme (hd-sound.ts) until its turn.

/** The sound comes a second and a half at a time, and may be late when RDS is read at that moment: the first waits this
 *  long. Every time none was left to play the wait gets twice as long, up to MOST_LEAD_S: the computer may be slow. */
const LEAD_S = 0.5;
const MOST_LEAD_S = 2;
/** More than this has gathered only if the samples stopped being taken. */
const MOST_S = 8;

export class HdQueue {
  private parts: Float32Array[] = [];
  private length = 0;
  /** Values taken from the first part. */
  private used = 0;
  private lead = LEAD_S;
  /** How many values to let go by before it plays, once there is any. */
  private wait: number;
  private playing = false;
  private readonly rate: number;

  /** `rate` of the interleaved stereo it holds. */
  constructor(rate: number) {
    this.rate = rate;
    this.wait = 2 * rate * LEAD_S;
  }

  push(samples: Float32Array) {
    this.parts.push(samples);
    this.length += samples.length;
    while (this.length > 2 * this.rate * MOST_S) {
      this.length -= this.parts.shift()!.length - this.used;
      this.used = 0;
    }
  }

  /** The next `n` values, or null while there aren't as many: before the first of them, and when reception breaks off. */
  take(n: number): Float32Array | null {
    if (this.length < n) {
      if (this.playing) this.lead = Math.min(MOST_LEAD_S, 2 * this.lead);
      this.playing = false;
      this.wait = 2 * this.rate * this.lead;
      return null;
    }
    if (this.wait > 0) {
      this.wait -= n;
      return null;
    }
    this.playing = true;
    const out = new Float32Array(n);
    for (let at = 0; at < n; ) {
      const piece = this.parts[0].subarray(this.used, this.used + n - at);
      out.set(piece, at);
      at += piece.length;
      this.used += piece.length;
      if (this.used === this.parts[0].length) {
        this.parts.shift();
        this.used = 0;
      }
    }
    this.length -= n;
    return out;
  }
}
