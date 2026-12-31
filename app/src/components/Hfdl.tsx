// HFDL: aircraft over oceans and poles on short waves. The monitor on the aviation screen with a map of where they
// are, and what was heard in the visit, also from the captures of recognition.
import { planeName, type HfdlHeard, type HfdlPlane } from "../hfdl.ts";
import { clock, num, tr, trn } from "../i18n.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { Messages } from "./Acars.tsx";
import type { Point } from "./map.ts";
import { Reads, Rows, Tool } from "./parts.tsx";
import { PlaneMap } from "./PlaneMap.tsx";
import { JobKey, Part, Why } from "./ui.tsx";

/** After this long without a word it is worth saying what short waves need, seconds. */
const LONG_S = 150;

function Planes({ heard, home, max }: { heard: HfdlHeard; home: Point | null; max: number }) {
  const station = (id: number) => heard.stations.find((s) => s.id === id)?.name ?? `#${id}`;
  const where = (a: HfdlPlane) => {
    if (!home || a.lat === null || a.lon === null) return null;
    const o = offset(home, { lat: a.lat, lon: a.lon });
    return tr("{distance} {direction}", { distance: formatDistance(o.m), direction: compass(o.deg) });
  };
  return (
    <Rows
      items={heard.aircraft.slice(0, max).map((a) => ({
        key: `${a.icao}|${a.reg}|${a.flight}`,
        kind: "vdl2",
        ink: "air",
        name: planeName(a),
        sub: [a.flight && a.reg, where(a), tr("talks to {station}", { station: station(a.station) })].filter(Boolean).join(", "),
        side: clock(a.last),
      }))}
    />
  );
}

/** The ground stations and the frequencies they were heard on. */
function Stations({ heard }: { heard: HfdlHeard }) {
  const list = heard.stations.map((s) => [s.name ?? `#${s.id}`, s.channels.length && `(${s.channels.map((c) => num(c / 1e3, 0)).join(", ")} kHz)`].filter(Boolean).join(" "));
  return <p className="t-small muted">{tr("Ground stations: {names}.", { names: list.join(", ") })}</p>;
}

export function HfdlSection() {
  const snap = useStore();
  const s = snap.hfdl;
  const heard = store.inventory.visit?.hfdl;
  const home = listenerAt(snap);
  const placed = heard?.aircraft.flatMap((a) => (a.lat !== null && a.lon !== null ? [{ name: planeName(a), lat: a.lat, lon: a.lon, there: a.there! }] : [])) ?? [];
  const planes = trn(heard?.aircraft.length ?? 0, "{n} aircraft", "{n} aircraft");
  const stations = trn(heard?.stations.length ?? 0, "{n} ground station", "{n} ground stations");
  let text: string;
  if (s) {
    text = tr("Listening around {freq}: {aircraft}, {ground}.", { freq: `${num(s.freqHz / 1e6, 1)} MHz`, aircraft: planes, ground: stations });
    if (!heard && s.before + s.seconds > LONG_S) text += " " + tr("Short waves need a long wire or a loop for an antenna.");
  } else if (heard) {
    text = tr("Last heard {aircraft} and {messages}.", { aircraft: planes, messages: stations });
  } else {
    text = tr("Where aircraft over oceans are and what they send to airlines, on short waves. Range is thousands of kilometres.");
  }
  return (
    <Part title={tr("Aircraft over oceans (HFDL)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor HFDL")}
        end={tr("End monitoring")}
        blocked={store.whyNot("hfdl", store.hfdlHz)}
        onStart={() => store.listenHfdl()}
        onEnd={() => store.endHfdl()}
      />
      {placed.length > 0 && <PlaneMap planes={placed} home={home} />}
      {heard && <Planes heard={heard} home={home} max={20} />}
      {heard && <Stations heard={heard} />}
      {heard && <Messages heard={heard} max={12} />}
    </Part>
  );
}

/** On the card of an HFDL channel: who was heard. */
export function HfdlBlock() {
  const snap = useStore();
  const heard = store.inventory.visit?.hfdl;
  const why = snap.hfdl ? null : store.whyNot("hfdl", store.hfdlHz);
  return (
    <Reads title={tr("Aircraft over oceans (HFDL)")}>
      {heard && <Planes heard={heard} home={listenerAt(snap)} max={8} />}
      {heard && <Stations heard={heard} />}
      <Why reason={why}>
        <JobKey running={!!snap.hfdl} start={tr("Monitor HFDL")} end={tr("End monitoring")} disabled={!!why} onStart={() => store.listenHfdl()} onEnd={() => store.endHfdl()} />
      </Why>
    </Reads>
  );
}
