// APRS: the listening button, the stations on a map and as a list, and the last packets. Stations heard in earlier
// sessions stay (inventory), this session's are merged on top as they come.
import L from "leaflet";
import { useEffect } from "react";

import { kindLabel, packetText, pathText, stationWhat, symbolName, weatherText } from "../aprs.ts";
import { formatFreq } from "../bands.ts";
import { ago, clock, getLang, tr, trn } from "../i18n.ts";
import { APRS_CHANNELS, aprsHz, regionAprsHz } from "../region.ts";
import type { AprsSaved } from "../inventory.ts";
import { compass, formatDistance, offset } from "../locate.ts";
import { store, useStore, type AprsSession } from "../store.ts";
import { arrow, escape, homeMark, named, paint, shape, useMap, type Point } from "./map.ts";
import { Reads, Tool } from "./parts.tsx";
import { Key, Part, Select, Why } from "./ui.tsx";

const MARK = paint("voice");

/** Saved stations with this session's on top, most recently heard first. */
function aprsStations(a: AprsSession | null): AprsSaved[] {
  const by = new Map(store.inventory.aprs);
  if (a) for (const s of store.mergedAprs(a)) by.set(s.call, s);
  return [...by.values()].sort((x, y) => y.last - x.last);
}

const moving = (s: AprsSaved) => s.speed_kmh !== null && s.speed_kmh >= 3 && s.course !== null;

function mark(s: AprsSaved): string {
  if (moving(s)) return arrow(MARK, s.course!, 20);
  // the symbol code, not its label (which is in a language): # digipeater, & gateway, _ weather station
  const code = s.symbol?.length === 2 ? s.symbol[1] : "";
  if (code === "#" || code === "&") return shape(`<path d="M0 -7 L7 0 L0 7 L-7 0 Z" fill="${MARK}"/>`);
  if (code === "_") return shape(`<rect x="-5.5" y="-5.5" width="11" height="11" fill="${MARK}"/>`);
  if (s.kind === "object" || s.kind === "item") return shape(`<circle r="5" fill="var(--surface)" stroke="${MARK}" stroke-width="2.5"/>`);
  return shape(`<circle r="5.5" fill="${MARK}"/>`);
}

function AprsMap({ stations, home }: { stations: AprsSaved[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(16);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    const placed = stations.filter((s) => s.lat !== null && s.lon !== null && !s.killed);
    for (const s of placed) {
      if (s.trail.length > 1) L.polyline(s.trail, { color: MARK, weight: 2, opacity: 0.5, interactive: false }).addTo(g);
      if (s.ambiguity_m) L.circle([s.lat!, s.lon!], { radius: s.ambiguity_m, color: MARK, weight: 1, dashArray: "4 4", fillOpacity: 0.05, interactive: false }).addTo(g);
      const what = [stationWhat(s), s.weather ? weatherText(s.weather) : "", s.comment].filter(Boolean).join(", ");
      L.marker([s.lat!, s.lon!], { icon: named(mark(s), s.call, 20), keyboard: false }).bindTooltip(escape(`${s.call}: ${what}`)).addTo(g);
      bounds.extend([s.lat!, s.lon!]);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new station shows up, so the user's panning and zooming stay
    if (bounds.isValid() && placed.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 13 });
      fitted.current = placed.length;
    }
  }, [stations, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("APRS station map")} />
    </div>
  );
}

function where(s: AprsSaved, home: Point | null): string {
  if (s.lat === null || s.lon === null) return tr("no position");
  if (!home) return s.ambiguity_m ? `±${formatDistance(s.ambiguity_m)}` : "";
  const o = offset(home, { lat: s.lat, lon: s.lon });
  const distance = formatDistance(o.m);
  const direction = compass(o.deg);
  return s.ambiguity_m
    ? tr("{distance} {direction} (±{accuracy})", { distance, direction, accuracy: formatDistance(s.ambiguity_m) })
    : tr("{distance} {direction}", { distance, direction });
}

function facts(s: AprsSaved): string {
  const parts: string[] = [];
  if (s.weather) parts.push(weatherText(s.weather));
  if (s.speed_kmh !== null && s.speed_kmh >= 3) parts.push(tr("heading {direction} at {speed} km/h", { direction: compass(s.course ?? 0), speed: Math.round(s.speed_kmh) }));
  if (s.altitude_m !== null) parts.push(tr("{alt} m above sea level", { alt: Math.round(s.altitude_m) }));
  if (s.device) parts.push(s.device);
  if (s.status) parts.push(s.status);
  if (s.comment) parts.push(s.comment);
  return parts.join(", ");
}

/** The APRS part of the Radio comms screen. */
export function AprsSection() {
  const snap = useStore();
  const a = snap.aprs;
  const stations = aprsStations(a);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const live = a?.live ?? false;
  const minutes = a ? Math.floor(a.seconds / 60) : 0;
  let text: string;
  if (a) {
    const heard = a.stations.length;
    const packets = trn(a.packets, "{n} packet", "{n} packets");
    const from = trn(heard, "from {n} station", "from {n} stations");
    text = !live
      ? tr("Tuning to {freq}…", { freq: formatFreq(a.freqHz) })
      : minutes
        ? tr("{packets} {stations}, listening for {minutes} min.", { packets, stations: from, minutes })
        : tr("{packets} {stations}, just started listening.", { packets, stations: from });
    if (live && !a.packets && a.seconds > 60) text += " " + tr("Stations transmit every few minutes, so this takes a while.");
  } else if (stations.length) {
    text = trn(stations.length, "{n} APRS station, last heard {ago}.", "{n} APRS stations, last heard {ago}.", { ago: ago(stations[0].last) });
  } else {
    text = tr("Positions and weather from radio amateurs. Stations transmit every few minutes.");
  }
  return (
    <Part title={tr("Radio amateurs (APRS)")}>
      <Tool
        text={text}
        running={!!a}
        start={tr("Monitor APRS")}
        end={tr("End monitoring")}
        blocked={store.whyNot("aprs", aprsHz())}
        onStart={() => store.listenAprs()}
        onEnd={() => store.endAprs()}
      >
        {!a && <AprsChannel />}
      </Tool>
      {stations.some((s) => s.lat !== null) && <AprsMap stations={stations} home={home} />}
      {stations.length > 0 && (
        <ul className="rows">
          {stations.map((s) => (
            <li key={s.call} className="entry">
              <div>
                <span className="t-name">{s.call}</span>
                {s.by && <span className="muted"> {tr("object reported by {by}", { by: s.by })}</span>}
                {s.killed && <span className="muted"> {tr("(deleted)")}</span>}
                <p>
                  {[
                    // an object's line already says it is one
                    s.by ? symbolName(s.symbol) : stationWhat(s),
                    facts(s),
                  ]
                    .filter(Boolean)
                    .join(", ")}
                </p>
                <p className="t-small muted">{[s.direct ? tr("direct") : pathText(s.path), trn(s.packets, "{n} packet", "{n} packets"), ago(s.last)].filter(Boolean).join(", ")}</p>
              </div>
              <span className="t-print">{where(s, home)}</span>
            </li>
          ))}
        </ul>
      )}
      {a && a.log.length > 0 && (
        <div className="table-wrap">
          <table className="table log">
            <caption>{tr("Recent packets")}</caption>
            <tbody>
              {[...a.log].reverse().slice(0, 10).map((h, i) => (
                <tr key={`${h.t}-${i}`}>
                  <td>{clock(a.startedAt + h.t * 1000, true)}</td>
                  <th scope="row">{h.packet.source}</th>
                  <td>{kindLabel(h.packet.kind)}</td>
                  <td className="text">{packetText(h.packet)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Part>
  );
}

/** The channel to listen on: the region's by default, another one for a border or a trip. */
function AprsChannel() {
  useStore();
  const here = regionAprsHz();
  return (
    <Select
      label={tr("APRS channel")}
      hideLabel
      width={210}
      value={aprsHz()}
      onChange={(e) => store.setAprsChannel(Number(e.target.value))}
      options={APRS_CHANNELS.map((hz) => [hz, hz === here ? tr("{freq} (here)", { freq: formatFreq(hz) }) : formatFreq(hz)])}
    />
  );
}

/** On the card of a signal on the APRS channel: start or stop decoding, and where the stations are listed. */
export function AprsCardBlock() {
  const snap = useStore();
  const a = snap.aprs;
  const n = aprsStations(a).length;
  return (
    <Reads title={`APRS, ${formatFreq(a?.freqHz ?? aprsHz())}`}>
      <p className="muted">
        {tr("Positions and weather from radio amateurs.")}{" "}
        {a?.live ? `${trn(a.packets, "{n} packet in this session.", "{n} packets in this session.")} ` : ""}
        {n ? trn(n, "{n} station on the Radio comms page.", "{n} stations on the Radio comms page.") : tr("Stations show up on the Radio comms page.")}
      </p>
      <Why reason={a ? null : store.whyNot("aprs", aprsHz())}>
        <Key light={!a} on={!!a} icon={a ? "stop" : undefined} disabled={!a && !store.canDo("aprs", aprsHz())} onClick={() => (a ? store.endAprs() : store.listenAprs())}>
          {a ? tr("End monitoring") : tr("Monitor APRS")}
        </Key>
      </Why>
    </Reads>
  );
}
