// Bluetooth Classic connections in 2.4 GHz (dsp/src/btc.rs) as device messages of the shape rtl_433's have, and in
// words: headphones, cars, keyboards and the phones and computers they are connected to. One entry a connection (a
// piconet), told apart by a part of the address of the device that runs it. What they send stays unread.
import { tr, trn } from "./i18n.ts";
import type { BtcPiconet, BtcReport, IsmEvent } from "./radio/protocol.ts";

const BTC = "Bluetooth Classic";

export const isBtc = (ev: IsmEvent) => ev.model === BTC;

/** Bluetooth's channel 0–78 as a frequency, MHz. */
const channelMhz = (ch: number) => 2402 + ch;

/** The connections of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function btcEvents(r: BtcReport, at = 0): IsmEvent[] {
  return r.piconets.map((p) => {
    const ev: IsmEvent = {
      model: BTC,
      at_s: at + p.first_s,
      id: p.lap.toString(16).toUpperCase().padStart(6, "0"),
      freq: channelMhz(p.channels[0] ?? 39),
      snr: Math.round(p.snr_db),
      channels: p.channels.join(" "),
    };
    // what this stretch did not say leaves no field, so that an earlier one's stays
    if (p.uap !== null) ev.uap = p.uap.toString(16).toUpperCase().padStart(2, "0");
    if (p.kind) ev.use = p.kind;
    return ev;
  });
}

const channels = (ev: IsmEvent) => String(ev.channels ?? "").split(" ").filter(Boolean).map(Number);

/** From what says most about a connection to what says least: between two songs, headphones are idle. */
const USES: BtcPiconet["kind"][] = ["call", "stream", "data", "idle"];

/** A connection's messages merge: it hops, so every stretch adds channels. */
export function mergeBtc(old: IsmEvent, ev: IsmEvent): IsmEvent {
  const both = [...new Set([...channels(old), ...channels(ev)])].sort((a, b) => a - b);
  const use = USES.find((u) => u === old.use || u === ev.use);
  return { ...old, ...ev, channels: both.join(" "), ...(use ? { use } : {}) };
}

/** "…5A:4C:21:F0": the part of the address that is on the air, with the byte its headers gave away. */
export const btcIdentity = (ev: IsmEvent): string => `…${[ev.uap, ...String(ev.id).match(/../g)!].filter(Boolean).join(":")}`;

function useText(use: unknown): string | null {
  switch (use) {
    case "call":
      return tr("voice call");
    case "stream":
      return tr("long packets, like music or a file");
    case "data":
      return tr("data");
    case "idle":
      return tr("connected, nothing to send");
    default:
      return null;
  }
}

export function btcFacts(ev: IsmEvent): string[] {
  const n = channels(ev).length;
  return [useText(ev.use), n > 0 && trn(n, "heard on {n} channel", "heard on {n} channels")].filter((s): s is string => !!s);
}
