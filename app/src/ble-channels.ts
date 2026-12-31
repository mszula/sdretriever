// Where Bluetooth LE advertises: on three channels, and since Bluetooth 5 an advertisement may go on on any of the
// other 37, which only a wide capture hears (dsp/src/ble.rs `scan`).
import type { BleReport } from "./radio/protocol.ts";

const ADVERTISING = [37, 38, 39];
/** Of a capture of 20 MHz, how far from its middle a channel still lies whole within it. */
const HALF_HZ = 9e6;

/** A channel's frequency by its index. */
export const bleChannelHz = (ch: number): number => (ch === 37 ? 2402 : ch === 38 ? 2426 : ch === 39 ? 2480 : ch <= 10 ? 2404 + 2 * ch : 2406 + 2 * ch) * 1e6;

/** The middle of the wide capture that hears how a report's advertisements go on: it keeps the channel they were heard
 *  on, for the ones that come next, and has as many of those they pointed to as fit. null: they point nowhere, or the
 *  report has what follows already. */
export function followHz(r: Pick<BleReport, "channels" | "follows">): number | null {
  const next = (r.follows ?? []).map(bleChannelHz);
  if (!next.length || r.channels.some((ch) => !ADVERTISING.includes(ch))) return null;
  const from = bleChannelHz(r.channels[0]);
  const held = (c: number) => next.filter((hz) => Math.abs(hz - c) <= HALF_HZ).length;
  // on odd megahertz the radio's own spike in the middle falls between two channels; within the band, there is more to hear
  const middles = [];
  for (let c = from - HALF_HZ; c <= from + HALF_HZ; c += 2e6) if (c >= 2411e6 && c <= 2471e6) middles.push(c);
  return middles.reduce((best, c) => (held(c) > held(best) ? c : best));
}

/** A report from such a capture on top of the one before it. */
export function mergeBle<T extends BleReport>(old: T, next: T): T {
  const again = new Set(next.devices.map((d) => d.address));
  // the numbers of its radios go on after the new ones'
  const kept = old.devices.filter((d) => !again.has(d.address)).map((d) => ({ ...d, radio: d.radio + next.radios }));
  const devices = [...next.devices, ...kept];
  return {
    ...next,
    packets: old.packets + next.packets,
    channels: [...new Set([...old.channels, ...next.channels])].sort((a, b) => a - b),
    devices,
    radios: new Set(devices.map((d) => d.radio)).size,
  };
}
