// What a decoder in another worker has waiting, in samples of its stream. When it falls behind, a long piece is left out
// at once rather than many short ones: after each gap a picture has to find its place again.

/** Waiting at most, seconds of the stream; past that nothing more is sent until only so much is left. */
const MOST_S = 0.7;
const ENOUGH_S = 0.1;

export class Backlog {
  private waiting = 0;
  private skipped = 0;
  private dropping = false;
  private counted = { sent: 0, left: 0 };
  private readonly fs: number;

  constructor(fs: number) {
    this.fs = fs;
  }

  /** A block of the stream: the samples left out before it, or null when it is to be left out too. */
  take(samples: number): number | null {
    const s = this.waiting / this.fs;
    this.dropping = s > (this.dropping ? ENOUGH_S : MOST_S);
    if (this.dropping) {
      this.skipped += samples;
      this.counted.left += samples;
      return null;
    }
    const before = this.skipped;
    this.skipped = 0;
    this.waiting += samples;
    this.counted.sent += samples;
    return before;
  }

  /** The decoder is through with so many. */
  done(samples: number) {
    this.waiting -= samples;
  }

  /** The share left out since the last call. */
  dropped(): number {
    const { sent, left } = this.counted;
    this.counted = { sent: 0, left: 0 };
    return left / Math.max(1, sent + left);
  }
}
