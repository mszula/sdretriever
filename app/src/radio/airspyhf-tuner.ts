// Airspy HF+ for software-radio.ts.
import { AIRSPYHF_RANGE, AirspyHf, hfLevel } from "./airspyhf.ts";
import { FloatTuner } from "./float-tuner.ts";
import type { SoftwareRadio } from "./tuner.ts";

const MAX_GAIN = 48; // no attenuation
const WIDE_FS = 912_000; // 2 × 456 kHz
/** 9 × 48 kHz, the rate the narrow decoders work at: at 456 kS/s, which they don't divide evenly, DMR gets bits wrong. */
const NARROW_FS = 432_000;
/** Off the DC spike, and as far from the band's edges as it can be. */
const OFFSET_HZ = 110e3;
/** VDL2 channels are 25 kHz apart: tuned at least this far from each, the DC spike is outside them. */
const CLEAR_HZ = 25e3;

export const AIRSPYHF_RADIO: SoftwareRadio = {
  label: "Airspy HF+",
  rates: {
    max: WIDE_FS,
    fm: { fs: WIDE_FS, offsetHz: 200e3 },
    voice: { fs: NARROW_FS, offsetHz: OFFSET_HZ },
    narrow: { fs: 500_000, offsetHz: OFFSET_HZ },
    decoder: { fs: NARROW_FS, offsetHz: OFFSET_HZ },
    // among the channels, near their middle: beside them the farthest would be outside the band
    vdl2(channels) {
      const middle = (Math.min(...channels) + Math.max(...channels)) / 2;
      const spots = channels.flatMap((c) => [c - CLEAR_HZ, c + CLEAR_HZ]).filter((f) => channels.every((c) => Math.abs(f - c) >= CLEAR_HZ));
      return { fs: WIDE_FS, centerHz: spots.sort((a, b) => Math.abs(a - middle) - Math.abs(b - middle))[0] };
    },
  },
  // The gain is an attenuator before the converter, which has range to spare: nothing is attenuated until it is loud.
  gain: { step: 6, max: MAX_GAIN, reference: MAX_GAIN, sweepMax: MAX_GAIN, streamMax: MAX_GAIN, enoughRms: 60 },
  maxBinHz: Number.POSITIVE_INFINITY,
  transfer: { bytes: 65_536, queued: 6 }, // 18 ms each at 912 kS/s
  async open(usb) {
    const a = await AirspyHf.open(usb);
    // low-IF rates before the others: the radio itself rejects the image there
    const rateFor = (fs: number) => {
      const enough = a.sampleRates.filter((r) => r >= fs);
      const low = enough.filter((r) => a.lowIf[a.sampleRates.indexOf(r)]);
      return low.length ? Math.min(...low) : enough.length ? Math.min(...enough) : Math.max(...a.sampleRates);
    };
    return new FloatTuner({
      name: a.model,
      detail: await a.firmware().catch(() => ""),
      range: AIRSPYHF_RANGE,
      driver: a,
      sweepFs: a.sweepRate(),
      fineHz: 5e3,
      settle: 16_384,
      block: 32_768,
      rateFor,
      setGain: (db) => a.setGain(Math.max(0, Math.min(MAX_GAIN, db))),
      tune: (hz) => a.tune(hz),
      level: hfLevel,
    });
  },
};
