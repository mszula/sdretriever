// Ships over AIS: the monitor on the radio comms screen, a map and a list of what was heard in the visit, also from the
// captures of recognition.
import L from "leaflet";
import { useEffect } from "react";

import { AIS_HZ, flagName, isBeacon, mmsiText, shipKind, shipMoves, shipName, shipStatus, type AisSaved } from "../ais.ts";
import { formatFreq } from "../bands.ts";
import { ago, getLang, num, tr, trn } from "../i18n.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { store, useStore } from "../store.ts";
import { arrow, escape, homeMark, named, paint, shape, useMap, type Point } from "./map.ts";
import { Reads, Tool } from "./parts.tsx";
import { JobKey, Part, Why } from "./ui.tsx";

const MARK = paint("voice");
/** On the page; the map has them all. */
const LISTED = 40;

function mark(s: AisSaved): string {
  if (isBeacon(s)) return shape(`<path d="M-7 -7 L7 7 M7 -7 L-7 7" fill="none" stroke="${MARK}" stroke-width="4"/>`);
  if (s.kind === "base") return shape(`<rect x="-5.5" y="-5.5" width="11" height="11" fill="${MARK}"/>`);
  if (s.kind === "aton") return shape(`<circle r="5" fill="var(--surface)" stroke="${MARK}" stroke-width="2.5"/>`);
  if (shipMoves(s)) return arrow(MARK, s.course!, 20);
  return shape(`<path d="M0 -7 L7 0 L0 7 L-7 0 Z" fill="${MARK}"/>`);
}

function ShipMap({ ships, home }: { ships: AisSaved[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(16);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    const placed = ships.filter((s) => s.lat !== null && s.lon !== null);
    for (const s of placed) {
      if (s.trail.length > 1) L.polyline(s.trail, { color: MARK, weight: 2, opacity: 0.5, interactive: false }).addTo(g);
      L.marker([s.lat!, s.lon!], { icon: named(mark(s), shipName(s), 20), keyboard: false })
        .bindTooltip(escape(`${shipName(s)}: ${[shipKind(s), ...facts(s)].join(", ")}`))
        .addTo(g);
      bounds.extend([s.lat!, s.lon!]);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new one shows up, so the user's panning and zooming stay
    if (bounds.isValid() && placed.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 13 });
      fitted.current = placed.length;
    }
  }, [ships, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Ship map")} />
    </div>
  );
}

/** What it is doing and where it goes. */
function facts(s: AisSaved): string[] {
  const speed = num(s.speed_kn ?? 0, 1);
  return [
    shipStatus(s),
    shipMoves(s) && tr("heading {direction} at {speed} kn", { direction: compass(s.course!), speed }),
    s.destination && tr("bound for {place}", { place: s.destination }),
  ].filter((x): x is string => !!x);
}

function size(s: AisSaved): string | null {
  if (!s.length_m) return null;
  return s.beam_m ? tr("{length} × {beam} m", { length: s.length_m, beam: s.beam_m }) : tr("{length} m long", { length: s.length_m });
}

function where(s: AisSaved, home: Point | null): string {
  if (s.lat === null || s.lon === null) return tr("no position");
  if (!home) return "";
  const o = offset(home, { lat: s.lat, lon: s.lon });
  return tr("{distance} {direction}", { distance: formatDistance(o.m), direction: compass(o.deg) });
}

function Ships({ ships, home }: { ships: AisSaved[]; home: Point | null }) {
  return (
    <ul className="rows">
      {ships.map((s) => (
        <li key={s.mmsi} className="entry">
          <div>
            <span className="t-name">{shipName(s)}</span>
            <p>{[shipKind(s), flagName(s.mmsi), size(s), ...facts(s)].filter(Boolean).join(", ")}</p>
            <p className="t-small muted">
              {[s.name && `MMSI ${mmsiText(s.mmsi)}`, s.imo && `IMO ${s.imo}`, s.callsign && tr("call sign {callsign}", { callsign: s.callsign }), trn(s.messages, "{n} message", "{n} messages"), ago(s.last)]
                .filter(Boolean)
                .join(", ")}
            </p>
          </div>
          <span className="t-print">{where(s, home)}</span>
        </li>
      ))}
    </ul>
  );
}

const useHome = (): Point | null => {
  const { geo } = useStore();
  return geo.status === "ok" ? { lat: geo.position.lat, lon: geo.position.lon } : null;
};

/** The AIS part of the Radio comms screen. */
export function AisSection() {
  const { ais: a } = useStore();
  const ships = store.shipsHeard()?.ships ?? [];
  const home = useHome();
  let text: string;
  if (a?.live) {
    text = tr("{messages} in {s} s.", { messages: trn(a.summary.messages, "{n} AIS message", "{n} AIS messages"), s: Math.round(a.seconds) });
    if (!a.summary.messages && a.seconds > 60) text += " " + tr("Ships are heard from tens of kilometres away over open water, and seldom inland.");
  } else if (a) {
    text = tr("Tuning…");
  } else if (ships.length) {
    text = trn(ships.length, "{n} station, last heard {ago}.", "{n} stations, last heard {ago}.", { ago: ago(ships[0].last) });
  } else {
    text = tr("Names, courses and destinations that ships send for everyone around, on {freq}. Range is tens of kilometres over open water.", { freq: formatFreq(AIS_HZ) });
  }
  return (
    <Part title={tr("Ships (AIS)")}>
      <Tool
        text={text}
        running={!!a}
        start={tr("Monitor AIS")}
        end={tr("End monitoring")}
        blocked={store.whyNot("ais", AIS_HZ)}
        onStart={() => store.listenAis()}
        onEnd={() => store.endAis()}
      />
      {ships.some((s) => s.lat !== null) && <ShipMap ships={ships} home={home} />}
      {ships.length > 0 && <Ships ships={ships.slice(0, LISTED)} home={home} />}
      {ships.length > LISTED && <p className="t-small muted">{trn(ships.length - LISTED, "{n} more was heard earlier.", "{n} more were heard earlier.")}</p>}
    </Part>
  );
}

/** On the card of an AIS channel: the ships heard last, on either channel. */
export function AisBlock() {
  const { ais: a } = useStore();
  const ships = store.shipsHeard()?.ships ?? [];
  const home = useHome();
  return (
    <Reads title={tr("Ships (AIS)")}>
      {ships.length > 0 && <Ships ships={ships.slice(0, 8)} home={home} />}
      <p className="t-small muted">{tr("Ships change channels with every message, so both channels carry the same ones. The map is on the Radio comms page.")}</p>
      <Why reason={a ? null : store.whyNot("ais", AIS_HZ)}>
        <JobKey running={!!a} start={tr("Monitor AIS")} end={tr("End monitoring")} disabled={!store.canDo("ais", AIS_HZ)} onStart={() => store.listenAis()} onEnd={() => store.endAis()} />
      </Why>
    </Reads>
  );
}
