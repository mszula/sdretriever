// What software-radio.ts needs from a radio that has no hardware sweep. Such a radio is added by writing a
// SoftwareRadio beside its driver (rtlsdr-tuner.ts, airspy-tuner.ts) and a worker of one line that runs it: the sweep,
// the captures, listening and the decoders are the same for all of them.
import type { Range } from "./spec.ts";

/** How loud some samples are: their RMS and the share of clipped ones. The RMS is on the scale of 8-bit samples (127.5
 *  is full scale) whatever the radio's own are. */
export type Level = { rms: number; clip: number };

/** One step of the sweep: IQ in the radio's own format, how many bytes of it came over USB, and its level if it was
 *  asked for. */
export type Step = { iq: Uint8Array | Float32Array; bytes: number; level: Level | null };

/** A sample rate, and how far off the middle of the band a narrow target sits at it, away from the DC spike. */
export type Band = { fs: number; offsetHz: number };

/** The rates a radio streams at. DAB, the monitor of devices and the captures for recognition come with rates of their
 *  own. */
export type Rates = {
  /** The highest it delivers without dropping samples. */
  max: number;
  /** Listening to broadcast FM: a multiple of 456 kHz, which FM decimates evenly down to audio. */
  fm: Band;
  /** Listening to everything narrower. */
  voice: Band;
  /** Long narrow captures (VOR), decimated in WASM as they come: a multiple of 125 kHz. */
  narrow: Band;
  /** The decoders of one channel. */
  decoder: Band;
  /** VDL2, all of the region's channels in one stream. */
  vdl2(channels: number[]): { fs: number; centerHz: number };
};

const OFFSET_HZ = 300e3;
/** The decoders' rate (as on HackRF): Mode S at 2 MS/s like dump1090 on the same sticks, APRS, digital voice, radiosondes and
 *  VDL2 at their own rates decimated from it. */
export const DECODER_FS = 2_000_000;

/** The rates of a radio that streams 2.4 MS/s or more. */
export const WIDE_RATES: Omit<Rates, "max"> = {
  // 5 × 456 kHz: integer decimation all the way down to audio, as on HackRF
  fm: { fs: 2_280_000, offsetHz: OFFSET_HZ },
  voice: { fs: 2_280_000, offsetHz: OFFSET_HZ },
  narrow: { fs: 2_000_000, offsetHz: OFFSET_HZ },
  decoder: { fs: DECODER_FS, offsetHz: OFFSET_HZ },
  // tuned 200 kHz below the lowest channel, as on HackRF
  vdl2: (channels) => ({ fs: DECODER_FS, centerHz: Math.min(...channels) - 200e3 }),
};

/** A radio's gain as the app counts it, dB. */
export type GainScale = {
  /** The steps it goes in, and the top one. */
  step: number;
  max: number;
  /** Where the automatic sweep starts. Its rows are brought to the levels this gain gives, so the map's scale and the
   *  detector's history stay put whatever gain a step ran at. */
  reference: number;
  /** The automatic sweep goes no higher. */
  sweepMax: number;
  /** Captures, listening and decoders go no higher. */
  streamMax: number;
  /** For samples so fine that a stream needs no more gain however quiet it is: the RMS past which it takes less. */
  enoughRms?: number;
};

/** A kind of radio without a hardware sweep. */
export type SoftwareRadio = {
  /** What it is called in messages about trouble. */
  label: string;
  rates: Rates;
  gain: GainScale;
  /** Row bins of its sweep at most this wide, Hz. */
  maxBinHz: number;
  /** Its bulk transfers while it streams: how large, and how many queued so that its buffer never overflows between
   *  two of them. */
  transfer: { bytes: number; queued: number };
  /** Makes an opened USB device ready. */
  open(usb: USBDevice): Promise<Tuner>;
};

/** An open radio. Each call ends in time: with a result, an error, or Stalled when the radio does not answer (see
 *  `deadline`). */
export interface Tuner {
  /** The model, and what else it says about itself. */
  readonly name: string;
  readonly detail: string;
  readonly range: Range;
  /** Points of the sweep's FFT. */
  readonly fft: number;

  /** Sets it up for the sweep; the rate its steps are sampled at. */
  startSweep(): Promise<number>;
  /** Samples at `fs` from now on, for probes and streams. */
  setRate(fs: number): Promise<void>;
  setGain(db: number): Promise<void>;
  /** Tunes to `hz`, or as near as it can: returns where the middle of its samples really is. */
  tune(hz: number): Promise<number>;
  /** A step of the sweep where it is tuned, without what still comes from before; null: too little came, the step has
   *  to be taken again. */
  readStep(measure: boolean): Promise<Step | null>;

  /** Throws away what it has buffered: before the probes, and before a stream. */
  flush(): Promise<void>;
  /** The level at the gain just set, from a few hundredths of a second. */
  probe(): Promise<Level>;
  /** For samples finer than 8 bits: chooses what a stream is multiplied by to come out at `target` RMS at the gain
   *  set. With `bursts` it is the noise that comes out there, whatever is on the air in this moment, unless that would
   *  not fit. */
  fit?(target: number, bursts: boolean): Promise<void>;
  /** That factor, dB: how much louder a stream is than the sweep at the same gain. */
  readonly scaledDb: number;
  /** A transfer of a stream as u8 IQ around 127.5 at the rate set. Gets every transfer in order: a conversion may carry
   *  something over from one to the next. May give nothing (samples from before the radio settled). */
  convert(raw: DataView): Uint8Array;
  /** Of such samples, in the stream since the last flush: the share clipped in the radio itself, and how far the
   *  loudest would be over full scale in 8 bits, dB. */
  clipped?(): number;
  overDb?(): number;

  close(): Promise<void>;
}

// A step (retune and a read) takes tens of milliseconds. WebUSB transfers have no timeout of their own, so a
// radio that stops streaming (pulled out, or taken over by another program) would keep everything waiting forever.
export const STEP_TIMEOUT_MS = 3000;

export class Stalled extends Error {
  constructor() {
    super("stopped responding");
  }
}

/** `p`, or a Stalled error once it has taken longer than `ms`. */
export function deadline<T>(p: Promise<T>, ms = STEP_TIMEOUT_MS): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(new Stalled()), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

/** The level of u8 IQ around 127.5. */
export function level(iq: Uint8Array): Level {
  let sum = 0;
  let clip = 0;
  for (let i = 0; i < iq.length; i++) {
    const v = iq[i] - 127.5;
    sum += v * v;
    if (iq[i] === 0 || iq[i] === 255) clip++;
  }
  const n = Math.max(1, iq.length);
  return { rms: Math.sqrt(sum / n), clip: clip / n };
}
