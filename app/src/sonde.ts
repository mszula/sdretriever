// Radiosondes and radio amateurs' balloons in words (dsp/src/sonde.rs).
import { tr } from "./i18n.ts";
import type { Sonde } from "./radio/protocol.ts";

/** Radiosondes fly on 400–406 MHz (meteorological aids). */
export const sondeRange = (hz: number) => hz >= 400e6 && hz <= 406.1e6;

/** Radio amateurs' balloons send in their bands, mostly around 434 MHz. */
export const balloonRange = (hz: number) => [[144e6, 148e6], [420e6, 450e6], [902e6, 928e6]].some(([lo, hi]) => hz >= lo && hz <= hi);

/** "DFM-17 12345678". Before the app knew other makes, all it saved were RS41. */
export const sondeName = (s: Pick<Sonde, "serial"> & Partial<Pick<Sonde, "kind" | "model">>) => `${s.model ?? s.kind ?? "RS41"} ${s.serial}`;

/** The same with what it is; a name is all the journal keeps. */
export const titleOf = (name: string) => (/^(?:Horus|Wenet) /.test(name) ? tr("Balloon {name}", { name }) : tr("Radiosonde {name}", { name }));
export const sondeTitle = (s: Sonde) => titleOf(sondeName(s));
