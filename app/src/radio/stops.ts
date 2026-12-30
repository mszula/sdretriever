// Where a monitor tunes in turn when what it listens to is spread over more than a stream takes in.
import { reaches, type Range } from "./spec.ts";

/** What the decoders take of a stream of 2 MS/s. */
const TAKES_HZ = 1.8e6;
/** This far from a channel the radio's DC spike is out of its way. */
const CLEAR_HZ = 300e3;

/** The stops of a radio that takes in `widthHz`, for `bands` from the bottom up: as many at a stop as fit, the stops
 *  nearest to `first` first. */
export function stopsOver(bands: [lo: number, hi: number][], r: Range, widthHz: number, first: number): number[] {
  const width = Math.min(TAKES_HZ, widthHz);
  const stops: [number, number][][] = [];
  for (const [lo, hi] of bands) {
    const b: [number, number] = [Math.max(lo, r.minHz), Math.min(hi, r.maxHz)];
    if (b[1] <= b[0] || !reaches(r, b[0])) continue;
    const last = stops.at(-1);
    if (last && b[1] - last[0][0] <= width) last.push(b);
    else stops.push([b]);
  }
  const far = (hz: number) => Math.abs(Math.log(hz / first));
  return stops.map((s) => centre(s, r, width)).sort((a, b) => far(a) - far(b));
}

/** Where to tune to take in all of `bands`, away from them if it can be. */
function centre(bands: [number, number][], r: Range, width: number): number {
  const [lo, hi] = [bands[0][0], bands.at(-1)![1]];
  const middle = (lo + hi) / 2;
  const clear = (hz: number) => Math.min(CLEAR_HZ, ...bands.map(([a, b]) => Math.max(a - hz, hz - b, 0)));
  let best = middle;
  for (let hz = Math.ceil(Math.max(hi - width / 2, r.minHz) / 10e3) * 10e3; hz <= Math.min(lo + width / 2, r.maxHz); hz += 10e3) {
    const more = clear(hz) - clear(best);
    if (more > 0 || (more === 0 && Math.abs(hz - middle) < Math.abs(best - middle))) best = hz;
  }
  return best;
}
