// Texts read while they are listened to (dsp/src/written.rs): radioteletype (RTTY) of weather services and radio amateurs,
// Morse, PSK31, MFSK and the calls of stations that link themselves (ALE).
import type { WrittenKind, WrittenText } from "./radio/protocol.ts";

/** Where the German weather service sends text for ships on long and short waves, the middle between its two tones. */
export const TELETYPE_HZ = [147.3e3, 4583e3, 7646e3, 10_100.8e3, 11_039e3, 14_467.3e3];
/** The dial is this far below, so that both tones are in the middle of the upper sideband. */
export const TELETYPE_DIAL_HZ = -1500;
/** Where radio amateurs' beacons around the world take turns, ten seconds each (NCDXF/IARU International Beacon Project). */
export const BEACONS_HZ = [14.1e6, 18.11e6, 21.15e6, 24.93e6, 28.2e6];
/** Where radio amateurs type to each other in PSK31, dials in the upper sideband. On 40 m and 15 m two places are in use. */
export const PSK_DIAL_HZ = [3580e3, 7040e3, 7070e3, 10_142e3, 14_070e3, 18_097e3, 21_070e3, 21_080e3, 24_920e3, 28_120e3];

/** Where radio amateurs' stations call each other by themselves (ALE), dials in the upper sideband: the channels of the HFN
 *  net that are the same all over the world (hflink.com/channels). */
export const ALE_DIAL_HZ = [3596e3, 7102e3, 10_145.5e3, 14_109e3, 18_106e3, 21_096e3, 24_926e3, 28_146e3];

/** Where Shortwave Radiogram, a programme of texts and pictures in MFSK, is broadcast in AM a few times a week: stations in
 *  North America (WRMI, WINB) that are heard far away. */
export const RADIOGRAM_HZ = [5850e3, 7780e3, 9265e3, 9955e3, 15_770e3];

/** Times in ms since the epoch. */
export type TeletypeText = {
  /** What it was sent in; radioteletype when it isn't there. */
  kind?: WrittenKind;
  /** The middle between the station's tones to 100 Hz, or its only tone to 10 Hz; in ALE the dial's place to 100 Hz, and of a
   *  broadcast its carrier. */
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
/** A station drifts, and others are at least so far from it. */
const APART_HZ = 20;

/** What a text was sent in, by its name. */
export const kindOf = (t: Pick<TeletypeText, "kind" | "baud">) =>
  ({ rtty: "RTTY", morse: "Morse", psk: t.baud > 40 ? "PSK63" : "PSK31", ale: "ALE", mfsk: `MFSK${Math.round(t.baud / 7.8125) * 8}` })[t.kind ?? "rtty"];

/** How many words a minute that many dots a second are. */
export const wordsAMinute = (baud: number) => Math.round(1.2 * baud);

/** Two lists as one, the latest first. */
export function joinTeletype(old: TeletypeText[], now: TeletypeText[]): TeletypeText[] {
  const all = new Map(old.map((t) => [`${t.hz}|${t.at}`, t]));
  for (const t of now) {
    const have = all.get(`${t.hz}|${t.at}`);
    if (!have || have.last <= t.last) all.set(`${t.hz}|${t.at}`, t);
  }
  return [...all.values()].sort((a, b) => b.at - a.at || a.hz - b.hz).slice(0, KEEP);
}

/** Adds a text as it stands, begun `at`; the list as it was when there is nothing to add yet. */
export function addTeletype<T extends TeletypeText[] | undefined>(old: T, t: WrittenText, hz: number, at: number, now: number): TeletypeText[] | T {
  if (t.text.length < SHORT) return old;
  const step = t.kind === "morse" || t.kind === "psk" ? 10 : 100;
  const place = old?.find((o) => o.at === at && Math.abs(o.hz - hz) < Math.max(step, APART_HZ))?.hz ?? Math.round(hz / step) * step;
  const kind = t.kind === "rtty" ? {} : { kind: t.kind };
  return joinTeletype(old ?? [], [{ ...kind, hz: place, text: t.text, at, last: now, baud: t.baud, shift: t.shift_hz, lost: t.lost }]);
}

/** The end of a text, for one line; in ALE the latest transmission. */
export function lastWords({ kind, text }: Pick<WrittenText, "kind" | "text">, chars = 60): string {
  const line = (kind === "ale" ? text.slice(text.lastIndexOf("\n") + 1) : text).replace(/\s+/g, " ").trim();
  return line.length <= chars ? line : `…${line.slice(-chars)}`;
}
