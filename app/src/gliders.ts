// Light aircraft that say where they are in the 868 MHz band: paragliders and hang gliders over FANET (LoRa packets,
// dsp/src/lora_mac.rs), gliders, light aircraft and drones over ADS-L (dsp/src/adsl.rs). They become device messages of
// the shape rtl_433's have, words, and marks on the map of aircraft. The weather stations on FANET come along.
import { num, tr, trn } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { AdslReport, Aircraft, Fanet, IsmDevice, IsmEvent } from "./radio/protocol.ts";
import { region } from "./region.ts";
import type { Entry } from "./signals.ts";
import { latestText, mergeTexts } from "./texts.ts";

type Point = { lat: number; lon: number };

export const FANET = "FANET";
const ADSL = "ADS-L";

export const isAdsl = (ev: IsmEvent) => ev.model === ADSL;
/** An aircraft or a station of theirs, which the page about aircraft shows. */
export const isGlider = (ev: IsmEvent) => ev.model === FANET || ev.model === ADSL;

/** How far from its centre a monitor (4 MHz wide) hears a channel whole. */
const REACH_HZ = 1.5e6;

/** Where to listen for them: on a monitor the region has anyway (Europe's sensors on 868.3 MHz cover FANET's channel
 *  and all of ADS-L's), if one reaches all of FANET's channels there, else between them. ADS-L is only in Europe. */
export function gliderHz(r = region()): number {
  const reaches = (hz: number) => r.fanet.every((ch) => Math.abs(ch - hz) <= REACH_HZ);
  const lo = Math.min(...r.fanet);
  const hi = Math.max(...r.fanet);
  return [...r.ism, r.lora].find(reaches) ?? (lo + hi) / 2;
}

/** Fields of a message without the ones it did not fill: an earlier message's stay. */
function filled(o: Record<string, string | number | boolean | null | undefined>): Partial<IsmEvent> {
  return Object.fromEntries(Object.entries(o).filter(([, v]) => v !== null && v !== undefined)) as Partial<IsmEvent>;
}

const tenth = (v: number | null) => (v === null ? null : Math.round(v * 10) / 10);

/** What a FANET packet adds to a LoRa device message. */
export function fanetFields(f: Fanet): Partial<IsmEvent> {
  // a thermal's place, climb and wind are not those of whoever reports it
  if (f.kind === "thermal") return { model: FANET, id: f.address };
  return filled({
    model: FANET,
    id: f.address,
    name: f.name,
    category: f.category,
    // a packet of either sort settles whether it flies
    airborne: f.kind === "tracking" ? true : f.kind === "ground" ? false : null,
    station: f.kind === "service" ? true : null,
    lat: f.lat,
    lon: f.lon,
    alt_m: f.alt_m === null ? null : Math.round(f.alt_m),
    speed_ms: tenth(f.speed_ms),
    climb_ms: tenth(f.climb_ms),
    track_deg: f.track_deg === null ? null : Math.round(f.track_deg),
    temperature_C: tenth(f.temp_c),
    humidity: f.humidity === null ? null : Math.round(f.humidity),
    pressure_hPa: tenth(f.pressure_hpa),
    wind_avg_m_s: tenth(f.wind_ms),
    wind_max_m_s: tenth(f.gust_ms),
    wind_dir_deg: f.wind_deg === null ? null : Math.round(f.wind_deg),
    // a call for help, or a pilot looking for a ride home
    ground: f.state,
    text: f.text,
  });
}

/** The aircraft of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). Those that
 *  hide their address share one message without a place: nothing tells in the next stretch which of them is which. */
export function adslEvents(r: AdslReport, at = 0): IsmEvent[] {
  const hidden = r.aircraft.filter((a) => !a.address);
  const events: IsmEvent[] = r.aircraft.filter((a) => a.address).map((a) => ({
    model: ADSL,
    at_s: at + a.first_s,
    ...filled({
      id: a.address,
      address: a.address_kind,
      freq: Math.round(a.freq_hz / 1e3) / 1e3,
      snr: Math.round(a.snr_db),
      category: a.category,
      airborne: a.airborne,
      emergency: a.emergency || null,
      lat: a.lat,
      lon: a.lon,
      alt_m: a.alt_m === null ? null : Math.round(a.alt_m),
      speed_ms: tenth(a.speed_ms),
      climb_ms: tenth(a.climb_ms),
      track_deg: a.track_deg === null ? null : Math.round(a.track_deg),
    }),
  }));
  if (hidden.length)
    events.push({
      model: ADSL,
      at_s: at + Math.min(...hidden.map((a) => a.first_s)),
      hidden: hidden.length,
      freq: Math.round(hidden[0].freq_hz / 1e3) / 1e3,
      snr: Math.round(Math.max(...hidden.map((a) => a.snr_db))),
    });
  return events;
}

const IN_FLIGHT = ["lat", "lon", "alt_m", "speed_ms", "climb_ms", "track_deg"];

/** Later packets go on top of earlier ones. One that flies again is no longer on the ground with its thumb out, and
 *  one that landed is no longer where it flew, unless it says where it stands. */
export function mergeGlider(old: IsmEvent, ev: IsmEvent): IsmEvent {
  const kept = { ...old };
  if (ev.airborne === true) delete kept.ground;
  if (ev.airborne === false) for (const k of IN_FLIGHT) delete kept[k];
  return { ...kept, ...ev, ...mergeTexts(old, ev) };
}

/** "Demo pilot, DE:2A3B": the pilot's or the station's name when it said it, and its address. */
export const gliderIdentity = (ev: IsmEvent): string => [ev.name, ev.id].filter(Boolean).join(", ");

function kindOf(ev: IsmEvent): string | null {
  if (ev.station) return tr("weather station");
  switch (ev.category) {
    case "glider":
      return tr("glider");
    case "paraglider":
      return tr("paraglider");
    case "hang_glider":
      return tr("hang glider");
    case "light":
      return tr("light aircraft");
    case "heavy":
      return tr("aeroplane");
    case "helicopter":
      return tr("helicopter");
    case "balloon":
      return tr("balloon");
    case "drone":
      return tr("drone");
    case "parachutist":
      return tr("parachutist");
    default:
      return null;
  }
}

/** What a pilot on the ground lets others know, when it matters to them. */
function groundOf(ev: IsmEvent): string | null {
  switch (ev.ground) {
    case "needs_ride":
      return tr("needs a ride");
    case "landed":
      return tr("landed well");
    case "needs_help":
      return tr("needs technical help");
    case "needs_medical_help":
      return tr("needs medical help");
    case "distress":
      return tr("calls for help");
    default:
      return ev.airborne === false ? tr("on the ground") : null;
  }
}

const number = (v: unknown) => (typeof v === "number" ? v : null);

/** Where one is and how it flies, or a station's weather. `home`: where the receiver is, when it is known. */
export function gliderFacts(ev: IsmEvent, home: Point | null = null): string[] {
  const [lat, lon, alt, speed, climb, track] = [ev.lat, ev.lon, ev.alt_m, ev.speed_ms, ev.climb_ms, ev.track_deg].map(number);
  const o = home && lat !== null && lon !== null ? offset(home, { lat, lon }) : null;
  const weather = ([
    ["temperature_C", (v) => tr("temperature {value} °C", { value: num(v, 1) })],
    ["wind_avg_m_s", (v) => tr("wind {value} m/s", { value: num(v, 1) })],
    ["wind_max_m_s", (v) => tr("gusts {value} m/s", { value: num(v, 1) })],
    ["wind_dir_deg", (v) => tr("wind direction {value}°", { value: num(v) })],
    ["humidity", (v) => tr("humidity {value}%", { value: num(v) })],
    ["pressure_hPa", (v) => tr("pressure {value} hPa", { value: num(v) })],
  ] as [string, (v: number) => string][]).map(([k, text]) => number(ev[k]) !== null && text(ev[k] as number));
  return [
    ev.emergency === true && tr("EMERGENCY"),
    typeof ev.hidden === "number" && trn(ev.hidden, "{n} aircraft that hides its address", "{n} aircraft that hide their addresses"),
    kindOf(ev),
    groundOf(ev),
    ...weather,
    ev.airborne !== false && alt !== null && !ev.station && tr("altitude {alt} m", { alt: num(alt) }),
    speed !== null && speed >= 0.5 && track !== null && tr("heading {direction} at {speed} km/h", { direction: compass(track), speed: num(speed * 3.6) }),
    climb !== null && Math.abs(climb) >= 0.5 && (climb > 0 ? tr("climbing {rate} m/s", { rate: num(climb, 1) }) : tr("sinking {rate} m/s", { rate: num(-climb, 1) })),
    o && tr("{distance} {direction} of you", { distance: formatDistance(o.m), direction: compass(o.deg) }),
    latestText(ev),
  ].filter((s): s is string => !!s);
}

export type HeardGlider = { d: IsmDevice; entry?: Entry };

/** One with a position as the map of aircraft takes them: an arrow with its name. A station has no place there. */
export function gliderMark({ d }: HeardGlider): Aircraft | null {
  const ev = d.message;
  const [lat, lon] = [number(ev.lat), number(ev.lon)];
  if (lat === null || lon === null || ev.station) return null;
  return markAt(String(ev.id), ev.name ? String(ev.name) : null, lat, lon, number(ev.track_deg));
}

/** What flies without a transponder, for the map of aircraft. */
export function markAt(id: string, name: string | null, lat: number, lon: number, track_deg: number | null): Aircraft {
  return {
    icao: id,
    callsign: name,
    altitude_ft: null,
    gnss_altitude_ft: null,
    speed_kt: null,
    speed_kind: "",
    track_deg,
    vertical_rate_fpm: null,
    lat,
    lon,
    position_s: 0,
    positions: 1,
    frames: {},
    address_parity: 0,
    first_s: 0,
    last_s: 0,
    level_db: 0,
    trail: [],
  };
}
