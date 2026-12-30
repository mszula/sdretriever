// Weather charts on the Radio comms screen: the one coming in, line by line, and those received before.
import { ago, clock, tr, trn } from "../i18n.ts";
import { pictureKey } from "../pictures.ts";
import { store, useStore } from "../store.ts";
import { Tool } from "./parts.tsx";
import { Canvas, Gallery, khz, Picture } from "./HeardPictures.tsx";
import { Part } from "./ui.tsx";

/** After this long without a chart it is worth saying what short waves need, seconds. */
const LONG_S = 600;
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
  const label = (p: { hz: number }) => tr("Weather chart on {freq}", { freq: khz(p.hz) });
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
        <Picture key={pictureKey(c.about)} label={label(c.about)} foot={`${khz(c.about.hz)} · ${c.open ? tr("coming in now") : clock(c.about.at)}`}>
          <Canvas image={c.image} />
        </Picture>
      ))}
      <Gallery saved={saved} label={label} part={tr("part of a chart")} file="chart" earlier={(n) => trn(n, "{n} earlier chart", "{n} earlier charts")} />
    </Part>
  );
}
