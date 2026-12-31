// Subtitles over the picture of the programme being watched: which of those it carries are shown, and each at its time by
// the clock that picture and sound share. They come as pictures (dsp/src/dvb_subtitles.rs) or as a page of teletext, which
// the captions of ATSC are turned into too (dsp/src/captions.rs).
import type { TvCuesChunk } from "./store.ts";
import type { TvText } from "./radio/protocol.ts";
import { drawPage, type TeletextPage } from "./teletext.ts";
import type { TvClock } from "./tv-video.ts";

/** Which of the programme's texts are the subtitles to show: in the reader's language before others, without the notes for
 *  the deaf before those with them, and as pictures before teletext, which is coarser. Null when it has none. */
export function pickSubtitles(texts: TvText[], languages: readonly string[]): number | null {
  const wanted = languages.map(language);
  const rank = (t: TvText) => {
    const at = wanted.indexOf(language(t.language));
    return (at < 0 ? wanted.length : at) * 4 + (t.hearing ? 2 : 0) + (t.kind === "page" ? 1 : 0);
  };
  return texts.reduce<number | null>((best, t, i) => (t.kind === "teletext" || (best !== null && rank(texts[best]) <= rank(t)) ? best : i), null);
}

/** "pol" and "pl-PL" are the same language: programmes give the code of three letters, browsers the short one. */
function language(code: string): string {
  try {
    return Intl.getCanonicalLocales(code)[0].split("-")[0];
  } catch {
    return code;
  }
}

/** Something to put on the picture `at` its time, ms by the programme's clock, for `ms` at most; without `draw` what
 *  stands there goes. */
type Due = { at: number; ms: number; draw: ((g: CanvasRenderingContext2D, width: number, height: number) => void) | null };

/** Teletext doesn't say how long a subtitle stands. One whose end was lost on the way goes after this. */
const TELETEXT_MS = 20_000;
/** What is due later than this belongs to a stream that has started over. */
const MOST_MS = 30_000;
/** While neither picture nor sound has said what time it is, no more than so many wait. Captions that roll up change with
 *  each picture. */
const MOST = 200;

/** The subtitles that wait for their time, in its order. */
export class SubtitleQueue {
  private due: Due[] = [];
  /** When what stands on the picture goes by itself. */
  private ends = Infinity;

  /** Another one for the same time replaces the one before. */
  push(d: Due) {
    this.due = [...this.due.filter((o) => o.at !== d.at), d].sort((a, b) => a.at - b.at).slice(-MOST);
  }

  /** What to put on the picture now: null for nothing, undefined to leave it as it is. */
  next(clock: Pick<TvClock, "until">, now: number): Due["draw"] | undefined {
    const left = (d: Due) => clock.until(d.at, now);
    this.due = this.due.filter((d) => left(d) <= MOST_MS || left(d) === Infinity);
    let turn: Due | undefined;
    while (this.due.length && left(this.due[0]) <= 0) turn = this.due.shift();
    if (turn) {
      this.ends = turn.draw ? now + left(turn) + turn.ms : Infinity;
      if (now < this.ends) return turn.draw;
    }
    if (now < this.ends) return undefined;
    this.ends = Infinity;
    return null;
  }
}

/** A canvas over the picture's. */
export class Subtitles {
  private readonly queue = new SubtitleQueue();
  private readonly canvas: HTMLCanvasElement;
  private readonly picture: HTMLCanvasElement;
  private readonly clock: TvClock;
  private raf = 0;

  constructor(canvas: HTMLCanvasElement, picture: HTMLCanvasElement, clock: TvClock) {
    this.canvas = canvas;
    this.picture = picture;
    this.clock = clock;
    this.tick();
  }

  /** A page of teletext that is subtitles. */
  page(p: TeletextPage) {
    // the page stands in the middle, as large as a set draws it
    const draw: Due["draw"] = (g, w, h) => {
      const height = h * 0.92;
      const width = Math.min(w * 0.92, (height * 4) / 3);
      drawPage(g, p, { x: (w - width) / 2, y: (h - height) / 2, width, height, over: true });
    };
    this.queue.push({ at: p.at, ms: TELETEXT_MS, draw: p.boxed ? draw : null });
  }

  /** Those that came as pictures, of which `of` are shown. */
  pictures(c: TvCuesChunk, of: number) {
    let [m, o] = [0, 0];
    while (m < c.meta.length) {
      const [text, at, us, sw, sh, n] = c.meta.subarray(m, m + 6);
      m += 6;
      const areas: { x: number; y: number; image: HTMLCanvasElement }[] = [];
      for (let i = 0; i < n; i++, m += 4) {
        const [x, y, w, h] = c.meta.subarray(m, m + 4);
        const rgba = new Uint8ClampedArray(c.data, o, 4 * w * h);
        o += rgba.length;
        if (text !== of) continue;
        const image = Object.assign(document.createElement("canvas"), { width: w, height: h });
        image.getContext("2d")!.putImageData(new ImageData(rgba, w, h), 0, 0);
        areas.push({ x, y, image });
      }
      if (text !== of) continue;
      const draw: Due["draw"] = (g, width, height) => {
        g.setTransform(width / sw, 0, 0, height / sh, 0, 0);
        for (const a of areas) g.drawImage(a.image, a.x, a.y);
        g.resetTransform();
      };
      this.queue.push({ at: at / 1000, ms: us / 1000, draw: areas.length ? draw : null });
    }
  }

  close() {
    cancelAnimationFrame(this.raf);
    this.canvas.width = 0;
  }

  private tick = () => {
    this.raf = requestAnimationFrame(this.tick);
    const draw = this.queue.next(this.clock, performance.now());
    if (draw === undefined) return;
    // of the picture's shape, so that both lie the same in their frame, and fine enough for letters
    this.canvas.height = 1080;
    this.canvas.width = Math.round((1080 * this.picture.width) / this.picture.height);
    const g = this.canvas.getContext("2d");
    if (g) draw?.(g, this.canvas.width, this.canvas.height);
  };
}
