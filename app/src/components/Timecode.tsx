// The time signals of long waves, on the radio screen: what the clocks of the stations say, ticking while the monitor
// hears them.
import { num, tr } from "../i18n.ts";
import type { TimecodeReading } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { stationClock, stationCountry, stationKey, type TimecodeHeard } from "../timecode.ts";
import { Rows, Tool, type Row } from "./parts.tsx";
import { Part } from "./ui.tsx";

/** After this long without a reading it is worth saying what long waves need, seconds. */
const LONG_S = 150;

const place = (s: Pick<TimecodeReading, "id" | "hz">) => [stationCountry(s.id), `${num(s.hz / 1e3, s.hz % 1e3 ? 1 : 0)} kHz`];

const about = (s: TimecodeHeard) =>
  [
    ...place(s),
    s.summer !== null && (s.summer ? tr("summer time") : tr("winter time")),
    // the USA has several time zones: its station gives none of them
    s.id === "WWVB" && tr("clock in UTC"),
    s.change && tr("clocks change soon"),
    s.leap && tr("leap second soon"),
  ].filter(Boolean).join(", ");

export function TimecodeSection() {
  const snap = useStore();
  const s = snap.timecode;
  const heard = store.inventory.visit?.timecode ?? [];
  // most radios don't receive that low: nothing to offer then
  if (!s && !heard.length && !store.canDo("timecode", store.timecodeHz)) return null;
  const live = new Map(s?.summary.stations.map((x) => [stationKey(x), x]));
  const rows: (Row & { hz: number })[] = heard.map((h) => {
    const now = live.get(stationKey(h));
    return { hz: h.hz, key: stationKey(h), kind: "carrier", ink: "radio", now: !!now, name: h.id, sub: about(h), side: now && s ? stationClock(now, s.seconds - now.at_s) : stationClock(h) };
  });
  for (const b of s?.summary.beats ?? []) {
    if (heard.some((h) => stationKey(h) === stationKey(b))) continue;
    const sub = [...place(b), b.missed > 0 && tr("too weak to read yet")].filter(Boolean).join(", ");
    rows.push({ hz: b.hz, key: stationKey(b), kind: "carrier", ink: "radio", now: true, name: b.id, sub, side: b.marked ? tr("{n} of 60 s", { n: b.seconds.length }) : tr("waiting for a minute to begin") });
  }
  // in place from the first beat on, also once a station gives its time
  rows.sort((a, b) => a.hz - b.hz);
  const weak = s && !live.size && s.seconds > LONG_S;
  return (
    <Part title={tr("Time signals")}>
      <Tool
        text={
          s
            ? tr("Listening. Most stations spell the time over a whole minute.") + (weak ? " " + tr("Long waves need a loop or a ferrite rod for an antenna.") : "")
            : tr("The stations on long waves that set radio-controlled clocks.")
        }
        running={!!s}
        start={tr("Listen to time signals")}
        end={tr("End monitoring")}
        blocked={store.whyNot("timecode", store.timecodeHz)}
        onStart={() => store.listenTimecode()}
        onEnd={() => store.endTimecode()}
      />
      {rows.length > 0 && <Rows items={rows} />}
    </Part>
  );
}
