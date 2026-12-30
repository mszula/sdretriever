// Weather charts on the Radio comms screen: the one coming in, line by line, and those received before.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { pictureKey, rgbaOf, type HeardPicture } from "../pictures.ts";
import type { FaxImage } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { Tool } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

/** After this long without a chart it is worth saying what short waves need, seconds. */
const LONG_S = 600;
/** As many are shown at once, the rest on request. */
const LISTED = 6;

const khz = (hz: number) => `${num(hz / 1e3, hz % 1e3 ? 1 : 0)} kHz`;

function Canvas({ image }: { image: FaxImage }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = canvas.current;
    if (!c) return;
    c.width = image.width;
    c.height = image.height;
    c.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(rgbaOf(image).rgba), image.width, image.height), 0, 0);
  }, [image]);
  return <canvas ref={canvas} />;
}

/** A click shows it as big as it came. */
function Chart({ about, children, foot }: { about: Pick<HeardPicture, "hz" | "whole">; children: ReactNode; foot: ReactNode }) {
  const [full, setFull] = useState(false);
  return (
    <figure className="chart">
      <button type="button" aria-expanded={full} aria-label={tr("Weather chart on {freq}", { freq: khz(about.hz) })} onClick={() => setFull(!full)}>
        {children}
      </button>
      <figcaption className="t-small muted">
        {khz(about.hz)} · {foot}
      </figcaption>
    </figure>
  );
}

const Saved = ({ p }: { p: HeardPicture }) => (
  <Chart
    about={p}
    foot={
      <>
        {clock(p.at)}
        {!p.whole && `, ${tr("part of a chart")}`} ·{" "}
        <a href={p.image} download={`chart-${p.hz / 1e3}kHz-${new Date(p.at).toISOString().slice(0, 16).replace(":", "")}.webp`}>
          {tr("Save picture")}
        </a>
      </>
    }
  >
    <img src={p.image} alt="" width={p.width} height={p.height} loading="lazy" />
  </Chart>
);

export function FaxSection() {
  const { fax: s } = useStore();
  const { coming, saved } = store.charts();
  // many radios begin above these waves: nothing to offer then
  if (!s && !saved.length && !store.canDo("fax", store.faxHz)) return null;
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (s) {
    const on = s.summary.on_air.map(khz);
    text = on.length ? tr("On the air now: {freq}.", { freq: on.join(", ") }) : tr("Listening around {freq}.", { freq: khz(s.freqHz) });
    if (!coming.length && !saved.length && s.before + s.seconds > LONG_S) text += " " + tr("Short waves need a long wire or a loop for an antenna.");
  } else if (saved.length) text = trn(saved.length, "{n} chart, received {ago}.", "{n} charts, the last one received {ago}.", { ago: ago(saved[0].last) });
  else text = tr("Weather charts that coast stations send to ships on short waves, line by line.");
  const more = saved.slice(LISTED);
  return (
    <Part title={tr("Weather charts (radiofax)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Receive charts")}
        end={tr("End monitoring")}
        blocked={store.whyNot("fax", store.faxHz)}
        onStart={() => store.listenFax()}
        onEnd={() => store.endFax()}
      />
      {coming.map((c) => (
        <Chart key={pictureKey(c.about)} about={c.about} foot={c.open ? tr("coming in now") : clock(c.about.at)}>
          <Canvas image={c.image} />
        </Chart>
      ))}
      {saved.length > 0 && <div className="charts">{saved.slice(0, LISTED).map((p) => <Saved key={pictureKey(p)} p={p} />)}</div>}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} earlier chart", "{n} earlier charts")}>
          <div className="charts">{more.map((p) => <Saved key={pictureKey(p)} p={p} />)}</div>
        </More>
      )}
    </Part>
  );
}
