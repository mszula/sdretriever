// Signals for the fake HackRF, so that the worker's decoders have something to say: made by the app's own synthesizers
// at the rate the worker receives at and as far off its centre as it tunes.
import type * as Dsp from "../dsp/pkg/sdretriever_dsp.js";
import type { OnAir } from "./fake-hackrf.ts";

export const onAir = (dsp: typeof Dsp): OnAir[] => [
  { centerHz: 100.0e6, fs: 2_280_000, cs8: dsp.synth_fm(2_280_000, 1, Float64Array.of(300e3, 500e3), Uint32Array.of(0, 1), 1) },
  { centerHz: 227.36e6, fs: 2_048_000, cs8: dsp.synth_dab(0, 0, 0, 1.92, 4) },
  { centerHz: 1090e6, fs: 2_000_000, cs8: dsp.synth_adsb(2_000_000, 0, 0, 1, 10, 20, 5) },
  { centerHz: 144.5e6, fs: 2_000_000, cs8: dsp.synth_aprs(2_000_000, 300e3, 0, 3, 10, 20, 3) },
  { centerHz: 439.2e6, fs: 2_000_000, cs8: dsp.synth_dmr(2_000_000, 300e3, 1.5, 2) },
  { centerHz: 402.7e6, fs: 2_000_000, cs8: dsp.synth_rs41(2_000_000, 300e3, 0, 2, 10, 20, 8) },
  { centerHz: 136.525e6, fs: 2_000_000, cs8: dsp.synth_vdl2(2_000_000, 200e3, 0, 2, 7) },
  { centerHz: 131.625e6, fs: 2_000_000, cs8: dsp.synth_acars(2_000_000, 131.625e6, 1, 2.2, 9) },
  { centerHz: 161.7e6, fs: 2_000_000, cs8: dsp.synth_ais(2_000_000, 161.7e6, 0, 3, 10, 20, 6) },
];
