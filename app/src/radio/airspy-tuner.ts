// Airspy R2, Airspy Mini and HydraSDR RFOne for software-radio.ts.
import { AIRSPY_GAIN_STEPS, Airspy, rawLevel } from "./airspy.ts";
import { FloatTuner } from "./float-tuner.ts";
import { WIDE_RATES } from "./reception.ts";
import type { SoftwareRadio } from "./tuner.ts";

/** The app keeps one tuner gain for the software-swept radios: dB as on an RTL-SDR, 0–50 over the linearity steps. */
const MAX_GAIN = 50;
const airspyStep = (db: number) => Math.round((Math.max(0, Math.min(MAX_GAIN, db)) / MAX_GAIN) * (AIRSPY_GAIN_STEPS - 1));

export const AIRSPY_RADIO: SoftwareRadio = {
  label: "Airspy",
  // of the slowest of their rates (R2 and RFOne: 2.5 MS/s, Mini: 3 MS/s): the fast ones would cost a worker several times
  // as much for bands no decoder uses
  rates: { ...WIDE_RATES, max: 2_500_000 },
  // about a linearity step each; where to stop goes by the RTL-SDR's R820T, a sibling of the tuner in these
  gain: { step: 2.5, max: MAX_GAIN, reference: 30, sweepMax: 40, streamMax: 37.5 },
  maxBinHz: Number.POSITIVE_INFINITY,
  transfer: { bytes: 262_144, queued: 6 }, // 22 ms each at 3 MS/s
  async open(usb) {
    const a = await Airspy.open(usb);
    return new FloatTuner({
      name: a.model,
      detail: a.firmware,
      // The makers say from 24 MHz, but at the rates of streams the centre gets no lower than 26.4 MHz (setFrequency).
      // What is 0.4 MHz below it is still well inside their band.
      range: { minHz: 26e6, maxHz: 1800e6 },
      driver: a,
      sweepFs: Math.max(...a.sampleRates),
      fineHz: 10e3,
      settle: 65_536,
      block: 65_536,
      rateFor: (fs) => Math.min(...a.sampleRates.filter((r) => r >= fs)),
      setGain: (db) => a.setGain(airspyStep(db)),
      tune: (hz) => a.setFrequency(hz),
      level: rawLevel,
      // a HydraSDR, also one with Airspy's USB id, has none here
      antennaPower: a.biasTee ? (on) => a.setRfBias(on) : undefined,
    });
  },
};

export const HYDRASDR_RADIO: SoftwareRadio = { ...AIRSPY_RADIO, label: "HydraSDR" };
