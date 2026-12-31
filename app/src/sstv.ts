// Pictures that radio amateurs and the space station send as sound, received in a visit (SSTV, dsp/src/sstv.rs). Only from
// the monitor: a picture takes from half a minute to several, far longer than the captures of recognition. The pictures that
// come between the letters of MFSK (dsp/src/mfsk.rs), while it is listened to, are kept with them.
import { formatFreq } from "./bands.ts";
import { bandName } from "./hams.ts";
import type { SstvShown } from "./radio/protocol.ts";
import { nearest, reaches, type Range } from "./radio/spec.ts";

/** Where they are sent on each band (CHANNELS in sstv.rs), in the order a monitor goes through them. 145.8 MHz is the space
 *  station's. */
const BANDS: number[][] = [[144.5e6, 145.5e6, 145.8e6], [14.232e6], [21.34e6], [28.68e6], [7.043e6, 7.168e6], [3.733e6, 3.845e6], [433.4e6]];

/** The frequencies to ask a radio about. */
export const SSTV_HZ = BANDS.flat();

/** Where a radio has its DC spike out of the way. */
export const BESIDE_HZ = 100e3;
/** Between several channels it tunes this far off their middle: the mirror image of one is then beside the other. */
const OFF_MIDDLE_HZ = 10e3;

/** A monitor goes on to the next stop after this long without a picture: one that has begun is known by its pulses. */
export const SSTV_QUIET_S = 15;

/** Where a monitor tunes in turn: a stop for each band, or for as much of it as a radio takes in (`widthHz`). */
export function sstvStops(r: Range, widthHz = Number.POSITIVE_INFINITY): number[] {
  const stops: number[][] = [];
  for (const band of BANDS) {
    let stop: number[] = [];
    for (const hz of band.filter((hz) => reaches(r, hz))) {
      if (stop.length && hz - stop[0] <= widthHz) stop.push(hz);
      else stops.push((stop = [hz]));
    }
  }
  return stops.map((s) => nearest(r, s.length > 1 ? (s[0] + s[s.length - 1]) / 2 + OFF_MIDDLE_HZ : s[0] + BESIDE_HZ));
}

/** "2 m", with the frequency where a band has several stops. */
export function stopName(hz: number, stops: number[]): string {
  const name = bandName(hz);
  return stops.some((s) => s !== hz && bandName(s) === name) ? `${name} (${formatFreq(hz, 1)})` : name;
}

/** Times in ms since the epoch: when it began, and when its last row came. */
export type SstvPicture = {
  at: number;
  last: number;
  hz: number;
  mode: string;
  /** A JPEG as a data URL, `rows` high. */
  image: string;
  width: number;
  rows: number;
};

const KEEP = 24;
/** Fewer rows show nothing. */
export const MIN_ROWS = 16;

/** The same one, perhaps from before it ended. The dial of single sideband is measured anew as more of it comes. */
const same = (a: SstvPicture, b: SstvPicture) => Math.abs(a.at - b.at) < 5000 && Math.abs(a.hz - b.hz) < 3000;

/** Two lists as one, the latest first. */
export function joinSstv(old: SstvPicture[], now: SstvPicture[]): SstvPicture[] {
  const out = [...old];
  for (const p of now) {
    const i = out.findIndex((o) => same(o, p));
    if (i < 0) out.push(p);
    else if (p.rows >= out[i].rows) out[i] = p;
  }
  return out.sort((a, b) => b.at - a.at).slice(0, KEEP);
}

/** A picture of a stream that began at `startedAt`, with `rows` drawn of it. */
export const received = (p: SstvShown, startedAt: number, seconds: number, rows: number): Omit<SstvPicture, "image"> => ({
  at: Math.round(startedAt + p.at_s * 1000), last: Math.round(startedAt + seconds * 1000), hz: p.hz, mode: p.mode, width: p.width, rows,
});
