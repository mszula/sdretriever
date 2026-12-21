// Zigbee, Thread and other IEEE 802.15.4 networks in 2.4 GHz (dsp/src/wpan.rs) as device messages of the shape
// rtl_433's have, and in words: one entry a network. What the devices tell each other is encrypted; the headers say
// which network they are in, and beacons what it is called.
import { num, tr, trn } from "./i18n.ts";
import type { IsmEvent, WpanReport } from "./radio/protocol.ts";

const WPAN = "IEEE 802.15.4";

/** Asks a monitor for the whole 2.4 GHz band, every channel in turn. The middle of the band, between two channels, so
 *  that no signal's own frequency means the same. */
export const WPAN_HZ = 2.4425e9;

export const isWpan = (ev: IsmEvent) => ev.model === WPAN;

/** Signals Zigbee could be on: its channels 11–26, 2 MHz wide, 5 MHz apart from 2405 MHz. */
export const wpanRange = (hz: number) => hz >= 2.403e9 && hz <= 2.482e9;

/** How long a monitor stays on one stretch of the band. */
export const WPAN_STRETCH_S = 0.5;

/** Where a monitor's 20 MS/s stretches are centred: four that hold channels 11–26 between them, or only the one that
 *  holds `hz` when it is a signal's own frequency. */
export function wpanStretches(hz: number): number[] {
  const all = [2412.5e6, 2432.5e6, 2452.5e6, 2472.5e6];
  return hz === WPAN_HZ ? all : [all.reduce((a, b) => (Math.abs(b - hz) < Math.abs(a - hz) ? b : a))];
}

/** The networks of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function wpanEvents(r: WpanReport, centerHz: number, at = 0): IsmEvent[] {
  return r.networks.map((n) => {
    const ev: IsmEvent = {
      model: WPAN,
      at_s: at + n.last_s,
      id: n.pan.toString(16).toUpperCase().padStart(4, "0"),
      channel: n.channel,
      freq: Math.round((centerHz + n.offset_hz) / 1e3) / 1e3,
      snr: Math.round(n.snr_db),
      nodes: n.nodes.join(" "),
    };
    // what this stretch did not say leaves no field, so that an earlier one's stays
    if (n.kind) ev.system = n.kind;
    if (n.name) ev.name = n.name;
    if (n.joinable !== null) ev.joinable = n.joinable;
    return ev;
  });
}

const nodes = (ev: IsmEvent) => String(ev.nodes ?? "").split(" ").filter(Boolean);

/** A network's messages merge: every one adds the devices it caught. */
export const mergeWpan = (old: IsmEvent, ev: IsmEvent): IsmEvent => ({ ...old, ...ev, nodes: [...new Set([...nodes(old), ...nodes(ev)])].sort().join(" ") });

export const wpanModel = (ev: IsmEvent): string => (ev.system === "zigbee" ? "Zigbee" : ev.system === "thread" ? "Thread" : WPAN);

/** "Home, PAN 1A5E". */
export const wpanIdentity = (ev: IsmEvent): string => [ev.name, `PAN ${ev.id}`].filter(Boolean).join(", ");

export function wpanFacts(ev: IsmEvent): string[] {
  const n = nodes(ev).length;
  return [
    tr("channel {n}", { n: num(Number(ev.channel)) }),
    n > 0 && trn(n, "{n} device", "{n} devices"),
    ev.joinable === true && tr("open for new devices"),
  ].filter((s): s is string => !!s);
}
