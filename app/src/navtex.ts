// NAVTEX heard in a visit: what coast stations broadcast to all ships as text (dsp/src/navtex.rs). Only from the monitor:
// a message lasts for minutes, far longer than the captures of recognition.
import { msg, tr } from "./i18n.ts";
import type { NavtexSummary } from "./radio/protocol.ts";
import { nearest, reaches, type Range } from "./radio/spec.ts";

/** NAVTEX on medium waves, in English and in the language of the country. */
const MEDIUM_HZ = [518e3, 490e3];
/** Where one stream takes in both. The radio's DC spike and the mirror image of either are then off the other. */
const MEDIUM_TUNE_HZ = 540e3;
/** The channels of maritime safety information on short waves (CHANNELS_HZ in navtex.rs), without the one on 26 MHz:
 *  sticks that begin at 24 MHz would offer it alone. */
const SHORT_HZ = [4210e3, 6314e3, 8416.5e3, 12_579e3, 16_806.5e3, 19_680.5e3, 22_376e3];
/** Tuned this far off a channel, a radio has its DC spike out of the way. */
const BESIDE_HZ = 100e3;

/** The frequencies to ask a radio about. */
export const NAVTEX_HZ = [...MEDIUM_HZ, ...SHORT_HZ];

/** A monitor goes on to the next stop after this long without a station: one is recognised in under 4 s. */
export const NAVTEX_QUIET_S = 12;

/** Where a monitor tunes in turn. On medium waves the stations take turns around the clock, so a radio that receives
 *  them stays there; on short waves few send, at hours of their own. */
export function navtexStops(r: Range): number[] {
  if (MEDIUM_HZ.some((hz) => reaches(r, hz))) return [nearest(r, MEDIUM_TUNE_HZ)];
  return SHORT_HZ.filter((hz) => reaches(r, hz)).map((hz) => nearest(r, hz + BESIDE_HZ));
}

/** Times in ms since the epoch. */
export type NavtexMessage = {
  hz: number;
  /** The station's letter, the subject's, and two digits. Null: it was not heard clearly. */
  id: string | null;
  text: string;
  /** When the copy kept here began. */
  at: number;
  /** When the message was last heard. */
  last: number;
  chars: number;
  lost: number;
  /** From its name to its end. */
  whole: boolean;
};

const KEEP = 200;
/** A name stands for the same message this long; receivers on ships don't print it again (M.540: 60 to 72 h). */
const SAME_MS = 72 * 3_600_000;

/** 00 is for what has to be printed every time. */
const named = (m: Pick<NavtexMessage, "id">): m is { id: string } => m.id !== null && !m.id.endsWith("00");
/** One message, perhaps sent again. */
const same = (a: NavtexMessage, b: NavtexMessage) => a.hz === b.hz && a.id === b.id && (a.at === b.at || (named(a) && Math.abs(a.last - b.last) < SAME_MS));
/** Whether the copy from before stays: it is whole, or has more of the text. Of two as good, the new one is kept. */
const better = (old: NavtexMessage, now: NavtexMessage) => (old.whole !== now.whole ? old.whole : old.whole ? old.lost < now.lost : old.chars - old.lost > now.chars - now.lost);

/** Two lists as one, the latest first. */
export function joinNavtex(old: NavtexMessage[], now: NavtexMessage[]): NavtexMessage[] {
  const out = [...old];
  for (const m of now) {
    const i = out.findIndex((x) => same(x, m));
    if (i < 0) out.push(m);
    else out[i] = { ...(better(out[i], m) ? out[i] : m), last: Math.max(out[i].last, m.last) };
  }
  return out.sort((a, b) => b.last - a.last || a.hz - b.hz).slice(0, KEEP);
}

/** Adds what a stream that began at `startedAt` gave so far; the rest may be there already. */
export function addNavtex(old: NavtexMessage[] | undefined, now: NavtexSummary, startedAt: number): NavtexMessage[] {
  const ms = (t: number) => Math.round(startedAt + t * 1000);
  return joinNavtex(old ?? [], now.messages.map((m) => ({ hz: m.hz, id: m.id, text: m.text, at: ms(m.at_s), last: ms(m.last_s), chars: m.chars, lost: m.lost, whole: m.whole })));
}

/** What the second letter of a name says (IMO NAVTEX Manual, 5.3). */
const SUBJECTS: Record<string, string> = {
  A: msg("navigational warning"),
  B: msg("weather warning"),
  C: msg("ice report"),
  D: msg("search and rescue"),
  E: msg("weather forecast"),
  F: msg("pilots and vessel traffic"),
  G: msg("AIS service"),
  H: "LORAN",
  J: msg("satellite navigation"),
  K: msg("navigation aids"),
  L: msg("navigational warning"),
  Z: msg("no messages"),
};

/** What a subject's letter stands for. */
export const subjectOf = (letter: string): string | null => (SUBJECTS[letter] ? tr(SUBJECTS[letter]) : null);

export const navtexSubject = (id: string | null): string | null => (id ? subjectOf(id[1]) : null);

/** Those that no ship may turn off, and that are about lives: search and rescue, piracy, tsunamis. */
export const isRescue = (id: string | null): boolean => id?.[1] === "D";

const SLOT_MS = 600_000;
/** When the station with a message's letter has its ten minutes next, by the table of the IMO NAVTEX Manual: A at 0:00
 *  UTC, each letter ten minutes after the one before, and all again after four hours. Null on short waves, which have no
 *  such order. */
export function nextTurn(m: Pick<NavtexMessage, "hz" | "id">, now: number): number | null {
  const n = (m.id?.charCodeAt(0) ?? 0) - 65;
  if (!MEDIUM_HZ.includes(m.hz) || n < 0 || n > 23) return null;
  const round = 24 * SLOT_MS;
  const t = Math.floor(now / round) * round + n * SLOT_MS;
  return t > now ? t : t + round;
}
