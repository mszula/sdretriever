// Buses and trams that tell the traffic lights ahead that they are coming (dsp/src/r09.rs), as the cards and lists show
// them. The numbers are each town's own: the app cannot say which stop or street a point is.
import { tr, trn } from "./i18n.ts";
import type { Telegram } from "./radio/protocol.ts";

export type TelegramHeard = Omit<Telegram, "at_s"> & { at: number };
/** The latest telegram first; `count`: how many there were in all. */
export type TransportHeard = { telegrams: TelegramHeard[]; count: number; at: number };

/** As many telegrams stay on a card. */
const KEPT = 30;
/** A vehicle may say the same twice at one point, ms. */
const AGAIN_MS = 5000;

const same = (a: TelegramHeard, b: TelegramHeard) => a.point === b.point && a.line === b.line && a.run === b.run && Math.abs(a.at - b.at) < AGAIN_MS;

export function mergeTelegrams(old: TransportHeard | undefined, heard: Telegram[], now: number): TransportHeard {
  let telegrams = old?.telegrams ?? [];
  let count = old?.count ?? 0;
  for (const { at_s: _, ...t } of heard) {
    const x = { ...t, at: now };
    if (telegrams.some((y) => same(x, y))) continue;
    telegrams = [x, ...telegrams].slice(0, KEPT);
    count += 1;
  }
  return { telegrams, count, at: now };
}

/** "Line 17, destination 42", or the point it passed when it says no line. */
export function telegramName(t: TelegramHeard): string {
  if (t.line === null) return tr("Reporting point {n}", { n: t.point });
  return t.destination !== null ? tr("Line {line}, destination {destination}", { line: t.line, destination: t.destination }) : tr("Line {line}", { line: t.line });
}

export function telegramFacts(t: TelegramHeard): string[] {
  return [
    t.line !== null && tr("reporting point {n}", { n: t.point }),
    t.run !== null && tr("run {n}", { n: t.run }),
    t.delay_min > 0 && tr("{n} min late", { n: t.delay_min }),
    t.delay_min < 0 && tr("{n} min early", { n: -t.delay_min }),
    !!t.priority && tr("priority {n}", { n: t.priority }),
  ].filter((x): x is string => !!x);
}

/** "12 telegrams, lines 5, 17". */
export function transportFacts(h: TransportHeard): string {
  const lines = [...new Set(h.telegrams.flatMap((t) => (t.line === null ? [] : [t.line])))].sort((a, b) => a - b);
  return [trn(h.count, "{n} telegram", "{n} telegrams"), lines.length > 0 && trn(lines.length, "line {list}", "lines {list}", { list: lines.join(", ") })].filter(Boolean).join(", ");
}
