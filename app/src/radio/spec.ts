// What a kind of radio says about itself. Each driver module declares one RadioSpec and radios.ts registers it. The
// rest of the app asks these fields what a radio can do and how it behaves, never which model it is.
import type { ScanSettings } from "./protocol.ts";

/** Where a radio can tune, Hz; `gap`: a stretch in the middle where it cannot. */
export type Range = { minHz: number; maxHz: number; gap?: [number, number] };

/** How a radio whose tuner starts above the short waves gets them: "direct", the antenna straight into its converter
 *  (an RTL-SDR Blog V3, with its tuner off), or through a converter before it that adds this many Hz. */
export type ShortWaves = "direct" | number;

/** What the converters that are sold add, Hz. */
const CONVERTERS: readonly ShortWaves[] = [100e6, 120e6, 125e6];

/** What comes through a converter, Hz. Nothing else does, so a radio behind one hears only this. */
export const CONVERTED: Range = { minHz: 0.5e6, maxHz: 60e6 };

/** The ways to short waves of a radio that takes any converter, and of one that also samples them itself. */
export const BY_CONVERTER = CONVERTERS;
export const DIRECT_OR_CONVERTER: readonly ShortWaves[] = ["direct", ...CONVERTERS];

export const inGap = ({ gap }: Range, hz: number): boolean => gap !== undefined && hz > gap[0] && hz < gap[1];

export const reaches = (r: Range, hz: number): boolean => hz >= r.minHz && hz <= r.maxHz && !inGap(r, hz);

/** Where to tune to have `hz` off the middle of the band, away from the DC spike: `by` below it, or above where the radio
 *  cannot tune below (nothing tunes below 0 Hz). */
export const aside = (r: Range, hz: number, by: number): number => (hz < by || inGap(r, hz - by) ? hz + by : hz - by);

/** The nearest frequency to `hz` that the radio receives. */
export function nearest(r: Range, hz: number): number {
  const [a, b] = r.gap ?? [0, 0];
  if (inGap(r, hz)) return hz - a < b - hz ? a : b;
  return Math.min(r.maxHz, Math.max(r.minHz, hz));
}

/** What none of the radios receives, Hz, from the bottom up. */
export function unreached(ranges: Range[]): [number, number][] {
  const parts = ranges.flatMap(({ minHz, maxHz, gap }) => (gap ? [[minHz, gap[0]], [gap[1], maxHz]] : [[minHz, maxHz]])).sort((a, b) => a[0] - b[0]);
  const out: [number, number][] = [];
  let top = 0;
  for (const [lo, hi] of parts) {
    if (lo > top) out.push([top, lo]);
    top = Math.max(top, hi);
  }
  return [...out, [top, Number.POSITIVE_INFINITY]];
}

/** The step nearest to `db`, the higher of two as near. */
export const nearestStep = (steps: readonly number[], db: number): number =>
  steps.reduce((a, b) => (Math.abs(b - db) <= Math.abs(a - db) ? b : a));

/** Why a radio does not sweep, however often it is asked to. */
export class CannotSweep extends Error {}

/** What a radio can be asked to do besides sweeping. "tv": watch a DVB-T2 multiplex live, which takes a stream of a
 *  TV channel's elementary rate (64/7 MS/s for 8 MHz). "dvbt": the same for DVB-T alone, received by a demodulator in the
 *  radio itself. "dvbs": the same for a DVB-S or DVB-S2 carrier that fits in 2.4 MS/s. "meteor": follow a Meteor-M pass for its pictures. "geosat": receive a weather satellite that stays over
 *  one place. "picture": show an analogue TV channel, in black and white where the stream is narrower than the channel.
 *  "camera": show the video that drones and wireless cameras send in FM, which takes a stream as wide as all of it.
 *  "airband": listen to every channel of 118–137 MHz at once, which takes 20 MS/s. */
export type Feature = "listen" | "capture" | "record" | "track" | "sense" | "aprs" | "dmr" | "sonde" | "vdl2" | "acars" | "hfdl" | "aero" | "ais" | "dsc" | "sarsat" | "trails" | "hydrogen" | "galileo" | "tv" | "dvbt" | "dvbs" | "meteor" | "geosat" | "timecode" | "navtex" | "safetynet" | "fax" | "hams" | "sstv" | "picture" | "camera" | "airband";

export type RadioSpec = {
  /** What it is called until it opens and says which model it is. */
  name: string;
  /** The USB ids it comes with. */
  usb: USBDeviceFilter[];
  /** Not a device but a file (recording.ts): nobody can connect it, and it receives nothing outside its band. */
  file?: true;
  /** What its USB product string says, for a radio that shares an id with another kind: it goes first where this fits, and
   *  the one registered earlier where it doesn't. */
  product?: RegExp;
  features: ReadonlySet<Feature>;
  sweep: SweepSpec;
  capture: CaptureSpec;
  /** The widest signal it takes in, Hz, where its band is narrower than what the app plays or records otherwise: DAB
   *  (1.5 MHz) needs more than some radios stream. */
  maxWidthHz?: number;
  /** The fastest IQ recording it makes (recordingPlan picks 2.28, 8 or 20 MS/s by the signal's width, or the rate of
   *  narrow captures where even the first is too fast). */
  maxRecordFs: number;
  /** Its own clock shows in the sweep, as narrow steady lines on multiples of 10 MHz. The detector marks such lines
   *  (`clock_spur`); on a radio without them they are transmitters (a station on 90.0 MHz), not to be hidden or put
   *  last. The lines that move with the tuning are found on any radio (`ownLine` in recognition.ts). */
  clockSpurs: boolean;
  /** The steps of its LNA, dB, where the settings have one for it (`HackrfGains`). A model with others says so when it
   *  opens. */
  lna?: readonly number[];
  /** DC it puts on its antenna socket when asked (a bias tee); null when it has none. */
  antennaPower: AntennaPower | null;
  /** The ways it may get short waves, for a model that doesn't have them by itself: the user says what is there. */
  shortWaves?: readonly ShortWaves[];
};

/** Power over the coax, for an active antenna or an amplifier at the antenna. It is switched off whenever the radio
 *  opens, and comes on only when the user asks. */
export type AntennaPower = {
  /** What it gives, about. */
  volts: number;
  /** Only some models of this kind have it; on the others the switch does nothing. */
  someModels?: boolean;
};

/** How a radio sweeps, and what its sweeps are worth. */
export type SweepSpec = {
  /** Sweeps in software, retuning step by step: slow, so its progress is worth showing. */
  software: boolean;
  /** Whole sweeps before its signals are looked for, and before a round of recognition. */
  minSweeps: number;
  /** How long it looks around before each round of recognition, besides `minSweeps`. */
  lookMs: number;
  /** Peak above the floor a detection needs before recognition spends a capture on it. */
  checkDb: number;
  /** How many of the last sweeps the detector looks at. */
  detectorSweeps: number;
  /** How many sweeps without the antenna make a fingerprint. */
  fingerprintSweeps: number;
  /** For things that hold a radio for long (listening, decoding): the one whose sweep is missed least, with the lowest
   *  number, goes first. */
  spareOrder: number;
  /** The gain it sweeps at with these settings, as a part of its fingerprint's key: a fingerprint only fits the gain it
   *  was recorded at. The keys are saved, so what this gives for the same settings has to stay the same. */
  gainKey(s: ScanSettings): string;
};

/** How a radio captures for recognition. */
export type CaptureSpec = {
  /** Captures shared by the narrow candidates within `span`. */
  narrow: { sampleRate: number; seconds: number; span: number };
  /** How far their middle moves off a target that sits on it, Hz, for the DC spike: 250 kHz unless said otherwise. */
  shiftHz?: number;
  /** The span of the GSM carriers in one capture. */
  gsmSpan: number;
  /** Wideband captures (20 MS/s OFDM, TV, LTE, Wi-Fi). */
  wide: boolean;
  /** Its own demodulator tells what DVB-T multiplexes there are, on a radio too slow to record one. */
  dvbt?: true;
  /** Takes a capture in the middle of a session, which goes on after it (an IQ recording while listening). */
  inSession: boolean;
};

/** Where software sweeps begin at the lowest, Hz: nobody has tried them below, on the radios that tune there. */
export const SOFTWARE_FROM_HZ = 1e6;

/** A software sweep: its rows already average ~128 FFTs per step on RTL-SDR (Airspy 64, HF+ 128). */
export const SOFTWARE_SWEEP: SweepSpec = {
  software: true,
  // one sweep is enough to start recognising, later ones tell steady transmitters from bursts
  minSweeps: 1,
  // a single pass takes as long as it is
  lookMs: 0,
  // whatever the detector finds (6 dB over the floor and up) is there
  checkDb: 6,
  detectorSweeps: 20,
  fingerprintSweeps: 3,
  spareOrder: 0,
  // the app keeps one tuner gain for all of them
  gainKey: (s) => `${s.rtlGain ?? "agc"}`,
};

/** Narrow captures and the GSM span of a radio with sample rate to spare: 4.56 MS/s is 10 × 456 kHz, so FM decimates
 *  evenly. */
export const NARROW: CaptureSpec["narrow"] = { sampleRate: 4_560_000, seconds: 1.5, span: 2.0e6 };
export const GSM_SPAN = 1.4e6;
