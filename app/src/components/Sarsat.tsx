// Distress beacons on 406 MHz on the Radio comms screen, and on the card of a signal that turned out to be one.
import L from "leaflet";
import { useEffect } from "react";

import { formatFreq } from "../bands.ts";
import { ago, clock, getLang, tr, trn } from "../i18n.ts";
import { beaconFacts, beaconName, beaconPlace, beaconState, isAlert, isPersonal, SARSAT_HZ, type BeaconSaved } from "../sarsat.ts";
import { listenerAt, store, useStore } from "../store.ts";
import { escape, homeMark, named, paint, shape, useMap, type Point } from "./map.ts";
import { Reads, Tool } from "./parts.tsx";
import { Part, Tag } from "./ui.tsx";

const MARK = paint("voice");
const LISTED = 20;
/** What is within this of a signal's frequency is its own. */
const SAME_HZ = 3000;

const cross = shape(`<path d="M-7 -7 L7 7 M7 -7 L-7 7" fill="none" stroke="${MARK}" stroke-width="4"/>`);

function BeaconMap({ beacons, home }: { beacons: BeaconSaved[]; home: Point | null }) {
  const { el, map, layer, fitted } = useMap(16);
  const lang = getLang();

  useEffect(() => {
    const m = map.current;
    const g = layer.current;
    if (!m || !g) return;
    g.clearLayers();
    const bounds = L.latLngBounds([]);
    const placed = beacons.filter((b) => b.lat !== null && b.lon !== null);
    for (const b of placed) {
      const at: L.LatLngTuple = [b.lat!, b.lon!];
      if ((b.within_m ?? 0) > 1000) L.circle(at, { radius: b.within_m!, color: MARK, weight: 1, dashArray: "4 4", fillOpacity: 0.05, interactive: false }).addTo(g);
      L.marker(at, { icon: named(cross, beaconName(b), 20), keyboard: false })
        .bindTooltip(escape(`${beaconName(b)}: ${[beaconState(b), ...beaconFacts(b)].filter(Boolean).join(", ")}`))
        .addTo(g);
      bounds.extend(at);
    }
    if (home) {
      homeMark(home).addTo(g);
      bounds.extend([home.lat, home.lon]);
    }
    // frame again only when a new one shows up, so the user's panning and zooming stay
    if (bounds.isValid() && placed.length !== fitted.current) {
      m.fitBounds(bounds.pad(0.2), { maxZoom: 8 });
      fitted.current = placed.length;
    }
  }, [beacons, home, lang]);

  return (
    <div className="map">
      <div ref={el} role="img" aria-label={tr("Map of distress beacons")} />
    </div>
  );
}

function Beacons({ beacons, home }: { beacons: BeaconSaved[]; home: Point | null }) {
  return (
    <ul className="rows">
      {beacons.map((b) => {
        const state = beaconState(b);
        const place = beaconPlace(b, home);
        return (
          <li key={`${b.id}|${b.test}`} className="entry">
            <div>
              <div className="inline">
                <span className="t-name">{beaconName(b)}</span>
                {state && (isAlert(b) ? <Tag>{state}</Tag> : <span className="muted">{state}</span>)}
              </div>
              <p>{beaconFacts(b).join(", ")}</p>
              {place && <p>{place}</p>}
              <p className="t-small muted">{[!isPersonal(b) && beaconName(b) !== b.id && `ID ${b.id}`, formatFreq(b.hz, 3), b.last - b.first > 30_000 && tr("since {time}", { time: clock(b.first) }), ago(b.last)].filter(Boolean).join(", ")}</p>
            </div>
          </li>
        );
      })}
    </ul>
  );
}

const ofRescue = () => tr("Satellites hear an alert too, and pass it on to rescuers.");

export function SarsatSection() {
  const snap = useStore();
  const s = snap.sarsat;
  const beacons = store.beaconsHeard();
  const home = listenerAt(snap);
  let text: string;
  if (s && !s.live) text = tr("Tuning…");
  else if (beacons.length) text = trn(beacons.length, "{n} distress beacon, last heard {ago}.", "{n} distress beacons, last heard {ago}.", { ago: ago(beacons[0].last) });
  else if (s) text = tr("Nothing yet. A beacon sends for half a second every 50 seconds.");
  else text = tr("Beacons of ships, aircraft and people in distress on {freq}, and their self-tests.", { freq: formatFreq(SARSAT_HZ) });
  if (beacons.some(isAlert)) text += " " + ofRescue();
  return (
    <Part title={tr("Distress beacons")}>
      <Tool
        text={text}
        running={!!s}
        start={tr("Monitor distress beacons")}
        end={tr("End monitoring")}
        blocked={store.whyNot("sarsat", SARSAT_HZ)}
        onStart={() => store.listenSarsat()}
        onEnd={() => store.endSarsat()}
      />
      {beacons.some((b) => b.lat !== null) && <BeaconMap beacons={beacons} home={home} />}
      {beacons.length > 0 && <Beacons beacons={beacons.slice(0, LISTED)} home={home} />}
      {beacons.length > LISTED && <p className="t-small muted">{trn(beacons.length - LISTED, "{n} more was heard earlier.", "{n} more were heard earlier.")}</p>}
    </Part>
  );
}

export function SarsatBlock({ freq }: { freq: number }) {
  const home = listenerAt(useStore());
  const beacons = store.beaconsHeard().filter((b) => Math.abs(b.hz - freq) < SAME_HZ);
  return (
    <Reads title={tr("Distress beacon")}>
      <Beacons beacons={beacons} home={home} />
      {beacons.some(isAlert) && <p className="muted">{ofRescue()}</p>}
    </Reads>
  );
}
