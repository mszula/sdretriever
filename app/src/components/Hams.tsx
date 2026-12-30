// Radio amateurs in FT8, FT4, JS8 and WSPR on the Radio comms screen: the monitor, which goes from band to band or stays on one,
// a map of the places they give, and the list with the latest first.
import L from "leaflet";
import { useEffect } from "react";

import { callCountry, callCountryName } from "../callsigns.ts";
import { bandName, locatorPlace, watts, type HamStation } from "../hams.ts";
import { ago, clock, getLang, num, tr, trn } from "../i18n.ts";
import { compass, farOffset, formatDistance } from "../locate.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { escape, homeMark, paint, useMap, type Point } from "./map.ts";
import { Rows, Tool, type Row } from "./parts.tsx";
import { More, Part, Select } from "./ui.tsx";

/** As many are listed at once, the rest on request. */
const LISTED = 8;
/** After this long without anybody it is worth saying what short waves need, seconds. */
const LONG_S = 150;
const SHORT_WAVES_HZ = 30e6;

function HamsMap({ stations, home }: { stations: HamStation[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(8);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    for (const s of stations) {
      const p = locatorPlace(s.locator!)!;
      L.circleMarker([p.lat, p.lon], { radius: 5, color: "var(--surface)", weight: 1.5, fillColor: paint("voice"), fillOpacity: 1 })
        .bindTooltip(escape([s.call, callCountryName(s.call), bandName(s.hz)].filter(Boolean).join(", ")))
        .addTo(g);
      bounds.extend([p.lat, p.lon]);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when somebody new shows up, so the user's panning and zooming stay
    if (stations.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.1), { maxZoom: 6 });
      fitted.current = stations.length;
    }
  }, [stations, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Map of radio amateurs")} />
    </div>
  );
}

function rowOf(s: HamStation, home: Point | null): Row {
  const place = s.locator ? locatorPlace(s.locator) : null;
  const o = home && place && farOffset(home, place);
  return {
    key: s.call,
    kind: "cw",
    ink: "voice",
    name: s.call,
    sub: [
      callCountryName(s.call),
      o ? tr("{distance} {direction}", { distance: formatDistance(o.m), direction: compass(o.deg) }) : s.locator,
      s.mode === "wspr" ? ["WSPR", s.power !== null && watts(s.power)].filter(Boolean).join(" ") : s.text,
      `${s.db < 0 ? "−" : "+"}${num(Math.abs(s.db))} dB`,
    ].filter(Boolean).join(", "),
    side: `${bandName(s.hz)}, ${clock(s.last)}`,
  };
}

export function HamsSection() {
  const snap = useStore();
  const s = snap.hams;
  const heard = store.hamsHeard();
  const home = listenerAt(snap);
  const placed = heard.filter((x) => x.locator && locatorPlace(x.locator));
  const stations = trn(heard.length, "{n} station", "{n} stations");
  const from = new Set(heard.map((x) => callCountry(x.call)).filter(Boolean)).size;
  const countries = trn(from, "{n} country", "{n} countries");
  let text: string;
  if (s) {
    text = heard.length ? tr("Listening on {band}: {stations}, {countries}.", { band: bandName(s.freqHz), stations, countries }) : tr("Listening on {band}.", { band: bandName(s.freqHz) });
    if (!heard.length && s.freqHz < SHORT_WAVES_HZ && s.before + s.seconds > LONG_S) text += " " + tr("Short waves need a long wire or a loop for an antenna.");
  } else if (heard.length) text = tr("{stations}, {countries}, last heard {ago}.", { stations, countries, ago: ago(heard[0].last) });
  else text = tr("Call signs, places and short messages that radio amateurs send across continents, read out of the noise.");
  const stops = store.hamsBands();
  const more = heard.slice(LISTED);
  return (
    <Part title={tr("Radio amateurs (FT8, FT4, JS8, WSPR)")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor FT8, FT4, JS8 and WSPR")}
        end={tr("End monitoring")}
        blocked={store.whyNot("hams", store.hamsHz)}
        onStart={() => store.listenHams()}
        onEnd={() => store.endHams()}
      >
        {s && stops.length > 1 && (
          <Select
            label={tr("Band")}
            hideLabel
            width={270}
            value={s.stops.length > 1 ? 0 : s.freqHz}
            options={[[0, tr("all bands in turn")], ...stops.map((hz): [number, string] => [hz, bandName(hz)])]}
            onChange={(e) => store.listenHams(Number(e.target.value) || null)}
          />
        )}
      </Tool>
      {placed.length > 0 && <HamsMap stations={placed} home={home} />}
      {heard.length > 0 && <Rows items={heard.slice(0, LISTED).map((x) => rowOf(x, home))} />}
      {more.length > 0 && (
        <More title={trn(more.length, "{n} more station", "{n} more stations")}>
          <Rows items={more.map((x) => rowOf(x, home))} />
        </More>
      )}
    </Part>
  );
}
