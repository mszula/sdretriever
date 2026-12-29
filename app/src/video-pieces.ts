// The sweep makes several signals of one analogue video transmitter. In a TV channel the channel puts them together; outside,
// for a camera's FM or a console, this does.
import type { Entry } from "./signals.ts";

/** How far apart the pieces' measures of where the transmitter is may be, Hz: each is recognised by a capture of its own,
 *  and the middle of FM comes out a little different in each. A vision carrier is a line. */
const FM_APART_HZ = 3e6;
const AM_APART_HZ = 300e3;

/** Whether both are pieces of one transmitter outside the TV channels. */
export function sameVideo(a: Entry, b: Entry): boolean {
  const [x, y] = [a.identity, b.identity];
  if (!x?.video || !y?.video || x.class !== y.class || a.radio !== b.radio || x.channelHz !== undefined || y.channelHz !== undefined) return false;
  return Math.abs((x.freqHz ?? a.s.freq) - (y.freqHz ?? b.s.freq)) < (x.class === "fm_video" ? FM_APART_HZ : AM_APART_HZ);
}
