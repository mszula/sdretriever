// The last quarter of a minute as rows of colour, newest on top, on the same axis as the dial above it. A row
// every quarter second, from whatever the radios do: sweeping, capturing, listening.
import { useMemo, useRef } from "react";

import { axisOf, columnBins, type Axis, type Segment } from "../dial.ts";
import { tr } from "../i18n.ts";
import { store } from "../store.ts";
import { useTheme } from "../theme.ts";
import { useLivePaint, useWidth } from "./Dial.tsx";

const ROW_H = 3;
const MAX_ROWS = 64;
const RANGE_DB = 50;

/** `rows`: how many of the last lines to show. */
export function Waterfall({ segments, rows = MAX_ROWS }: { segments: Segment[]; rows?: number }) {
  const [ref, width] = useWidth<HTMLDivElement>();
  const canvas = useRef<HTMLCanvasElement>(null);
  const theme = useTheme();
  const key = segments.map((s) => `${s.lo}-${s.hi}-${s.weight ?? 1}`).join("|");
  const ax = useMemo(() => axisOf(segments, Math.max(1, width)), [key, width]);
  useLivePaint(() => {
    if (canvas.current && width) draw(canvas.current, ax, rows);
  }, [ax, theme, rows]);
  return (
    <div ref={ref} className="plate">
      <canvas ref={canvas} className="waterfall" style={{ height: rows * ROW_H }} role="img" aria-label={tr("Waterfall: the last seconds, newest on top")} />
    </div>
  );
}

let ramp: Uint8Array | null = null;
/** From quiet to loud through the six colours of the tokens (the same in both themes). */
export function heat(el: Element): Uint8Array {
  if (ramp) return ramp;
  const css = getComputedStyle(el);
  const stops = Array.from({ length: 6 }, (_, i) => {
    const n = parseInt(css.getPropertyValue(`--heat-${i}`).trim().slice(1), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  });
  if (stops.some((s) => s.some(Number.isNaN))) return new Uint8Array(256 * 3); // the styles are still loading
  ramp = new Uint8Array(256 * 3);
  for (let i = 0; i < 256; i++) {
    const t = (i / 255) * 5;
    const k = Math.min(4, Math.floor(t));
    for (let c = 0; c < 3; c++) ramp[i * 3 + c] = Math.round(stops[k][c] + (stops[k + 1][c] - stops[k][c]) * (t - k));
  }
  return ramp;
}

function draw(el: HTMLCanvasElement, ax: Axis, rows: number) {
  const { width } = ax;
  if (el.width !== width) el.width = width;
  if (el.height !== rows) el.height = rows;
  const ctx = el.getContext("2d")!;
  const lut = heat(el);
  const img = ctx.createImageData(width, rows);
  // a column shows its strongest bin, over the floor of the radio that heard it best
  const levels = new Float32Array(rows * width).fill(-Infinity);
  for (const r of Object.values(store.snap.radios)) {
    if (!r.grid || !r.lines.length) continue;
    const cols = columnBins(r.grid, ax);
    const newest: number[] = [];
    const mine = new Float32Array(rows * width).fill(-Infinity);
    for (let y = 0; y < Math.min(rows, r.lines.length); y++) {
      const row = r.lines[y];
      for (let x = 0; x < width; x++) {
        let v = -Infinity;
        for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) if (row[i] > v) v = row[i];
        mine[y * width + x] = v;
        if (y === 0 && v > -Infinity) newest.push(v);
      }
    }
    newest.sort((a, b) => a - b);
    const quiet = (newest[Math.floor(newest.length * 0.2)] ?? -80) - 3;
    for (let i = 0; i < levels.length; i++) if (mine[i] - quiet > levels[i]) levels[i] = mine[i] - quiet;
  }
  for (let i = 0; i < levels.length; i++) {
    const t = Math.max(0, Math.min(255, Math.round((levels[i] / RANGE_DB) * 255)));
    img.data.set([lut[t * 3], lut[t * 3 + 1], lut[t * 3 + 2], 255], i * 4);
  }
  ctx.putImageData(img, 0, 0);
}
