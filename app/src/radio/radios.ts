// The radios the app knows, by kind. A new one is registered here and nowhere else: its declaration (a RadioSpec in its
// driver module) and its worker.
import { AIRSPY, HYDRASDR } from "./airspy.ts";
import { AIRSPYHF } from "./airspyhf.ts";
import { HACKRF, LNA_STEPS } from "./hackrf.ts";
import type { RadioId } from "./protocol.ts";
import { RECORDING } from "./recording.ts";
import { RTLSDR } from "./rtlsdr.ts";
import { SOFTWARE_FROM_HZ, type RadioSpec } from "./spec.ts";

/** A radio's declaration, and how to start its worker. The worker is not in the driver module because the worker imports
 *  that one: its bundle would have to contain itself. Vite bundles a worker only when `new Worker(new URL(…))` is
 *  written out like this. */
type Radio = RadioSpec & { worker: () => Worker };

/** The kind is the id of the first radio of its kind (RadioId), so it is saved with everything the radio finds: never
 *  rename one. */
export const RADIOS = {
  hackrf: { ...HACKRF, worker: () => new Worker(new URL("./hackrf.worker.ts", import.meta.url), { type: "module" }) },
  rtlsdr: { ...RTLSDR, worker: () => new Worker(new URL("./rtlsdr.worker.ts", import.meta.url), { type: "module" }) },
  airspy: { ...AIRSPY, worker: () => new Worker(new URL("./airspy.worker.ts", import.meta.url), { type: "module" }) },
  airspyhf: { ...AIRSPYHF, worker: () => new Worker(new URL("./airspyhf.worker.ts", import.meta.url), { type: "module" }) },
  hydrasdr: { ...HYDRASDR, worker: () => new Worker(new URL("./hydrasdr.worker.ts", import.meta.url), { type: "module" }) },
  // a file opened in the app
  recording: { ...RECORDING, worker: () => new Worker(new URL("./recording.worker.ts", import.meta.url), { type: "module" }) },
} satisfies Record<string, Radio>;

export type RadioKind = keyof typeof RADIOS;

export const RADIO_KINDS = Object.keys(RADIOS) as RadioKind[];

/** ?demo: a synthetic HackRF. Its worker makes up what that one sends over USB, and the rest of the app takes it for a
 *  real one. */
export const DEMO: { kind: RadioKind; worker: () => Worker } = {
  kind: "hackrf",
  worker: () => new Worker(new URL("./demo.worker.ts", import.meta.url), { type: "module" }),
};

/** The radio that goes without saying: a signal is taken for its own when nothing tells which radio heard it, and the
 *  lists name only the others. */
export const DEFAULT_RADIO: RadioKind = "hackrf";

/** The kind of a USB device: of those that have its ids the one its product string names, or else the first; null when it
 *  is none of the radios. */
export function kindOf(d: Pick<USBDevice, "vendorId" | "productId"> & { productName?: string | null }): RadioKind | null {
  const has = (f: USBDeviceFilter) => f.vendorId === d.vendorId && f.productId === d.productId;
  const kinds = RADIO_KINDS.filter((k) => RADIOS[k].usb.some(has));
  return kinds.find((k) => RADIOS[k].product?.test(d.productName ?? "")) ?? kinds[0] ?? null;
}

/** A connected radio, as it says it is once it opens (`maxHz` is 0 until then). */
type Connected = { kind: RadioKind; minHz: number; maxHz: number; lna?: readonly number[] };

/** Where the whole band begins for these radios together, Hz: at the lowest that one of them sweeps. */
export function sweepsFrom(radios: Connected[]): number {
  const from = radios.filter((r) => r.maxHz).map((r) => (RADIOS[r.kind].sweep.software ? Math.max(SOFTWARE_FROM_HZ, r.minHz) : r.minHz));
  return from.length ? Math.min(...from) : SOFTWARE_FROM_HZ;
}

/** The steps to offer for the gain of the LNA, dB. The radios share the setting and each takes its own step nearest to it,
 *  so these are the steps of the one that has the most: each of them does something. */
export function lnaSteps(radios: Connected[]): readonly number[] {
  const steps = radios.map((r) => r.lna ?? RADIOS[r.kind].lna).filter((s) => s !== undefined);
  return steps.sort((a, b) => b.length - a.length)[0] ?? LNA_STEPS;
}

/** The kind of a radio from its id alone ("rtlsdr" for "rtlsdr-2"), as it may not be connected now; null when it is no
 *  radio's id. */
export function kindOfId(id: RadioId): RadioKind | null {
  const kind = id.replace(/-\d+$/, "");
  return RADIO_KINDS.find((k) => k === kind) ?? null;
}
