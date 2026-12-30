// The last seconds of what a session receives, so that something heard a moment ago can still be saved.
import type { Place } from "./reception.ts";

/** How far back it goes, unless that takes more than MOST_BYTES (2.4 s of a HackRF's 20 MS/s). */
const LONGEST_S = 20;
/** As much as a recording made on request takes at most. */
const MOST_BYTES = 96e6;

export class Recent {
  readonly fs: number;
  readonly centerHz: number;
  private readonly ring: Uint8Array;
  /** Where the next byte goes, and how many there are. */
  private at = 0;
  private filled = 0;

  constructor({ fs, centerHz }: Place, mostBytes = MOST_BYTES) {
    this.fs = fs;
    this.centerHz = centerHz;
    this.ring = new Uint8Array(2 * Math.floor(Math.min(LONGEST_S * fs, mostBytes / 2)));
  }

  push(cs8: Uint8Array) {
    const size = this.ring.length;
    const b = cs8.length > size ? cs8.subarray(cs8.length - size) : cs8;
    const first = Math.min(b.length, size - this.at);
    this.ring.set(b.subarray(0, first), this.at);
    this.ring.set(b.subarray(first), 0);
    this.at = (this.at + b.length) % size;
    this.filled = Math.min(size, this.filled + b.length);
  }

  /** The stream broke off: what comes next does not follow what is here. */
  clear() {
    this.at = 0;
    this.filled = 0;
  }

  /** The last samples, `bytes` at most, the oldest first. */
  last(bytes = Infinity): Uint8Array<ArrayBuffer> {
    const size = this.ring.length;
    const n = 2 * Math.floor(Math.min(bytes, this.filled) / 2);
    const out = new Uint8Array(n);
    const from = (this.at - n + size) % size;
    const first = Math.min(n, size - from);
    out.set(this.ring.subarray(from, from + first), 0);
    out.set(this.ring.subarray(0, n - first), first);
    return out;
  }
}
