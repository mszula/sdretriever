// Z-Wave smart home networks below 1 GHz (dsp/src/zwave.rs) as device messages of the shape rtl_433's have, and in
// words: one entry a network. Only frame headers are read: which network it is and which of its devices talk.
import { num, tr, trn } from "./i18n.ts";
import type { IsmEvent, ZwaveReport } from "./radio/protocol.ts";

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
  }));
}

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
  ].filter((s): s is string => !!s);
}
