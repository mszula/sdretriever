// Teletext of the programme being watched: a page over the picture, where a click on a page's number or on a coloured word
// of the last row goes there, and the field with the number.
import { useEffect, useRef, useState } from "react";
import { tr } from "../i18n.ts";
import { COLS, drawPage, has, leads, neighbour, ROWS, textOf, type TeletextPage } from "../teletext.ts";
import { Button, Field, IconButton } from "./ui.tsx";

/** By number, those that have come while the programme was watched. */
export type TeletextPages = ReadonlyMap<number, TeletextPage>;
/** The page open, and whether it shows what it hides (the answers of a quiz). */
export type TeletextOpen = { number: number; reveal: boolean };

type Props = { pages: TeletextPages; open: TeletextOpen; onOpen: (o: TeletextOpen) => void };

export function TeletextScreen({ pages, open, onOpen }: Props) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [dark, setDark] = useState(false);
  const page = pages.get(open.number);
  const flashes = !!page && has.flash(page);
  useEffect(() => {
    const canvas = ref.current;
    if (!canvas) return;
    const o = new ResizeObserver(() => setSize({ width: Math.round(canvas.clientWidth * devicePixelRatio), height: Math.round(canvas.clientHeight * devicePixelRatio) }));
    o.observe(canvas);
    return () => o.disconnect();
  }, []);
  useEffect(() => {
    if (!flashes || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const t = setInterval(() => setDark((d) => !d), 500);
    return () => {
      clearInterval(t);
      setDark(false);
    };
  }, [flashes]);
  useEffect(() => {
    const canvas = ref.current;
    const g = canvas?.getContext("2d");
    if (!canvas || !g) return;
    [canvas.width, canvas.height] = [size.width, size.height];
    if (page) drawPage(g, page, { ...size, reveal: open.reveal, dark });
  }, [page, size, open.reveal, dark]);
  const pct = (n: number, of: number) => `${(100 * n) / of}%`;
  return (
    <div className="ttx">
      <div className="ttx-page">
        <canvas ref={ref} aria-hidden="true" />
        {page ? (
          <>
            <pre className="sr">{Array.from({ length: ROWS }, (_, r) => textOf(page, r).trimEnd()).join("\n")}</pre>
            {leads(page, (n) => pages.has(n)).map((l) => (
              <button
                key={`${l.row}-${l.col}`}
                type="button"
                aria-label={tr("Page {n}", { n: l.page })}
                style={{ left: pct(l.col, COLS), top: pct(l.row, ROWS), width: pct(l.width, COLS), height: pct(1, ROWS) }}
                onClick={() => onOpen({ number: l.page, reveal: false })}
              />
            ))}
          </>
        ) : (
          <p className="tv-note">{tr("Waiting for page {n}…", { n: open.number })}</p>
        )}
      </div>
    </div>
  );
}

export function TeletextKeys({ pages, open, onOpen }: Props) {
  // what is typed so far: three digits go to the page
  const [typed, setTyped] = useState<string | null>(null);
  const page = pages.get(open.number);
  const go = (number: number) => {
    setTyped(null);
    onOpen({ number, reveal: false });
  };
  const type = (v: string) => {
    if (!/^([1-8]\d{0,2})?$/.test(v)) return;
    if (v.length === 3) go(Number(v));
    else setTyped(v);
  };
  const step = (n: 1 | -1) => go(neighbour(pages.keys(), open.number, n));
  return (
    <div className="ttx-keys">
      <IconButton icon="left" label={tr("Previous page")} onClick={() => step(-1)} />
      <Field
        label={tr("Page number")}
        hideLabel
        width={72}
        inputMode="numeric"
        autoComplete="off"
        value={typed ?? open.number}
        onChange={(e) => type(e.target.value)}
        onFocus={(e) => e.target.select()}
        onBlur={() => setTyped(null)}
        onKeyDown={(e) => {
          const n = e.key === "ArrowUp" ? 1 : e.key === "ArrowDown" ? -1 : 0;
          if (!n) return;
          e.preventDefault();
          // these keys change the channel elsewhere
          e.stopPropagation();
          step(n);
        }}
      />
      <IconButton icon="right" label={tr("Next page")} onClick={() => step(1)} />
      {page && has.concealed(page) && (
        <Button aria-pressed={open.reveal} onClick={() => onOpen({ ...open, reveal: !open.reveal })}>
          {tr("Reveal")}
        </Button>
      )}
    </div>
  );
}
