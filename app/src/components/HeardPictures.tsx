// Pictures that came over the air, on the Radio comms screen: one as it comes in, those received before, and radio
// amateurs' (SSTV), which come with listening.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { formatFreq } from "../bands.ts";
import { clock, num, tr, trn } from "../i18n.ts";
import { settingsFor } from "../listen.ts";
import { pictureKey, rgbaOf, SSTV_CHANNELS, type HeardPicture, type Rgba } from "../pictures.ts";
import type { FaxImage } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { Key, More, Part, Why } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 6;

export function Canvas({ image }: { image: FaxImage | Rgba }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = canvas.current;
    if (!c || !image.height) return;
    c.width = image.width;
    c.height = image.height;
    const { rgba } = "rgba" in image ? image : rgbaOf(image);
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
              {khz(p.hz)} · {[clock(p.at), p.mode, !p.whole && part].filter(Boolean).join(", ")} ·{" "}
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

export function SstvSection() {
  const { listening: l } = useStore();
  const saved = store.inventory.pictures.filter((p) => p.kind === "sstv");
  const channels = SSTV_CHANNELS.filter((c) => store.canListen(c.hz));
  if (!saved.length && !channels.length) return null;
  const blocked = channels.length ? store.whyNot("listen", channels[0].hz) : null;
  return (
    <Part title={tr("Pictures sent as sound (SSTV)")}>
      <div className="stack">
        <p>{tr("Radio amateurs send them, and now and then the space station. While you listen to one, it is drawn line by line.")}</p>
        <Why reason={blocked}>
          <div className="line">
            {channels.map((c) => {
              const on = l?.freqHz === c.hz && l.settings.mode === c.mode;
              const at = formatFreq(c.hz, 3);
              return (
                <Key
                  key={c.hz}
                  light
                  on={on}
                  icon={on ? "stop" : "play"}
                  disabled={!!blocked}
                  onClick={() => (on ? void store.endListening() : store.listen(c.hz, { ...settingsFor(c.mode), squelch: "off" }))}
                >
                  {c.space ? tr("Space station, {freq}", { freq: at }) : at}
                </Key>
              );
            })}
          </div>
        </Why>
      </div>
      <Gallery
        saved={saved}
        label={(p) => tr("Picture on {freq}", { freq: khz(p.hz) })}
        part={tr("part of a picture")}
        file="sstv"
        earlier={(n) => trn(n, "{n} earlier picture", "{n} earlier pictures")}
      />
    </Part>
  );
}
