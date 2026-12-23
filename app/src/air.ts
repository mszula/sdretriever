// The picture at the top of the first page: made-up signals on a dial that the retriever holds, their waterfall below
// it and a needle that goes from one to the next, or follows the pointer. It only draws. Nothing here comes from a
// radio, and nothing that tells signals apart looks at it.
import { num, tr, trn } from "./i18n.ts";
import type { Ink } from "./inks.ts";

/** What mostly lives where, about right anywhere in the world: it colours the stick and the bars of the radios. */
export const BANDS: [loMhz: number, hiMhz: number, ink: Ink][] = [
  [0.1, 24, "radio"], [24, 87, "voice"], [87, 108, "radio"], [108, 137, "air"], [137, 174, "voice"], [174, 240, "radio"],
  [240, 400, "voice"], [400, 433, "air"], [433, 470, "data"], [470, 694, "tv"], [694, 862, "cell"], [862, 876, "data"],
  [876, 960, "cell"], [960, 1700, "air"], [1700, 2400, "cell"], [2400, 2500, "wifi"], [2500, 3800, "cell"],
  [3800, 5150, "air"], [5150, 6000, "wifi"],
];

/** The ends of the stick, in MHz. */
const LO = 24;
const HI = 6000;

/** Where a frequency stands on a log scale, 0 to 1. */
export const along = (mhz: number, lo: number, hi: number): number => Math.log(mhz / lo) / Math.log(hi / lo);
const at = (mhz: number): number => along(mhz, LO, HI);
const mhzText = (mhz: number): string => (mhz >= 1000 ? `${num(mhz / 1000, 2)} GHz` : `${num(mhz, mhz < 300 ? 1 : 0)} MHz`);

/** A number from 0 to 1 that is always the same for the same place. */
export const hash = (a: number, b = 0): number => {
  const v = Math.sin(a * 127.1 + b * 311.7) * 43758.5453;
  return v - Math.floor(v);
};

// ---------- the signals ----------

/** How strong a signal is at `d`, from -1 to 1 across it, in row `r`; `s` is the signal's own number. */
type Look = (d: number, r: number, s: number) => number;
const bell = (x: number, w: number): number => Math.exp(-((x / w) ** 2));
const LOOKS = {
  fm: (d, r, s) => bell(d - 0.42 * Math.sin(r * 0.19 + s) - 0.26 * Math.sin(r * 0.071 + s * 2), 0.26),
  ofdm: (d, r) => (Math.abs(d) < 0.92 ? 0.62 + 0.3 * hash(d * 40, r) : 0),
  lte: (d, r, s) => (Math.abs(d) > 0.95 ? 0 : hash(Math.floor((d + 1) * 5) + s, Math.floor(r / 5)) > 0.42 ? 0.72 + 0.2 * hash(d * 50, r) : 0.3),
  nr: (d, r, s) => (r % 14 > 10 || Math.abs(d) > 0.95 ? 0 : hash(Math.floor((d + 1) * 6) + s, Math.floor(r / 7)) > 0.35 ? 0.85 : 0.32),
  gsm: (d, r) => bell(d, 0.6) * (r % 9 ? 0.85 : 0.2),
  wifi: (d, r, s) => (Math.abs(d) > 0.94 ? 0 : hash(Math.floor(r / 4), s) > 0.5 ? 0.86 + 0.14 * hash(d * 30, r) : 0.08),
  burst: (d, r, s) => (hash(r, s) > 0.66 ? bell(d, 0.8) : 0),
  slots: (d, r) => (Math.floor(r / 3) % 4 === 3 ? 0.1 : bell(d, 0.6) * 0.9),
  lora: (d, r) => (Math.floor(r / 16) % 5 > 2 ? 0 : bell(d - (((r % 16) / 16) * 2 - 1), 0.17)),
  fsk: (d, r, s) => bell(Math.abs(d) - 0.55, 0.22) * (hash(r, s + (d > 0 ? 1 : 0)) > 0.4 ? 0.95 : 0.25),
  sensor: (d, r) => (r % 46 < 7 ? bell(Math.abs(d) - 0.5, 0.25) : 0),
} satisfies Record<string, Look>;

/** `width` in columns of the waterfall, `level` up to 1; `rank`: the lower, the sooner its name gets a place. */
type Signal = { mhz: number; width: number; level: number; look: keyof typeof LOOKS; ink: Ink; name?: string; note?: string; rank?: number };

const signals = (): Signal[] => [
  { mhz: 89.9, width: 9, level: 0.95, look: "fm", ink: "radio", name: "POP FM", note: tr("FM radio"), rank: 1 },
  { mhz: 97.2, width: 8, level: 0.6, look: "fm", ink: "radio" },
  { mhz: 104.5, width: 9, level: 1, look: "fm", ink: "radio", name: "ROCK 99", note: tr("FM radio"), rank: 5 },
  { mhz: 131.7, width: 5, level: 0.7, look: "burst", ink: "air", name: "ACARS", note: tr("messages from aircraft"), rank: 11 },
  { mhz: 162, width: 5, level: 0.75, look: "slots", ink: "voice", name: "AIS", note: tr("ships"), rank: 8 },
  { mhz: 223.9, width: 13, level: 0.8, look: "ofdm", ink: "radio", name: tr("Local multiplex"), note: `DAB+, ${trn(12, "{n} station", "{n} stations")}`, rank: 6 },
  { mhz: 402, width: 7, level: 0.8, look: "fsk", ink: "air", name: tr("Radiosonde"), note: tr("balloon, {km} km up", { km: 18 }), rank: 4 },
  { mhz: 433.9, width: 7, level: 1, look: "sensor", ink: "data", name: tr("Weather sensor"), note: `${num(21.4, 1)} °C`, rank: 2 },
  { mhz: 562, width: 15, level: 0.85, look: "ofdm", ink: "tv", name: tr("Channel {n}", { n: 32 }), note: "DVB-T2", rank: 3 },
  { mhz: 642, width: 15, level: 0.7, look: "ofdm", ink: "tv" },
  { mhz: 806, width: 16, level: 0.95, look: "lte", ink: "cell", name: "LTE", note: tr("cell tower"), rank: 7 },
  { mhz: 868.3, width: 13, level: 1, look: "lora", ink: "data", name: "Meshtastic", note: "LoRa", rank: 9 },
  { mhz: 942, width: 5, level: 0.8, look: "gsm", ink: "cell" },
  { mhz: 1090, width: 9, level: 1, look: "burst", ink: "air", name: tr("Plane"), note: `${num(10400, 0, true)} m, ${num(830)} km/h`, rank: 0 },
  { mhz: 1842, width: 16, level: 0.85, look: "lte", ink: "cell", name: "LTE", note: tr("cell tower"), rank: 12 },
  { mhz: 2110, width: 14, level: 0.6, look: "lte", ink: "cell" },
  { mhz: 2437, width: 19, level: 1, look: "wifi", ink: "wifi", name: tr("Home Sweet Home"), note: `Wi-Fi, ${tr("channel {n}", { n: 6 })}`, rank: 1.5 },
  { mhz: 3500, width: 24, level: 0.85, look: "nr", ink: "cell", name: "5G", note: tr("cell tower"), rank: 6.5 },
  { mhz: 5180, width: 18, level: 0.75, look: "wifi", ink: "wifi", name: `${tr("Home Sweet Home")} 5G`, note: `Wi-Fi, ${tr("channel {n}", { n: 36 })}`, rank: 10 },
];

// ---------- where the names hang ----------

/** A name at the line of its signal, `x`; `l` to `r` is what it covers, to the left of the line where `flip`. */
export type Hung = { x: number; w: number; l: number; r: number; row: number; flip: boolean };

/** Hangs names under the stick, from the right leftwards, each in the first row where no line crosses a name.
 *  `taken`: what covers the top rows, the retriever's chin. Null when they don't all fit. */
export function hang<T extends { x: number; w: number }>(names: T[], width: number, rows: number, taken?: { l: number; r: number; rows: number }): (T & Hung)[] | null {
  const done: (T & Hung)[] = [];
  for (const n of [...names].sort((a, b) => b.x - a.x)) {
    const flip = n.x + n.w > width - 4;
    const l = flip ? n.x - n.w : n.x;
    const r = flip ? n.x : n.x + n.w;
    const free = (row: number) =>
      !(taken && row < taken.rows && l < taken.r && r > taken.l) &&
      !done.some((o) => (o.row === row && o.l < r && o.r > l) || (o.row >= row && o.x >= l && o.x <= r) || (o.row < row && o.l <= n.x && o.r >= n.x));
    let row = 0;
    while (row < rows && !free(row)) row++;
    if (row === rows) return null;
    done.push({ ...n, flip, l, r, row });
  }
  return done;
}

// ---------- the picture ----------

/** The colours of the stick, 1000 by 100: what the page shows until playAir knows its width and adds the numbers. */
export const bareStick = (): string =>
  BANDS.filter(([, hi]) => hi > LO)
    .map(([lo, hi, ink]) => [ink, Math.max(0, at(lo) * 1000), at(hi) * 1000] as const)
    .map(([ink, from, to]) => `<rect data-fam="${ink}" x="${from.toFixed(1)}" width="${(to - from + 0.6).toFixed(1)}" height="100"/>`)
    .join("") + `<rect class="shade" y="84" width="1000" height="16"/>`;

/** Pixels a cell of the waterfall takes. */
const CELL = 3;

/** Brings the picture inside `hero` (components/Landing.tsx) to life. Returns what stops it. */
export function playAir(hero: HTMLElement, ramp: Uint8Array, full = false): () => void {
  const $ = <T extends Element>(s: string) => hero.querySelector<T>(s)!;
  const band = $<HTMLElement>(".air-band");
  const fall = $<HTMLElement>(".air-fall");
  const water = $<HTMLCanvasElement>(".air-fall canvas");
  const peaks = $<HTMLCanvasElement>(".air-peaks");
  const names = $<HTMLElement>(".air-names");
  const needle = $<HTMLElement>(".air-needle.read");
  const readout = $<HTMLElement>(".air-needle.read span");
  const needles = [...hero.querySelectorAll<HTMLElement>(".air-needle")];
  const css = getComputedStyle(hero);
  const colourOf = (ink: Ink) => css.getPropertyValue(`--show-${ink}`).trim();
  const quiet = css.getPropertyValue("--show-floor").trim();
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const all = signals().map((s, i) => ({ ...s, i, col: 0 }));

  let width = 0;
  let cols = 0;
  let rows = 0;
  /** The unit of the retriever's drawing, in pixels, and where its nose is. */
  let unit = 10;
  let nose = 0;
  /** Signals get narrower with the page. */
  let thin = 1;
  let level = new Float32Array(0);
  let floor = new Float32Array(0);
  /** How high the peaks may go in a column: under the text they stay lower. */
  let cap = new Float32Array(0);
  let colour: (string | null)[] = [];
  let line = new ImageData(1, 1);
  let row = 0;

  const drawStick = () => {
    const h = band.clientHeight;
    const svg = $<SVGElement>(".air-stick svg");
    svg.setAttribute("viewBox", `0 0 ${width} ${h}`);
    let out = BANDS.filter(([, hi]) => hi > LO)
      .map(([lo, hi, ink]) => `<rect data-fam="${ink}" x="${(at(lo) * width).toFixed(1)}" width="${((at(hi) - at(lo)) * width + 0.6).toFixed(1)}" height="${h}"/>`)
      .join("");
    out += `<rect class="shade" y="${h * 0.84}" width="${width}" height="${h * 0.16}"/>`;
    const size = Math.min(23, Math.max(12, 1.9 * unit));
    let last = -99;
    for (let decade = 10; decade < HI; decade *= 10) {
      for (let k = 1; k < 10; k++) {
        const mhz = decade * k;
        if (mhz < LO * 1.1 || mhz > HI * 0.99) continue;
        const x = at(mhz) * width;
        const big = k === 1 || k === 2 || k === 5;
        out += `<path d="M${x.toFixed(1)} ${h}v${(-h * (big ? 0.3 : 0.16)).toFixed(1)}" stroke-width="${big ? 3 : 2}"/>`;
        if (!big || Math.abs(x - nose) < 12.6 * unit + size * 1.4 || x - last < size * 4.2 || x > width - size * 1.9) continue;
        const text = mhz >= 1000 ? `${mhz / 1000} GHz` : mhz === 50 || mhz === 100 ? `${mhz} MHz` : `${mhz}`;
        out += `<text x="${x.toFixed(1)}" y="${(h * 0.5).toFixed(1)}" text-anchor="middle">${text}</text>`;
        last = x;
      }
    }
    svg.innerHTML = out;
  };

  type Flag = Hung & { s: Signal; el: HTMLElement };
  let flags: Flag[] = [];
  const placeNames = () => {
    names.textContent = "";
    const small = width < 560;
    const rowHeight = small ? 47 : 56;
    const room = Math.max(1, Math.floor((fall.clientHeight - (small ? 46 : 58)) / rowHeight));
    const chin = { l: nose - 9 * unit, r: nose + 9 * unit, rows: Math.ceil((6.4 * unit) / rowHeight) };
    const kept: { s: Signal; el: HTMLElement; x: number; w: number }[] = [];
    for (const s of all.filter((s) => s.name).sort((a, b) => a.rank! - b.rank!)) {
      const el = document.createElement("div");
      el.className = "air-name";
      el.dataset.fam = s.ink;
      const text = (tag: string, textContent: string) => Object.assign(document.createElement(tag), { textContent });
      el.append(document.createElement("i"), text("b", s.name!), text("small", s.note!));
      names.append(el);
      const next = { s, el, x: at(s.mhz) * width, w: el.offsetWidth + 6 };
      const hung = hang([...kept, next], width, room, chin);
      if (hung) {
        kept.push(next);
        flags = hung;
      } else el.remove();
    }
    flags.sort((a, b) => a.x - b.x);
    for (const f of flags) {
      const top = f.row * rowHeight + 8;
      f.el.style.top = `${top}px`;
      f.el.style[f.flip ? "right" : "left"] = `${f.flip ? width - f.x : f.x}px`;
      f.el.classList.toggle("flip", f.flip);
      (f.el.firstChild as HTMLElement).style.cssText = `top:${-top}px;height:calc(100% + ${top}px)`;
    }
  };

  const measure = () => {
    const box = hero.getBoundingClientRect();
    const dog = $(".air-dog").getBoundingClientRect();
    width = hero.clientWidth;
    unit = dog.width / 56;
    nose = dog.left - box.left + dog.width / 2;
    thin = Math.min(1, Math.max(0.42, width / 1200));
    cols = Math.ceil(width / CELL);
    rows = Math.ceil(fall.clientHeight / CELL);
    row = 0;
    water.width = cols;
    water.height = rows;
    const g = water.getContext("2d")!;
    line = g.createImageData(cols, 1);
    level = new Float32Array(cols);
    floor = new Float32Array(cols).map(() => Math.random());
    colour = new Array<string | null>(cols).fill(null);
    for (const s of all) {
      s.col = Math.round(at(s.mhz) * cols);
      const half = Math.ceil((s.width * thin) / 2);
      colour.fill(colourOf(s.ink), Math.max(0, s.col - half), s.col + half + 1);
    }
    const dpr = Math.min(2, devicePixelRatio || 1);
    peaks.width = width * dpr;
    peaks.height = peaks.clientHeight * dpr;
    peaks.getContext("2d")!.setTransform(dpr, 0, 0, dpr, 0, 0);
    cap = new Float32Array(cols).fill(peaks.clientHeight);
    const top = band.getBoundingClientRect().top;
    for (const el of hero.querySelectorAll(".hero-say > :not(.acts), .hero-say .acts > *")) {
      const b = el.getBoundingClientRect();
      const free = Math.max(12, top - b.bottom - 16);
      for (let i = Math.max(0, Math.floor((b.left - box.left - 16) / CELL)); i < Math.min(cols, (b.right - box.left + 24) / CELL); i++) cap[i] = Math.min(cap[i], free);
    }
    drawStick();
    placeNames();
  };

  /** One more row on top of the waterfall. */
  const pour = () => {
    const g = water.getContext("2d")!;
    const value = new Float32Array(cols).map(() => 0.05 + 0.19 * Math.random() ** 2);
    row++;
    for (const s of all) {
      const half = Math.max(1.5, (s.width * thin) / 2);
      for (let i = -Math.ceil(half); i <= Math.ceil(half); i++) {
        const c = s.col + i;
        if (c >= 0 && c < cols) value[c] = Math.max(value[c], Math.min(1, LOOKS[s.look](i / half, row, s.i) * s.level));
      }
    }
    for (let i = 0; i < cols; i++) {
      const k = 3 * Math.round(value[i] * 255);
      line.data.set([ramp[k], ramp[k + 1], ramp[k + 2], 255], 4 * i);
      level[i] = Math.max(level[i] * 0.93, value[i]);
    }
    g.drawImage(water, 0, 0, cols, rows - 1, 0, 1, cols, rows - 1);
    g.putImageData(line, 0, 0);
  };

  const drawPeaks = () => {
    const g = peaks.getContext("2d")!;
    const height = peaks.clientHeight;
    g.clearRect(0, 0, width, height);
    for (let i = 0; i < cols; i++) {
      const lit = level[i] > 0.24 ? colour[i] : null;
      floor[i] += (Math.random() - floor[i]) * 0.2;
      const h = lit ? cap[i] * level[i] * 0.97 : 5 + floor[i] * unit * 0.9;
      g.fillStyle = lit ?? quiet;
      g.fillRect(i * CELL, height - h, CELL - (lit ? 0 : 1), h);
    }
  };

  // ---------- the needle ----------

  let x = 0;
  let goal = 0;
  /** The name it stands at, since when and for how long. */
  let stop = -1;
  let since = 0;
  let hold = 0;
  let pointer: number | null = null;
  let heard: Flag | null = null;
  let ears = 0;

  const aim = (now: number) => {
    if (pointer !== null) goal = pointer;
    else if (flags.length && now - since > hold) {
      since = now;
      stop++;
      if (stop < flags.length) {
        goal = flags[stop].x;
        hold = stop === flags.length - 1 ? 3200 : 1050;
      } else {
        stop = -1;
        goal = 0;
        hold = 900;
        for (const f of flags) f.el.classList.remove("on", "now");
      }
    }
  };

  const show = () => {
    for (const n of needles) n.style.transform = `translateX(${x.toFixed(1)}px)`;
    needles[0].style.height = `${cap[Math.min(cols - 1, Math.max(0, Math.floor(x / CELL)))]}px`;
    needle.classList.toggle("flip", x > width - 150);
    let near: Flag | null = null;
    for (const f of flags) if (Math.abs(f.x - x) < 14 && (!near || Math.abs(f.x - x) < Math.abs(near.x - x))) near = f;
    readout.textContent = mhzText(near ? near.s.mhz : LO * (HI / LO) ** Math.min(1, Math.max(0, x / width)));
    if (near !== heard) {
      heard?.el.classList.remove("now");
      heard = near;
      if (near) {
        near.el.classList.add("on", "now");
        hero.classList.add("hears");
        clearTimeout(ears);
        ears = window.setTimeout(() => hero.classList.remove("hears"), 420);
      }
    }
    // the eyes go where the needle is
    const away = (x - nose) / Math.max(nose, width - nose);
    hero.style.setProperty("--eye-x", (Math.sign(away) * Math.min(1, Math.abs(away) * 2.2) * 2.3).toFixed(2));
    hero.style.setProperty("--eye-y", (1.5 - Math.abs(away) * 0.9).toFixed(2));
  };

  // ---------- time ----------

  /** The whole picture at once: without motion, and where the browser holds animations back (a tab in the background). */
  const settle = () => {
    for (let i = 0; i < rows; i++) pour();
    drawPeaks();
    x = goal = flags[Math.floor(flags.length / 3)]?.x ?? 0;
    for (const f of flags) f.el.classList.add("on");
    show();
  };

  let raf = 0;
  let last = 0;
  let poured = 0;
  const frame = (now: number) => {
    const dt = Math.min(60, now - last);
    last = now;
    aim(now);
    x += (goal - x) * (1 - Math.exp(-dt / (pointer === null ? 130 : 60)));
    // the first screenful pours in faster
    const filling = row < rows;
    if (now - poured > (filling ? 9 : 31)) {
      poured = now;
      pour();
      if (filling) pour();
      drawPeaks();
    }
    show();
    raf = requestAnimationFrame(frame);
  };
  const run = (on: boolean) => {
    cancelAnimationFrame(raf);
    raf = on && !still && width ? requestAnimationFrame(frame) : 0;
  };

  const done = new AbortController();
  const { signal } = done;
  hero.addEventListener("pointermove", (e) => (pointer = e.clientX - hero.getBoundingClientRect().left), { signal });
  const leave = () => {
    pointer = null;
    since = performance.now();
    hold = 1200;
    const next = flags.findIndex((f) => f.x > x + 1);
    stop = (next < 0 ? flags.length : next) - 1;
  };
  hero.addEventListener("pointerleave", leave, { signal });
  hero.addEventListener("pointercancel", leave, { signal });

  let seen = true;
  const eye = new IntersectionObserver(([e]) => run((seen = e.isIntersecting)));
  const resized = new ResizeObserver(() => {
    if (hero.clientWidth === width && Math.ceil(fall.clientHeight / CELL) === rows) return;
    heard = null;
    stop = -1;
    hold = 0;
    measure();
    if (still || document.hidden) settle();
  });
  let late = 0;
  const start = () => {
    if (signal.aborted) return;
    measure();
    hero.classList.add("live");
    resized.observe(hero);
    eye.observe(hero);
    if (still) return settle();
    if (full) {
      for (let i = 0; i < rows; i++) pour();
      drawPeaks();
    }
    run(seen);
    late = window.setTimeout(() => row || settle(), 900);
  };
  // the widths of the names depend on the font, but the page doesn't wait for it long
  const font = '700 19px "Radio Canada Variable"';
  if (full && document.fonts.check(font)) start();
  else void Promise.race([document.fonts.load(font), new Promise((r) => setTimeout(r, 1500))]).then(start, start);

  return () => {
    done.abort();
    eye.disconnect();
    resized.disconnect();
    cancelAnimationFrame(raf);
    clearTimeout(late);
    clearTimeout(ears);
    names.textContent = "";
  };
}
