// The classic view: the spectrum over the last quarter of a minute as rows of colour, newest on top, on the same log
// axis as the map above. A row every quarter second, from whatever the radio does: sweeping, capturing, listening.
import { useEffect, useRef, useState } from "react";

import { tr } from "../i18n.ts";
import { store, useStore } from "../store.ts";
import { columnBins, type View } from "./SpectrumMap.tsx";

const ROW_H = 3;
const MAX_ROWS = 64;
const RANGE_DB = 50;
const MIN_FRAME_MS = 100; // a focused sweep brings a row every 20 ms; ten frames a second are plenty

// black, violet, red, orange, pale yellow: the usual perceptual ramp for intensity
const STOPS: [number, number, number][] = [
  [0, 0, 4],
  [40, 11, 84],
  [101, 21, 110],
  [159, 42, 99],
  [212, 72, 66],
  [245, 125, 21],
  [250, 193, 39],
  [252, 255, 164],
];
const LUT = (() => {
  const out = new Uint8Array(256 * 3);
  for (let i = 0; i < 256; i++) {
    const t = (i / 255) * (STOPS.length - 1);
    const k = Math.min(STOPS.length - 2, Math.floor(t));
    const f = t - k;
    for (let c = 0; c < 3; c++) out[i * 3 + c] = Math.round(STOPS[k][c] + (STOPS[k + 1][c] - STOPS[k][c]) * f);
  }
  return out;
})();

export function Waterfall({ view }: { view: View }) {
  const snap = useStore();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [width, setWidth] = useState(0);
  const last = useRef(0);
  const pending = useRef<number | null>(null);

  useEffect(() => {
    const el = canvas.current!;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => {
    const paint = () => {
      pending.current = null;
      last.current = performance.now();
      const el = canvas.current;
      if (!el || width === 0) return;
      draw(el, width, view);
    };
    const wait = MIN_FRAME_MS - (performance.now() - last.current);
    if (wait <= 0) paint();
    else if (pending.current === null) pending.current = window.setTimeout(paint, wait);
  }, [snap.version, width, view]);

  useEffect(() => () => void (pending.current !== null && clearTimeout(pending.current)), []);

  return <canvas ref={canvas} className="waterfall" height={MAX_ROWS * ROW_H} role="img" aria-label={tr("Waterfall: the last seconds, newest on top")} />;
}

function draw(el: HTMLCanvasElement, width: number, view: View) {
  const r = Object.values(store.snap.radios).find((x) => x.grid && x.lines.length);
  el.width = width;
  el.height = MAX_ROWS * ROW_H;
  const ctx = el.getContext("2d")!;
  ctx.fillStyle = "rgb(0 0 4)";
  ctx.fillRect(0, 0, width, el.height);
  if (!r) return;
  const rows = r.lines.slice(0, MAX_ROWS);
  const cols = columnBins(r.grid!, width, view);
  // a column shows its strongest bin; the colour range starts a little under the newest row's quiet level
  const levels = new Float32Array(rows.length * width);
  for (let y = 0; y < rows.length; y++) {
    const row = rows[y];
    for (let x = 0; x < width; x++) {
      let v = -Infinity;
      for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) if (row[i] > v) v = row[i];
      levels[y * width + x] = v;
    }
  }
  const newest = Array.from(levels.subarray(0, width)).filter(Number.isFinite).sort((a, b) => a - b);
  const lo = (newest[Math.floor(newest.length * 0.2)] ?? -80) - 3;
  const img = ctx.createImageData(width, rows.length);
  for (let i = 0; i < levels.length; i++) {
    const t = Math.max(0, Math.min(255, Math.round(((levels[i] - lo) / RANGE_DB) * 255)));
    img.data[i * 4] = LUT[t * 3];
    img.data[i * 4 + 1] = LUT[t * 3 + 1];
    img.data[i * 4 + 2] = LUT[t * 3 + 2];
    img.data[i * 4 + 3] = 255;
  }
  const tmp = document.createElement("canvas");
  tmp.width = width;
  tmp.height = rows.length;
  tmp.getContext("2d")!.putImageData(img, 0, 0);
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(tmp, 0, 0, width, rows.length * ROW_H);
}
