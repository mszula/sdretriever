// Time signals, on the radio screen: what the clocks of the stations on long waves say, and WWV's on short waves, ticking
// while they are heard.
import { formatFreq } from "../bands.ts";
import { num, tr } from "../i18n.ts";
import type { TimecodeReading } from "../radio/protocol.ts";
import { store, useStore } from "../store.ts";
import { stationClock, stationCountry, stationKey, WWV_HZ, type TimecodeHeard } from "../timecode.ts";
import { Channels, Rows, Tool, type Row } from "./parts.tsx";
import { Part } from "./ui.tsx";

/** After this long without a reading it is worth saying what long waves need, seconds. */
const LONG_S = 150;

const place = (s: Pick<TimecodeReading, "id" | "hz">) => [stationCountry(s.id), s.hz < 1e6 ? `${num(s.hz / 1e3, s.hz % 1e3 ? 1 : 0)} kHz` : formatFreq(s.hz)];

const about = (s: TimecodeHeard) =>
  [
    ...place(s),
    s.summer !== null && (s.summer ? tr("summer time") : tr("winter time")),
    // the USA has several time zones: its station gives none of them
    s.id.startsWith("WWV") && tr("clock in UTC"),
    s.change && tr("clocks change soon"),
    s.leap && tr("leap second soon"),
  ].filter(Boolean).join(", ");

export function TimecodeSection() {
  const snap = useStore();
  const s = snap.timecode;
  const heard = store.inventory.visit?.timecode ?? [];
  // most radios don't receive that low: nothing to offer then
  const long = !!s || store.canDo("timecode", store.timecodeHz);
  const short = WWV_HZ.filter((hz) => store.canListen(hz));
  if (!long && !heard.length && !short.length) return null;
  const clock = snap.listening?.clock;
  const live = new Map(s?.summary.stations.map((x) => [stationKey(x), x]));
  const rows: (Row & { hz: number })[] = heard.map((h) => {
    const now = live.get(stationKey(h));
    if (clock && stationKey(clock) === stationKey(h)) {
      return { hz: h.hz, key: stationKey(h), kind: "carrier", ink: "radio", now: true, name: h.id, sub: about(clock), side: stationClock(clock, (Date.now() - clock.last) / 1000) };
    }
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
      {long && <Tool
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
      />}
      {short.length > 0 && (
        <Channels
          text={tr("WWV and WWVH in the USA say the time on short waves. While you listen to them, their clock is read.")}
          channels={short.map((hz) => ({ hz, mode: "am", name: formatFreq(hz) }))}
        />
      )}
      {rows.length > 0 && <Rows items={rows} />}
    </Part>
  );
}
