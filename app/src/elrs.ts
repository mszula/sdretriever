// ExpressLRS links (dsp/src/elrs.rs) as device messages of the shape rtl_433's have, and in words. There is nothing that
// names a link here on purpose: with that number somebody could take the aircraft over.
import { tr } from "./i18n.ts";
import type { ElrsLink, ElrsReport, IsmEvent } from "./radio/protocol.ts";

const ELRS = "ExpressLRS";

export const isElrs = (ev: IsmEvent) => ev.model === ELRS;

/** The links of a capture or a monitor stretch, told apart by their rate as ExpressLRS calls it. `at` adds the stretch's
 *  start (s). */
export function elrsEvents(r: ElrsReport, at = 0): IsmEvent[] {
  return r.links.map((l) => ({
    model: ELRS,
    at_s: at + l.first_s,
    id: `${l.packets_per_s} Hz${l.bytes > 8 ? " Full" : ""}`,
    version: l.version,
    snr: Math.round(l.snr_db),
    packets: l.packets,
    ...(l.telemetry === null ? {} : { telemetry: l.telemetry }),
  }));
}

/** How far from a channel's middle a packet reaches, Hz. */
const HALF_HZ = 250e3;

/** When a link was on the air within `halfHz` of `freqHz`, seconds in the stretch. */
export const elrsSpans = (l: ElrsLink, freqHz: number, halfHz: number): [number, number][] =>
  l.heard.filter(([, hz]) => Math.abs(hz - freqHz) < halfHz + HALF_HZ).map(([t]) => [t, t + l.packet_s]);

/** The same packets for the search for LoRa, which leaves them out (`known` of `lora_scan`): from and to, s, and between
 *  which frequencies, Hz from the centre. */
export const elrsKnown = (r: ElrsReport | null, centerHz: number): Float64Array =>
  Float64Array.from((r?.links ?? []).flatMap((l) => l.heard.flatMap(([t, hz]) => [t, t + l.packet_s, hz - centerHz - 1.2 * HALF_HZ, hz - centerHz + 1.2 * HALF_HZ])));

/** How often the aircraft answers comes only now and then. */
export const mergeElrs = (old: IsmEvent, ev: IsmEvent): IsmEvent => ({ ...("telemetry" in old ? { telemetry: old.telemetry } : {}), ...ev });

export const elrsIdentity = (ev: IsmEvent): string => String(ev.id);

export function elrsFacts(ev: IsmEvent): string[] {
  const n = ev.telemetry;
  return [
    tr("remote control of a drone or a model"),
    tr("version {n}", { n: String(ev.version) }),
    typeof n === "number" && (n > 0 ? tr("telemetry in 1 packet of {n}", { n }) : tr("no telemetry")),
  ].filter((s): s is string => !!s);
}
