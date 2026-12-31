// Pages of teletext as the radio's worker reads them (dsp/src/teletext.rs): what is on them, where they lead, and how they
// are drawn. The page keeps those of the programme being watched for as long as it is watched.

export const COLS = 40;
export const ROWS = 25;
const CELLS = COLS * ROWS;

/** `sub`: which of the pages that take turns under the number. `at`: the programme's time it is for, ms, or NaN.
 *  `boxed`: made to go over the picture, as subtitles are. `links`: the pages of the red, green, yellow and cyan words of
 *  the last row, 0 for none, one more, and the index. `cells`: a word for each character, see `cell` in the crate. */
export type TeletextPage = { number: number; sub: number; at: number; boxed: boolean; links: number[]; cells: Uint32Array };

const CHAR = 0x1fffff;
const FLASH = 1 << 27;
const CONCEALED = 1 << 28;
const CLEAR = 1 << 29;
const TALL = 1 << 30;
const WIDE = 1 << 31;
const MOSAIC = 0xe000;
const fg = (c: number) => (c >>> 21) & 7;
const bg = (c: number) => (c >>> 24) & 7;
const isMosaic = (c: number) => (c & CHAR) >>> 7 === MOSAIC >>> 7;

/** What the worker sent: `meta` ten numbers a page. */
export function pagesOf(cells: Uint32Array, meta: Float64Array): TeletextPage[] {
  return Array.from({ length: Math.floor(meta.length / 10) }, (_, i) => {
    const [number, sub, at, boxed, ...links] = meta.subarray(10 * i, 10 * i + 10);
    return { number, sub, at: at / 1000, boxed: boxed === 1, links, cells: cells.slice(CELLS * i, CELLS * (i + 1)) };
  });
}

/** What a row or a part of it says, mosaics left out. */
export function textOf(p: TeletextPage, row: number, from = 0, to = COLS): string {
  return Array.from(p.cells.subarray(row * COLS + from, row * COLS + to), (c) => (isMosaic(c) || c & CONCEALED ? " " : String.fromCodePoint(c & CHAR))).join("");
}

export const has = {
  flash: (p: TeletextPage) => p.cells.some((c) => (c & FLASH) !== 0),
  concealed: (p: TeletextPage) => p.cells.some((c) => (c & CONCEALED) !== 0 && (c & CHAR) !== 0x20),
};

/** Red, green, yellow, cyan: the colours of the last row's words, in the order of the page's links. */
const LINKS = [1, 2, 3, 6];

/** The places of a page that lead to another one: the coloured words of its last row, and the numbers of pages that have
 *  come. */
export function leads(p: TeletextPage, known: (number: number) => boolean): { page: number; row: number; col: number; width: number }[] {
  const out = [];
  for (let row = 1; row < ROWS; row++) {
    for (const m of textOf(p, row).matchAll(/(?<![\d.,:/])[1-8]\d\d(?![\d:%/]|[.,]\d)/g)) {
      const page = Number(m[0]);
      if (page !== p.number && known(page)) out.push({ page, row, col: m.index, width: 3 });
    }
  }
  const last = ROWS - 1;
  LINKS.forEach((colour, i) => {
    const page = p.links[i];
    if (!page) return;
    const cols = Array.from({ length: COLS }, (_, c) => c).filter((c) => fg(p.cells[last * COLS + c]) === colour && textOf(p, last, c, c + 1) !== " ");
    if (cols.length) out.push({ page, row: last, col: cols[0], width: cols[cols.length - 1] + 1 - cols[0] });
  });
  return out;
}

/** The next page before (-1) or after (1) `number` that has come; `number` itself when there is no other. */
export function neighbour(known: Iterable<number>, number: number, step: 1 | -1): number {
  const all = [...known].sort((a, b) => a - b);
  const next = step > 0 ? all.find((n) => n > number) : all.findLast((n) => n < number);
  return next ?? (step > 0 ? all[0] : all[all.length - 1]) ?? number;
}

const COLOURS = ["#000", "#f00", "#0f0", "#ff0", "#00f", "#f0f", "#0ff", "#fff"];
const FONT = 'ui-monospace, "SF Mono", Menlo, Consolas, "Liberation Mono", monospace';

/** Draws a page into a rectangle. `over`: over the picture, which shows wherever the page has nothing; `reveal`: with the
 *  answers it hides; `dark`: now that its flashing text is off. */
export function drawPage(
  g: CanvasRenderingContext2D,
  p: TeletextPage,
  { x: x0 = 0, y: y0 = 0, width, height, over = false, reveal = false, dark = false }: { x?: number; y?: number; width: number; height: number; over?: boolean; reveal?: boolean; dark?: boolean },
) {
  const [w, h] = [width / COLS, height / ROWS];
  // whole pixels, or the ground would show between the cells
  const [left, top] = [(c: number) => Math.round(x0 + c * w), (r: number) => Math.round(y0 + r * h)];
  const each = (f: (c: number, col: number, row: number) => void) => p.cells.forEach((c, i) => f(c, i % COLS, Math.floor(i / COLS)));
  each((c, col, row) => {
    if (over && c & CLEAR) return;
    g.fillStyle = COLOURS[bg(c)];
    g.fillRect(left(col), top(row), left(col + 1) - left(col), top(row + 1) - top(row));
  });
  g.textAlign = "center";
  g.textBaseline = "alphabetic";
  g.font = `${h * 0.94}px ${FONT}`;
  const across = Math.min(1.5, w / g.measureText("M").width);
  each((c, col, row) => {
    const char = c & CHAR;
    if (char === 0x20 || (over && c & CLEAR) || (c & CONCEALED && !reveal) || (c & FLASH && dark)) return;
    g.fillStyle = COLOURS[fg(c)];
    const [cw, ch] = [c & WIDE ? 2 : 1, c & TALL ? 2 : 1];
    if (isMosaic(c)) return mosaic(g, char, left(col), top(row), left(col + cw), top(row + ch));
    g.save();
    g.translate(x0 + (col + cw / 2) * w, y0 + (row + 0.78 * ch) * h);
    g.scale(across * cw, ch);
    g.fillText(String.fromCodePoint(char), 0, 0);
    g.restore();
  });
}

/** Two by three blocks, the lowest bit's first. */
function mosaic(g: CanvasRenderingContext2D, char: number, x1: number, y1: number, x2: number, y2: number) {
  const gap = char & 0x40 ? Math.max(1, Math.round((x2 - x1) / 8)) : 0;
  const x = [x1, Math.round((x1 + x2) / 2), x2];
  const y = [0, 1, 2, 3].map((r) => Math.round(y1 + ((y2 - y1) * r) / 3));
  for (let i = 0; i < 6; i++) {
    if (!((char >> i) & 1)) continue;
    const [c, r] = [i & 1, i >> 1];
    g.fillRect(x[c] + gap, y[r] + gap, x[c + 1] - x[c] - gap, y[r + 1] - y[r] - gap);
  }
}
