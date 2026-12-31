// A recording opened in the app (recordings.ts) as one of the radios: recording-radio.ts plays it. It has no antenna, no gain
// and nothing to plug in, and receives what is in the file.
import { msg } from "../i18n.ts";
import { GSM_SPAN, NARROW, type RadioSpec } from "./spec.ts";

/** Between two rows of its spectrum, ms. */
export const ROW_MS = 50;

export const RECORDING: RadioSpec = {
  name: msg("recording"),
  usb: [],
  file: true,
  features: new Set(["listen", "capture", "track", "sense", "aprs", "dmr", "sonde", "vdl2", "acars", "ais", "dsc", "sarsat", "trails", "galileo", "tv", "dvbs", "meteor", "geosat", "sstv", "safetynet", "aero", "hfdl", "navtex", "fax", "hams", "timecode", "picture", "camera", "airband"]),
  sweep: {
    // every row is the whole recording's band
    software: false,
    minSweeps: 20,
    // most recordings are short, and there is one band to look at
    lookMs: 5_000,
    // its rows average 64 FFTs, as the software sweeps do
    checkDb: 6,
    detectorSweeps: 100,
    fingerprintSweeps: 20,
    spareOrder: 0,
    gainKey: () => "file",
  },
  // longer than a radio's: nothing is missed meanwhile
  capture: { narrow: { ...NARROW, seconds: 3 }, gsmSpan: GSM_SPAN, wide: true, inSession: false },
  maxRecordFs: 0,
  clockSpurs: false,
  antennaPower: null,
};
