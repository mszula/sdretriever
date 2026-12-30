// Weather charts on the Radio comms screen: one as it comes in, and those received before.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { clock, num, tr } from "../i18n.ts";
import { pictureKey, rgbaOf, type HeardPicture } from "../pictures.ts";
import type { FaxImage } from "../radio/protocol.ts";
import { More } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 6;

export function Canvas({ image }: { image: FaxImage }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = canvas.current;
    if (!c || !image.height) return;
    c.width = image.width;
    c.height = image.height;
    const { rgba } = rgbaOf(image);
    c.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(rgba), image.width, image.height), 0, 0);
  }, [image]);
  return <canvas ref={canvas} />;
}

/** A click shows it as big as it came. */
export function Picture({ label, foot, children }: { label: string; foot: ReactNode; children: ReactNode }) {
  const [full, setFull] = useState(false);
  return (
    <figure className="chart">
      <button type="button" aria-expanded={full} aria-label={label} onClick={() => setFull(!full)}>
        {children}
      </button>
      <figcaption className="t-small muted">{foot}</figcaption>
    </figure>
  );
}

/** Those received before: `label` says what one is, `part` that it isn't whole, `earlier` how many more there are. */
export function Gallery({ saved, label, part, file, earlier }: {
  saved: HeardPicture[]; label: (p: HeardPicture) => string; part: string; file: string; earlier: (n: number) => string;
}) {
  const more = saved.slice(LISTED);
  const grid = (all: HeardPicture[]) => (
    <div className="charts">
      {all.map((p) => (
        <Picture
          key={pictureKey(p)}
          label={label(p)}
          foot={
            <>
              {khz(p.hz)} · {[clock(p.at), !p.whole && part].filter(Boolean).join(", ")} ·{" "}
              <a href={p.image} download={`${file}-${p.hz / 1e3}kHz-${new Date(p.at).toISOString().slice(0, 16).replace(":", "")}.webp`}>
                {tr("Save picture")}
              </a>
            </>
          }
        >
          <img src={p.image} alt="" width={p.width} height={p.height} loading="lazy" />
        </Picture>
      ))}
    </div>
  );
  return (
    <>
      {saved.length > 0 && grid(saved.slice(0, LISTED))}
      {more.length > 0 && <More title={earlier(more.length)}>{grid(more)}</More>}
    </>
  );
}

export const khz = (hz: number) => `${num(hz / 1e3, hz % 1e3 ? 1 : 0)} kHz`;
