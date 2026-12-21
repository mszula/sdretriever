// ACARS heard in a visit: the short messages between aircraft and airlines on VHF (dsp/src/acars.rs). Recognition and
// the monitor add to the same list.
import { tr } from "./i18n.ts";
import type { Acars, AcarsMessage } from "./radio/protocol.ts";

/** Where a monitor tunes: the channels in use everywhere (131.550 MHz and, by region, 131.450, 131.525, 131.725, 131.825…)
 *  are within 1 MHz, and none is on this one, where the radio's DC spike sits. */
export const ACARS_HZ = 131.5e6;

/** Times in ms since the epoch. */
export type AcarsHeard = {
  /** All messages; `messages` keeps the last KEEP. */
  count: number;
  aircraft: { reg: string; flight: string | null; messages: number; first: number; last: number }[];
  messages: { at: number; channelHz: number; acars: Acars }[];
};

const KEEP = 100;
/** Overlapping captures and monitors on two radios hear the same transmission twice. */
const SAME_MS = 1_500;

/** The registration without the dots ACARS pads it with; empty when a ground station calls everybody. */
export const acarsReg = (a: Acars) => a.reg.replace(/^\.+/, "").trim();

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
  }
  heard.messages = heard.messages.sort((a, b) => a.at - b.at).slice(-KEEP);
  heard.aircraft.sort((a, b) => b.last - a.last);
  return { heard, fresh: [...fresh.values()] };
}

/** What common ACARS labels mean (ARINC 618/620). */
const LABELS = new Map<string, () => string>([
  ["H1", () => tr("onboard systems message")],
  ["B9", () => tr("ATIS request")],
  ["B6", () => tr("oceanic clearance request")],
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

export const acarsLabel = (label: string): string => LABELS.get(label)?.() ?? label;
