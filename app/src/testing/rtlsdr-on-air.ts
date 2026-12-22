// Signals for the fake stick, so that the worker's decoders have something to say: made by the app's own synthesizers
// at the rate the stick samples at and as far off its centre as the worker tunes.
import type * as Dsp from "../dsp/pkg/sdretriever_dsp.js";
import type { OnAir } from "./fake-rtlsdr.ts";

export const onAir = (dsp: typeof Dsp): OnAir[] => [
  { centerHz: 100.0e6, fs: 2_280_000, cs8: dsp.synth_fm(2_280_000, 1, Float64Array.of(300e3, 500e3), Uint32Array.of(0, 1), 1) },
  { centerHz: 91.05e6, fs: 2_280_000, cs8: dsp.synth_fm(2_280_000, 1, Float64Array.of(250e3), Uint32Array.of(1), 2) },
  { centerHz: 144.5e6, fs: 2_000_000, cs8: dsp.synth_aprs(2_000_000, 300e3, 0, 3, 10, 20, 3) },
  { centerHz: 227.36e6, fs: 2_048_000, cs8: dsp.synth_dab(0, 0, 0, 1.92, 4) },
  { centerHz: 1090e6, fs: 2_000_000, cs8: dsp.synth_adsb(2_000_000, 0, 0, 1, 10, 20, 5) },
  { centerHz: 161.7e6, fs: 2_000_000, cs8: dsp.synth_ais(2_000_000, 161.7e6, 0, 3, 10, 20, 6) },
];
