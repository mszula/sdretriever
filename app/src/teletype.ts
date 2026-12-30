// Radioteletype (RTTY) read while it is listened to (dsp/src/rtty.rs): weather services and radio amateurs.
import type { RttyText } from "./radio/protocol.ts";

/** Where the German weather service sends text for ships on long and short waves, the middle between its two tones. */
export const TELETYPE_HZ = [147.3e3, 4583e3, 7646e3, 10_100.8e3, 11_039e3, 14_467.3e3];
/** The dial is this far below, so that both tones are in the middle of the upper sideband. */
export const TELETYPE_DIAL_HZ = -1500;

/** Times in ms since the epoch. */
export type TeletypeText = {
  /** The middle between the station's tones, to 100 Hz. */
  hz: number;
  text: string;
  at: number;
  last: number;
  baud: number;
  shift: number;
  /** Letters that were not clear, `*` in the text. */
  lost: number;
};

const KEEP = 100;
/** A text shorter than this says nothing: the first letters of one to come, or what is left of one that ended. */
const SHORT = 10;

/** Two lists as one, the latest first. */
export function joinTeletype(old: TeletypeText[], now: TeletypeText[]): TeletypeText[] {
  const all = new Map(old.map((t) => [`${t.hz}|${t.at}`, t]));
  for (const t of now) {
    const have = all.get(`${t.hz}|${t.at}`);
    if (!have || have.last <= t.last) all.set(`${t.hz}|${t.at}`, t);
  }
  return [...all.values()].sort((a, b) => b.at - a.at || a.hz - b.hz).slice(0, KEEP);
}

/** Adds a text as it stands, begun `at`; null: there is nothing to add yet. */
export function addTeletype(old: TeletypeText[] | undefined, t: RttyText, hz: number, at: number, now: number): TeletypeText[] | null {
  if (t.text.length < SHORT) return null;
  return joinTeletype(old ?? [], [{ hz: Math.round(hz / 100) * 100, text: t.text, at, last: now, baud: t.baud, shift: t.shift_hz, lost: t.lost }]);
}

/** The end of a text, for one line. */
export function lastWords(text: string, chars = 60): string {
  const line = text.replace(/\s+/g, " ").trim();
  return line.length <= chars ? line : `…${line.slice(-chars)}`;
}
