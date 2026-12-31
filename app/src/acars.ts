// ACARS heard in a visit: the short messages between aircraft and airlines on VHF (dsp/src/acars.rs). Recognition and
// the monitor add to the same list.
import { num, tr } from "./i18n.ts";
import type { Acars, AcarsMessage, AtcReport } from "./radio/protocol.ts";

/** Where a monitor tunes: the channels in use everywhere (131.550 MHz and, by region, 131.450, 131.525, 131.725, 131.825…)
 *  are within 1 MHz, and none is on this one, where the radio's DC spike sits. */
export const ACARS_HZ = 131.5e6;

/** Times in ms since the epoch. */
export type AcarsHeard = {
  /** All messages; `messages` keeps the last KEEP. */
  count: number;
  aircraft: AcarsPlane[];
  messages: { at: number; channelHz: number; acars: Acars }[];
};
export type AcarsPlane = { reg: string; flight: string | null; messages: number; first: number; last: number; place?: Reported };
/** Where an aircraft said it was, and when. */
export type Reported = { lat: number; lon: number; altFt: number; there: number };

const KEEP = 100;
/** Overlapping captures and monitors on two radios hear the same transmission twice. */
const SAME_MS = 1_500;

/** The registration without the dots ACARS pads it with; empty when a ground station calls everybody. */
export const acarsReg = (a: Acars) => a.reg.replace(/^\.+/, "").trim();

const HOUR_MS = 3_600_000;

/** Where a message heard at `at` says its aircraft is; the report counts its time from the hour. */
export function reported(a: Acars, at: number): Reported | null {
  const r = a.atc?.report;
  if (!r) return null;
  const t = Math.floor(at / HOUR_MS) * HOUR_MS + r.past_hour_s * 1000;
  // the latest such moment that is not after `at`, give or take a clock
  return { lat: r.lat, lon: r.lon, altFt: r.alt_ft, there: t > at + 60_000 ? t - HOUR_MS : t };
}

/** Adds messages (seconds of a stream that began at `startedAt`). `fresh`: aircraft that are new, or named their flight
 *  for the first time. */
export function addAcars(old: AcarsHeard | undefined, messages: AcarsMessage[], startedAt: number): { heard: AcarsHeard; fresh: { reg: string; flight: string | null }[] } {
  const heard: AcarsHeard = { count: old?.count ?? 0, aircraft: (old?.aircraft ?? []).map((a) => ({ ...a })), messages: [...(old?.messages ?? [])] };
  const fresh = new Map<string, { reg: string; flight: string | null }>();
  for (const m of messages) {
    const at = startedAt + m.t * 1000;
    if (heard.messages.some((x) => Math.abs(x.at - at) < SAME_MS && x.acars.reg === m.acars.reg && x.acars.block_id === m.acars.block_id && x.acars.text === m.acars.text)) continue;
    heard.count++;
    heard.messages.push({ at, channelHz: m.channel_hz, acars: m.acars });
    const reg = acarsReg(m.acars);
    if (!reg) continue;
    const flight = m.acars.flight || null;
    let a = heard.aircraft.find((x) => x.reg === reg);
    if (!a || (flight && !a.flight)) fresh.set(reg, { reg, flight });
    if (!a) heard.aircraft.push((a = { reg, flight, messages: 0, first: at, last: at }));
    a.messages++;
    a.last = Math.max(a.last, at);
    a.flight = flight ?? a.flight;
    const place = reported(m.acars, at);
    if (place && place.there >= (a.place?.there ?? 0)) a.place = place;
  }
  heard.messages = heard.messages.sort((a, b) => a.at - b.at).slice(-KEEP);
  heard.aircraft.sort((a, b) => b.last - a.last);
  return { heard, fresh: [...fresh.values()] };
}

/** What common ACARS labels mean (ARINC 618/620). */
const LABELS = new Map<string, () => string>([
  ["H1", () => tr("onboard systems message")],
  ["B9", () => tr("ATIS request")],
  ["A0", () => tr("logon to air traffic control")],
  ["B0", () => tr("logon to air traffic control")],
  ["A1", () => tr("oceanic clearance")],
  ["B1", () => tr("oceanic clearance request")],
  ["B2", () => tr("oceanic clearance")],
  ["A3", () => tr("departure clearance")],
  ["B3", () => tr("departure clearance request")],
  ["B4", () => tr("departure clearance")],
  ["A6", () => tr("position report")],
  ["B6", () => tr("position report")],
  ["AA", () => tr("air traffic control")],
  ["BA", () => tr("air traffic control")],
  ["5Z", () => tr("airline message")],
  ["Q0", () => tr("link test")],
  ["_d", () => tr("acknowledgement")],
  ["10", () => tr("flight report")],
  ["15", () => tr("position report")],
  ["16", () => tr("position report")],
  ["80", () => tr("OOOI report (out, off, on, in)")],
  ["SA", () => tr("link status")],
  ["4N", () => tr("position and flight data")],
  ["2Z", () => tr("flight data")],
  ["QQ", () => tr("takeoff report")],
  ["QR", () => tr("landing report")],
]);

/** What kind of message it is. What air traffic services say may come under the label of the onboard systems. */
export const acarsLabel = (a: Pick<Acars, "label" | "atc">): string =>
  a.atc ? (a.atc.kind === "cpdlc" ? tr("air traffic control") : tr("position report")) : (LABELS.get(a.label)?.() ?? a.label);

/** With a point in every language, so that the comma parts the two. */
const place = (p: { lat: number; lon: number }) => `${p.lat.toFixed(2)}, ${p.lon.toFixed(2)}`.replace(/-/g, "−");

function report(r: AtcReport): string {
  return [
    r.emergency && tr("emergency"),
    place(r),
    `${num(r.alt_ft, 0, true)} ft`,
    r.ground_kt !== null && `${num(r.ground_kt)} kt`,
    r.wind_deg !== null && r.wind_kt !== null && tr("wind {deg}°, {speed} kt", { deg: num(r.wind_deg), speed: num(r.wind_kt) }),
    r.temp_c !== null && `${num(r.temp_c)} °C`,
    r.next.length > 0 && tr("next {places}", { places: r.next.map(place).join(" → ") }),
  ]
    .filter(Boolean)
    .join(", ");
}

/** What a message says, for people: its text, unless that is digits with something in them. */
export function acarsText(a: Acars): string {
  const atc = a.atc;
  if (atc?.says.length) return atc.says.join(". ");
  if (atc?.report) return report(atc.report);
  if (atc?.kind === "contract") return tr("asks for position reports");
  if (atc?.kind === "adsc") return tr("about position reports");
  return a.text || tr("no text");
}
