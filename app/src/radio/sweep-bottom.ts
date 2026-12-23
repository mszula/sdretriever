// The bottom of a sweep that begins at 0 Hz, for a HackRF that receives from 0.1 MHz (Pro). What is under the radio's range
// is no signal, and it does not stay there: the FFT's window spreads a line over the bins above it, further the stronger
// it is. There are transmitters down there (time signals), and at 0 Hz a line of the radio's own: tuned that low, its
// first oscillator runs right where the next stage listens, and some of it leaks in. How strong that is nobody has
// measured yet. So a bin above is left out only as far as something below explains what is in it: up to a fixed
// frequency, long wave would be lost behind a weak line, or a strong one get through.
// Pure, for tests: hackrf-sweep.ts puts its rows through it.

/** Bins looked at. At the last a line is 80 dB down, more than there is between it and the noise. */
const REACH = 16;
/** Rows averaged: in a single one, with one FFT per bin, the noise goes up and down too much to compare. */
const ROWS = 16;
/** What stands out is this many times (6 dB) stronger: a line than the quietest bin, a signal above the range's edge than
 *  what a line below puts there. */
const MARGIN = 4;

/** The most of a line's power that gets into the bins above the one it is in, against that one: a Hann window's, for a
 *  line right under the bin's upper edge. */
const SPREAD = Array.from({ length: REACH }, (_, i) => (0.375 / ((i + 0.5) * (1 - (i + 0.5) ** 2))) ** 2);

export class SweepBottom {
  /** Bins under the radio's range. */
  private readonly under: number;
  private readonly mean = new Float64Array(REACH);
  private rows = 0;

  constructor(minHz: number, binHz: number) {
    this.under = Math.max(1, Math.round(minHz / binHz));
  }

  /** Takes out of a row (dB) that begins at 0 Hz what is under the range and what comes from there. */
  clear(row: Float32Array) {
    const { mean, under } = this;
    if (!Number.isNaN(row[0])) {
      const k = 1 / Math.min(++this.rows, ROWS);
      for (let i = 0; i < REACH; i++) mean[i] += (10 ** (row[i] / 10) - mean[i]) * k;
    }
    row.fill(NaN, 0, under);
    const line = Math.max(...mean.subarray(0, under)); // wherever it is: as if right under the edge
    if (line < MARGIN * Math.min(...mean)) return;
    for (let i = under; i < REACH; i++) if (mean[i] < MARGIN * SPREAD[i - under] * line) row[i] = NaN;
  }
}
