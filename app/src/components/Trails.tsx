// Meteors on the Aviation screen, counted by the echoes of a radar beyond the horizon.
import { useEffect, useRef, useState } from "react";

import { formatFreq } from "../bands.ts";
import { heat } from "../heat.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { region } from "../region.ts";
import { store, useStore } from "../store.ts";
import { useTheme } from "../theme.ts";
import { echoesIn, hoursShown, LONG_S, rateOf, TRAILS_COLUMNS, TRAILS_ROWS, type Echo, type EchoHour, type TrailsHeard } from "../trails.ts";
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

function perHour(h: EchoHour): string {
  const n = Math.round(rateOf(h)!);
  return trn(n, "{n} an hour", "{n} an hour");
}

function hourText(h: EchoHour): string {
  const span = `${clock(h.at)}–${clock(h.at + 3_600_000)}`;
  return [`${span}: ${perHour(h)}`, h.long > 0 && trn(h.long, "{n} longer than a second", "{n} longer than a second")].filter(Boolean).join(", ");
}

/** Echoes an hour, hour by hour. The line under it is about the bar pointed at, or the highest. */
function Hours({ heard }: { heard: TrailsHeard }) {
  const [at, setAt] = useState<number | null>(null);
  const hours = hoursShown(heard);
  if (!hours.length) return null;
  const known = hours.flatMap((h) => h.hour ?? []);
  const most = known.reduce((a, b) => (rateOf(b)! > rateOf(a)! ? b : a));
  const top = Math.max(1, rateOf(most)!);
  const about = known.find((h) => h.at === at) ?? most;
  const step = hours.length > 12 ? 6 : hours.length > 6 ? 3 : 1;
  return (
    <div className="hours-chart" data-fam="air">
      <ol className="hours" aria-label={tr("Echoes hour by hour")} onPointerLeave={() => setAt(null)}>
        {hours.map(({ at: t, hour }) => (
          <li key={t} data-on={about.at === t || undefined} aria-label={hour ? hourText(hour) : `${clock(t)}: ${tr("not listening")}`} onPointerEnter={() => setAt(t)}>
            {hour && <i style={{ height: `${(100 * rateOf(hour)!) / top}%` }} />}
            {new Date(t).getHours() % step === 0 && <small aria-hidden>{clock(t)}</small>}
          </li>
        ))}
      </ol>
      <p className="t-small muted">{hourText(about)}</p>
    </div>
  );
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
      {heard && <Hours heard={heard} />}
      {heard && heard.latest.length > 0 && <Rows items={heard.latest.slice(0, LISTED).map(echoRow)} />}
      {heard && heard.latest.length > LISTED && (
        <More title={tr("Earlier echoes")}>
          <Rows items={heard.latest.slice(LISTED).map(echoRow)} />
        </More>
      )}
    </Part>
  );
}
