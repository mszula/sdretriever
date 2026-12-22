// Digital selective calling on VHF channel 70 (dsp/src/dsc.rs): which ships and coast stations call whom, kept over
// captures. Never a distress position or time: the decoder does not read them.
import { tr } from "./i18n.ts";
import type { DscCall, DscReport } from "./radio/protocol.ts";

/** Calls heard here, each with when it was last heard (ms) and how many captures heard it. */
export type DscHeard = { calls: (DscCall & { seen: number; count: number })[]; at: number };

const KEEP = 30;

const callKey = (c: DscCall) => [c.from, c.to, c.format, c.category, c.telecommand, c.channel].join("|");

/** Adds a capture's calls to what was heard here before; the same call again only moves its time. */
export function mergeDsc(old: DscHeard | undefined, r: DscReport, now: number): DscHeard {
  const by = new Map((old?.calls ?? []).map((c) => [callKey(c), c]));
  for (const c of r.calls) {
    const k = callKey(c);
    by.set(k, { ...c, count: (by.get(k)?.count ?? 0) + 1, seen: Math.round(now - Math.max(0, r.seconds - c.at_s) * 1000) });
  }
  return { calls: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, KEEP), at: now };
}

/** A ship's MMSI as it is, a coast station's (00 in front) said so. */
export const station = (mmsi: string) => (mmsi.startsWith("00") ? tr("coast station {mmsi}", { mmsi }) : mmsi);

const CATEGORY: Record<number, () => string> = { 108: () => tr("safety"), 110: () => tr("urgency"), 112: () => tr("distress") };

/** "→ 211999902, channel 72", "all ships, safety, channel 16". */
export function dscFacts(c: DscCall): string[] {
  const to =
    c.format === 112 ? tr("distress alert") : c.format === 116 ? tr("all ships") : c.format === 102 ? tr("ships in an area") : c.to && `→ ${station(c.to)}`;
  return [
    to,
    c.category !== null && CATEGORY[c.category]?.(),
    c.telecommand === 118 && tr("test"),
    c.channel !== null && tr("channel {ch}", { ch: c.channel }),
  ].filter((v): v is string => !!v);
}
