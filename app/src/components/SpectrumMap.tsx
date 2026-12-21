import { Maximize2 } from "lucide-react";
// The spectrum map: the band plan drawn like an allocation chart, the live sweep over it, detected signals marked,
// and an activity strip coloured by service. Log frequency axis; wheel zooms, drag pans, double-click resets.
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";

import { CATEGORIES, bandAt, bands as planBands, formatFreq } from "../bands.ts";
import { tr } from "../i18n.ts";
import type { Grid } from "../radio/protocol.ts";
import { findEntry, kindShort, shownFreq, type Entry, type Selection } from "../signals.ts";
import { store, type RadioState } from "../store.ts";

/** Zoom-out limit. */
export const FULL_VIEW = { lo: 1e6, hi: 6e9 };
/** Start and reset view: below ~24 MHz HackRF hears little, and on a log axis it would take 40% of the width. */
export const DEFAULT_VIEW = { lo: 24e6, hi: 6e9 };
export type View = { lo: number; hi: number };

const SPEC_H = 214;
const CHART_H = 30;
const AXIS_H = 22;
const ACT_H = 56;
const HEIGHT = SPEC_H + CHART_H + AXIS_H + ACT_H;
const LABEL_FONT = "600 12px 'Barlow Condensed'";
const CHART_FONT = "500 11px 'Barlow Condensed'";
const INK = "#18222f";
const SHEET = "#f7f9fb";
/** The receiver's dial lamp (the same amber as the listening bar). */
const TUNED = "#e8a317";
const RADIO_INK: Record<string, string> = { hackrf: INK, rtlsdr: "#5d6f86", airspy: "#3f6f8f", airspyhf: "#6b5a7e" };

type Props = {
  view: View;
  onView: (v: View) => void;
  entries: Entry[];
  selection: Selection;
  onSelect: (s: Selection) => void;
  showSpurs: boolean;
};

type Hover = { x: number; freq: number; entry?: Entry; level?: number };

export function SpectrumMap({ view, onView, entries, selection, onSelect, showSpurs }: Props) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const strip = useRef<HTMLCanvasElement | null>(null);
  const [width, setWidth] = useState(0);
  const [hover, setHover] = useState<Hover | null>(null);
  const [fontsReady, setFontsReady] = useState(false);
  const drag = useRef<{ x: number; view: View; moved: boolean } | null>(null);
  const version = store.snap.version;

  useEffect(() => {
    void document.fonts.ready.then(() => setFontsReady(true));
    const el = canvas.current!;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const visible = entries.filter((e) => showSpurs || !e.spur);
  const selected = findEntry(entries, selection);

  useEffect(() => {
    const el = canvas.current;
    if (!el || width === 0) return;
    const dpr = window.devicePixelRatio || 1;
    el.width = Math.round(width * dpr);
    el.height = Math.round(HEIGHT * dpr);
    const ctx = el.getContext("2d")!;
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    strip.current ??= document.createElement("canvas");
    draw(ctx, strip.current, width, view, store.snap.radios, visible, selected, store.snap.listening?.freqHz ?? null);
  }, [width, view, version, fontsReady, showSpurs, selection, entries]);

  const xToFreq = (x: number) => freqAt(x, width, view);

  function onWheel(e: React.WheelEvent) {
    const rect = canvas.current!.getBoundingClientRect();
    const f = xToFreq(e.clientX - rect.left);
    const k = Math.exp(e.deltaY * 0.0015);
    onView(clampView({ lo: f * (view.lo / f) ** k, hi: f * (view.hi / f) ** k }, f));
  }

  function onPointerDown(e: ReactPointerEvent) {
    canvas.current!.setPointerCapture(e.pointerId);
    drag.current = { x: e.clientX, view, moved: false };
  }

  function onPointerMove(e: ReactPointerEvent) {
    const rect = canvas.current!.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const d = drag.current;
    if (d && Math.abs(e.clientX - d.x) > 3) {
      d.moved = true;
      const ratio = Math.exp(((d.x - e.clientX) / width) * Math.log(d.view.hi / d.view.lo));
      onView(clampView({ lo: d.view.lo * ratio, hi: d.view.hi * ratio }));
      canvas.current!.classList.add("dragging");
      setHover(null);
      return;
    }
    const freq = xToFreq(x);
    const entry = visible.find((v) => v.s.freq_lo - halfPx(freq) <= freq && freq <= v.s.freq_hi + halfPx(freq));
    setHover({ x, freq, entry, level: levelAt(store.snap.radios, freq) });
  }

  function halfPx(f: number) {
    return (f * Math.log(view.hi / view.lo)) / width * 3;
  }

  function onPointerUp() {
    const d = drag.current;
    drag.current = null;
    canvas.current!.classList.remove("dragging");
    if (d && !d.moved && hover?.entry) onSelect({ radio: hover.entry.radio, freq: hover.entry.s.freq });
  }

  function onKey(e: React.KeyboardEvent) {
    const span = Math.log(view.hi / view.lo);
    const pan = (dir: number) => {
      const r = Math.exp(dir * span * 0.1);
      onView(clampView({ lo: view.lo * r, hi: view.hi * r }));
    };
    const mid = Math.sqrt(view.lo * view.hi);
    const zoom = (k: number) => onView(clampView({ lo: mid / (mid / view.lo) ** k, hi: mid * (view.hi / mid) ** k }));
    if (e.key === "ArrowLeft") pan(-1);
    else if (e.key === "ArrowRight") pan(1);
    else if (e.key === "+" || e.key === "=") zoom(0.7);
    else if (e.key === "-") zoom(1 / 0.7);
    else if (e.key === "0" || e.key === "Escape") onView(DEFAULT_VIEW);
    else return;
    e.preventDefault();
  }

  const empty = !Object.values(store.snap.radios).some((r) => r.row);
  const tipLeft = hover ? Math.min(Math.max(hover.x + 14, 8), width - 290) : 0;

  return (
    <div className="map">
      <canvas
        ref={canvas}
        height={HEIGHT}
        style={{ height: HEIGHT }}
        tabIndex={0}
        role="img"
        aria-label={tr("Spectrum from {lo} to {hi}. Arrow keys pan, plus and minus zoom, zero resets.", {
          lo: formatFreq(view.lo),
          hi: formatFreq(view.hi),
        })}
        onWheel={onWheel}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerLeave={() => setHover(null)}
        onDoubleClick={() => onView(DEFAULT_VIEW)}
        onKeyDown={onKey}
      />
      {empty && <MapEmpty />}
      {(view.lo !== DEFAULT_VIEW.lo || view.hi !== DEFAULT_VIEW.hi) && (
        <button className="btn reset-view" onClick={() => onView(DEFAULT_VIEW)} title={tr("Or double-click the map")}>
          <Maximize2 className="icon" size={14} aria-hidden="true" /> {tr("Full range")}
        </button>
      )}
      {hover && (
        <>
          <div className="hairline" style={{ left: hover.x }} />
          <div className="tip" style={{ left: tipLeft }}>
            <strong>{formatFreq(hover.freq, hover.freq < 1e9 ? 3 : 4)}</strong>
            <div>
              <span className="swatch" style={{ background: CATEGORIES[bandAt(hover.freq).category].color }} />
              {bandAt(hover.freq).label}
            </div>
            {hover.entry ? (
              <div>
                +{hover.entry.s.peak_db.toFixed(0)} dB, {kindShort(hover.entry.s)}
              </div>
            ) : (
              hover.level !== undefined && <div>{tr("level {level} dB", { level: hover.level.toFixed(0) })}</div>
            )}
          </div>
        </>
      )}
    </div>
  );
}

function MapEmpty() {
  const { radios, scanning, usbSupported } = store.snap;
  const connected = Object.keys(radios).length > 0;
  let text = tr("Connect a HackRF or an RTL-SDR.");
  if (connected && !scanning) text = tr("Radio ready. Click Scan.");
  if (scanning) text = tr("First sweep. HackRF needs a second, RTL-SDR a minute or more for its whole range.");
  return (
    <div className="empty">
      <p>{text}</p>
      {!connected && usbSupported && (
        <div className="row">
          <button className="btn" onClick={() => void store.connect("hackrf").catch(() => {})}>
            {tr("Connect HackRF")}
          </button>
          <button className="btn" onClick={() => void store.connect("rtlsdr").catch(() => {})}>
            {tr("Connect RTL-SDR")}
          </button>
          <button className="btn" onClick={() => void store.connect().catch(() => {})}>
            {tr("Another radio")}
          </button>
        </div>
      )}
    </div>
  );
}

export function freqAt(x: number, width: number, v: View): number {
  return v.lo * Math.exp((x / width) * Math.log(v.hi / v.lo));
}

/** Keeps the view inside 1 MHz–6 GHz and no narrower than 0.05% (about 50 kHz at 100 MHz). */
function clampView(v: View, anchor?: number): View {
  let { lo, hi } = v;
  if (hi / lo < 1.0005) {
    const f = anchor ?? Math.sqrt(lo * hi);
    lo = f / 1.00025;
    hi = f * 1.00025;
  }
  const span = hi / lo;
  if (lo < FULL_VIEW.lo) {
    lo = FULL_VIEW.lo;
    hi = Math.min(FULL_VIEW.hi, lo * span);
  }
  if (hi > FULL_VIEW.hi) {
    hi = FULL_VIEW.hi;
    lo = Math.max(FULL_VIEW.lo, hi / span);
  }
  return { lo, hi };
}

function levelAt(radios: Record<string, RadioState>, f: number): number | undefined {
  for (const r of Object.values(radios)) {
    if (!r.grid || !r.row) continue;
    const i = Math.floor((f - r.grid.startHz) / r.grid.binHz);
    if (i >= 0 && i < r.grid.bins && Number.isFinite(r.row[i])) return r.row[i];
  }
  return undefined;
}

/** Bin range [i0, i1) under each pixel column. */
export function columnBins(grid: Grid, width: number, v: View): Int32Array {
  const out = new Int32Array(width * 2);
  for (let x = 0; x < width; x++) {
    const f0 = freqAt(x, width, v);
    const f1 = freqAt(x + 1, width, v);
    let i0 = Math.floor((f0 - grid.startHz) / grid.binHz);
    let i1 = Math.ceil((f1 - grid.startHz) / grid.binHz);
    if (i1 <= i0) i1 = i0 + 1;
    out[2 * x] = Math.max(0, i0);
    out[2 * x + 1] = Math.min(grid.bins, i1);
  }
  return out;
}

function aggregate(a: Float32Array | undefined, cols: Int32Array, width: number, pick: "max" | "min"): Float32Array {
  const out = new Float32Array(width).fill(NaN);
  if (!a) return out;
  for (let x = 0; x < width; x++) {
    let v = NaN;
    for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) {
      const y = a[i];
      if (y === y) v = v !== v ? y : pick === "max" ? Math.max(v, y) : Math.min(v, y);
    }
    out[x] = v;
  }
  return out;
}

function hexRgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function textOn(hex: string): string {
  const [r, g, b] = hexRgb(hex);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b > 150 ? INK : "#ffffff";
}

function draw(
  ctx: CanvasRenderingContext2D,
  stripCanvas: HTMLCanvasElement,
  width: number,
  view: View,
  radios: Record<string, RadioState>,
  entries: Entry[],
  selected: Entry | undefined,
  tuned: number | null,
) {
  const X = (f: number) => (Math.log(f / view.lo) / Math.log(view.hi / view.lo)) * width;
  ctx.fillStyle = SHEET;
  ctx.fillRect(0, 0, width, HEIGHT);

  // band tint behind the spectrum and the allocation strip below it (narrow bands drawn last, on top)
  const bands = [...planBands()].sort((a, b) => b.hi - b.lo - (a.hi - a.lo));
  for (const b of bands) {
    const x0 = X(b.lo * 1e6);
    const x1 = X(b.hi * 1e6);
    if (x1 < 0 || x0 > width) continue;
    const color = CATEGORIES[b.category].color;
    ctx.globalAlpha = 0.07;
    ctx.fillStyle = color;
    ctx.fillRect(x0, 0, Math.max(1, x1 - x0), SPEC_H);
    ctx.globalAlpha = 1;
    ctx.fillRect(x0, SPEC_H, Math.max(1, x1 - x0), CHART_H);
    ctx.strokeStyle = SHEET;
    ctx.lineWidth = 1;
    ctx.strokeRect(x0 + 0.5, SPEC_H + 0.5, Math.max(1, x1 - x0) - 1, CHART_H - 1);
  }
  ctx.font = CHART_FONT;
  ctx.textBaseline = "middle";
  for (const b of bands) {
    const x0 = Math.max(0, X(b.lo * 1e6));
    const x1 = Math.min(width, X(b.hi * 1e6));
    const w = x1 - x0;
    if (w < 30) continue;
    let label = b.label;
    while (label.length > 3 && ctx.measureText(label).width > w - 8) label = label.slice(0, -2);
    if (label !== b.label) label = label.trimEnd() + "…";
    if (ctx.measureText(label).width > w - 8) continue;
    ctx.fillStyle = textOn(CATEGORIES[b.category].color);
    ctx.fillText(label, x0 + 4, SPEC_H + CHART_H / 2);
  }

  drawAxis(ctx, width, view, X);

  // spectrum: pick the dB range from what is visible
  const traces = Object.values(radios)
    .filter((r) => r.grid && r.row)
    .map((r) => {
      const cols = columnBins(r.grid!, width, view);
      return {
        r,
        row: aggregate(r.row, cols, width, "max"),
        mean: aggregate(r.mean, cols, width, "max"),
        max: aggregate(r.max, cols, width, "max"),
        floor: aggregate(r.floor, cols, width, "min"),
      };
    });
  let lo = Infinity;
  let hi = -Infinity;
  for (const t of traces) {
    for (let x = 0; x < width; x++) {
      const base = t.floor[x] === t.floor[x] ? t.floor[x] : t.row[x];
      const top = t.max[x] === t.max[x] ? t.max[x] : t.row[x];
      if (base === base) lo = Math.min(lo, base);
      if (top === top) hi = Math.max(hi, top);
    }
  }
  if (lo === Infinity) {
    lo = -100;
    hi = -20;
  }
  lo = Math.floor((lo - 4) / 5) * 5;
  hi = Math.ceil((hi + 3) / 5) * 5;
  if (hi - lo < 30) hi = lo + 30;
  const top = 26; // room for signal labels
  const Y = (db: number) => top + (1 - (db - lo) / (hi - lo)) * (SPEC_H - top - 4);

  ctx.font = "400 11px Barlow";
  ctx.textBaseline = "alphabetic";
  for (let db = Math.ceil(lo / 10) * 10; db <= hi; db += 10) {
    const y = Math.round(Y(db)) + 0.5;
    ctx.strokeStyle = "rgb(24 34 47 / 8%)";
    ctx.beginPath();
    ctx.moveTo(0, y);
    ctx.lineTo(width, y);
    ctx.stroke();
    ctx.fillStyle = "#7b8698";
    ctx.fillText(`${db === 0 ? 0 : db} dB`, 4, y - 3);
  }

  // detected signals: a tinted column per signal
  for (const e of entries) {
    const x0 = X(e.s.freq_lo);
    const x1 = X(e.s.freq_hi);
    if (x1 < 0 || x0 > width) continue;
    ctx.globalAlpha = e === selected ? 0.32 : e.spur ? 0.08 : 0.18;
    ctx.fillStyle = e.color;
    ctx.fillRect(x0, top - 6, Math.max(2, x1 - x0), SPEC_H - top + 6);
    ctx.globalAlpha = 1;
    ctx.fillRect(x0, top - 6, Math.max(2, x1 - x0), 3);
  }

  // the selected one stands out at any zoom: a framed band at least a few pixels wide and a pointer under it
  if (selected) {
    const c = (X(selected.s.freq_lo) + X(selected.s.freq_hi)) / 2;
    const w = Math.max(8, X(selected.s.freq_hi) - X(selected.s.freq_lo));
    if (c + w / 2 >= 0 && c - w / 2 <= width) {
      ctx.globalAlpha = 0.3;
      ctx.fillStyle = selected.color;
      ctx.fillRect(c - w / 2, top - 6, w, SPEC_H - top + 6);
      ctx.globalAlpha = 1;
      ctx.strokeStyle = INK;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(c - w / 2 + 0.75, top - 6 + 0.75, w - 1.5, SPEC_H - top + 4.5);
      ctx.fillStyle = INK;
      ctx.beginPath();
      ctx.moveTo(c, SPEC_H - 9);
      ctx.lineTo(c - 6, SPEC_H);
      ctx.lineTo(c + 6, SPEC_H);
      ctx.closePath();
      ctx.fill();
    }
  }

  for (const t of traces) {
    const ink = RADIO_INK[t.r.kind];
    // the mean is the calm main line; a single sweep jumps by ±5 dB, so it stays faint underneath
    const hasMean = t.mean.some((v) => v === v);
    line(ctx, t.max, Y, ink, 0.22, 1);
    line(ctx, t.floor, Y, ink, 0.35, 1, [3, 3]);
    line(ctx, t.row, Y, ink, hasMean ? 0.28 : 0.95, 1);
    if (hasMean) line(ctx, t.mean, Y, ink, 0.95, 1.4);
  }

  // where the receiver is tuned: a lamp-coloured line through the spectrum
  if (tuned !== null && tuned >= view.lo && tuned <= view.hi) {
    const x = Math.round(X(tuned)) + 0.5;
    ctx.strokeStyle = TUNED;
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.moveTo(x, top - 6);
    ctx.lineTo(x, SPEC_H);
    ctx.stroke();
    ctx.fillStyle = TUNED;
    ctx.beginPath();
    ctx.arc(x, top - 6, 4, 0, Math.PI * 2);
    ctx.fill();
  }

  // labels for the strongest signals in view, without overlaps
  ctx.font = LABEL_FONT;
  ctx.textBaseline = "alphabetic";
  const taken: [number, number][] = [];
  const zoomedIn = view.hi - view.lo < 400e6;
  const ordered = [...entries]
    .filter((e) => !e.spur && X(e.s.freq) >= 0 && X(e.s.freq) <= width)
    .sort((a, b) => (a === selected ? -1 : b === selected ? 1 : b.s.peak_db - a.s.peak_db));
  for (const e of ordered.slice(0, 40)) {
    const text = e.emitter?.label || e.rds?.ps.trim() || formatFreq(shownFreq(e), zoomedIn ? 3 : 1);
    const w = ctx.measureText(text).width + 8;
    const x = Math.min(Math.max(X(e.s.freq) - w / 2, 2), width - w - 2);
    if (taken.some(([a, b]) => x < b + 4 && x + w > a - 4)) continue;
    taken.push([x, x + w]);
    ctx.fillStyle = e === selected ? INK : SHEET;
    ctx.fillRect(x, 3, w, 16);
    ctx.strokeStyle = e.color;
    ctx.lineWidth = 1;
    ctx.strokeRect(x + 0.5, 3.5, w - 1, 15);
    ctx.fillStyle = e === selected ? SHEET : INK;
    ctx.fillText(text, x + 4, 15);
    if (taken.length >= 14) break;
  }

  drawActivity(ctx, stripCanvas, width, view, radios);
}

function line(
  ctx: CanvasRenderingContext2D,
  ys: Float32Array,
  Y: (db: number) => number,
  color: string,
  alpha: number,
  lw: number,
  dash: number[] = [],
) {
  ctx.save();
  ctx.globalAlpha = alpha;
  ctx.strokeStyle = color;
  ctx.lineWidth = lw;
  ctx.setLineDash(dash);
  ctx.beginPath();
  let pen = false;
  for (let x = 0; x < ys.length; x++) {
    const v = ys[x];
    if (v !== v) {
      pen = false;
      continue;
    }
    if (pen) ctx.lineTo(x + 0.5, Y(v));
    else ctx.moveTo(x + 0.5, Y(v));
    pen = true;
  }
  ctx.stroke();
  ctx.restore();
}

function niceStep(span: number, target: number): number {
  const raw = span / target;
  const p = 10 ** Math.floor(Math.log10(raw));
  for (const m of [1, 2, 5, 10]) if (m * p >= raw) return m * p;
  return 10 * p;
}

function drawAxis(ctx: CanvasRenderingContext2D, width: number, view: View, X: (f: number) => number) {
  const y0 = SPEC_H + CHART_H;
  let ticks: number[] = [];
  if (Math.log10(view.hi / view.lo) > 0.6) {
    for (let d = Math.floor(Math.log10(view.lo)); d <= Math.ceil(Math.log10(view.hi)); d++) {
      for (const m of [1, 2, 5]) ticks.push(m * 10 ** d);
    }
  } else {
    const step = niceStep(view.hi - view.lo, Math.max(3, width / 110));
    for (let f = Math.ceil(view.lo / step) * step; f <= view.hi; f += step) ticks.push(f);
  }
  ticks = ticks.filter((f) => f >= view.lo && f <= view.hi);
  ctx.font = "500 12px 'Barlow Condensed'";
  ctx.textBaseline = "middle";
  ctx.fillStyle = "#4a5668";
  ctx.strokeStyle = "#c9d1da";
  const digits = view.hi - view.lo < 2e6 ? 3 : view.hi - view.lo < 50e6 ? 1 : 0;
  let lastRight = -Infinity;
  for (const f of ticks) {
    const x = Math.round(X(f)) + 0.5;
    ctx.beginPath();
    ctx.moveTo(x, y0);
    ctx.lineTo(x, y0 + 5);
    ctx.stroke();
    const label = f >= 1e9 && digits === 0 ? formatFreq(f, f % 1e9 === 0 ? 0 : 1) : formatFreq(f, f >= 1e9 ? 3 : digits);
    const w = ctx.measureText(label).width;
    if (x - w / 2 < lastRight + 8) continue;
    ctx.fillText(label, Math.min(Math.max(x - w / 2, 2), width - w - 2), y0 + 13);
    lastRight = x + w / 2;
  }
}

/** The waterfall's last lines as rows (newest on top), excess over the floor coloured by the service at that
 *  frequency. */
function drawActivity(
  ctx: CanvasRenderingContext2D,
  stripCanvas: HTMLCanvasElement,
  width: number,
  view: View,
  radios: Record<string, RadioState>,
) {
  const y0 = SPEC_H + CHART_H + AXIS_H;
  ctx.fillStyle = "#eef1f4";
  ctx.fillRect(0, y0, width, ACT_H);
  const r = Object.values(radios).find((x) => x.grid && x.floor && x.lines.length);
  if (!r) return;
  const rows = r.lines.length;
  stripCanvas.width = width;
  stripCanvas.height = rows;
  const sctx = stripCanvas.getContext("2d")!;
  const img = sctx.createImageData(width, rows);
  const cols = columnBins(r.grid!, width, view);
  const floor = r.floor!;
  const tint = new Uint8Array(width * 3);
  for (let x = 0; x < width; x++) {
    const [cr, cg, cb] = hexRgb(CATEGORIES[bandAt(freqAt(x + 0.5, width, view)).category].color);
    tint.set([cr, cg, cb], x * 3);
  }
  const base = [238, 241, 244];
  for (let y = 0; y < rows; y++) {
    const row = r.lines[y];
    for (let x = 0; x < width; x++) {
      let v = 0;
      for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) {
        const d = row[i] - floor[i];
        if (d > v) v = d;
      }
      const a = Math.min(1, Math.max(0, (v - 9) / 21)); // below ~9 dB it is noise speckle
      const o = (y * width + x) * 4;
      for (let c = 0; c < 3; c++) img.data[o + c] = base[c] + (tint[x * 3 + c] - base[c]) * a;
      img.data[o + 3] = 255;
    }
  }
  sctx.putImageData(img, 0, 0);
  ctx.imageSmoothingEnabled = false;
  ctx.drawImage(stripCanvas, 0, y0, width, Math.min(ACT_H, rows * 2));
}
