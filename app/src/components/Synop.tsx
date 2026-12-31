// Weather reports on the Radio comms screen, out of the teletype that was read while listening: where the ships that sent
// them were, and what the latest say. A land station gives only its number, which tells its country.
import { useMemo } from "react";

import { ago, clock, num, tr, trn } from "../i18n.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { keyOf, reportText, stationCountry, type WeatherReport } from "../synop.ts";
import { PlaneMap } from "./PlaneMap.tsx";
import { More, Part } from "./ui.tsx";

/** As many are shown at once, the rest on request. */
const LISTED = 6;

const nameOf = (r: WeatherReport) => (r.ship ? tr("Ship {name}", { name: r.station }) : tr("Station {id}", { id: r.station }));

function Reports({ reports }: { reports: WeatherReport[] }) {
  return (
    <ul className="rows">
      {reports.map((r) => {
        const country = r.ship ? null : stationCountry(r.station);
        return (
          <li key={keyOf(r)} className="entry">
            <div className="inline">
              <span className="t-name">{nameOf(r)}</span>
              {country && <span className="muted">{country}</span>}
            </div>
            <span className="t-small muted">{clock(r.time)}</span>
            <p>{reportText(r)}</p>
          </li>
        );
      })}
    </ul>
  );
}

export function SynopSection() {
  const snap = useStore();
  const reports = store.inventory.visit?.weather;
  const ships = useMemo(
    () => (reports ?? []).flatMap((r) => (r.lat === undefined || r.lon === undefined ? [] : [{ name: r.temp_c === undefined ? r.station : `${r.station} ${num(r.temp_c, 0)} °C`, lat: r.lat, lon: r.lon, there: r.time }])),
    [reports],
  );
  if (!reports?.length) return null;
  const more = reports.slice(LISTED);
  return (
    <Part title={tr("Weather reports (SYNOP)")}>
      <p>{trn(reports.length, "{n} station, last heard {ago}.", "{n} stations, last heard {ago}.", { ago: ago(Math.max(...reports.map((r) => r.last))) })}</p>
      {ships.length > 0 && <PlaneMap planes={ships} home={listenerAt(snap)} ink="voice" label={tr("Weather map")} />}
      <Reports reports={reports.slice(0, LISTED)} />
      {more.length > 0 && (
        <More title={trn(more.length, "{n} more station", "{n} more stations")}>
          <Reports reports={more} />
        </More>
      )}
    </Part>
  );
}
