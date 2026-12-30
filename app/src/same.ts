// Warnings on the weather radio of North America and on its broadcast stations, from the data sent before they are spoken
// (dsp/src/same.rs, SAME): what is coming, where, and until when.
import { clock, dateTime, tr, trn } from "./i18n.ts";
import type { SameAlert } from "./radio/protocol.ts";

/** The dangers that come as a warning, a watch or a statement: the code without its last letter (47 CFR 11.31). */
const DANGER: Record<string, () => string> = {
  TO: () => tr("Tornado"), SV: () => tr("Severe thunderstorm"), FF: () => tr("Flash flood"), FL: () => tr("Flood"), CF: () => tr("Coastal flood"),
  HU: () => tr("Hurricane"), HL: () => tr("Hurricane"), TR: () => tr("Tropical storm"), SS: () => tr("Storm surge"), HW: () => tr("High wind"),
  EW: () => tr("Extreme wind"), WS: () => tr("Winter storm"), BZ: () => tr("Blizzard"), DS: () => tr("Dust storm"), AV: () => tr("Avalanche"),
  TS: () => tr("Tsunami"), EQ: () => tr("Earthquake"), VO: () => tr("Volcano"), FR: () => tr("Fire"), SM: () => tr("Storm at sea"),
  HM: () => tr("Hazardous materials"), RH: () => tr("Radiation"), NU: () => tr("Nuclear power plant"), CD: () => tr("Danger to the public"),
};

const warning = (what: string) => tr("{what}: warning", { what });
const LEVEL: Record<string, (what: string) => string> = {
  W: warning,
  // two codes older than the rule: TOR and SVR
  R: warning,
  A: (what) => tr("{what}: watch", { what }),
  S: (what) => tr("{what}: update", { what }),
};

const WHOLE: Record<string, () => string> = {
  EAN: () => tr("National emergency"), CEM: () => tr("Civil emergency"), LAE: () => tr("Local emergency"), EVI: () => tr("Evacuate now"),
  SPW: () => tr("Take shelter now"), LEW: () => tr("Police warning"), BLU: () => tr("Attack on a police officer"), CAE: () => tr("Missing child"),
  MEP: () => tr("Missing person"), TOE: () => tr("Emergency number out of order"), SVS: () => tr("Weather update"), SPS: () => tr("Weather update"),
  RWT: () => tr("Test alert"), RMT: () => tr("Test alert"), NPT: () => tr("Test alert"), DMO: () => tr("Test alert"),
  ADR: () => tr("Administrative message"), NIC: () => tr("Administrative message"), NMN: () => tr("Administrative message"),
};

/** The station only shows that the way works, or talks to other stations. */
export const isDrill = (a: SameAlert) => ["RWT", "RMT", "NPT", "DMO", "ADR", "NIC", "NMN"].includes(a.event);

const eventName = (code: string) => WHOLE[code]?.() ?? (DANGER[code.slice(0, 2)] ? LEVEL[code[2]]?.(DANGER[code.slice(0, 2)]()) : undefined) ?? code;

const STATES: Record<string, string> = {
  "01": "Alabama", "02": "Alaska", "04": "Arizona", "05": "Arkansas", "06": "California", "08": "Colorado", "09": "Connecticut", "10": "Delaware",
  "11": "District of Columbia", "12": "Florida", "13": "Georgia", "15": "Hawaii", "16": "Idaho", "17": "Illinois", "18": "Indiana", "19": "Iowa",
  "20": "Kansas", "21": "Kentucky", "22": "Louisiana", "23": "Maine", "24": "Maryland", "25": "Massachusetts", "26": "Michigan", "27": "Minnesota",
  "28": "Mississippi", "29": "Missouri", "30": "Montana", "31": "Nebraska", "32": "Nevada", "33": "New Hampshire", "34": "New Jersey", "35": "New Mexico",
  "36": "New York", "37": "North Carolina", "38": "North Dakota", "39": "Ohio", "40": "Oklahoma", "41": "Oregon", "42": "Pennsylvania", "44": "Rhode Island",
  "45": "South Carolina", "46": "South Dakota", "47": "Tennessee", "48": "Texas", "49": "Utah", "50": "Vermont", "51": "Virginia", "53": "Washington",
  "54": "West Virginia", "55": "Wisconsin", "56": "Wyoming", "60": "American Samoa", "64": "Micronesia", "66": "Guam", "68": "Marshall Islands",
  "70": "Palau", "72": "Puerto Rico", "78": "U.S. Virgin Islands",
};

/** "3 counties in Oklahoma", "Texas". Other countries number their places their own way, so states are named only when
 *  the station's call sign is one of the United States'. */
function placesText(a: SameAlert): string {
  const area = (n: number) => trn(n, "{n} area", "{n} areas");
  if (!/^[KNWPT]/.test(a.station)) return area(a.places.length);
  const by = new Map<string, string[]>();
  for (const p of a.places) by.set(p.slice(1, 3), [...(by.get(p.slice(1, 3)) ?? []), p.slice(3)]);
  return [...by]
    .map(([s, counties]) => {
      const state = s === "00" ? tr("the whole country") : STATES[s];
      if (!state) return area(counties.length);
      return counties.includes("000") ? state : trn(new Set(counties).size, "{n} county in {state}", "{n} counties in {state}", { state });
    })
    .join(", ");
}

/** When it ends (ms): it says the day of the year, so the year is the one that puts it closest to now. */
export function endsAt(a: SameAlert, now: number): number {
  const year = new Date(now).getUTCFullYear();
  const sent = [year - 1, year, year + 1].map((y) => Date.UTC(y, 0, a.day, a.hour, a.minute));
  return sent.reduce((best, t) => (Math.abs(t - now) < Math.abs(best - now) ? t : best)) + a.minutes * 60_000;
}

/** "Tornado: warning, 3 counties in Oklahoma, until 20:45". */
export function sameText(a: SameAlert, now: number): string {
  const end = endsAt(a, now);
  const time = new Date(end).toDateString() === new Date(now).toDateString() ? clock(end) : dateTime(end);
  return [eventName(a.event), placesText(a), tr("until {time}", { time })].join(", ");
}

export const sameKey = (a: SameAlert) => ["same", a.event, a.day, a.hour, a.minute, ...a.places].join(" ");
