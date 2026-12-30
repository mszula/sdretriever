// Weather charts that coast stations send to ships on short waves (dsp/src/fax.rs). Only from the monitor: a chart comes
// for ten minutes, far longer than the captures of recognition.
import type { FaxSummary } from "./radio/protocol.ts";
import type { Range } from "./radio/spec.ts";
import { stopsOver } from "./radio/stops.ts";

/** The middles of the stations' channels, Hz, from the bottom up: NOAA's list of the world's schedules (Worldwide Marine
 *  Radiofacsimile Broadcast Schedules, 2023). A carrier for sideband is 1.9 kHz below. */
export const FAX_HZ = [
  2054, 2618.5, 2628, 3585, 3622.5, 3855, 4199.75, 4228, 4235, 4274, 4298, 4317.9, 4322, 4346, 4416, 4482.9, 4610, 5100, 5336, 5755,
  5857.5, 6340.5, 6445.5, 6915.1, 7395, 7433.5, 7535, 7795, 7880, 7908.8, 8040, 8106.9, 8412.5, 8459, 8503.9, 8658, 8677, 8682, 8696,
  9110, 9165, 9982.5, 10_130, 10_555, 11_030, 11_086.5, 11_090, 12_412.5, 12_629.25, 12_750, 12_786, 12_789.9, 13_074, 13_570,
  13_882.5, 13_920, 13_988.5, 15_615, 16_135, 16_826.25, 16_907.5, 16_971, 17_146.4, 17_151.2, 18_060, 20_469, 22_527, 22_559.6,
].map((khz) => khz * 1e3);

/** Around here the waves carry far by day and by night. */
const FIRST_HZ = 8e6;
/** Half of a channel. */
const HALF_HZ = 2e3;

/** Where a monitor tunes in turn, for a radio that takes in `widthHz`, the stop most likely to have something first. */
export const faxStops = (r: Range, widthHz = Number.POSITIVE_INFINITY): number[] => stopsOver(FAX_HZ.map((hz) => [hz - HALF_HZ, hz + HALF_HZ]), r, widthHz, FIRST_HZ);

/** A chart that was missed the beginning of is recognised in under 15 s. */
const QUIET_S = 20;
/** Stations send one chart after another, with a pause between them. */
const AFTER_S = 120;

/** How long a monitor stays at a stop without a station. */
export const faxQuietS = (s: FaxSummary): number => (s.pictures.length ? AFTER_S : QUIET_S);
