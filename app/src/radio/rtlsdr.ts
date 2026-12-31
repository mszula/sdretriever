// RTL-SDR sticks as the app sees them. The USB driver is a package (@jtarrio/webrtlsdr) that rtlsdr.worker.ts runs.
import { RTL_USB_FILTERS } from "./rtlsdr-ids.ts";
import { DIRECT_OR_CONVERTER, SOFTWARE_SWEEP, type RadioSpec } from "./spec.ts";

export const RTLSDR: RadioSpec = {
  name: "RTL-SDR",
  usb: RTL_USB_FILTERS,
  // every decoder runs at 2–2.4 MS/s, within what the stick delivers; IQ recording only for narrow signals (maxRecordFs)
  features: new Set(["listen", "capture", "record", "track", "sense", "aprs", "dmr", "sonde", "vdl2", "acars", "ais", "dsc", "sarsat", "trails", "hydrogen", "galileo", "meteor", "geosat", "sstv", "safetynet", "aero", "hfdl", "navtex", "fax", "hams", "picture", "dvbt", "dvbs"]),
  sweep: SOFTWARE_SWEEP,
  capture: {
    // 2.28 MS/s (5 × 456 kHz, so FM decimates evenly); the RTL2832U filter leaves about ±0.9 MHz of it usable
    narrow: { sampleRate: 2_280_000, seconds: 1.5, span: 1.2e6 },
    gsmSpan: 1.0e6,
    wide: false,
    // what the stick was made for (rtl2832-dvbt.ts)
    dvbt: true,
    inSession: true,
  },
  maxRecordFs: 2.56e6,
  clockSpurs: false,
  // a bias tee on GPIO 0 (as librtlsdr's rtlsdr_set_bias_tee): 4.5 V on RTL-SDR Blog sticks, most others have none
  antennaPower: { volts: 4.5, someModels: true },
  // a V3 says nothing of itself that other sticks don't
  shortWaves: DIRECT_OR_CONVERTER,
};
