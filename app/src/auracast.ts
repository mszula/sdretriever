// Auracast, the public audio broadcasts of Bluetooth LE Audio (dsp/src/ble_ext.rs), as device messages of the shape
// rtl_433's have, and in words: a television in a gym, a cinema, a gate at an airport, for anybody's headphones. Only
// their announcements are read; the sound is in a stream of its own that hops over the band.
import { bleChannelHz } from "./ble-channels.ts";
import { tr } from "./i18n.ts";
import type { BleBroadcast, BleReport, IsmEvent } from "./radio/protocol.ts";

export const AURACAST = "Auracast";

export const isAuracast = (ev: IsmEvent) => ev.model === AURACAST;

/** The broadcasts of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function auracastEvents(r: BleReport, at = 0): IsmEvent[] {
  return r.devices.flatMap((d) => {
    const b = d.broadcast;
    if (!b || b.id === null) return [];
    const ev: IsmEvent = { model: AURACAST, at_s: at, id: b.id.toString(16).toUpperCase().padStart(6, "0"), freq: bleChannelHz(d.channel ?? 37) / 1e6, snr: Math.round(d.snr_db ?? 0) };
    // what this packet did not say leaves no field, so that an earlier one's stays
    if (b.name) ev.name = b.name;
    if (b.encrypted !== null) Object.assign(ev, { encrypted: b.encrypted, standard: b.standard, high: b.high });
    return [ev];
  });
}

/** Its name, else its number. */
export const auracastIdentity = (ev: IsmEvent): string => String(ev.name ?? ev.id);

const factsOf = (b: Pick<BleBroadcast, "encrypted" | "standard" | "high">): string[] =>
  [
    b.encrypted === null ? null : b.encrypted ? tr("encrypted, takes a code") : tr("open to everybody"),
    b.standard && b.high ? tr("standard and high quality") : b.high ? tr("high quality") : b.standard ? tr("standard quality") : null,
  ].filter((s): s is string => !!s);

export const auracastFacts = (ev: IsmEvent): string[] =>
  factsOf({ encrypted: typeof ev.encrypted === "boolean" ? ev.encrypted : null, standard: ev.standard === true, high: ev.high === true });

/** What a device's card says of the broadcast it announces. */
export const broadcastFacts = (b: BleBroadcast): string[] => [b.name && tr("broadcast “{name}”", { name: b.name }), ...factsOf(b)].filter((s): s is string => !!s);
