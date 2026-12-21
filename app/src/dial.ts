// The geometry of the dial: where a frequency is on it, what is printed under it and which names fit above it.
// A dial is one or more pieces of the spectrum side by side, with a cut between them, each on a log scale (which
// for a narrow piece is as good as a linear one). Nothing here draws; components/Dial.tsx does.
import type { Grid } from "./radio/protocol.ts";

/** A piece of the spectrum, Hz. */
export type Segment = { lo: number; hi: number; weight?: number };
export type Part = { lo: number; hi: number; x0: number; x1: number };
export type Axis = { width: number; parts: Part[] };

/** Pixels between two pieces. */
export const CUT = 22;

export function axisOf(segments: Segment[], width: number): Axis {
  const total = segments.reduce((n, s) => n + (s.weight ?? 1), 0);
  const room = Math.max(1, width - CUT * (segments.length - 1));
  let x = 0;
  const parts = segments.map((s) => {
    const w = (room * (s.weight ?? 1)) / total;
    const p = { lo: s.lo, hi: s.hi, x0: x, x1: x + w };
    x += w + CUT;
    return p;
  });
  return { width, parts };
}

const inPart = (p: Part, hz: number) => p.x0 + (Math.log(hz / p.lo) / Math.log(p.hi / p.lo)) * (p.x1 - p.x0);

/** Where `hz` is, or null when the dial does not show it. */
export function xOf(ax: Axis, hz: number): number | null {
  const p = ax.parts.find((q) => hz >= q.lo && hz <= q.hi);
  return p ? inPart(p, hz) : null;
}

/** The pixels a range of frequencies covers, cut to what the dial shows; null when it shows none of it. */
export function spanOf(ax: Axis, lo: number, hi: number): [number, number] | null {
  const p = ax.parts.find((q) => hi >= q.lo && lo <= q.hi);
  return p ? [inPart(p, Math.max(lo, p.lo)), inPart(p, Math.min(hi, p.hi))] : null;
}

/** The frequency under pixel `x` (in a cut: the end of the piece before it). */
export function hzAt(ax: Axis, x: number): number {
  const p = ax.parts.find((q) => x < q.x1 + CUT) ?? ax.parts[ax.parts.length - 1];
  const t = Math.max(0, Math.min(1, (x - p.x0) / (p.x1 - p.x0)));
  return p.lo * Math.exp(t * Math.log(p.hi / p.lo));
}

/** The bins [i0, i1) of a radio's grid under each pixel column; an empty range in a cut and beyond the grid. */
export function columnBins(grid: Grid, ax: Axis): Int32Array {
  const out = new Int32Array(ax.width * 2);
  for (const p of ax.parts) {
    const k = Math.log(p.hi / p.lo) / (p.x1 - p.x0);
    for (let x = Math.ceil(p.x0); x < Math.min(ax.width, p.x1); x++) {
      const f0 = p.lo * Math.exp((x - p.x0) * k);
      const f1 = p.lo * Math.exp((x + 1 - p.x0) * k);
      const i0 = Math.floor((f0 - grid.startHz) / grid.binHz);
      const i1 = Math.max(i0 + 1, Math.ceil((f1 - grid.startHz) / grid.binHz));
      out[2 * x] = Math.min(grid.bins, Math.max(0, i0));
      out[2 * x + 1] = Math.max(out[2 * x], Math.min(grid.bins, i1));
    }
  }
  return out;
}

// ---------- the print under the dial ----------

export type Tick = { x: number; big: boolean; /** The number to print, MHz, with this many decimals. */ mhz?: number; digits?: number };

const STEPS = [0.005, 0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 4, 5, 10, 20, 50, 100, 200, 500, 1000];
const decimals = (step: number) => (step >= 1 ? 0 : step >= 0.1 ? 1 : step >= 0.01 ? 2 : 3);

/** Ticks with numbers at least `gap` pixels apart. */
export function ticksOf(p: Part, gap = 46): Tick[] {
  const out: Tick[] = [];
  const lo = p.lo / 1e6;
  const hi = p.hi / 1e6;
  const width = p.x1 - p.x0;
  const at = (mhz: number) => inPart(p, Math.min(p.hi, Math.max(p.lo, mhz * 1e6)));
  if (hi / lo > 5) {
    let last = -Infinity;
    for (let d = 10 ** Math.floor(Math.log10(lo)); d <= hi; d *= 10)
      for (let k = 1; k < 10; k++) {
        const mhz = d * k;
        if (mhz < lo * 0.9999 || mhz > hi * 1.0001) continue;
        const x = at(mhz);
        const big = k === 1 || k === 2 || k === 5;
        const named = big && x - last >= gap;
        if (named) last = x;
        out.push({ x, big, ...(named && { mhz, digits: mhz < 1 ? 1 : 0 }) });
      }
    return out;
  }
  const step = STEPS.find((s) => (width * s) / (hi - lo) >= gap + 9 * decimals(s)) ?? 1000;
  const minor = step / (step === 4 || String(step).endsWith("2") ? 4 : 5);
  const digits = decimals(step);
  let last = -Infinity;
  for (let i = Math.ceil(lo / minor - 1e-6); i * minor <= hi + minor * 1e-6; i++) {
    const mhz = i * minor;
    const x = at(mhz);
    const n = mhz / step;
    const big = Math.abs(n - Math.round(n)) < 1e-6;
    const named = big && x - p.x0 > 8 && p.x1 - x > 8 && x - last >= gap - 4;
    if (named) last = x;
    out.push({ x, big, ...(named && { mhz: Math.round(mhz / step) * step, digits }) });
  }
  return out;
}

// ---------- the names above it ----------

export type Name = { id: string; text: string; x: number; /** Width of the text in pixels. */ w: number };
export type Flag = Name & { row: number; /** At the right edge: the name is left of its line. */ flip: boolean };

/** Names as flags: a hairline up from the signal, the name to its right. From the right edge leftwards each name
 *  takes the lowest free row, so a hairline never crosses another name. The names come in order of importance;
 *  what does not fit is left to the list. */
export function flagsOf(names: Name[], width: number, rows: number): Flag[] {
  if (rows < 1) return [];
  let chosen: Name[] = [];
  let placed: Flag[] = [];
  for (const n of names) {
    const next = place([...chosen, n], width, rows);
    if (!next) continue;
    chosen = [...chosen, n];
    placed = next;
  }
  return placed;
}

function place(names: Name[], width: number, rows: number): Flag[] | null {
  const out: Flag[] = [];
  const starts: number[] = new Array(rows).fill(Infinity);
  for (const n of [...names].sort((a, b) => b.x - a.x)) {
    if (n.x + n.w > width) {
      if (out.length || n.x - n.w < 0) return null; // only one can turn its back to the edge
      starts.fill(n.x - n.w - 10);
      out.push({ ...n, row: 0, flip: true });
      continue;
    }
    let row = 0;
    while (row < rows && n.x + n.w + 6 > Math.min(...starts.slice(row))) row++;
    if (row === rows || n.x > Math.min(...starts) - 3) return null;
    starts[row] = n.x;
    out.push({ ...n, row, flip: false });
  }
  return out;
}

// ---------- what a dial shows ----------

/** The pieces of a page's dial: its bands, and around whatever the page holds outside them, up to six in all. */
export function withOutliers(bands: Segment[], freqs: number[]): Segment[] {
  const out = [...bands].sort((a, b) => a.lo - b.lo);
  for (const hz of freqs) {
    if (out.some((s) => hz >= s.lo && hz <= s.hi)) continue;
    const near = out.find((s) => hz > s.lo * 0.9 && hz < s.hi * 1.1);
    if (near) out[out.indexOf(near)] = { ...near, lo: Math.min(near.lo, hz * 0.995), hi: Math.max(near.hi, hz * 1.005) };
    else if (out.length < 6) out.push({ lo: hz * 0.99, hi: hz * 1.01, weight: 0.5 });
  }
  out.sort((a, b) => a.lo - b.lo);
  // two that grew into each other become one
  const merged: Segment[] = [];
  for (const s of out) {
    const last = merged.at(-1);
    if (last && s.lo <= last.hi) merged[merged.length - 1] = { lo: last.lo, hi: Math.max(last.hi, s.hi), weight: (last.weight ?? 1) + (s.weight ?? 1) / 2 };
    else merged.push(s);
  }
  return merged;
}
