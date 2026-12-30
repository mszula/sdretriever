// The control channel of an analogue trunked network (dsp/src/mpt1327.rs): its system number and the channels it sent
// calls to, kept over captures. The numbers of the radios never leave the decoder.
import { tr, trn } from "./i18n.ts";
import type { MptReport } from "./radio/protocol.ts";

export type TrunkHeard = { system: number; channels: number[]; at: number };

export function mergeTrunk(old: TrunkHeard | undefined, r: MptReport, now: number): TrunkHeard {
  const before = old?.system === r.system ? old.channels : [];
  return { system: r.system, channels: [...new Set([...before, ...r.channels])].sort((a, b) => a - b), at: now };
}

/** The channels a line names, the rest counted. */
const SHOWN = 12;

/** "calls on channels 112, 118, 121", or that it was waiting. */
export function trunkFacts(t: TrunkHeard): string {
  if (!t.channels.length) return tr("no call while listening");
  const list = t.channels.slice(0, SHOWN).join(", ") + (t.channels.length > SHOWN ? "…" : "");
  return trn(t.channels.length, "calls on channel {list}", "calls on channels {list}", { list });
}
