// The drawings of the first page and of "About the project": what the app recognises, the radios, a mug. They are drawn
// here, in the colours of styles/tokens.css, and move with the classes of styles/landing.css.
import type { ReactNode } from "react";

import { hash } from "../air.ts";
import { num } from "../i18n.ts";
import { INKS, type Ink } from "../inks.ts";
import { Mark } from "./Mark.tsx";

const INK = "var(--dog-ink)";
const CREAM = "var(--dog-muzzle)";
const show = (ink: Ink) => `var(--show-${ink})`;
const lasts = (seconds: number) => ({ animationDuration: `${seconds}s` });

// ---------- signs on keys and links ----------

const SIGNS = {
  github: <path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8z" />,
  cup: (
    <>
      <path d="M1.5 6h10v6A2.5 2.5 0 0 1 9 14.5H4A2.5 2.5 0 0 1 1.5 12z" />
      <path d="M11.5 7.5h1a2 2 0 0 1 0 4h-1M4.5 4.2c-.8-1 .8-1.6 0-2.7M8 4.2c-.8-1 .8-1.6 0-2.7" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </>
  ),
  play: <path d="M3.5 1.8 14 8 3.5 14.2z" />,
  usb: <path fillRule="evenodd" d="M5 1h6v5H5zM3.5 6h9v5a4 4 0 0 1-3.5 4v1H7v-1a4 4 0 0 1-3.5-4zM6.4 2.4v1.4h1V2.4zm2.2 0v1.4h1V2.4z" />,
};
export type SignName = keyof typeof SIGNS;

export function Sign({ name, className = "sign" }: { name: SignName; className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" aria-hidden="true">
      {SIGNS[name]}
    </svg>
  );
}

// ---------- what the app recognises ----------

export type PictureName = Ink | "rest";

/** The strengths of an unknown signal, column by column, and the step of the heat each is painted with. */
const HUMP: [height: number, heat: number][] = [[46, 2], [82, 2], [60, 3], [120, 3], [150, 4], [104, 5], [134, 4], [70, 3], [92, 3], [52, 2], [38, 2]];

const PICTURES: Record<PictureName, () => ReactNode> = {
  radio: () => (
    <>
      <path className="ln" d="M206 74 258 14" />
      <circle className="r" cx="260" cy="12" r="9" />
      <path className="wave" d="M236-8a30 30 0 0 0-2 40" />
      <path className="wave b" d="M216-22a54 54 0 0 0-4 66" />
      <path className="d" d="M62 204h30v14a4 4 0 0 1-4 4H66a4 4 0 0 1-4-4zM208 204h30v14a4 4 0 0 1-4 4h-22a4 4 0 0 1-4-4z" />
      <rect className="d" x="24" y="70" width="252" height="142" rx="24" />
      <circle className="c" cx="98" cy="141" r="54" />
      <g className="beat">
        <circle cx="98" cy="141" r="38" fill={show("radio")} />
        <circle className="d" cx="98" cy="141" r="14" />
      </g>
      <rect className="c" x="168" y="92" width="88" height="42" rx="6" />
      <path d="M178 92v12M192 92v18M206 92v12M220 92v18M234 92v12M248 92v18" stroke={INK} strokeWidth="3" />
      <rect className="r tune" x="178" y="92" width="6" height="42" />
      <g className="turn">
        <circle className="g" cx="190" cy="174" r="20" />
        <path d="M190 158v14" stroke={INK} strokeWidth="5" strokeLinecap="round" />
      </g>
      <circle className="g" cx="238" cy="174" r="20" />
      <path d="M238 158v14" stroke={INK} strokeWidth="5" strokeLinecap="round" />
    </>
  ),
  tv: () => (
    <>
      <path className="ln" d="M150 52 98 4M150 52l52-48" />
      <circle className="r" cx="98" cy="4" r="8" />
      <circle className="r" cx="202" cy="4" r="8" />
      <path className="ln" d="m92 208-14 22M208 208l14 22" strokeWidth="10" />
      <rect className="d" x="28" y="48" width="244" height="164" rx="24" />
      <clipPath id="tv-glass">
        <rect x="46" y="66" width="174" height="128" rx="12" />
      </clipPath>
      <g clipPath="url(#tv-glass)">
        {INKS.map((ink, i) => (
          <rect key={ink} x={46 + i * 24.9} y="66" width="25.4" height="96" fill={show(ink)} />
        ))}
        <rect className="c" x="46" y="160" width="174" height="34" />
        <rect className="d" x="70" y="160" width="60" height="34" />
        <rect className="w scan" x="46" y="66" width="174" height="22" opacity="0.45" />
      </g>
      <circle className="c" cx="246" cy="92" r="11" />
      <circle className="c" cx="246" cy="124" r="11" />
      <path d="M236 158h20M236 170h20M236 182h20" stroke={CREAM} strokeWidth="5" strokeLinecap="round" />
    </>
  ),
  cell: () => (
    <>
      <path className="ln" d="M142 74 98 230M158 74l44 156M134 104h32M125 136h50M115 170h70M106 204h88" />
      <path className="ln" d="m134 104 41 32-60 34 79 34M166 104l-41 32 60 34-79 34" strokeWidth="5" />
      <path className="d" d="M144 26h12v54h-12zM134 44h32v7h-32zM134 68h32v7h-32z" />
      <rect className="w" x="112" y="34" width="22" height="52" rx="5" />
      <rect className="w" x="166" y="34" width="22" height="52" rx="5" />
      <circle className="r blinks" cx="150" cy="16" r="10" />
      <path className="wave" d="M92 30a42 42 0 0 0 0 60M208 30a42 42 0 0 1 0 60" />
      <path className="wave b" d="M70 12a68 68 0 0 0 0 96M230 12a68 68 0 0 1 0 96" />
      <path className="wave e" d="M48-6a94 94 0 0 0 0 132M252-6a94 94 0 0 1 0 132" />
    </>
  ),
  wifi: () => (
    <>
      <path className="wave" d="M126 104a34 34 0 0 1 48 0" />
      <path className="wave b" d="M104 80a66 66 0 0 1 92 0" />
      <path className="wave e" d="M82 56a98 98 0 0 1 136 0" />
      <rect className="d" x="50" y="52" width="16" height="116" rx="8" />
      <rect className="d" x="234" y="52" width="16" height="116" rx="8" />
      <rect className="d" x="76" y="206" width="26" height="14" rx="4" />
      <rect className="d" x="198" y="206" width="26" height="14" rx="4" />
      <rect className="d" x="28" y="142" width="244" height="70" rx="22" />
      <rect className="w" x="44" y="156" width="212" height="8" rx="4" opacity="0.25" />
      <circle cx="64" cy="186" r="8" fill={show("data")} />
      <circle className="blinks" cx="90" cy="186" r="8" fill={show("data")} />
      <circle className="blinks g" cx="116" cy="186" r="8" style={lasts(0.7)} />
      <circle className="blinks" cx="142" cy="186" r="8" fill={show("air")} style={lasts(1.9)} />
      <path d="M196 186h44" stroke={CREAM} strokeWidth="6" strokeLinecap="round" />
    </>
  ),
  air: () => (
    <>
      <path className="trail" d="M8 225 92 160M44 247 116 192" />
      <g className="flies">
        <g transform="translate(168 104) rotate(52)">
          <path className="d" d="M12-26 122 40v20L12 26zM-12-26-122 40v20L-12 26zM8 64 50 94v14L6 94zM-8 64-50 94v14L-6 94z" />
          <rect className="c" x="46" y="-16" width="17" height="34" rx="8" />
          <rect className="c" x="-63" y="-16" width="17" height="34" rx="8" />
          <path className="w" d="M0-112C13-100 17-78 17-56V52C17 78 8 106 0 114-8 106-17 78-17 52V-56C-17-78-13-100 0-112z" />
          <path className="d" d="M-11-80C-8-88-4-91 0-91s8 3 11 11C4-83-4-83-11-80z" />
          <path className="r" d="M0 62c4 14 4 40 0 52-4-12-4-38 0-52z" />
        </g>
      </g>
    </>
  ),
  voice: () => (
    <>
      <path className="wave" d="M96 12a34 34 0 0 0 0 48M156 12a34 34 0 0 1 0 48" />
      <path className="wave b" d="M72-6a60 60 0 0 0 0 84M180-6a60 60 0 0 1 0 84" />
      <rect className="d" x="117" y="2" width="18" height="96" rx="9" />
      <rect className="r" x="162" y="68" width="30" height="24" rx="5" />
      <rect className="r" x="86" y="118" width="14" height="42" rx="5" />
      <rect className="d" x="96" y="84" width="112" height="150" rx="20" />
      <rect className="c" x="112" y="100" width="80" height="44" rx="7" />
      {[20, 30, 24, 32, 26, 29, 18].map((h, i) => (
        <rect key={i} className="jumps d" x={120 + i * 9.6} y={138 - h} width="6" height={h} style={lasts([0.6, 0.45, 0.8, 0.5, 0.7, 0.55, 0.65][i])} />
      ))}
      <path d="M116 166h72M116 184h72M116 202h72M116 220h44" stroke={show("voice")} strokeWidth="7" strokeLinecap="round" />
    </>
  ),
  data: () => (
    <>
      <path className="wave" d="M68 58a40 40 0 0 1 56 0" />
      <path className="wave b" d="M48 36a70 70 0 0 1 96 0" />
      <path className="wave e" d="M28 14a100 100 0 0 1 136 0" />
      <path className="d" d="M58 220h76l8 14H50z" />
      <rect className="w" x="22" y="80" width="148" height="146" rx="34" />
      <circle className="r blinks" cx="146" cy="104" r="7" />
      <text className="d" x="96" y="168" textAnchor="middle" fontSize="50" fontWeight="700" letterSpacing="-2">
        {num(21.4, 1)}°
      </text>
      <path d="M58 192h76" stroke={INK} strokeWidth="8" strokeLinecap="round" opacity="0.2" />
      <path d="M58 192h46" stroke={show("data")} strokeWidth="8" strokeLinecap="round" />
      <path className="d" d="M300 96h-58c-20 0-32 12-32 32v16h30v-12c0-5 3-7 8-7h52zM252 74h24v24h-24z" />
      <rect className="r" x="236" y="62" width="56" height="16" rx="8" />
      <path className="c drips" d="M225 156c10 14 15 22 15 30a15 15 0 0 1-30 0c0-8 5-16 15-30z" />
    </>
  ),
  rest: () => (
    <>
      {HUMP.map(([h, heat], i) => (
        <rect key={i} className="jumps" x={60 + i * 16.6} y={200 - h} width="13" height={h} fill={`var(--heat-${heat})`} style={lasts(0.5 + hash(i, 9) * 0.7)} />
      ))}
      <path className="brackets" d="M70 20H28v44M230 20h42v44M70 224H28v-44M230 224h42v-44" />
    </>
  ),
};

export function Picture({ name }: { name: PictureName }) {
  return (
    <svg className="art" viewBox="0 -14 300 254" aria-hidden="true">
      {PICTURES[name]()}
    </svg>
  );
}

// ---------- the waterfall behind a picture ----------

/** Which cells of a tile, 20 columns by 16 rows, are lit. */
const FLOWS: Record<PictureName, (c: number, r: number) => boolean> = {
  radio: (c, r) => Math.abs(c - 9.5 - 5 * Math.sin((r / 16) * 2 * Math.PI)) < 2.2,
  tv: (c, r) => c > 2 && c < 17 && hash(c, r) > 0.35,
  cell: (c, r) => c > 1 && c < 18 && hash(Math.floor(c / 2), Math.floor(r / 2)) > 0.5,
  wifi: (c, r) => c > 1 && c < 18 && "1110011011110010"[r] === "1",
  air: (c, r) => c > 5 && c < 14 && hash(r, 3) > 0.55,
  voice: (c, r) => c > 6 && c < 13 && r % 4 !== 3,
  data: (c, r) => Math.abs(c - 2 - r) < 1.4,
  rest: (c, r) => hash(c, r + 40) > 0.72,
};
const tile = (lit: (c: number, r: number) => boolean): string => {
  let d = "";
  for (let r = 0; r < 16; r++) for (let c = 0; c < 20; c++) if (lit(c, r)) d += `M${c * 10} ${r * 6}h10.3v6.2h-10.3z`;
  return d;
};
const TILES = Object.fromEntries(Object.entries(FLOWS).map(([name, lit]) => [name, tile(lit)])) as Record<PictureName, string>;

export function Flow({ name }: { name: PictureName }) {
  return (
    <svg className="flow" viewBox="0 0 200 480" preserveAspectRatio="none" aria-hidden="true">
      <pattern id={`flow-${name}`} width="200" height="96" patternUnits="userSpaceOnUse">
        <path d={TILES[name]} />
      </pattern>
      <rect width="200" height="480" fill={`url(#flow-${name})`} />
    </svg>
  );
}

// ---------- the radios ----------

const Socket = ({ x, y }: { x: number; y: number }) => (
  <>
    <path d={`M${x} ${y - 5}h5v10h-5z`} fill="var(--gold-edge)" />
    <path className="g" d={`M${x + 5} ${y - 7}h11v14h-11z`} />
    <path className="c" d={`M${x + 16} ${y - 3}h5v6h-5z`} />
  </>
);
const Lights = ({ x, y, n }: { x: number; y: number; n: number }) => (
  <>
    {[show("data"), "var(--dog)", "var(--show-red)"].slice(0, n).map((c, i) => (
      <circle key={c} cx={x + i * 8} cy={y} r="2.6" fill={c} />
    ))}
  </>
);
/** A case between two corners, its lower edge in shade. */
const Case = ({ l, r, t, b, of }: { l: number; r: number; t: number; b: number; of: "" | "-light" | "-teal" }) => (
  <>
    <rect x={l} y={t} width={r - l} height={b - t} rx="6" fill={`var(--case${of})`} />
    <path d={`M${l} ${b - 12}h${r - l}v6a6 6 0 0 1-6 6H${l + 6}a6 6 0 0 1-6-6z`} fill={`var(--case${of}-2)`} />
  </>
);
const Print = ({ d, dark }: { d: string; dark?: boolean }) => <path d={d} stroke={dark ? "var(--case)" : "var(--case-light-2)"} strokeWidth="4" strokeLinecap="round" />;

const DEVICES = {
  hackrf: (
    <>
      <Case l={4} r={106} t={8} b={64} of="" />
      <Lights x={14} y={58} n={3} />
      <Socket x={106} y={28} />
      <circle cx="80" cy="30" r="9" fill="var(--case-2)" />
      <Print d="M16 22h34M16 30h22" />
    </>
  ),
  hackrfPro: (
    <>
      <Case l={4} r={106} t={12} b={60} of="-light" />
      <Lights x={14} y={54} n={3} />
      <Socket x={106} y={32} />
      <Print d="M16 26h34M16 34h22" dark />
      <rect className="d" x="70" y="22" width="24" height="14" rx="3" />
    </>
  ),
  rtlsdr: (
    <>
      <rect y="27" width="17" height="18" fill="var(--case-light-2)" />
      <path className="d" d="M4 31h6v3H4zM4 38h6v3H4z" />
      <Case l={17} r={104} t={21} b={51} of="-light" />
      <Lights x={27} y={30} n={1} />
      <Socket x={104} y={36} />
      <Print d="M42 30h38" dark />
    </>
  ),
  airspy: (
    <>
      <Case l={12} r={96} t={16} b={56} of="" />
      <Lights x={22} y={50} n={1} />
      <Socket x={96} y={34} />
      <Print d="M24 28h52" />
    </>
  ),
  hydrasdr: (
    <>
      <Case l={12} r={96} t={16} b={56} of="-teal" />
      <Lights x={22} y={50} n={2} />
      <Socket x={96} y={34} />
      <Print d="M24 28h28M24 36h16" />
    </>
  ),
  airspyHf: (
    <>
      <Case l={20} r={96} t={10} b={62} of="" />
      <Lights x={30} y={56} n={1} />
      <Socket x={96} y={24} />
      <Socket x={96} y={46} />
      <Print d="M32 24h36" />
    </>
  ),
};
export type DeviceName = keyof typeof DEVICES;

export function Device({ name }: { name: DeviceName }) {
  return (
    <svg className="art" viewBox="0 0 132 72" aria-hidden="true">
      {DEVICES[name]}
    </svg>
  );
}

/** A stick with its antenna, plugged into the laptop to its left. */
export function Stick() {
  return (
    <svg className="art stick" viewBox="0 0 240 420" aria-hidden="true">
      <path d="M150 384H176C206 384 206 352 206 330V214" fill="none" stroke={INK} strokeWidth="7" />
      <path d="M206 214V40" stroke={INK} strokeWidth="9" strokeLinecap="round" />
      <circle className="r" cx="206" cy="36" r="9" />
      <path className="d" d="M176 232h60l-10-24h-40z" />
      <rect x="22" y="368" width="34" height="32" fill="var(--case-light-2)" />
      <rect x="52" y="360" width="92" height="48" rx="7" fill="var(--night-ink)" />
      <path d="M52 388h92v13a7 7 0 0 1-7 7H59a7 7 0 0 1-7-7z" fill="var(--case-light)" />
      <rect x="140" y="374" width="18" height="20" fill="var(--dog-ear)" />
      <circle className="blinks" cx="68" cy="376" r="5" fill={show("data")} />
      <path className="wave" d="M184 58a30 30 0 0 1 0-44M228 58a30 30 0 0 0 0-44" />
      <path className="wave b" d="M166 72a54 54 0 0 1 0-72" />
    </svg>
  );
}

export function Mug() {
  return (
    <svg className="art mug" viewBox="0 0 400 440" aria-hidden="true">
      <g className="steam">
        <path stroke={show("radio")} d="M112 150c-34-34 34-58 0-96s18-46 8-70" />
        <path stroke={show("tv")} d="M172 150c-34-34 34-58 0-96s18-46 8-86" />
        <path stroke={show("air")} d="M232 150c-34-34 34-58 0-96s18-46 8-62" />
      </g>
      <path d="M300 218h26a54 54 0 0 1 0 108h-34" fill="none" stroke="var(--show-red-2)" strokeWidth="30" />
      <path className="r" d="M34 176h276v196a68 68 0 0 1-68 68H102a68 68 0 0 1-68-68z" />
      <path d="M250 176h60v196a68 68 0 0 1-60 67.5z" fill="var(--show-red-2)" />
      <ellipse cx="172" cy="176" rx="138" ry="24" fill="var(--show-red-3)" />
      <ellipse cx="172" cy="178" rx="118" ry="16" fill="var(--coffee)" />
      <g transform="translate(66 212)">
        <Mark size={196} />
      </g>
    </svg>
  );
}
