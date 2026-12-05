// Words for what the DECT decoder (dsp/src/dect.rs) returns.
import { tr } from "./i18n.ts";

/** EMC manufacturer codes of class A identities, a selection; the full list is in the
 *  DECT registry. */
const EMC: Record<number, string> = {
  0x2222: "Siemens/Gigaset",
  0x3a89: "Gigaset",
  0x1ea0: "Gigaset",
  0x0290: "Panasonic",
  0x08a0: "Panasonic",
  0x1120: "Motorola",
  0x0b8e: "Philips",
  0x02e0: "Alcatel",
  0x01c0: "Audioline",
};

export function dectMaker(ariClass: number, emc: number): string {
  if (ariClass !== 0) return tr("class {class} identity", { class: String.fromCharCode(65 + ariClass) });
  return EMC[emc] ?? tr("EMC manufacturer {code}", { code: `0x${emc.toString(16).toUpperCase().padStart(4, "0")}` });
}
