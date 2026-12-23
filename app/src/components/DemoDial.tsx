// The dial as the demo lights it: a still picture for the first page, before there is a radio to paint a live one.
import { useEffect, useMemo, useState } from "react";

import { axisOf, flagsOf, xOf, type Axis } from "../dial.ts";
import { tr } from "../i18n.ts";
import type { Ink } from "../inks.ts";
import { useStore } from "../store.ts";
import { bandStrip, DEFAULT_VIEW, FLAG_FONT, Print, ROW, textWidth, TOP, useWidth } from "./Dial.tsx";
import { useSmall } from "./Glass.tsx";

/** MHz, level (0 to 1), ink. */
type Signal = [mhz: number, level: number, ink: Ink];

/** What the demo's synthetic HackRF hears, about. */
const SIGNALS: Signal[] = [
  [88.4, 0.8, "radio"], [89.9, 0.62, "radio"], [91.5, 0.55, "radio"], [96, 0.72, "radio"], [98.8, 0.6, "radio"],
  [101.3, 0.66, "radio"], [104.5, 0.86, "radio"], [106.8, 0.58, "radio"], [113, 0.4, "air"], [121.5, 0.3, "air"],
  [136.9, 0.34, "air"], [144.8, 0.42, "voice"], [162, 0.45, "voice"], [178, 0.5, "radio"], [225.6, 0.62, "radio"],
  [425, 0.6, "voice"], [439.7, 0.48, "voice"], [456.3, 0.5, "voice"], [554, 0.56, "tv"], [626, 0.62, "tv"],
  [666, 0.42, "tv"], [777, 0.6, "cell"], [801, 0.78, "cell"], [811, 0.7, "cell"], [868.3, 0.52, "data"],
  [949, 0.66, "cell"], [953, 0.6, "cell"], [1090, 0.5, "air"], [1626, 0.25, "air"], [1842, 0.72, "cell"],
  [1899, 0.5, "voice"], [2412, 0.5, "wifi"], [2437, 0.6, "wifi"], [2462, 0.45, "wifi"], [2595, 0.55, "cell"],
  [3650, 0.5, "cell"], [5180, 0.42, "wifi"], [5260, 0.3, "wifi"],
];

/** Names for them, the most important first: what does not fit is left out. */
const names = (): [mhz: number, text: string][] => [
  [88.4, "RADIO 1"], [554, tr("Channel {n}", { n: 31 })], [801, "LTE"], [1090, "ADS-B"], [2437, "Wi-Fi"], [425, "TETRA"], [225.6, "DAB+"],
  [3650, "5G"], [1899, "DECT"], [162, "AIS"], [868.3, "Meshtastic"], [104.5, "ROCK 99"], [456.3, "DMR"], [113, "VOR"], [96, "JAZZ FM"],
  [439.7, "M17"],
];

/** Pixels a column of the picture takes. */
const STEP = 3;

/** Noise that is the same at every render. */
function noise(seed: number): () => number {
  let s = seed;
  return () => {
    s = (s * 48271) % 2147483647;
    return s / 2147483647;
  };
}

const steps = (levels: number[], base: number, height: number): string =>
  `M0 ${base}${levels.map((v) => `V${Math.round(base - v * height)}h${STEP}`).join("")}V${base}z`;

const bar = (x: number, w: number, base: number, height: number): string => `M${(x - w / 2).toFixed(1)} ${base}v${-Math.round(height)}h${w}v${Math.round(height)}z`;

function picture(ax: Axis, base: number, height: number) {
  const random = noise(7);
  const floor = Array.from({ length: Math.floor(ax.width / STEP) }, (_, i) => 0.07 + 0.05 * random() + 0.03 * Math.sin((i * STEP) / 37));
  const held = floor.map((v) => v + 0.05 + 0.06 * random());
  const w = Math.max(2, ax.width / 400);
  const signals = SIGNALS.map(([mhz, level, ink]) => ({ mhz, ink, d: bar(xOf(ax, mhz * 1e6)!, w, base, level * height * 0.94) }));
  return { floor: steps(floor, base, height), held: steps(held, base, height), signals };
}

export function DemoDial() {
  const snap = useStore();
  const small = useSmall();
  const [ref, width] = useWidth<HTMLDivElement>();
  const [fonts, setFonts] = useState(false);
  useEffect(() => void document.fonts.load(FLAG_FONT).then(() => setFonts(true)), []);

  const height = small ? 84 : 150;
  const rows = small ? 3 : 4;
  const base = TOP + rows * ROW + 6 + height;
  const ax = useMemo(() => axisOf([DEFAULT_VIEW], Math.max(1, width)), [width]);
  const art = useMemo(() => picture(ax, base, height), [ax, base, height]);
  const bands = useMemo(() => (snap.bandPlan === "on" ? bandStrip(ax) : []), [ax, snap.bandPlan, snap.region.id, snap.lang]);
  const flags = useMemo(
    () => flagsOf(names().map(([mhz, text]) => ({ id: `${mhz}`, text, x: xOf(ax, mhz * 1e6)!, w: textWidth(text) + 8 })), ax.width, rows),
    [ax, rows, fonts, snap.lang],
  );

  return (
    <div className="dial still" ref={ref} style={{ height: base + 26 }}>
      {width > 0 && (
        <svg width={width} height={base + 26} viewBox={`0 0 ${width} ${base + 26}`} role="img" aria-label={tr("Dial: {names}", { names: flags.map((f) => f.text).join(", ") })}>
          <path className="held" d={art.held} />
          <path className="floor" d={art.floor} />
          {art.signals.map((s) => (
            <path key={s.mhz} className="peak" data-fam={s.ink} d={s.d} />
          ))}
          <Print ax={ax} base={base} bands={bands} />
          {flags.map((f) => {
            const [, level, ink] = SIGNALS.find(([mhz]) => `${mhz}` === f.id)!;
            const y = TOP + (rows - 1 - f.row) * ROW;
            return (
              <g key={f.id} className="flag" data-fam={ink}>
                <line className="lead" x1={f.x} x2={f.x} y1={y + 2} y2={Math.max(y + 14, base - level * height * 0.94)} />
                <text x={f.flip ? f.x - 5 : f.x + 5} y={y + 13} textAnchor={f.flip ? "end" : "start"}>
                  {f.text}
                </text>
              </g>
            );
          })}
        </svg>
      )}
    </div>
  );
}
