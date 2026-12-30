// How the radios receive when they don't sweep: at what rates, tuned where, how loud. Shared by the workers
// (radio-worker.ts) and by the radios themselves, whose Rates say what is their own.

/** How loud some samples are: their RMS and the share of clipped ones. The RMS is on the scale of 8-bit samples (127.5
 *  is full scale) whatever the radio's own are. */
export type Level = { rms: number; clip: number };

/** Level aimed at, RMS: about -16 dBFS, enough above quantisation and far from clipping. */
export const TARGET_RMS = 20;
/** For pulses between long quiet stretches (aircraft, sensors, APRS, DMR, sondes): noise this low leaves them 20 dB
 *  of headroom. */
export const PULSE_RMS = 6;

/** How fast to sample, and where to tune. */
export type Place = { fs: number; centerHz: number };

/** A place, and the level to bring it to. `bursts`: what counts there comes and goes. `filterHz`: how wide the baseband
 *  filter is to be, on a radio that has one to set, where not as the rate has it. */
export type Tuning = Place & { rms: number; bursts: boolean; filterHz?: number };

/** A sample rate, and how far off the middle of the band a narrow target sits at it, away from the DC spike. */
export type Band = { fs: number; offsetHz: number };

/** The rates a radio streams at. DAB and the captures for recognition come with rates of their own. */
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
  vdl2(channels: number[]): Place;
  /** The monitor of devices around a frequency, for a radio that hears more of the band than 2.4 MS/s of it. */
  sense?(freqHz: number): Place;
  /** Analogue video, where not at the place `p` that a radio would take: a recording has the stream it has. */
  picture?(p: Place): Place;
  /** Zigbee and Thread, a stretch of their band at a time: only for a radio whose worker can (hardware-radio.ts), and
   *  that delivers 20 MS/s, four of their channels. */
  stretch?: number;
};

const OFFSET_HZ = 300e3;
/** The decoders' rate: Mode S at 2 MS/s like dump1090, APRS, digital voice, radiosondes and VDL2 at their own rates
 *  decimated from it. */
export const DECODER_FS = 2_000_000;

/** The rates of a radio that streams 2.4 MS/s or more. */
export const WIDE_RATES: Omit<Rates, "max"> = {
  // 5 × 456 kHz: integer decimation all the way down to audio
  fm: { fs: 2_280_000, offsetHz: OFFSET_HZ },
  voice: { fs: 2_280_000, offsetHz: OFFSET_HZ },
  narrow: { fs: 2_000_000, offsetHz: OFFSET_HZ },
  decoder: { fs: DECODER_FS, offsetHz: OFFSET_HZ },
  // tuned 200 kHz below the lowest channel
  vdl2: (channels) => ({ fs: DECODER_FS, centerHz: Math.min(...channels) - 200e3 }),
};

/** Takes the samples of a stream; false: that was enough. */
export type OnData = (iq: Uint8Array) => boolean;

/** Fills `out` with what comes. */
export function filling(out: Uint8Array): OnData {
  let filled = 0;
  return (b) => {
    const n = Math.min(b.length, out.length - filled);
    out.set(b.subarray(0, n), filled);
    filled += n;
    return filled < out.length;
  };
}

/** Bytes of a stream at `fs` in its first 10 ms, which are unsettled after tuning. */
export const settlingBytes = (fs: number) => Math.round(fs * 0.01) * 2;

/** What comes after the first 10 ms of a stream at `fs`. */
export function settled(fs: number, onData: OnData): OnData {
  let skip = settlingBytes(fs);
  return (b) => {
    if (skip > 0) {
      const k = Math.min(skip, b.length);
      b = b.subarray(k);
      skip -= k;
    }
    return onData(b);
  };
}
