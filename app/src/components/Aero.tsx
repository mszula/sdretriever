// Inmarsat's Classic Aero on the aviation screen: what a satellite passes on to aircraft over oceans, which ones, and
// the ground stations behind it.
import { aeroName, satelliteAt, type AeroHeard } from "../aero.ts";
import { clock, num, tr, trn } from "../i18n.ts";
import { store, useStore } from "../store.ts";
import { Messages } from "./Acars.tsx";
import { Rows, Tool } from "./parts.tsx";
import { Part } from "./ui.tsx";

/** After this long without a satellite it is worth saying what it takes, seconds. */
const LONG_S = 60;

function Planes({ heard, max }: { heard: AeroHeard; max: number }) {
  const station = (id: number) => heard.stations.find((s) => s.id === id)?.name ?? `#${id}`;
  return (
    <Rows
      items={heard.aircraft.slice(0, max).map((a) => ({
        key: a.icao,
        kind: "vdl2",
        ink: "air",
        name: aeroName(a),
        sub: [a.reg && `ICAO ${a.icao.toUpperCase()}`, tr("talks to {station}", { station: station(a.station) })].filter(Boolean).join(", "),
        side: clock(a.last),
      }))}
    />
  );
}

/** The ground stations behind the satellite and the frequencies they have there; `named`: where it is is said above. */
function Stations({ heard, named }: { heard: AeroHeard; named: boolean }) {
  const list = heard.stations.map((s) => [s.name ?? `#${s.id}`, s.channels.length && `(${s.channels.map((c) => num(c / 1e6, 3)).join(", ")} MHz)`].filter(Boolean).join(" "));
  return (
    <p className="t-small muted">
      {[!named && heard.satellite !== null && tr("Satellite at {place}.", { place: satelliteAt(heard.satellite) }), list.length > 0 && tr("Ground stations: {names}.", { names: list.join(", ") })].filter(Boolean).join(" ")}
    </p>
  );
}

export function AeroSection() {
  const { aero: s } = useStore();
  const heard = store.inventory.visit?.aero;
  // how well it comes in, for whoever is turning the antenna
  const best = Math.max(...(s?.summary.on_air.map((c) => c.db) ?? []));
  const at = s?.summary.satellite_deg ?? null;
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (s && Number.isFinite(best)) text = tr("Receiving the satellite ({ocean}), {db} dB above the noise.", { ocean: at === null ? "–" : satelliteAt(at), db: num(best, 1) });
  else if (s) {
    text = tr("Looking for a satellite.");
    if (s.totalS > LONG_S) text += " " + tr("They stand over the equator. It takes an amplified antenna for 1.5 GHz that points at one, with nothing in between.");
  } else if (heard) {
    text = tr("Last heard {aircraft} and {messages}.", {
      aircraft: trn(heard.aircraft.length, "{n} aircraft", "{n} aircraft"),
      messages: trn(heard.stations.length, "{n} ground station", "{n} ground stations"),
    });
  } else {
    text = tr("What airlines and air traffic control send to aircraft over oceans. It takes an amplified antenna for 1.5 GHz.");
  }
  return (
    <Part title={tr("Aircraft over oceans by satellite (Inmarsat Aero)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor Aero")}
        end={tr("End monitoring")}
        blocked={store.whyNot("aero", store.aeroHz)}
        onStart={() => store.listenAero()}
        onEnd={() => store.endAero()}
      />
      {heard && heard.aircraft.length > 0 && <Planes heard={heard} max={20} />}
      {heard && <Stations heard={heard} named={at !== null} />}
      {heard && <Messages heard={heard} max={12} />}
    </Part>
  );
}
