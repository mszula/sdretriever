// Radiosondes in words (dsp/src/sonde.rs).
import type { Sonde } from "./radio/protocol.ts";

/** Radiosondes fly on 400–406 MHz (meteorological aids). */
export const sondeRange = (hz: number) => hz >= 400e6 && hz <= 406.1e6;

/** "DFM-17 12345678". Before the app knew other makes, all it saved were RS41. */
export const sondeName = (s: Pick<Sonde, "serial"> & Partial<Pick<Sonde, "kind" | "model">>) => `${s.model ?? s.kind ?? "RS41"} ${s.serial}`;
