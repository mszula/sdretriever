// What a decoder read out of a signal against what a later capture only guesses from its looks. Many transmitters
// are heard for a moment now and then, and others share their channel, so a capture that catches only noise, or a
// neighbour's burst, says nothing about them.
import { PULSES } from "./pulses.ts";
import type { Classification, IsmDevice } from "./radio/protocol.ts";

/** From here up a decoder stands behind the answer: a check that held, or a cell or station that gave its identity.
 *  Looks and bare synchronisation patterns stay at 0.9 or below (dsp/src/classify.rs). */
export const DECODED = 0.95;

/** How long that outweighs guesses. After it, whatever the captures say now is the better answer. */
export const CONFIRMED_KEEP_MS = 7 * 86_400_000;

type Earlier = Classification & {
  at: number;
  confirmed?: number;
  ism?: { devices: Pick<IsmDevice, "message">[] };
};

/** When a decoder last stood behind this identity; null when none did. */
export function confirmedAt(old: Earlier): number | null {
  if (old.confidence < DECODED) return null;
  // bursts of a transmitter that no decoder knows are not a reading, however often they came
  if (old.class === "ism_device" && old.ism?.devices.length && old.ism.devices.every((d) => d.message.model === PULSES)) return null;
  return old.confirmed ?? old.at;
}

/** Whether the earlier answer stays although a new capture says something else. */
export function outweighs(old: Earlier, c: Classification, now: number): boolean {
  const at = confirmedAt(old);
  return at !== null && c.confidence < DECODED && now - at <= CONFIRMED_KEEP_MS;
}

/** Whether a new capture's answer takes the place of the earlier one. `version`: RECOGNITION_VERSION. A raised version
 *  judges the looks again, not what a decoder read: a guess replaced every confirmed signal once, and its devices
 *  and cells went with it. */
export function replaces(old: (Earlier & { v?: number }) | undefined, c: Classification, now: number, version: number): boolean {
  if (!old) return true;
  if (outweighs(old, c, now)) return false;
  return old.v !== version || c.confidence >= old.confidence - 0.15 || now - old.at > 3_600_000;
}
