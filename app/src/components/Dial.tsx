// The dial: the live spectrum behind lit glass, with the names of what is heard as flags above it, the way old
// radios had cities printed on theirs. The red needles are where the radios are right now. The spectrum is a
// canvas painted from the store on its own clock; the print and the flags over it are SVG.
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent as ReactPointerEvent, type RefObject } from "react";

import { bandAt, bands as planBands } from "../bands.ts";
import { axisOf, columnBins, flagsOf, hzAt, spanOf, ticksOf, xOf, type Axis, type Segment, type Tick } from "../dial.ts";
import { num, tr } from "../i18n.ts";
import { INKS, inkOfCategory } from "../inks.ts";
import { entryInk, flagName } from "../names.ts";
import { region } from "../region.ts";
import { shownFreq, type Entry, type Selection } from "../signals.ts";
import { sweepsFrom } from "../radio/radios.ts";
import { unreached } from "../radio/spec.ts";
import { liveBands, store, useStore, type RadioState, type Snapshot } from "../store.ts";
import { useTheme } from "../theme.ts";

export type View = { lo: number; hi: number };
/** The band of the recording that plays: there is nothing else to see then. */
function playedView(): View | null {
  const r = store.snap.playback && Object.values(store.snap.radios)[0];
  return r && r.maxHz ? { lo: Math.max(r.minHz, r.maxHz / 1000), hi: r.maxHz } : null; // the axis has no 0 Hz
}
/** Zoom-out limit: down to 1 MHz, or to where a radio that receives below it begins. */
export const fullView = (): View => playedView() ?? { lo: Math.min(1e6, sweepsFrom(Object.values(store.snap.radios))), hi: 6e9 };
/** Start and reset view: below ~24 MHz little is heard, and on a log axis it would take 40% of the width. */
export const DEFAULT_VIEW: View = { lo: 24e6, hi: 6e9 };
export const resetView = (): View => playedView() ?? DEFAULT_VIEW;

export type Hover = { hz: number; entry?: Entry; level?: number };

type Props = {
  segments: Segment[];
  entries: Entry[];
  selected?: Entry;
  onSelect: (s: Selection) => void;
  /** Height of the spectrum, px, and how many rows of names fit above it. */
  height: number;
  rows: number;
  /** Lines every 10 dB. */
  grid?: boolean;
  /** The spectrum page: the wheel zooms, dragging pans, and signals without a name show their frequency. */
  onView?: (v: View) => void;
  onHover?: (h: Hover | null) => void;
};

/** The height of a row of names, and the space above the first. */
const ROW = 19;
const TOP = 4;
const FLAG_FONT = "600 13px 'Radio Canada Variable', 'Segoe UI', system-ui, sans-serif";

export function useWidth<T extends HTMLElement>(): [RefObject<T | null>, number] {
  const ref = useRef<T>(null);
  const [w, setW] = useState(0);
  useLayoutEffect(() => {
    const el = ref.current!;
    const ro = new ResizeObserver(() => setW(Math.round(el.clientWidth)));
    ro.observe(el);
    setW(Math.round(el.clientWidth));
    return () => ro.disconnect();
  }, []);
  return [ref, w];
}

/** Paints whenever the store has something new, ten times a second at most (now and then for who asked for less
 *  motion), and at once when `deps` change. */
export function useLivePaint(paint: () => void, deps: unknown[]) {
  const last = useRef(0);
  useEffect(() => {
    let timer: number | null = null;
    const now = () => {
      timer = null;
      last.current = performance.now();
      paint();
    };
    now();
    const calm = matchMedia("(prefers-reduced-motion: reduce)");
    const off = store.subscribe(() => {
      timer ??= window.setTimeout(now, Math.max(0, (calm.matches ? 2000 : 100) - (performance.now() - last.current)));
    });
    return () => {
      off();
      if (timer !== null) clearTimeout(timer);
    };
  }, deps);
}

let ruler: CanvasRenderingContext2D | null = null;
function textWidth(text: string): number {
  ruler ??= document.createElement("canvas").getContext("2d");
  if (!ruler) return text.length * 6.6;
  ruler.font = FLAG_FONT;
  ruler.fontStretch = "condensed";
  return ruler.measureText(text).width;
}

// ---------- where the radios are ----------

type Needle = { id: string; hz: number; label: string };

/** A radio that sweeps in hardware is everywhere at once: it has no needle until it stops on something. */
function needlesOf(snap: Snapshot): Needle[] {
  const vdl2 = region().vdl2;
  const out: Needle[] = [];
  for (const r of Object.values(snap.radios)) {
    const session = [snap.listening, snap.tracking, snap.sensing, snap.aprs, snap.dmr, snap.sonde, snap.acars, snap.hfdl, snap.aero, snap.timecode, snap.navtex, snap.safetynet, snap.fax, snap.geosat, snap.hams, snap.sstv, snap.dsc, snap.sarsat, snap.trails, snap.hydrogen, snap.galileo, snap.ais].find((s) => s?.radio === r.id);
    const hz =
      (session === snap.listening ? snap.listening?.air : null) ??
      session?.freqHz ??
      (snap.vdl2?.radio === r.id ? (vdl2[0] + vdl2[vdl2.length - 1]) / 2 : undefined) ??
      snap.recognition.now[r.id] ??
      (r.status === "scanning" && snap.scanning ? r.atHz : undefined);
    if (hz !== undefined) out.push({ id: r.id, hz, label: r.name });
  }
  return out;
}

// ---------- the dial ----------

export function Dial({ segments, entries, selected, onSelect, height, rows, grid, onView, onHover }: Props) {
  const snap = useStore();
  const theme = useTheme();
  const [ref, width] = useWidth<HTMLDivElement>();
  const canvas = useRef<HTMLCanvasElement>(null);
  const [fonts, setFonts] = useState(false);
  const [cursor, setCursor] = useState<number | null>(null);
  useEffect(() => void document.fonts.load(FLAG_FONT).then(() => setFonts(true)), []);

  const segKey = segments.map((s) => `${s.lo}-${s.hi}-${s.weight ?? 1}`).join("|");
  const ax = useMemo(() => axisOf(segments, Math.max(1, width)), [segKey, width]);
  const lit = Object.keys(snap.radios).length > 0;

  const base = TOP + rows * ROW + (rows ? 6 : 0) + height;
  // the strongest signal decides the scale; in steps, so that the picture does not breathe
  const strongest = Math.max(0, ...entries.map((e) => e.s.peak_db));
  const range = Math.min(80, Math.max(46, Math.ceil((strongest + 4) / 8) * 8));

  const latest = useRef({ entries, range });
  latest.current = { entries, range };
  useLivePaint(() => {
    if (canvas.current && width) paintSpectrum(canvas.current, ax, height, latest.current.range, latest.current.entries, !!grid);
  }, [ax, height, range, grid, theme, lit, snap.scanning]);

  const flags = useFlags(entries, selected, ax, rows, !!onView, fonts);

  const bands = useMemo(() => (snap.bandPlan === "on" ? bandStrip(ax) : []), [ax, snap.bandPlan, snap.region.id, snap.lang, fonts]);
  const named = bands.filter((b) => b.label !== null);
  const total = base + 26 + (named.length ? 17 : 0);
  const out = outOfReach(Object.values(snap.radios));
  // what a session hears goes on the map live: on a wide view a slice of a pixel or two, marked so it is seen
  const lives = liveBands(snap).flatMap((b) => {
    const x0 = xOf(ax, b.lo);
    const x1 = xOf(ax, b.hi);
    if (x0 === null || x1 === null) return [];
    const w = Math.max(4, x1 - x0);
    return [{ key: `${b.lo}`, x: (x0 + x1) / 2 - w / 2, w }];
  });
  const needles = needlesOf(snap).flatMap((n) => {
    const x = xOf(ax, n.hz);
    return x === null ? [] : [{ ...n, x, w: textWidth(n.label) + 12 }];
  });

  const entryAt = (x: number) => {
    const hz = hzAt(ax, x);
    const lo = hzAt(ax, x - 3);
    const hi = hzAt(ax, x + 3);
    return entries.filter((e) => e.s.freq_lo <= hi && e.s.freq_hi >= lo).sort((a, b) => Math.abs(a.s.freq - hz) - Math.abs(b.s.freq - hz))[0];
  };
  const mouse = useDialMouse(ref, ax, onView, (x) => {
    const e = entryAt(x);
    if (e) onSelect({ radio: e.radio, freq: e.s.freq });
  });
  const hover = (x: number | null) => {
    if (!onHover) return;
    setCursor(x);
    onHover(x === null ? null : { hz: hzAt(ax, x), entry: entryAt(x), level: levelAt(hzAt(ax, x)) });
  };

  const [lo, hi] = [segments[0].lo, segments[segments.length - 1].hi];
  const label = flags.length
    ? tr("Dial: {names}", { names: flags.map((f) => f.text).join(", ") })
    : tr("Dial from {lo} to {hi} MHz, nothing recognised yet", { lo: num(lo / 1e6), hi: num(hi / 1e6) });

  return (
    <div
      className="dial"
      ref={ref}
      style={{ height: total }}
      data-zoom={onView ? "true" : undefined}
      tabIndex={onView ? 0 : undefined}
      role={onView ? "application" : undefined}
      aria-label={onView ? tr("Spectrum. Arrow keys pan, plus and minus zoom, zero shows it all.") : undefined}
      onKeyDown={onView ? (e) => keyView(e, { lo, hi }, onView) : undefined}
      onPointerDown={mouse.down}
      onPointerMove={(e) => {
        const x = mouse.move(e);
        hover(x);
      }}
      onPointerUp={mouse.up}
      onPointerLeave={() => hover(null)}
      onDoubleClick={onView ? () => onView(resetView()) : undefined}
    >
      <canvas ref={canvas} style={{ top: base - height, height }} aria-hidden="true" />
      {width > 0 && (
        <svg width={width} height={total} viewBox={`0 0 ${width} ${total}`} role="img" aria-label={label}>
          <defs>
            <pattern id="dial-hatch" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
              <rect className="hatching" width="1.5" height="6" />
            </pattern>
          </defs>
          {grid &&
            lit &&
            Array.from({ length: Math.floor((range - 4) / 10) }, (_, i) => (i + 1) * 10).map((db) => (
              <text key={db} className="faint" x={2} y={base - (db / range) * height - 3}>
                {db} dB
              </text>
            ))}
          {selected && <Chosen ax={ax} e={selected} top={base - height} height={height} />}
          {out && ax.parts.map((p, i) => <OutOfReach key={i} p={p} ax={ax} out={out} top={base - height} height={height} />)}
          <Print ax={ax} base={base} bands={bands} />
          {named.map((b) => (
            <text key={b.key} className="faint" x={(b.x0 + b.x1) / 2} y={base + 39} textAnchor="middle">
              {b.label}
            </text>
          ))}
          {lives.map((b) => (
            <rect key={b.key} className="live-band" x={b.x} y={TOP} width={b.w} height={base - TOP} />
          ))}
          {cursor !== null && <line className="cursor" x1={cursor} x2={cursor} y1={TOP} y2={base} />}
          {needles.map((n) => (
            <line key={n.id} className="needle" x1={0} x2={0} y1={0} y2={base + 11} style={{ transform: `translateX(${n.x}px)` }} />
          ))}
          {flags.map((f) => {
            const y = TOP + (rows - 1 - f.row) * ROW;
            const peak = base - Math.min(0.97, f.e.s.peak_db / range) * height;
            return (
              <g
                key={f.id}
                className="flag"
                data-fam={entryInk(f.e)}
                data-sel={f.e === selected || undefined}
                onClick={(e) => {
                  e.stopPropagation();
                  onSelect({ radio: f.e.radio, freq: f.e.s.freq });
                }}
              >
                <line className="lead" x1={f.x} x2={f.x} y1={y + 2} y2={Math.max(y + 14, peak - 2)} />
                <rect x={f.flip ? f.x - f.w : f.x} y={y} width={f.w} height={17} />
                <text x={f.flip ? f.x - 5 : f.x + 5} y={y + 13} textAnchor={f.flip ? "end" : "start"}>
                  {f.text}
                </text>
              </g>
            );
          })}
          {needles.map((n, i) => {
            // two radios next to each other: the second one's name goes up a line
            const up = needles.slice(0, i).filter((m) => Math.abs(m.x - n.x) < (m.w + n.w) / 2 + 2).length;
            const shift = Math.max(n.w / 2 - n.x, 0) + Math.min(width - n.w / 2 - n.x, 0);
            return (
              <g key={n.id} className="needle" style={{ transform: `translate(${n.x + shift}px, ${-up * 20}px)` }}>
                <rect x={-n.w / 2} y={base - 18} width={n.w} height={18} rx="2" />
                <text x={0} y={base - 4.5} textAnchor="middle">
                  {n.label}
                </text>
              </g>
            );
          })}
        </svg>
      )}
    </div>
  );
}

/** What is printed under a dial: the scale and the strip of the band plan. */
function Print({ ax, base, bands }: { ax: Axis; base: number; bands: Strip[] }) {
  const { width } = ax;
  return (
    <>
      {ax.parts.map((p, i) => {
        const ticks = ticksOf(p);
        const first = i === 0 ? ticks.find((t) => t.mhz !== undefined) : undefined;
        return (
          <g key={i}>
            <line className="tick big" x1={p.x0} x2={p.x1} y1={base} y2={base} />
            {ticks.map((t, j) => (
              <g key={j}>
                <line className={t.big ? "tick big" : "tick"} x1={t.x} x2={t.x} y1={base} y2={base + (t.big ? 11 : 8)} />
                {t.mhz !== undefined && (
                  <text x={t.x} y={base + 24} textAnchor={t.x < 14 ? "start" : t.x > width - 18 ? "end" : "middle"}>
                    {tickText(t, t === first && roomForUnit(ticks, t))}
                  </text>
                )}
              </g>
            ))}
            {i > 0 && <line className="tick big" x1={p.x0} x2={p.x0} y1={base - 14} y2={base + 8} />}
            {i < ax.parts.length - 1 && <line className="tick big" x1={p.x1} x2={p.x1} y1={base - 14} y2={base + 8} />}
          </g>
        );
      })}
      {bands.map((b) => (
        <rect key={b.key} className="band" data-fam={b.ink} x={b.x0} y={base + 1} width={Math.max(1, b.x1 - b.x0)} height={6} />
      ))}
    </>
  );
}

function tickText(t: Tick, unit: boolean): string {
  const mhz = t.mhz!;
  if (mhz >= 1000 && mhz % 100 === 0 && !t.digits) return `${num(mhz / 1000, mhz % 1000 ? 1 : 0)} GHz`;
  return unit ? `${num(mhz, t.digits)} MHz` : num(mhz, t.digits);
}

/** The first number carries the unit when the next one leaves room for it. */
function roomForUnit(ticks: Tick[], first: Tick): boolean {
  const next = ticks.find((t) => t.mhz !== undefined && t.x > first.x);
  return !next || next.x - first.x > 84;
}

function Chosen({ ax, e, top, height }: { ax: Axis; e: Entry; top: number; height: number }) {
  const span = spanOf(ax, e.s.freq_lo, e.s.freq_hi);
  if (!span) return null;
  const w = Math.max(8, span[1] - span[0]);
  return <rect className="chosen" x={(span[0] + span[1]) / 2 - w / 2} y={top} width={w} height={height} />;
}

/** What none of the connected radios receives, Hz; null while none has said. */
function outOfReach(radios: RadioState[]): [number, number][] | null {
  const known = radios.filter((r) => r.maxHz);
  return known.length ? unreached(known) : null;
}

function OutOfReach({ p, ax, out, top, height }: { p: Axis["parts"][0]; ax: Axis; out: [number, number][]; top: number; height: number }) {
  const cuts = out.map(([lo, hi]) => (hi > p.lo && lo < p.hi ? spanOf({ width: ax.width, parts: [p] }, lo, hi) : null));
  return cuts.map((c, i) => c && c[1] - c[0] > 1 && <rect key={i} x={c[0]} y={top} width={c[1] - c[0]} height={height} fill="url(#dial-hatch)" />);
}

// ---------- the strip of the band plan ----------

type Strip = { key: string; x0: number; x1: number; ink: string | undefined; label: string | null };

/** Bands that touch and print in the same ink are one stripe; its label is the band plan's, when it fits. */
function bandStrip(ax: Axis): Strip[] {
  const out: Strip[] = [];
  let run: { x0: number; ink: string; labels: Map<string, number> } | null = null;
  const end = (x1: number) => {
    if (!run) return;
    const label = [...run.labels].sort((a, b) => b[1] - a[1])[0][0];
    out.push({ key: `${run.x0}`, x0: run.x0, x1, ink: run.ink, label: x1 - run.x0 >= textWidth(label) + 4 ? label : null });
    run = null;
  };
  if (!planBands().length) return out;
  for (const p of ax.parts) {
    for (let x = Math.ceil(p.x0); x < p.x1; x++) {
      const b = bandAt(hzAt(ax, x + 0.5));
      const ink = inkOfCategory(b.category);
      if (run && run.ink !== ink) end(x);
      if (!ink) continue;
      run ??= { x0: x, ink, labels: new Map() };
      run.labels.set(b.label, (run.labels.get(b.label) ?? 0) + 1);
    }
    end(p.x1);
  }
  return out;
}

// ---------- flags ----------

type Shown = { id: string; text: string; x: number; w: number; row: number; flip: boolean; e: Entry };

function useFlags(entries: Entry[], selected: Entry | undefined, ax: Axis, rows: number, all: boolean, fonts: boolean): Shown[] {
  const before = useRef(new Set<string>());
  const names: { id: string; text: string; x: number; e: Entry; rank: number }[] = [];
  for (const e of entries) {
    if (e.spur || e.emitter?.hidden) continue;
    const name = flagName(e);
    const text = name ?? (all ? num(shownFreq(e) / 1e6, 1) : null);
    const x = xOf(ax, shownFreq(e));
    if (text === null || x === null) continue;
    // what the user marked first, then what has a name, then what already had a flag, then the strongest
    const rank = (e === selected ? 1e6 : 0) + (e.emitter?.starred || e.emitter?.watched ? 1e5 : 0) + (name ? 1e4 : 0) + (before.current.has(e.key) ? 1e3 : 0) + e.s.peak_db;
    names.push({ id: e.key, text, x, e, rank });
  }
  names.sort((a, b) => b.rank - a.rank);
  // pieces of one transmitter say the same name side by side: once is enough
  const once = names.filter((n, i) => !names.some((m, j) => j < i && m.text === n.text && Math.abs(m.x - n.x) < 60)).slice(0, 90);
  const key = `${once.map((n) => `${n.id}|${n.text}|${Math.round(n.x)}`).sort().join(";")}#${selected?.key ?? ""}`;
  const placed = useMemo(() => flagsOf(once.map((n) => ({ ...n, w: textWidth(n.text) + 8 })), ax.width, rows), [key, ax, rows, fonts]);
  const byId = new Map(once.map((n) => [n.id, n.e]));
  const shown = placed.flatMap((f) => (byId.has(f.id) ? [{ ...f, e: byId.get(f.id)! }] : []));
  before.current = new Set(shown.map((f) => f.id));
  return shown;
}

// ---------- painting ----------

function levelAt(hz: number): number | undefined {
  for (const r of Object.values(store.snap.radios)) {
    if (!r.grid || !r.row) continue;
    const i = Math.floor((hz - r.grid.startHz) / r.grid.binHz);
    if (i >= 0 && i < r.grid.bins && Number.isFinite(r.row[i])) return r.row[i];
  }
  return undefined;
}

/** How far the strongest bin of every column stands over the noise floor, dB; NaN where nothing was measured. */
function over(r: RadioState, line: Float32Array | undefined, cols: Int32Array, width: number): Float32Array {
  const out = new Float32Array(width).fill(NaN);
  if (!line) return out;
  const floor = r.floor;
  for (let x = 0; x < width; x++) {
    for (let i = cols[2 * x]; i < cols[2 * x + 1]; i++) {
      const v = line[i] - (floor ? floor[i] : 0);
      if (v === v && !(v <= out[x])) out[x] = v;
    }
  }
  if (!floor) {
    // before the first analysis: the quiet fifth of the picture stands in for the floor
    const sorted = Float32Array.from(out.filter((v) => v === v)).sort();
    const quiet = sorted[Math.floor(sorted.length * 0.2)] ?? 0;
    for (let x = 0; x < width; x++) out[x] -= quiet;
  }
  return out;
}

const louder = (a: Float32Array, b: Float32Array) => {
  for (let i = 0; i < a.length; i++) if (b[i] === b[i] && !(b[i] <= a[i])) a[i] = b[i];
};

function paintSpectrum(el: HTMLCanvasElement, ax: Axis, height: number, range: number, entries: Entry[], grid: boolean) {
  const { width } = ax;
  const dpr = window.devicePixelRatio || 1;
  const [w, h] = [Math.round(width * dpr), Math.round(height * dpr)];
  if (el.width !== w || el.height !== h) {
    el.width = w;
    el.height = h;
  }
  const ctx = el.getContext("2d")!;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const css = getComputedStyle(el);
  const ink = css.getPropertyValue("--glass-ink");

  if (grid) {
    ctx.fillStyle = ink;
    ctx.globalAlpha = 0.16;
    for (let db = 10; db < range - 4; db += 10) ctx.fillRect(0, Math.round(height - (db / range) * height), width, 1);
    ctx.globalAlpha = 1;
  }

  const now = new Float32Array(width).fill(NaN);
  const held = new Float32Array(width).fill(NaN);
  for (const r of Object.values(store.snap.radios)) {
    if (!r.grid || !r.row) continue;
    const cols = columnBins(r.grid, ax);
    louder(now, over(r, r.row, cols, width));
    louder(held, over(r, r.max, cols, width));
  }
  const y = (v: number) => height - (v === v ? Math.max(0, Math.min(0.97, v / range)) * height : 0);
  const area = (line: Float32Array, a: number, b: number) => {
    ctx.beginPath();
    ctx.moveTo(a, height);
    for (let x = a; x < b; x++) {
      ctx.lineTo(x, y(line[x]));
      ctx.lineTo(x + 1, y(line[x]));
    }
    ctx.lineTo(b, height);
    ctx.closePath();
    ctx.fill();
  };
  ctx.fillStyle = ink;
  ctx.globalAlpha = 0.2;
  area(held, 0, width);
  ctx.globalAlpha = 1;
  area(now, 0, width);

  // a recognised signal prints in the ink of its family; until then it stays in the colour of the print
  const inks = Object.fromEntries(INKS.map((i) => [i, css.getPropertyValue(`--paint-${i}-lit`)]));
  for (const e of entries) {
    const own = entryInk(e);
    const span = own && spanOf(ax, e.s.freq_lo, e.s.freq_hi);
    if (!own || !span) continue;
    let a = Math.max(0, Math.floor(span[0] - 2));
    let b = Math.min(width, Math.ceil(span[1] + 2));
    const loud = Math.min(10, e.s.peak_db / 2);
    while (a < b && !(now[a] >= loud) && !(held[a] >= loud)) a++;
    while (b > a && !(now[b - 1] >= loud) && !(held[b - 1] >= loud)) b--;
    if (a >= b) continue;
    ctx.fillStyle = inks[own];
    ctx.globalAlpha = 0.35;
    area(held, a, b);
    ctx.globalAlpha = 1;
    area(now, a, b);
  }
}

// ---------- zoom and pan ----------

/** Keeps the view inside 1 MHz–6 GHz and no narrower than 0.05% (about 50 kHz at 100 MHz), or a tenth of a recording. */
function clampView(v: View, anchor?: number): View {
  let { lo, hi } = v;
  const full = fullView();
  const least = Math.min(1.0005, (full.hi / full.lo) ** 0.1);
  if (hi / lo < least) {
    const f = anchor ?? Math.sqrt(lo * hi);
    lo = f / Math.sqrt(least);
    hi = f * Math.sqrt(least);
  }
  const span = hi / lo;
  if (lo < full.lo) {
    lo = full.lo;
    hi = Math.min(full.hi, lo * span);
  }
  if (hi > full.hi) {
    hi = full.hi;
    lo = Math.max(full.lo, hi / span);
  }
  return { lo, hi };
}

export function zoomed(v: View, k: number, at = Math.sqrt(v.lo * v.hi)): View {
  return clampView({ lo: at * (v.lo / at) ** k, hi: at * (v.hi / at) ** k }, at);
}

function keyView(e: KeyboardEvent, v: View, onView: (v: View) => void) {
  const pan = (dir: number) => {
    const r = Math.exp(dir * Math.log(v.hi / v.lo) * 0.1);
    return clampView({ lo: v.lo * r, hi: v.hi * r });
  };
  const next =
    e.key === "ArrowLeft" ? pan(-1)
    : e.key === "ArrowRight" ? pan(1)
    : e.key === "+" || e.key === "=" ? zoomed(v, 0.7)
    : e.key === "-" ? zoomed(v, 1 / 0.7)
    : e.key === "0" || e.key === "Escape" ? resetView()
    : null;
  if (!next) return;
  onView(next);
  e.preventDefault();
}

/** A click picks what is under it; with `onView` the wheel zooms around the pointer and dragging pans. */
function useDialMouse(ref: RefObject<HTMLDivElement | null>, ax: Axis, onView: ((v: View) => void) | undefined, onClick: (x: number) => void) {
  const drag = useRef<{ x: number; view: View; moved: boolean } | null>(null);
  const now = useRef({ ax, onView });
  now.current = { ax, onView };
  const view = (): View => ({ lo: now.current.ax.parts[0].lo, hi: now.current.ax.parts[0].hi });
  const px = (clientX: number) => clientX - ref.current!.getBoundingClientRect().left;

  // React listens to the wheel passively, and the page must not scroll while the dial zooms
  useEffect(() => {
    const el = ref.current!;
    if (!onView) return;
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      now.current.onView?.(zoomed(view(), Math.exp(e.deltaY * 0.0015), hzAt(now.current.ax, px(e.clientX))));
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, [!!onView]);

  return {
    down(e: ReactPointerEvent) {
      drag.current = { x: e.clientX, view: view(), moved: false };
    },
    /** The pixel under the pointer, or null while dragging. */
    move(e: ReactPointerEvent): number | null {
      const d = drag.current;
      if (d && onView && Math.abs(e.clientX - d.x) > 3) {
        if (!d.moved) ref.current!.setPointerCapture(e.pointerId);
        d.moved = true;
        const r = Math.exp(((d.x - e.clientX) / ax.width) * Math.log(d.view.hi / d.view.lo));
        onView(clampView({ lo: d.view.lo * r, hi: d.view.hi * r }));
        return null;
      }
      return px(e.clientX);
    },
    up(e: ReactPointerEvent) {
      const d = drag.current;
      drag.current = null;
      if (d && !d.moved && !(e.target as Element).closest(".flag")) onClick(px(e.clientX));
    },
  };
}
