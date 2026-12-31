// Words for what rtl_433 and our own decoders of small devices report; the readings' are in readings.ts.
import { auracastFacts, auracastIdentity, isAuracast } from "./auracast.ts";
import { btcFacts, btcIdentity, isBtc } from "./btc.ts";
import { droneFacts, droneName, droneOf, isDrone } from "./drones.ts";
import { gliderFacts, gliderIdentity, isGlider } from "./gliders.ts";
import { num, tr, trn } from "./i18n.ts";
import { isLora, loraFacts, loraIdentity, loraModel, mergeMessage } from "./lora.ts";
import { isMeter, meterFacts, meterIdentity, meterModel } from "./meters.ts";
import { PULSES } from "./pulses.ts";
import { readingText } from "./readings.ts";
import type { IsmDevice, IsmEvent } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";
import { elrsFacts, elrsIdentity, isElrs } from "./elrs.ts";
import { isSigfox, sigfoxFacts, sigfoxIdentity } from "./sigfox.ts";
import { isWpan, wpanFacts, wpanIdentity, wpanModel } from "./zigbee.ts";
import { isZwave, zwaveFacts, zwaveIdentity } from "./zwave.ts";

/** Fields that describe the reception or the message itself, not the device. */
const META = new Set(["time", "model", "id", "channel", "mic", "mod", "freq", "freq1", "freq2", "rssi", "snr", "noise", "at_s", "protocol", "subtype"]);

const isPulses = (ev: IsmEvent) => ev.model === PULSES;

/** What the device is: rtl_433's model name, or a transmitter none of its decoders knows. */
export function ismModel(ev: IsmEvent): string {
  if (isLora(ev)) return loraModel(ev);
  if (isMeter(ev)) return meterModel(ev);
  if (isWpan(ev)) return wpanModel(ev);
  if (isDrone(ev)) return droneName(droneOf(ev));
  if (isZwave(ev) || isBtc(ev) || isAuracast(ev) || isGlider(ev)) return ev.model;
  return isPulses(ev) ? tr("Unrecognised transmitter") : ev.model;
}

/** How an unrecognised transmitter sends its bits: OOK or FSK, the coding and its timings. */
function coding(ev: IsmEvent): string {
  const [kind, ...rest] = String(ev.modulation).split("_");
  const short = num(Number(ev.short_us), 0);
  const long = num(Number(ev.long_us ?? 0), 0);
  switch (rest.join("_")) {
    case "PWM":
      return tr("{kind}, pulse width {short}/{long} µs", { kind, short, long });
    case "PPM":
      return tr("{kind}, gap length {short}/{long} µs", { kind, short, long });
    case "PCM":
      return tr("{kind}, NRZ, {short} µs per bit", { kind, short });
    case "MC_ZEROBIT":
      return tr("{kind}, Manchester code, {short} µs", { kind, short });
    default:
      return kind;
  }
}

/** The device's readings, one phrase each; for an unrecognised transmitter, how it transmits. */
export function ismFacts(ev: IsmEvent, home: { lat: number; lon: number } | null = null): string[] {
  if (isLora(ev)) return loraFacts(ev, home);
  if (isMeter(ev)) return meterFacts(ev);
  if (isWpan(ev)) return wpanFacts(ev);
  if (isZwave(ev)) return zwaveFacts(ev);
  if (isSigfox(ev)) return sigfoxFacts(ev);
  if (isElrs(ev)) return elrsFacts(ev);
  if (isBtc(ev)) return btcFacts(ev);
  if (isAuracast(ev)) return auracastFacts(ev);
  if (isDrone(ev)) return droneFacts(droneOf(ev), home);
  if (isGlider(ev)) return gliderFacts(ev, home);
  if (isPulses(ev)) {
    const changes = Number(ev.variants ?? 1) > 1;
    return [
      coding(ev),
      trn(Number(ev.bits), "{n} bit", "{n} bits"),
      changes ? tr("different every time") : Number(ev.repeats) > 1 ? trn(Number(ev.repeats), "{n} copy in a row", "{n} copies in a row") : null,
    ].filter((s): s is string => !!s);
  }
  const out: string[] = [];
  for (const [k, v] of Object.entries(ev)) {
    if (META.has(k) || v === null || v === undefined) continue;
    const text = readingText(k, v);
    if (text) out.push(text);
  }
  return out;
}

/** "id 191, channel 2"; an unrecognised transmitter's fixed code, which is what tells it apart. */
export function ismIdentity(ev: IsmEvent): string {
  if (isLora(ev)) return loraIdentity(ev);
  if (isMeter(ev)) return meterIdentity(ev);
  if (isWpan(ev)) return wpanIdentity(ev);
  if (isZwave(ev)) return zwaveIdentity(ev);
  if (isSigfox(ev)) return sigfoxIdentity(ev);
  if (isElrs(ev)) return elrsIdentity(ev);
  if (isBtc(ev)) return btcIdentity(ev);
  if (isAuracast(ev)) return auracastIdentity(ev);
  // its name has it
  if (isDrone(ev)) return "";
  if (isGlider(ev)) return gliderIdentity(ev);
  if (isPulses(ev)) return Number(ev.variants ?? 1) > 1 ? "" : tr("code {value}", { value: String(ev.code) });
  return [ev.id !== undefined ? `id ${ev.id}` : null, ev.channel !== undefined ? tr("channel {channel}", { channel: String(ev.channel) }) : null]
    .filter(Boolean)
    .join(", ");
}

/** A capture's device messages: the ones for the signal's own card, and the ones heard beside it. Zigbee, Bluetooth
 *  Classic, Wi-Fi and Bluetooth LE share their channels, so what a capture in 2.4 GHz heard of them goes on the card
 *  only of a signal that is that very thing, and otherwise straight to its page. Audio broadcasts and drones always do:
 *  they change channels, and Bluetooth LE's card has a list of its own. */
export function cardAndBeside(events: IsmEvent[] | null | undefined, cls: string): { card: IsmEvent[] | null; beside: IsmEvent[] } {
  const own = (ev: IsmEvent) => (isWpan(ev) ? cls === "wpan" : isBtc(ev) ? cls === "btc" : !isAuracast(ev) && !isDrone(ev));
  const card = events?.filter(own) ?? [];
  return { card: card.length ? card : null, beside: events?.filter((ev) => !own(ev)) ?? [] };
}

/** Shown with the aircraft, or with Wi-Fi and Bluetooth, and not among the devices. */
export const hasOwnPage = (ev: IsmEvent) => isGlider(ev) || isBtc(ev) || isAuracast(ev) || isDrone(ev);

export type HeardDevice = { entry?: Entry; d: IsmDevice };

/** Every device once, as last heard, the latest first: from signals' cards and `beside` them (monitoring started from
 *  a page, saved or going on). */
export function heardDevices(entries: Entry[], beside: IsmDevice[]): HeardDevice[] {
  const by = new Map<string, HeardDevice>();
  const all: HeardDevice[] = [...entries.flatMap((entry) => (entry.identity?.ism?.devices ?? []).map((d) => ({ entry, d }))), ...beside.map((d) => ({ d }))];
  for (const x of all) {
    const o = by.get(x.d.key);
    // a node's name may be in an older message than its latest reading; a card to open comes from either
    if (!o) by.set(x.d.key, x);
    else if (o.d.last < x.d.last) by.set(x.d.key, { entry: x.entry ?? o.entry, d: { ...x.d, message: mergeMessage(o.d.message, x.d.message) } });
    else by.set(x.d.key, { entry: o.entry ?? x.entry, d: { ...o.d, message: mergeMessage(x.d.message, o.d.message) } });
  }
  return [...by.values()].sort((a, b) => b.d.last - a.d.last);
}
