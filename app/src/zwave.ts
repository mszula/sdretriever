// Z-Wave smart home networks below 1 GHz (dsp/src/zwave.rs) as device messages of the shape rtl_433's have, and in
// words: one entry a network, with the devices that talk and what they said of themselves without encryption. Lamps,
// locks and sensors tell whether somebody is at home, so that is shown under the same rule as meters' readings.
import { num, tr, trn } from "./i18n.ts";
import { readingsVisible, SHOW_ALL_READINGS } from "./meters.ts";
import type { IsmEvent, ZwaveReport } from "./radio/protocol.ts";
import { readingsText, type Reading } from "./readings.ts";

const ZWAVE = "Z-Wave";

export const isZwave = (ev: IsmEvent) => ev.model === ZWAVE;

/** The networks of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function zwaveEvents(r: ZwaveReport, at = 0): IsmEvent[] {
  return r.networks.map((n) => ({
    model: ZWAVE,
    at_s: at + n.first_s,
    id: n.home.toString(16).toUpperCase().padStart(8, "0"),
    freq: Math.round(n.freq_hz / 1e3) / 1e3,
    snr: Math.round(n.snr_db),
    rates: n.rates_kbps.join(" "),
    nodes: n.nodes.join(" "),
    // "7.temperature_C": 21.5
    ...Object.fromEntries((n.devices ?? []).flatMap((d) => d.readings.map((r) => [`${d.node}.${r.what}`, r.value]))),
  }));
}

/** A smart home is busy when somebody is in it, so when its networks are on the air is under the same rule. */
export const hoursVisible = (networks: IsmEvent[]): boolean => SHOW_ALL_READINGS || (networks.length > 0 && networks.every(readingsVisible));

/** What each device said last. */
function devicesOf(ev: IsmEvent): Map<number, Reading[]> {
  const out = new Map<number, Reading[]>();
  for (const [k, value] of Object.entries(ev)) {
    const m = /^(\d+)\.(\w+)$/.exec(k);
    if (m && typeof value === "number") out.set(Number(m[1]), [...(out.get(Number(m[1])) ?? []), { what: m[2], value }]);
  }
  return new Map([...out].sort(([a], [b]) => a - b));
}

/** Whether any device's own words rode along (apart from whether they may be shown). */
export const saysThings = (ev: IsmEvent): boolean => devicesOf(ev).size > 0;

const list = (v: unknown) => String(v ?? "").split(" ").filter(Boolean).map(Number);
const joined = (a: unknown, b: unknown) => [...new Set([...list(a), ...list(b)])].sort((x, y) => x - y).join(" ");

/** A network's messages merge: every one adds the devices it caught. */
export const mergeZwave = (old: IsmEvent, ev: IsmEvent): IsmEvent => ({ ...old, ...ev, nodes: joined(old.nodes, ev.nodes), rates: joined(old.rates, ev.rates) });

/** "D3A05E17": the network's home ID. */
export const zwaveIdentity = (ev: IsmEvent): string => String(ev.id);

export function zwaveFacts(ev: IsmEvent): string[] {
  const nodes = list(ev.nodes);
  return [
    nodes.length > 0 && trn(nodes.length, "{n} device", "{n} devices"),
    // the first device of a network is the one that runs it
    nodes.includes(1) && tr("controller heard"),
    `${list(ev.rates).map((r) => num(r, r % 1 ? 1 : 0)).join(", ")} kbit/s`,
    ...(readingsVisible(ev) ? [...devicesOf(ev)].map(([node, list]) => tr("device {n}: {readings}", { n: node, readings: readingsText(list).join(", ") })) : []),
  ].filter((s): s is string => !!s);
}
