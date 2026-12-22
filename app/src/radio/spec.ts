// What a kind of radio says about itself. Each driver module declares one RadioSpec and radios.ts registers it. The
// rest of the app asks these fields what a radio can do and how it behaves, never which model it is.
import type { ScanSettings } from "./protocol.ts";

/** What a radio can be asked to do besides sweeping. */
export type Feature = "listen" | "capture" | "record" | "track" | "sense" | "aprs" | "dmr" | "sonde" | "vdl2" | "acars" | "ais";

export type RadioSpec = {
  /** What it is called until it opens and says which model it is. */
  name: string;
  /** The USB ids it comes with. */
  usb: USBDeviceFilter[];
  features: ReadonlySet<Feature>;
  sweep: SweepSpec;
  capture: CaptureSpec;
  /** The fastest IQ recording it makes (recordingPlan picks 2.28, 8 or 20 MS/s by the signal's width). */
  maxRecordFs: number;
  /** Its own clock shows in the sweep, as narrow steady lines on multiples of 10 MHz. The detector marks such lines
   *  (`clock_spur`); on a radio without them they are transmitters (a station on 90.0 MHz), not to be hidden or put
   *  last. */
  clockSpurs: boolean;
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
  /** The span of the GSM carriers in one capture. */
  gsmSpan: number;
  /** Wideband captures (20 MS/s OFDM, TV, LTE, Wi-Fi). */
  wide: boolean;
  /** Takes a capture in the middle of a session, which goes on after it (an IQ recording while listening). */
  inSession: boolean;
};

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
