// Meteors on the Aviation screen, counted by the echoes of a radar beyond the horizon.
import { useEffect, useRef } from "react";

import { formatFreq } from "../bands.ts";
import { heat } from "../heat.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { region } from "../region.ts";
import { store, useStore } from "../store.ts";
import { useTheme } from "../theme.ts";
import { echoesIn, hoursShown, LONG_S, rateOf, TRAILS_COLUMNS, TRAILS_ROWS, type Echo, type EchoHour } from "../trails.ts";
import { HourBars } from "./Hours.tsx";
import { Rows, Tool } from "./parts.tsx";
import { More, Part } from "./ui.tsx";

const LISTED = 8;
/** The strip's steps of a quarter of a decibel that its colours span. */
const [QUIET, LOUD] = [24, 130];

/** The last minute around the radar's frequency, now on the right. An echo is a dot or a streak in the middle. */
function Strip({ strip }: { strip: Uint8Array }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const theme = useTheme();
  useEffect(() => {
    const el = canvas.current;
    if (!el) return;
    const lut = heat(el);
    const ctx = el.getContext("2d")!;
    const img = ctx.createImageData(TRAILS_COLUMNS, TRAILS_ROWS);
    const first = TRAILS_COLUMNS - strip.length / TRAILS_ROWS;
    for (let x = 0; x < TRAILS_COLUMNS; x++) {
      for (let y = 0; y < TRAILS_ROWS; y++) {
        const v = x < first ? 0 : strip[(x - first) * TRAILS_ROWS + TRAILS_ROWS - 1 - y];
        const t = Math.max(0, Math.min(255, Math.round(((v - QUIET) / (LOUD - QUIET)) * 255)));
        img.data.set([lut[t * 3], lut[t * 3 + 1], lut[t * 3 + 2], 255], (y * TRAILS_COLUMNS + x) * 4);
      }
    }
    ctx.putImageData(img, 0, 0);
  }, [strip, theme]);
  return (
    <div>
      <div className="plate">
        <canvas ref={canvas} className="waterfall" width={TRAILS_COLUMNS} height={TRAILS_ROWS} style={{ height: TRAILS_ROWS }} role="img" aria-label={tr("The last minute, an echo is a bright streak")} />
      </div>
      <div className="plate-axis t-print">
        <span>{tr("a minute ago")}</span>
        <span>{tr("now")}</span>
      </div>
    </div>
  );
}

function hourText(h: EchoHour): string {
  const n = Math.round(rateOf(h)!);
  return [trn(n, "{n} an hour", "{n} an hour"), h.long > 0 && trn(h.long, "{n} longer than a second", "{n} longer than a second")].filter(Boolean).join(", ");
}

const echoRow = (e: Echo) => ({ key: String(e.at), name: clock(e.at, true), sub: tr("lasted {s} s", { s: num(e.for_s, e.for_s < LONG_S ? 2 : 1) }), db: Math.round(e.db) });

export function MeteorsSection() {
  const snap = useStore();
  const s = snap.trails;
  const heard = store.meteorsHeard();
  const to = region().echoes ?? (heard && { hz: heard.hz, from: "" });
  if (!to) return null;
  const n = echoesIn(heard);
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (n && heard!.latest.length) text = trn(n, "{n} echo of a meteor, the last one {ago}.", "{n} echoes of meteors, the last one {ago}.", { ago: ago(heard!.latest[0].at) });
  else if (s) text = tr("Nothing yet. Most meteors come before dawn.");
  else text = tr("A meteor's trail reflects the radar {name} on {freq} for a moment. It works up to 2000 km from France, best with an antenna outdoors.", { name: to.from, freq: formatFreq(to.hz) });
  return (
    <Part title={tr("Meteors")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Count meteors")}
        end={tr("Stop counting")}
        blocked={store.whyNot("trails", to.hz)}
        onStart={() => store.countMeteors()}
        onEnd={() => store.endTrails()}
      />
      {s?.live && <Strip strip={s.strip} />}
      {heard && (
        <div data-fam="air">
          <HourBars label={tr("Echoes hour by hour")} bars={hoursShown(heard).map(({ at, hour }) => ({ at, value: hour ? rateOf(hour) : null, text: hour ? hourText(hour) : "" }))} />
        </div>
      )}
      {heard && heard.latest.length > 0 && <Rows items={heard.latest.slice(0, LISTED).map(echoRow)} />}
      {heard && heard.latest.length > LISTED && (
        <More title={tr("Earlier echoes")}>
          <Rows items={heard.latest.slice(LISTED).map(echoRow)} />
        </More>
      )}
    </Part>
  );
}
