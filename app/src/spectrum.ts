// Rows of levels on a radio's bin grid: laying newer measurements over older ones, and moving a row onto another
// grid when the sweep's range changes, so the map and the waterfall keep what was seen instead of going blank.
import type { Grid } from "./radio/protocol.ts";

export const sameGrid = (a: Grid, b: Grid) => a.startHz === b.startHz && a.binHz === b.binHz && a.bins === b.bins;

/** `base` (a row of `bins`) with the measured values of `top` laid over it from bin `start` on. A new array: rows
 *  in the store are never changed in place (the waterfall keeps the old ones). */
export function overlay(base: Float32Array | undefined, top: Float32Array, start: number, bins: number): Float32Array {
  const out = base && base.length === bins ? base.slice() : new Float32Array(bins).fill(NaN);
  const from = Math.max(0, -start);
  const to = Math.min(top.length, bins - start);
  for (let i = from; i < to; i++) if (top[i] === top[i]) out[start + i] = top[i];
  return out;
}

/** `row` on the grid `to`: each new bin the strongest measured old bin under it (a coarser grid) or the old bin it
 *  lies in (a finer one); bins the old grid did not reach are NaN. */
export function regrid(row: Float32Array, from: Grid, to: Grid): Float32Array {
  const out = new Float32Array(to.bins).fill(NaN);
  for (let j = 0; j < to.bins; j++) {
    const lo = to.startHz + j * to.binHz;
    const a = Math.max(0, Math.floor((lo - from.startHz) / from.binHz));
    const b = Math.min(from.bins, Math.ceil((lo + to.binHz - from.startHz) / from.binHz));
    let v = NaN;
    for (let i = a; i < b; i++) {
      const x = row[i];
      if (x === x && !(x <= v)) v = x;
    }
    out[j] = v;
  }
  return out;
}
