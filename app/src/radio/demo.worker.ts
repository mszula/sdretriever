// Development stand-in for the HackRF (open the app with ?demo). It synthesises raw RX_SWEEP blocks, so the
// whole pipeline after USB runs for real: the WASM sweep assembler, the detector, the inventory and the UI.
import init, { AcarsListener, AdsbTracker, AeroListener, AeroTransmitter, AirbandDemo, AisListener, AleTransmitter, AprsListener, DabDemo, DmrListener, DrmDemo, DscListener, FaxListener, FaxTransmitter, GalileoDemo, GeosatListener, GeosatTransmitter, HackrfSweep, HamsListener, HfdlListener, HydrogenListener, MeteorListener, MeteorTransmitter, MorseTransmitter, NavtexListener, PictureTransmitter, PskTransmitter, RttyTransmitter, SafetynetListener, SarsatListener, SondeListener, SstvDemo, SstvListener, TimecodeListener, TrailsListener, TvDemo, Vdl2Listener, VoiceListener, WwvTransmitter, fft_size, sweep_range_mhz, synth_adsb, synth_ais, synth_am, synth_dect, synth_fm, synth_ism, synth_remote, synth_tetra, synth_wifi, synth_wifi5, synth_dab, synth_atsc3, synth_dvbs, synth_dvbt, synth_dvbt2, synth_aprs, synth_vor, synth_navaid, synth_hydrogen, synth_gsm, synth_dmr, synth_dfm, synth_rs41, synth_vdl2, synth_lte, synth_lora, synth_nr, synth_nbiot, synth_umts, synth_pager, synth_satellite, synth_voice, synth_fm_voice, synth_called, synth_dme, synth_iridium, synth_gnss, synth_radar, synth_ssb, synth_v2x, synth_cv2x, synth_acars, synth_hfdl, synth_timecode, synth_navtex, synth_safetynet, synth_argos, synth_sarsat, synth_trails, synth_hams, add_ble, add_btc, add_gliders, add_hd_radio, hd_radio_loop_s, add_lora, add_meter, add_meter_n, add_wpan, add_elrs, add_sigfox, add_zwave, synth_dsc, synth_dsc_calls, synth_packet, synth_drm, synth_am_station, synth_fm_video, synth_signed, synth_mpt1327, synth_tetrapol, tv_demo_said, RadiogramTransmitter, synth_horus, synth_wenet, synth_r09 } from "../dsp/pkg/sdretriever_dsp.js";
import { GNSS_BANDS } from "../satellites.ts";
import { trueHz } from "../clock.ts";
import { FAX_HZ } from "../fax.ts";
import { HYDROGEN_HZ } from "../hydrogen.ts";
import { GALILEO_HZ } from "../galileo.ts";
import { evenMinuteIn } from "../hams.ts";
import { dvbsRate, isDvbs } from "../dvbs.ts";
import { msg } from "../i18n.ts";
import { ARGOS } from "../argos.ts";
import { SARSAT_HZ } from "../sarsat.ts";
import { ALE_DIAL_HZ, BEACONS_HZ, PSK_DIAL_HZ, RADIOGRAM_HZ, TELETYPE_DIAL_HZ, TELETYPE_HZ } from "../teletype.ts";
import { WWV_HZ } from "../timecode.ts";
import { SWEEP } from "./hackrf.ts";
import { AIRBAND, AIRBAND_STREAM } from "../airband.ts";
import { AirChain } from "./air-chain.ts";
import { DabChain } from "./dab-chain.ts";
import { DrmChain } from "./drm-chain.ts";
import { TvChain } from "./tv-chain.ts";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { PictureChain, picturePlace } from "./picture-chain.ts";
import { LiveSpectrum } from "./live.ts";
import { Recent } from "./recent.ts";
import { RdsClient } from "./rds-client.ts";
import { scope } from "./scope.ts";
import { faxCharts, geosatPictures, meteorPass, sondesHeard, sstvPictures } from "./sessions.ts";
import { WPAN_STRETCH_S, wpanRange, wpanStretches } from "../zigbee.ts";
import type { AcarsSummary, AeroSummary, Aircraft, AisSummary, AprsHeard, AprsStation, DmrBurst, DmrSummary, DscSummary, FromRadio, GalileoReport, HamsSummary, HfdlSummary, HydrogenProfile, NavtexSummary, SafetynetSummary, SarsatSummary, TimecodeSummary, TrailsNews, Vdl2Summary, VoiceReport, ListenSettings, ScanSettings, ToRadio, WrittenKind } from "./protocol.ts";

type Emitter = {
  mhz: number;
  widthKhz: number;
  db: number;
  /** Chance of being on in a given sweep. */
  duty: number;
};

/** The demo's DVB-T2 multiplexes, each as `synth_dvbt2`'s variant of its index. */
const T2_MUXES = [554e6, 626e6];

// a plausible Polish suburb
const SCENE: Emitter[] = [
  ...[88.4, 89.9, 91.5, 93.7, 96.0, 98.8, 101.3, 102.3, 104.5, 106.8].map((mhz, i) => ({
    mhz,
    widthKhz: 180,
    db: 34 - (i % 4) * 5,
    duty: 1,
  })),
  { mhz: 7.1515, widthKhz: 3, db: 22, duty: 0.7 }, // a radio amateur who talks in single sideband
  { mhz: 9.42, widthKhz: 9, db: 25, duty: 1 }, // an AM broadcaster on short wave, music
  { mhz: 13.81, widthKhz: 10, db: 22, duty: 1 }, // a DRM station on short wave, from far away
  { mhz: 109.3, widthKhz: 25, db: 22, duty: 1 }, // ILS localizer "IDM"
  { mhz: 113.75, widthKhz: 25, db: 26, duty: 1 }, // VOR "DMO"
  { mhz: 332, widthKhz: 25, db: 18, duty: 1 }, // the glide path that goes with "IDM"
  { mhz: 127.6, widthKhz: 10, db: 22, duty: 0.35 },
  { mhz: 131.725, widthKhz: 12, db: 20, duty: 0.2 }, // ACARS
  { mhz: 144.8, widthKhz: 12, db: 24, duty: 0.15 },
  { mhz: 161.975, widthKhz: 20, db: 22, duty: 0.2 }, // AIS, both channels
  { mhz: 162.025, widthKhz: 20, db: 22, duty: 0.2 },
  { mhz: 406.028, widthKhz: 3, db: 24, duty: 0.05 }, // a yacht's EPIRB in its self-test
  { mhz: 156.525, widthKhz: 12, db: 22, duty: 0.15 }, // DSC on channel 70: the ferry calls a yacht, the coast station all ships
  { mhz: 223.936, widthKhz: 1536, db: 24, duty: 1 },
  { mhz: 229.072, widthKhz: 1536, db: 20, duty: 1 },
  { mhz: 425.5, widthKhz: 25, db: 26, duty: 1 },
  { mhz: 425.0125, widthKhz: 25, db: 28, duty: 1 },
  { mhz: 433.92, widthKhz: 150, db: 30, duty: 0.12 },
  { mhz: 433.65, widthKhz: 60, db: 22, duty: 0.08 }, // MeshCore repeater, 62.5 kHz
  { mhz: 433.775, widthKhz: 125, db: 20, duty: 0.05 }, // a radio amateur's weather station, LoRa APRS
  { mhz: 430.5, widthKhz: 20, db: 20, duty: 0.15 }, // a telemetry beacon, packet at 9600 bit/s
  { mhz: 406.037, widthKhz: 3, db: 20, duty: 0.1 }, // the beacon of a ship in distress
  { mhz: 401.65, widthKhz: 8, db: 21, duty: 0.08 }, // a buoy and a stork that report to the satellites of Argos
  { mhz: 446.09375, widthKhz: 12, db: 30, duty: 0.25 }, // PMR446 handhelds, analogue FM with DCS 023
  { mhz: 145.225, widthKhz: 12, db: 24, duty: 0.3 }, // a radio amateurs' FM repeater, CTCSS 88.5 Hz
  { mhz: 159.35, widthKhz: 12, db: 24, duty: 0.3 }, // a taxi company, which calls its cars by tones (ZVEI)
  { mhz: 145.8, widthKhz: 12, db: 22, duty: 0.7 }, // the space station, sending pictures
  { mhz: 456.3, widthKhz: 12, db: 24, duty: 0.6 }, // DMR repeater
  { mhz: 164.2, widthKhz: 10, db: 23, duty: 1 }, // the control channel of a bus company's trunked network
  { mhz: 152.3, widthKhz: 12, db: 23, duty: 0.3 }, // buses and trams asking the traffic lights for green
  { mhz: 442.6, widthKhz: 10, db: 24, duty: 1 }, // the control channel of a TETRAPOL cell
  { mhz: 458.1, widthKhz: 8, db: 23, duty: 0.4 }, // a company's NXDN repeater
  { mhz: 466.2, widthKhz: 6, db: 21, duty: 0.4 }, // dPMR handhelds
  { mhz: 438.55, widthKhz: 8, db: 22, duty: 0.4 }, // a radio amateurs' D-STAR repeater
  { mhz: 439.7, widthKhz: 9, db: 21, duty: 0.4 }, // and their M17 one
  { mhz: 437.6, widthKhz: 1, db: 20, duty: 1 }, // a balloon of theirs, Horus Binary
  { mhz: 444.2, widthKhz: 190, db: 22, duty: 1 }, // and one with a camera, Wenet
  { mhz: 403.0, widthKhz: 12, db: 20, duty: 1 }, // RS41 radiosonde
  { mhz: 405.3, widthKhz: 12, db: 18, duty: 1 }, // DFM-09 radiosonde
  { mhz: 136.975, widthKhz: 20, db: 20, duty: 0.1 }, // VDL2 common signalling channel
  { mhz: 137.25, widthKhz: 8, db: 16, duty: 1 }, // an Orbcomm satellite passing over
  { mhz: 137.9, widthKhz: 120, db: 18, duty: 1 }, // and a Meteor-M weather satellite
  { mhz: 1694.1, widthKhz: 1000, db: 14, duty: 1 }, // a GOES weather satellite in a dish: not one that a Polish suburb sees
  { mhz: 169.8, widthKhz: 12, db: 24, duty: 0.6 }, // pagers, POCSAG at 1200 bit/s (far enough from the gas meter for the sweep to tell them apart)
  { mhz: 169.43125, widthKhz: 8, db: 24, duty: 0.15 }, // gas meter, Wireless M-Bus mode N at 2.4 kbit/s
  { mhz: 153.35, widthKhz: 16, db: 22, duty: 0.6 }, // and FLEX at 1600 symbols/s
  { mhz: 554, widthKhz: 7600, db: 26, duty: 1 },
  { mhz: 575.25, widthKhz: 150, db: 33, duty: 1 }, // an analogue TV channel: its vision carrier, the picture and the sound
  { mhz: 577.5, widthKhz: 6000, db: 19, duty: 1 },
  { mhz: 580.75, widthKhz: 100, db: 24, duty: 1 },
  { mhz: 602, widthKhz: 5800, db: 21, duty: 1 }, // ATSC 3.0
  { mhz: 626, widthKhz: 7600, db: 22, duty: 1 },
  { mhz: 666, widthKhz: 7600, db: 20, duty: 1 }, // an older DVB-T multiplex
  { mhz: 777.76, widthKhz: 9000, db: 26, duty: 1 }, // 5G, band n28
  { mhz: 801, widthKhz: 9000, db: 30, duty: 1 },
  { mhz: 811, widthKhz: 9000, db: 26, duty: 1 },
  { mhz: 868.1, widthKhz: 125, db: 20, duty: 0.03 }, // LoRaWAN sensor, SF7
  { mhz: 868.3, widthKhz: 200, db: 24, duty: 0.06 },
  { mhz: 868.95, widthKhz: 180, db: 20, duty: 0.05 }, // water meter, Wireless M-Bus mode T
  { mhz: 869.525, widthKhz: 250, db: 22, duty: 0.04 }, // Meshtastic nodes, LongFast
  { mhz: 869.85, widthKhz: 60, db: 22, duty: 0.08 }, // Z-Wave, 100 kbit/s (its middle: the edges would join the nodes above)
  { mhz: 921.6, widthKhz: 200, db: 24, duty: 1 }, // the railway's GSM-R, ARFCN 957
  { mhz: 942.6, widthKhz: 4000, db: 28, duty: 1 }, // 3G, band 8
  { mhz: 949.4, widthKhz: 180, db: 24, duty: 1 }, // NB-IoT on a channel of its own
  { mhz: 952.8, widthKhz: 200, db: 30, duty: 1 }, // GSM broadcast carrier, ARFCN 89
  { mhz: 1045, widthKhz: 300, db: 20, duty: 1 }, // the DME beside VOR "DMO": channel 84Y, paired with 113.75 MHz
  { mhz: 1090, widthKhz: 1200, db: 18, duty: 0.3 },
  { mhz: 1200, widthKhz: 1, db: 20, duty: 1 }, // HackRF clock harmonic
  { mhz: 1281, widthKhz: 1050, db: 20, duty: 1 }, // a television repeater of radio amateurs, DVB-S2
  { mhz: 1626.27, widthKhz: 40, db: 18, duty: 0.4 }, // Iridium's ring alert channel
  { mhz: 1842.5, widthKhz: 14000, db: 26, duty: 1 },
  { mhz: 1899.4, widthKhz: 1100, db: 24, duty: 0.8 },
  { mhz: 2406, widthKhz: 1000, db: 22, duty: 0.1 }, // one of the channels the demo's Bluetooth headphones hop over
  { mhz: 2402, widthKhz: 1000, db: 22, duty: 0.1 }, // Bluetooth LE: two audio broadcasts and a drone begin here
  { mhz: 2437, widthKhz: 18000, db: 29, duty: 0.6 }, // more would not fit in 8 bits, and clipping puts false signals beside it
  { mhz: 2462, widthKhz: 18000, db: 28, duty: 0.4 },
  { mhz: 2475, widthKhz: 2000, db: 20, duty: 0.05 }, // Zigbee and Thread, channel 25
  { mhz: 2595, widthKhz: 9000, db: 22, duty: 0.6 }, // LTE TDD, band 38: the uplink subframes are quiet here
  { mhz: 2654, widthKhz: 18000, db: 22, duty: 1 },
  { mhz: 2800, widthKhz: 2000, db: 24, duty: 0.25 }, // the airport's surveillance radar, its beam here every 4.8 s
  { mhz: 3050, widthKhz: 3000, db: 22, duty: 0.4 }, // a harbour's radar, every 2.5 s
  { mhz: 3649.56, widthKhz: 18000, db: 16, duty: 1 }, // 5G, band n78
  { mhz: 4720.4, widthKhz: 1, db: 20, duty: 1 }, // a line of the HackRF's own: a capture, tuned otherwise, does not find it
  { mhz: 5180, widthKhz: 18000, db: 24, duty: 0.5 },
  { mhz: 5740, widthKhz: 14000, db: 22, duty: 1 }, // an FPV drone's camera, analogue video in FM
  { mhz: 5900, widthKhz: 9000, db: 20, duty: 0.3 }, // ITS-G5's control channel: cars, a bus, a tram and a traffic light
  { mhz: 5915, widthKhz: 16500, db: 19, duty: 0.3 }, // C-V2X's channel of 20 MHz: two cars, a lorry and a roadside unit
];

const ready = init();
let timer: ReturnType<typeof setInterval> | null = null;
const rand = Math.random;
const gauss = () => Math.sqrt(-2 * Math.log(rand() + 1e-12)) * Math.cos(2 * Math.PI * rand());

let rdsClient: RdsClient | null = null;

function post(msg: FromRadio, transfer: Transferable[] = []) {
  scope.postMessage(msg, transfer);
}

/** `n` samples of the scene (int8 IQ) as the radio hears it tuned to `centerHz` at `fs`. The noise is as strong in
 *  each sample whatever the rate, as the radio's gain makes it; each emitter stands `db` over it in each bin of an FFT
 *  of `res` points. */
function hear(centerHz: number, fs: number, n: number, res: number, on: Emitter[]): Uint8Array {
  const re = new Float32Array(n);
  const im = new Float32Array(n);
  for (let k = 0; k < n; k++) {
    re[k] = gauss() * 1.6;
    im[k] = gauss() * 1.6;
  }
  for (const e of on) {
    const f = e.mhz * 1e6;
    const w = Math.max(e.widthKhz * 1e3, 1);
    if (Math.abs(f - centerHz) - w / 2 > fs / 2) continue;
    // band-limited noise as a comb of tones with random phases, about two per FFT bin; `db` is the level above
    // the noise in each bin (Hann: coherent gain 0.5, noise gain 0.375 / res)
    const tones = Math.max(1, Math.round(w / (fs / res / 2)));
    const amp = 1.6 * Math.sqrt((0.75 * 10 ** (e.db / 10)) / res);
    for (let t = 0; t < tones; t++) {
      const df = (f - w / 2 + (w * (t + 0.5)) / tones - centerHz) / fs;
      if (Math.abs(df) >= 0.5) continue;
      // the tone turns by the same angle each sample
      const ph = rand() * 2 * Math.PI;
      const [c, sn] = [Math.cos(2 * Math.PI * df), Math.sin(2 * Math.PI * df)];
      let [x, y] = [amp * Math.cos(ph), amp * Math.sin(ph)];
      for (let k = 0; k < n; k++) {
        re[k] += x;
        im[k] += y;
        [x, y] = [x * c - y * sn, x * sn + y * c];
      }
    }
  }
  const out = new Uint8Array(2 * n);
  const clip = (v: number) => (Math.max(-127, Math.min(127, Math.round(v))) + 256) % 256;
  for (let k = 0; k < n; k++) {
    out[2 * k] = clip(re[k]);
    out[2 * k + 1] = clip(im[k]);
  }
  return out;
}

/** One RX_SWEEP block: header + n samples at the end (all the assembler reads). The header is on the radio's scale,
 *  which the assembler moves by the correction (`set_clock`); the scene is heard where that puts it. */
function block(stepHz: number, n: number, on: Emitter[]): Uint8Array {
  const b = new Uint8Array(SWEEP.bytesPerStep);
  b[0] = 0x7f;
  b[1] = 0x7f;
  new DataView(b.buffer).setBigUint64(2, BigInt(stepHz), true);
  b.set(hear(trueHz(stepHz + SWEEP.offsetHz, clockPpm), SWEEP.sampleRate, n, n, on), SWEEP.bytesPerStep - 2 * n);
  return b;
}

// ---------- the clock ----------

/** The demo HackRF's crystal is 12 ppm slow, and `clockPpm` of that is what the app makes up for (ToRadio "clock"),
 *  by tuning to f / (1 + ppm) for f. What is left over shows on the GSM cells and the DAB ensembles, which the clock is
 *  measured on: they come in 12 ppm high until the app knows, and on their channels after. The other synthesisers have
 *  tuning errors of their own, and the scene is heard as if the correction were right, so they behave as they always
 *  have. */
const CRYSTAL_PPM = -12;
let clockPpm = 0;
/** How far up the demo HackRF hears a GSM cell or a DAB ensemble in a capture tuned to `centerHz`: asked for
 *  centerHz / (1 + c), its crystal puts it on centerHz (1 + e) / (1 + c). */
const offClock = (centerHz: number) => centerHz * (1 - (1 + CRYSTAL_PPM * 1e-6) / (1 + clockPpm * 1e-6));
/** synth_dab puts its ensemble this far up by itself, which is the crystal's 12 ppm at 224 MHz: offClock has it. */
const DAB_SYNTH_ERROR_HZ = 2_700;

// ---------- the spectrum outside the sweep ----------
// The sweep stops while the radio does something else; what it receives meanwhile goes to the map and the waterfall,
// as on the HackRF. That is the scene rather than a session's synthetic IQ: each synthesiser has a noise of its own,
// and the scene's is the sweep's.

const live = new LiveSpectrum(post);
const LIVE_MS = 250;
const LIVE_SAMPLES = 4096;
/** LiveSpectrum's FFT. */
const LIVE_RES = 256;
let liveTimer: ReturnType<typeof setInterval> | null = null;

/** A spectrum of what the radio hears at `centerHz` at `fs`. The same noise in each sample spreads over a narrower
 *  band at a lower rate, as more gain would make it: the sweep's rows are at SWEEP.sampleRate. */
function hearLive(centerHz: number, fs: number) {
  if (!live.hasGrid()) return;
  const on = SCENE.filter((e) => rand() < e.duty);
  live.pushCs8(hear(centerHz, fs, LIVE_SAMPLES, LIVE_RES, on), centerHz, fs, 10 * Math.log10(SWEEP.sampleRate / fs), true);
}

/** The grid of a sweep over the whole range at the usual bins, for what the radio hears before it has swept. */
function wholeRange() {
  const [lo, hi] = sweep_range_mhz(1, 6000, 20);
  const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, 100_000), SWEEP.sampleRate);
  const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
  asm.free();
  return grid;
}

/** The last seconds of what a session's transmitters made, as a radio keeps of its stream. */
let recent: Recent | null = null;

/** `cs8` on its way to a session's decoder. */
function aired(cs8: Uint8Array, fs: number, centerHz: number): Uint8Array {
  recent ??= new Recent({ fs, centerHz });
  recent.push(cs8);
  return cs8;
}

/** The sweep pauses for a session tuned to `centerHz` at `fs`; what the radio hears there is shown meanwhile. */
function tuneTo(centerHz: number, fs: number) {
  recent = null;
  if (timer) clearInterval(timer);
  timer = null;
  live.needGrid(wholeRange);
  if (liveTimer) clearInterval(liveTimer);
  hearLive(centerHz, fs);
  liveTimer = setInterval(() => hearLive(centerHz, fs), LIVE_MS);
}

/** A session ended: its spectrum stops, and the sweep comes back if there is one (`resume`): afresh if it was asked
 *  for meanwhile. */
function untune(resume: boolean) {
  if (liveTimer) clearInterval(liveTimer);
  liveTimer = null;
  recent = null;
  // another session that takes over at once (`resume` false) leaves a sweep asked for meanwhile to its own end
  if (!resume || !lastScan) return;
  const fresh = deferred;
  deferred = false;
  void scan(lastScan, !fresh);
}

/** A session holds the radio (its spectrum is on). */
const inSession = () => liveTimer !== null;
/** A sweep was asked for during a session: it waits for its end, as on the HackRF. */
let deferred = false;

/** A capture to the app, and what the radio heard for it to the map and the waterfall. */
function captured(id: number, cs8: Uint8Array, fs: number, centerHz: number, rms: number) {
  hearLive(centerHz, fs);
  post({ type: "capture", id, cs8: cs8.buffer as ArrayBuffer, sampleRate: fs, centerHz, vga: 30, rms, ...(clockPpm && { ppm: clockPpm }) }, [cs8.buffer as ArrayBuffer]);
}

/** A pulse capture with no pulses (dsp/src/radar.rs `Capture::to_bytes`): seconds, overflow, count. */
function noPulses(seconds: number): Uint8Array {
  const b = new Uint8Array(16);
  new DataView(b.buffer).setFloat64(0, seconds, true);
  return b;
}

let lastScan: ScanSettings | null = null;
/** Recognition goes through its list: no sweeps meanwhile. */
let hold = false;
let listenTimer: ReturnType<typeof setInterval> | null = null;

/** Broadcast FM stations of the scene (the only ones the demo can synthesise as IQ). */
const fmStations = () => SCENE.map((e, i) => ({ e, i })).filter(({ e }) => e.widthKhz === 180);
/** The one called POP FM (synth_fm names them by their numbers) sends HD Radio too. */
const hasHd = ({ i }: { i: number }) => i === 1;

/** Where the demo's aircraft fly when the browser gives no position: Warsaw. */
/** The demo gate remote (fixed-code OOK, pressed every 9 s): rtl_433 has no decoder for it, its analyser describes it. */
const REMOTE_HZ = 433.92e6;
const NBIOT_HZ = 949.4e6;
const UMTS_HZ = 942.6e6;
const HORUS_HZ = 437.6e6;
const WENET_HZ = 444.2e6;
const ATV_HZ = 1281e6;
/** The scene's digital voice channels and what they send. */
const VOICES: { hz: number; synth: (fs: number, offsetHz: number, seconds: number, seed: number) => Uint8Array }[] = [
  { hz: 456.3e6, synth: synth_dmr },
  ...([[438.55e6, "D-STAR"], [439.7e6, "M17"], [458.1e6, "NXDN"], [466.2e6, "dPMR"]] as const).map(([hz, mode]) => ({
    hz,
    synth: (fs: number, offsetHz: number, seconds: number, seed: number) => synth_voice(mode, fs, offsetHz, seconds, seed),
  })),
  // no voice, but in the same captures: a radio amateurs' balloon, ten minutes into its flight, as a packet begins
  { hz: HORUS_HZ, synth: (fs, offsetHz, seconds, seed) => synth_horus(fs, offsetHz, 604.8, seconds, sky.lat, sky.lon, seed) },
  { hz: WENET_HZ, synth: (fs, offsetHz, seconds, seed) => synth_wenet(fs, offsetHz, 604.8, seconds, sky.lat, sky.lon, seed) },
  // on either side of that balloon, so that they get into its captures
  { hz: 442.6e6, synth: (fs, offsetHz, seconds, seed) => synth_tetrapol(fs, offsetHz, TETRAPOL_T0, seconds, seed) },
  { hz: 446.09375e6, synth: (fs, offsetHz, seconds, seed) => synth_fm_voice(fs, offsetHz, seconds, 0.1, seconds - 0.1, 0, 23, seed) },
];
const DFM_HZ = 405.3e6;
const DRM_HZ = 13.81e6;
const AM_STATION_HZ = 9.42e6;
/** The dial of the radio amateur who talks below it. */
const SSB_HZ = 7.153e6;
/** The FPV camera's channel (F1 of the usual 5.8 GHz raster). */
const FPV_HZ = 5740e6;
/** The vision carrier of the analogue TV channel, on the lower part of channel 34. */
const ANALOGUE_TV_HZ = 575.25e6;
const ATSC3_HZ = 602e6;
/** Just before the demo meter calls (every 8 s, from the third second on). */
const METER_T0 = 2.8;
/** Just before the demo gas meter calls (every 15 s, from the sixth second on). */
const METER_N_T0 = 5.8;
/** Just before the ferry's call on channel 70 (every 20 s, from the fifth second on). */
const DSC_T0 = 4.9;
/** Just before the telemetry beacon (every 10 s, from the second second on). */
const PACKET_T0 = 1.9;
/** Just before the TETRAPOL cell says who it is (every 2 s). */
const TETRAPOL_T0 = 1.7;
/** Just before a frame of the demo's Z-Wave network (every 5 s, from the second second on). */
const ZWAVE_T0 = 1.8;
const DEMO_SKY = { lat: 52.23, lon: 21.01 };
let sky = DEMO_SKY;
const flightStart = performance.now();
/** Seconds into the demo aircraft's flight (they start over every 20 minutes). */
const flightTime = () => ((performance.now() - flightStart) / 1000) % 1200;

/** Captures of one band made apart, as one; the first is changed. */
function together([cs8, ...more]: Uint8Array[]): Uint8Array {
  const all = new Int8Array(cs8.buffer, cs8.byteOffset, cs8.length);
  for (const m of more) {
    const other = new Int8Array(m.buffer, m.byteOffset, m.length);
    for (let k = 0; k < all.length; k++) all[k] = Math.max(-127, Math.min(127, all[k] + other[k]));
  }
  return cs8;
}

/** A capture: synthetic FM with RDS for the scene's stations in band, Mode S near 1090 MHz, noise elsewhere. */
function capture(id: number, centerHz: number, fs: number, seconds: number, pulses = false) {
  // a pulse capture is the radar's pulses, not IQ: the airport's and the harbour's, or none where there is no radar
  if (pulses) {
    const radar = ([[2800e6, "surveillance"], [3050e6, "marine"]] as const).find(([hz]) => Math.abs(hz - centerHz) < fs / 2);
    captured(id, radar ? synth_radar(radar[1], fs, seconds, id) : noPulses(seconds), fs, centerHz, 0);
    return;
  }
  // the vehicles on 5.9 GHz, in a capture of their channel at its own rate
  if (fs === 10e6 && Math.abs(5900e6 - centerHz) < 1e3) {
    captured(id, synth_v2x(5900e6 - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  if (fs === 20e6 && Math.abs(5915e6 - centerHz) < 1e3) {
    captured(id, synth_cv2x(5915e6 - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // the FPV camera, in a wide capture (the sweep may put its middle a few MHz off)
  if (fs >= 8e6 && Math.abs(FPV_HZ - centerHz) < 6e6) {
    captured(id, synth_fm_video(fs, FPV_HZ - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // a radio amateur in the lower sideband
  if (Math.abs(SSB_HZ - centerHz) < Math.min(fs / 2 - 20e3, Math.abs(AM_STATION_HZ - centerHz))) {
    captured(id, synth_ssb(fs, SSB_HZ - centerHz, true, seconds, id), fs, centerHz, 20);
    return;
  }
  // the amateurs' television repeater
  if (Math.abs(ATV_HZ - centerHz) < fs / 2 - 650e3) {
    captured(id, synth_dvbs(fs, ATV_HZ - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // an AM broadcaster on short wave
  if (Math.abs(AM_STATION_HZ - centerHz) < fs / 2 - 20e3) {
    captured(id, synth_am_station(fs, AM_STATION_HZ - centerHz, seconds, true, id), fs, centerHz, 20);
    return;
  }
  // a DRM broadcaster on short wave
  if (Math.abs(DRM_HZ - centerHz) < fs / 2 - 20e3) {
    captured(id, synth_drm(fs, DRM_HZ - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // the navaids, in the long narrow captures the app asks for in their band
  const navaid = [
    { hz: 113.75e6, radial: 245, ddm: 0, ident: "DMO" },
    { hz: 109.3e6, radial: NaN, ddm: 0.05, ident: "IDM" },
  ].find((n) => Math.abs(n.hz - centerHz) < fs / 2 - 15e3);
  if (navaid && fs === 125_000) {
    const cs8 = synth_vor(fs, navaid.hz - centerHz, seconds, navaid.radial, navaid.ddm, navaid.ident, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  if (Math.abs(332e6 - centerHz) < fs / 2 - 15e3 && fs === 125_000) {
    captured(id, synth_navaid(fs, 332e6 - centerHz, seconds, "gs", -0.2, "", id), fs, centerHz, 20);
    return;
  }
  // a distress beacon's burst, 0.3 s after the capture starts, or several in the minute that the app takes of their band
  if (Math.abs(SARSAT_HZ - centerHz) < Math.min(Math.max(fs / 2 - 100e3, 1e3), Math.abs(DFM_HZ - centerHz))) {
    captured(id, synth_sarsat(fs, centerHz, 3.3, seconds, DISTRESS_AT.lat, DISTRESS_AT.lon), fs, centerHz, 20);
    return;
  }
  // the platforms of Argos, in the minute that the app takes of their band or in what is tuned nearer to them than to 403 MHz
  if (Math.abs(ARGOS.hz - centerHz) < Math.min(Math.max(fs / 2 - 100e3, 1e3), Math.abs(403e6 - centerHz))) {
    captured(id, synth_argos(fs, centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // a radiosonde on 403.0 MHz, ten minutes into its flight
  if (Math.abs(403e6 - centerHz) < Math.min(fs / 2 - 50e3, Math.abs(DFM_HZ - centerHz))) {
    const cs8 = synth_rs41(fs, 403e6 - centerHz, 600.7, seconds, sky.lat, sky.lon, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // another maker's on 405.3 MHz; it takes longer than a capture to say its serial number
  if (Math.abs(DFM_HZ - centerHz) < fs / 2 - 50e3) {
    const cs8 = synth_dfm(fs, DFM_HZ - centerHz, 900.2, seconds, sky.lat, sky.lon, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // digital voice: every channel of the scene in the capture, each with a transmission that begins in it
  const voices = VOICES.filter((v) => Math.abs(v.hz - centerHz) < fs / 2 - 50e3);
  if (voices.length) {
    captured(id, together(voices.map((v, i) => v.synth(fs, v.hz - centerHz, seconds, id + i))), fs, centerHz, 20);
    return;
  }
  // the weather satellite of 1.69 GHz
  if (Math.abs(1694.1e6 - centerHz) < fs / 2 - 600e3) {
    const tx = new GeosatTransmitter(fs, 1694.1e6 - centerHz, id);
    captured(id, tx.next(seconds), fs, centerHz, 20);
    tx.free();
    return;
  }
  // the satellites of 137 MHz, the Doppler shift of a pass taking them a few kHz from their channels
  const sats = ([[137.25e6, "orbcomm"], [137.9e6, "meteor"]] as const).filter(([hz, which]) => Math.abs(hz - centerHz) < fs / 2 - (which === "meteor" ? 150e3 : 50e3));
  // pagers in Europe's old paging band, and a gas meter in mode N beside them
  const pagers = ([[169.8e6, "POCSAG"], [153.35e6, "FLEX"]] as const).filter(([hz]) => Math.abs(hz - centerHz) < fs / 2 - 50e3);
  const gasMeter = Math.abs(169.43125e6 - centerHz) < fs / 2 - 20e3;
  // ships' calls on channel 70, the control channel of a trunked network, the packets of a telemetry beacon, buses
  const dsc = Math.abs(156.525e6 - centerHz) < fs / 2 - 20e3;
  const trunk = Math.abs(164.2e6 - centerHz) < fs / 2 - 20e3;
  const packet = Math.abs(430.5e6 - centerHz) < fs / 2 - 20e3;
  const buses = Math.abs(BUS_HZ - centerHz) < fs / 2 - 20e3;
  if (sats.length || pagers.length || gasMeter || dsc || trunk || packet || buses) {
    const t = performance.now() / 1000;
    const parts = [
      ...sats.map(([hz, which], i) => synth_satellite(which, fs, hz - centerHz, 3000 * Math.sin(t / 200 + i), seconds, id + i)),
      ...pagers.map(([hz, protocol], i) => synth_pager(protocol, fs, hz - centerHz, seconds, id + 10 + i)),
      ...(dsc ? [synth_dsc(fs, 156.525e6 - centerHz, DSC_T0, seconds, id + 20)] : []),
      ...(trunk ? [synth_mpt1327(fs, 164.2e6 - centerHz, seconds, id + 22)] : []),
      ...(packet ? [synth_packet(fs, 430.5e6 - centerHz, PACKET_T0, seconds, id + 21)] : []),
      ...(buses ? [synth_r09(fs, BUS_HZ - centerHz, seconds, id + 24)] : []),
    ];
    const cs8 = together(parts.length ? parts : [synth_fm(fs, seconds, new Float64Array(), new Uint32Array(), id)]);
    if (gasMeter) add_meter_n(cs8, fs, centerHz, METER_N_T0);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // the taxi company calls a car
  if (Math.abs(TAXI_HZ - centerHz) < fs / 2 - 50e3) {
    captured(id, synth_called(fs, TAXI_HZ - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  // analogue FM: the radio amateurs' repeater, somebody talking through the capture
  if (Math.abs(145.225e6 - centerHz) < fs / 2 - 50e3) {
    const parts = [synth_fm_voice(fs, 145.225e6 - centerHz, seconds, 0.1, seconds - 0.1, 88.5, 0, id)];
    if (Math.abs(SSTV_HZ - centerHz) < fs / 2 - 50e3) {
      // from somewhere in the picture, past its header
      const tx = new SstvDemo(SSTV_MODE, sstvPicture(), fs, SSTV_HZ - centerHz, 0, 46);
      tx.next(Math.round(fs * 1.5));
      parts.push(tx.next(Math.round(fs * seconds)));
      tx.free();
    }
    captured(id, together(parts), fs, centerHz, 20);
    return;
  }
  // the DME beside the VOR, its replies to aircraft and its squitter, 2700 pairs a second
  if (Math.abs(1045e6 - centerHz) < fs / 2 - 300e3) {
    captured(id, synth_dme(fs, 1045e6 - centerHz, seconds, 30, 2700, false, id), fs, centerHz, 20);
    return;
  }
  // navigation satellites under the noise, fading in and out over minutes
  const satellites = GNSS_BANDS.find((b) => Math.abs(b.middleHz - centerHz) < (fs - b.wholeHz) / 2);
  if (satellites) {
    captured(id, synth_gnss(satellites.class, fs, satellites.hz - centerHz, seconds, (performance.now() - flightStart) / 1000, id), fs, centerHz, 20);
    return;
  }
  // Iridium's ring alerts, a satellite passing over moving them by tens of kHz
  if (Math.abs(1626.27e6 - centerHz) < fs / 2 - 100e3) {
    const doppler = 25e3 * Math.sin(performance.now() / 1000 / 150);
    captured(id, synth_iridium(fs, 1626.270833e6 - centerHz, seconds, doppler, id), fs, centerHz, 20);
    return;
  }
  // 3G, in captures wide enough for a carrier
  if (fs >= 6e6 && Math.abs(UMTS_HZ - centerHz) < fs / 2 - 2e6) {
    captured(id, synth_umts(fs, centerHz, UMTS_HZ, (offClock(centerHz) / centerHz) * 1e6, (performance.now() / 1000) % 40, seconds, id), fs, centerHz, 20);
    return;
  }
  // NB-IoT: a carrier on a channel of its own among the base stations of 900 MHz
  if (Math.abs(NBIOT_HZ - centerHz) < fs / 2 - 150e3 && Math.abs(NBIOT_HZ - centerHz) < Math.abs(952.8e6 - centerHz)) {
    const cs8 = synth_nbiot(fs, NBIOT_HZ - centerHz, (performance.now() / 1000) % 40, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // GSM: the demo's public cell on 952.8 MHz or the railway's on 921.6 MHz, in a capture at GSM's own rate
  const gsm = [952.8e6, 921.6e6].find((hz) => Math.abs(hz - centerHz) < fs / 2 - 150e3);
  if (Math.abs(fs - 13e6 / 6) < 1 && gsm !== undefined) {
    // up by what is left of the crystal's error, which the radio clock in the settings measures
    const cs8 = synth_gsm(fs, gsm - centerHz + offClock(centerHz), seconds, gsm < 925e6, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // LTE: the scene's carriers on 801, 811 and 1842.5 MHz, and a TDD one on 2595 MHz (synthetic cells with MIB and
  // SIB1) in wide captures
  const lte = [801e6, 811e6, 1842.5e6, 2595e6].map((hz, i) => ({ hz, i })).filter(({ hz }) => Math.abs(hz - centerHz) < fs / 2 - 1e6);
  if (lte.length && fs >= 10e6) {
    const cs8 = synth_lte(fs, Float64Array.from(lte, ({ hz }) => hz - centerHz), Uint32Array.from(lte, ({ i }) => i), (performance.now() / 1000) % 100, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // 5G: the scene's carriers on 778 and 3650 MHz (synthetic cells with MIB and SIB1) in wide captures
  const nr = [777.76e6, 3649.56e6].findIndex((hz) => Math.abs(hz - centerHz) < fs / 2 - 1e6);
  if (nr >= 0 && fs >= 10e6) {
    const cs8 = synth_nr(fs, centerHz, nr, (performance.now() / 1000) % 10, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // LoRa: a Meshtastic node on 869.525 MHz (a capture starting just before it names itself) and a LoRaWAN sensor on
  // 868.1 MHz (just before its next uplink)
  const loraT0 = Math.abs(centerHz - 869.525e6) < Math.abs(centerHz - 868.1e6) ? 23.9 : 21.9;
  const station = 868.3e6;
  if (Math.abs(station - centerHz) < fs / 2 - 200e3) {
    // half a second before the station's next packet, so the capture catches one
    const cs8 = synth_ism(fs, station - centerHz, 15.5, seconds, id);
    add_lora(cs8, fs, centerHz, loraT0, sky.lat, sky.lon);
    add_meter(cs8, fs, centerHz, METER_T0);
    add_zwave(cs8, fs, centerHz, ZWAVE_T0);
    captured(id, cs8, fs, centerHz, 6);
    return;
  }
  if (Math.abs(869.85e6 - centerHz) < fs / 2 - 100e3 || Math.abs(869.525e6 - centerHz) < fs / 2 - 150e3 || Math.abs(868.1e6 - centerHz) < fs / 2 - 150e3) {
    const cs8 = synth_lora(fs, centerHz, loraT0, seconds, sky.lat, sky.lon, id);
    add_meter(cs8, fs, centerHz, METER_T0);
    add_zwave(cs8, fs, centerHz, ZWAVE_T0);
    captured(id, cs8, fs, centerHz, 6);
    return;
  }
  // a gate remote rtl_433 has no decoder for, pressed just after the capture starts, the MeshCore repeater and the
  // beginning of the LoRa APRS station's packet (it takes four seconds: the monitor reads it whole)
  if (Math.abs(REMOTE_HZ - centerHz) < fs / 2 - 200e3) {
    const cs8 = synth_remote(fs, REMOTE_HZ - centerHz, 8.8, seconds, id);
    add_lora(cs8, fs, centerHz, 13.4, sky.lat, sky.lon);
    captured(id, cs8, fs, centerHz, 6);
    return;
  }
  // DVB-T2: the scene's multiplexes on channels 31 and 39 when the capture is at the 8 MHz elementary rate
  const t2 = T2_MUXES.findIndex((f) => Math.abs(f - centerHz) < 4e6);
  if (t2 >= 0 && Math.abs(fs - 64e6 / 7) < 10) {
    const hz = T2_MUXES[t2];
    const cs8 = synth_dvbt2(hz, t2, hz - centerHz, (performance.now() / 1000) % 10, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // DVB-T: the scene's older multiplex on channel 45, with its TPS
  if (Math.abs(666e6 - centerHz) < 4e6 && Math.abs(fs - 64e6 / 7) < 10) {
    captured(id, synth_dvbt(666e6 - centerHz, seconds, id), fs, centerHz, 20);
    return;
  }
  if (Math.abs(ATSC3_HZ - centerHz) < 1e6 && fs > 6e6 && fs < 10e6) {
    captured(id, synth_atsc3(fs, centerHz, ATSC3_HZ, (offClock(centerHz) / centerHz) * 1e6, (performance.now() / 1000) % 10, seconds, id), fs, centerHz, 20);
    return;
  }
  // the analogue TV channel, whole or its vision carrier alone
  if (Math.abs(ANALOGUE_TV_HZ - centerHz) < fs / 2 - 300e3) {
    const tx = new PictureTransmitter(false, fs, ANALOGUE_TV_HZ - centerHz);
    captured(id, tx.next(Math.round(fs * seconds)), fs, centerHz, 20);
    tx.free();
    return;
  }
  // DAB: the scene's two ensembles (blocks 12A and 12D) when the capture is at DAB's rate
  const dab = [223.936e6, 229.072e6].findIndex((f) => Math.abs(f - centerHz) < 0.8e6);
  if (dab >= 0 && fs === 2_048_000) {
    const ens = [223.936e6, 229.072e6][dab];
    const cs8 = synth_dab(dab, ens - centerHz + offClock(centerHz) - DAB_SYNTH_ERROR_HZ, (performance.now() / 1000) % 10, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // 5 GHz Wi-Fi: OFDM beacons on channel 36
  if (Math.abs(centerHz - 5180e6) <= 6e6 && fs === 20e6) {
    const cs8 = synth_wifi5(36, 5180e6 - centerHz, (performance.now() / 1000) % 100, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // 2.4 GHz Wi-Fi: the scene's access points on channels 6 and 11 (802.11b beacons)
  const wifi = [6, 11].find((ch) => Math.abs(2407e6 + 5e6 * ch - centerHz) <= 6e6);
  if (wifi !== undefined && fs === 20e6) {
    const t = (performance.now() / 1000) % 100;
    const cs8 = synth_wifi(wifi, 2407e6 + 5e6 * wifi - centerHz, t, seconds, sky.lat, sky.lon, id);
    add_btc(cs8, fs, centerHz, t);
    add_ble(cs8, fs, centerHz, t, sky.lat, sky.lon);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // Zigbee and Thread on channel 25, where the app captures for Wi-Fi's channel 13, and Bluetooth all over the band
  if ((wpanRange(centerHz) && fs === 20e6) || Math.abs(centerHz - 2402e6) < 1e6) {
    const cs8 = synth_fm(fs, seconds, new Float64Array(), new Uint32Array(), id);
    const t = (performance.now() / 1000) % 100;
    add_wpan(cs8, fs, centerHz, t);
    add_btc(cs8, fs, centerHz, t);
    add_ble(cs8, fs, centerHz, t, sky.lat, sky.lon);
    captured(id, cs8, fs, centerHz, 6);
    return;
  }
  // ACARS on 131.725 MHz, a message just after the capture starts
  if (Math.abs(131.725e6 - centerHz) < fs / 2 - 100e3) {
    const cs8 = synth_acars(fs, centerHz, 1, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // AIS on its two channels: a message a second, on each in turn. The capture starts just before one on the upper
  // channel, which is the one in the scene
  if (Math.abs(162e6 - centerHz) < fs / 2 - 100e3) {
    const cs8 = synth_ais(fs, centerHz, 2 * Math.floor((performance.now() / 2000) % 600) + 0.6, seconds, sky.lat, sky.lon, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  const am = SCENE.filter((e) => e.widthKhz === 10).find((e) => Math.abs(e.mhz * 1e6 - centerHz) < fs / 2 - 20e3);
  if (am) {
    const cs8 = synth_am(fs, am.mhz * 1e6 - centerHz, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  const dect = SCENE.find((e) => e.mhz === 1899.4)!;
  if (Math.abs(dect.mhz * 1e6 - centerHz) < fs / 2 - 1e6) {
    const cs8 = synth_dect(fs, dect.mhz * 1e6 - centerHz, seconds, id);
    captured(id, cs8, fs, centerHz, 20);
    return;
  }
  // a TETRA cell, its main carrier and another
  const tetra = [425.0125e6, 425.5e6].filter((hz) => Math.abs(hz - centerHz) < fs / 2 - 50e3);
  if (tetra.length) {
    captured(id, together(tetra.map((hz, i) => synth_tetra(fs, hz - centerHz, seconds, id + i))), fs, centerHz, 20);
    return;
  }
  if (Math.abs(centerHz - 1090e6) < fs / 2 - 1e6) {
    const cs8 = synth_adsb(fs, 1090e6 - centerHz, flightTime(), seconds, sky.lat, sky.lon, id);
    captured(id, cs8, fs, centerHz, 6);
    return;
  }
  const inBand = fmStations().filter(({ e }) => Math.abs(e.mhz * 1e6 - centerHz) < fs / 2 - 150e3);
  const cs8 = synth_fm(
    fs,
    seconds,
    Float64Array.from(inBand, ({ e }) => e.mhz * 1e6 - centerHz),
    Uint32Array.from(inBand, ({ i }) => i),
    id,
  );
  for (const { e } of inBand.filter(hasHd)) add_hd_radio(cs8, fs, e.mhz * 1e6 - centerHz);
  captured(id, cs8, fs, centerHz, 20);
}

let chain: ListenChain | DabChain | DrmChain | AirChain | null = null;
const rds = () => (rdsClient ??= new RdsClient());

/** The demo's DAB clips (public/demo): AAC for the DAB+ stations, Layer II for the MP2 one. */
let dabClips: Promise<[Uint8Array, Uint8Array, Uint8Array]> | null = null;
const clip = (name: string) =>
  fetch(`/demo/${name}`)
    .then((r) => (r.ok ? r.arrayBuffer() : new ArrayBuffer(0)))
    .then((b) => new Uint8Array(b))
    .catch(() => new Uint8Array(0));

/** The picture that the demo's stations send with their sound: a wave over a colour. */
async function demoPicture(): Promise<Uint8Array> {
  const c = new OffscreenCanvas(320, 240);
  const g = c.getContext("2d")!;
  g.fillStyle = "#2b1b46";
  g.fillRect(0, 0, 320, 240);
  g.lineWidth = 10;
  g.lineCap = "round";
  for (let i = 0; i < 17; i++) {
    const h = 12 + 78 * Math.abs(Math.sin(i * 0.55)) * Math.sin((Math.PI * (i + 0.5)) / 17);
    g.strokeStyle = i % 4 === 1 ? "#ef8a52" : "#dfa543";
    g.beginPath();
    g.moveTo(32 + 16 * i, 120 - h);
    g.lineTo(32 + 16 * i, 120 + h);
    g.stroke();
  }
  return new Uint8Array(await (await c.convertToBlob({ type: "image/jpeg", quality: 0.5 })).arrayBuffer());
}

/** A demo DAB ensemble streamed at real-time pace into the DAB chain (the scene's blocks 12A and 12D). */
async function listenDab(freqHz: number, settings: ListenSettings) {
  const token = ++broadcastToken;
  dabClips ??= Promise.all([clip("dab-aac.bin"), clip("dab-mp2.bin"), demoPicture()]);
  const [aac, mp2, picture] = await dabClips;
  // stopped or replaced while the clips loaded
  if (token !== broadcastToken) return;
  const which = Math.abs(freqHz - 229.072e6) < Math.abs(freqHz - 223.936e6) ? 1 : 0;
  const fs = 2_048_000;
  const tx = new DabDemo(which, 0, aac, mp2, picture, 11);
  const c = new DabChain(fs, freqHz, freqHz, settings, post);
  chain = c;
  const chunk = 131_072;
  post({ type: "listening", freqHz });
  listenTimer = setInterval(() => {
    if (chain === c) c.push(aired(tx.next(chunk), fs, freqHz));
  }, (chunk / fs) * 1000);
  dabTx = tx;
}
/** The demo's DRM station, streamed at real-time pace. */
async function listenDrm(freqHz: number, settings: ListenSettings) {
  const token = ++broadcastToken;
  drmClip ??= clip("drm-aac.bin");
  const aac = await drmClip;
  if (token !== broadcastToken) return;
  const { fs, shiftHz } = DRM_STREAM;
  const tx = new DrmDemo(fs, DRM_HZ - freqHz + shiftHz, aac, "Now playing: a tune by a computer", 5);
  const c = new DrmChain(fs, freqHz - shiftHz, freqHz, settings, post);
  chain = c;
  const chunk = 91_200;
  post({ type: "listening", freqHz });
  listenTimer = setInterval(() => {
    if (chain === c) c.push(aired(tx.next(chunk), fs, freqHz - shiftHz));
  }, (chunk / fs) * 1000);
  drmTx = tx;
}
/** As a radio that sweeps by retuning would take it: slower than the rest, and a little beside the station. */
const DRM_STREAM = { fs: 912_000, shiftHz: 150e3 };
let drmClip: Promise<Uint8Array> | null = null;
let drmTx: DrmDemo | null = null;
/** A part of the airband, with somebody on two channels in turn: all of it would take the page's time for noise. */
function listenAir(settings: ListenSettings) {
  const [fs, centerHz] = [2_500_000, 121.004e6];
  const tx = new AirbandDemo(fs, centerHz);
  const c = new AirChain(fs, centerHz, settings, post);
  chain = c;
  airTx = tx;
  const chunk = 125_000;
  post({ type: "listening", freqHz: AIRBAND.hz });
  listenTimer = setInterval(() => {
    if (chain === c) c.push(aired(tx.next(chunk), fs, centerHz));
  }, (chunk / fs) * 1000);
}
let airTx: AirbandDemo | null = null;
let dabTx: DabDemo | null = null;
let broadcastToken = 0;

/** What the demo's weather service sends as teletype: a forecast, and what stations and ships report. */
const FORECAST =
  "ZCZC 042\nSAMPLE WEATHER SERVICE\nSEA AREA FORECAST TIL TOMORROW 18 UTC:\nCENTRAL BALTIC: WEST 5 TO 6, SHIFTING NORTHWEST, GUSTS 8, SEA 2.5 METRES.\nSOUTHERN BALTIC: WEST 4 TO 5, SHOWERS, SEA 1.5 METRES.\nNNNN\n\n";
const reports = () => {
  const now = new Date(Date.now() - 1_800_000);
  const hour = [now.getUTCDate(), now.getUTCHours()].map((n) => String(n).padStart(2, "0")).join("");
  return (
    `ZCZC 043\nAAXX ${hour}1\n10999 11458 83210 10024 20011 40158 52008 76162\n87500=\n12699 11970 42305 11012 21035 40276 53012=\nNNNN\n\n` +
    `ZCZC 044\nBBXX\nQ0AA ${hour}3 99548 10132 41298 63120 10057 20024 40092 57011=\nQ1BBB ${hour}4 99561 10034 41494 82728 10071 20060 40034 76566=\nNNNN\n\n`
  );
};
/** Its beacons that take turns in Morse: a call sign and four long tones. */
const BEACONS = "Q0AA ————\nQ1BBB ————\nQ2CC ————\n4Q3D ————\n";
/** Its radio amateurs who type in PSK31, and how far above the dial each of them is, Hz. */
const TYPED: [string, number][] = [
  ["CQ CQ CQ de Q0AA Q0AA Q0AA pse k\r\n", 700],
  ["Q1BBB de Q2CC, hello Max, thanks for the call. My name is Eva, the rig sends 5 W into a dipole. How do you read me? k\r\n", 1240],
  ["4Q3D de Q5EE, solid copy. WX here is sunny, 21 C. Best 73 and see you! sk\r\n", 1885],
];
/** Its stations that link themselves: one says that it is there, two call each other, one tells everybody something. */
const CALLS = ["Q0AA!", "Q1BBB>Q2CC", "Q2CC>Q1BBB", "Q5EE>@?@:NET AT 18 UTC"];
/** Its programme of texts and a picture, broadcast in AM. */
const RADIOGRAM = [
  "This is a sample of radio that you can read.\nIt is sent in MFSK32, as the sound of an ordinary station.\n\nNow a picture, the sun over some hills:",
  "Thank you for reading. Best 73!",
];
/** VHF channel 10, where a barge talks and signs what it says (ATIS). */
const INLAND_HZ = 156.5e6;
/** Where a taxi company calls its cars. */
const TAXI_HZ = 159.35e6;
const BUS_HZ = 152.3e6;

/** What the demo's short waves have at a frequency, and where: WWV, a weather service's teletype, beacons, amateurs who
 *  type, stations that link themselves, and a programme of texts. */
function onShortWaves(freqHz: number, mode: ListenSettings["mode"]): { kind: "wwv" | WrittenKind; hz: number } | undefined {
  const near = (kind: "wwv" | WrittenKind, all: readonly number[], withinHz = 1e3, dialHz = 0) => {
    const hz = all.find((hz) => Math.abs(hz + dialHz - freqHz) < withinHz);
    return hz === undefined ? undefined : { kind, hz };
  };
  if (mode === "am") return near("wwv", WWV_HZ, 5e3) ?? near("mfsk", RADIOGRAM_HZ, 5e3);
  if (mode === "cw") return near("morse", BEACONS_HZ);
  if (mode !== "usb") return undefined;
  return near("psk", PSK_DIAL_HZ) ?? near("ale", ALE_DIAL_HZ) ?? near("rtty", TELETYPE_HZ, 1e3, TELETYPE_DIAL_HZ);
}

/** Those stations on the air, `at` so many Hz from the centre. */
function transmitter(kind: "wwv" | WrittenKind, fs: number, at: number) {
  if (kind === "wwv") return new WwvTransmitter("WWV", fs, at, Date.now() / 1000);
  if (kind === "morse") return new MorseTransmitter(BEACONS, 22, fs, at);
  if (kind === "psk") return new PskTransmitter(TYPED.map(([text]) => text), 31.25, fs, Float64Array.from(TYPED, ([, hz]) => at + hz));
  if (kind === "ale") return new AleTransmitter(CALLS, 3, fs, at);
  if (kind === "mfsk") return new RadiogramTransmitter(RADIOGRAM, fs, at);
  return new RttyTransmitter(FORECAST + reports(), 50, 450, fs, at);
}
/** Which of them is on the air. */
let onAir: ReturnType<typeof onShortWaves>;

function listen(freqHz: number, settings: ListenSettings, deemphasisUs: number) {
  // the demo has one station on the air, so another one in the same band has to come on first
  const next = onShortWaves(freqHz, settings.mode);
  const another = next && (next.kind !== onAir?.kind || next.hz !== onAir.hz);
  if (!another && chain?.retune(freqHz, settings)) {
    post({ type: "listening", freqHz });
    return;
  }
  stopListen(false, false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  if (settings.mode === "air") {
    tuneTo(AIRBAND_STREAM.centerHz, AIRBAND_STREAM.fs);
    listenAir(settings);
    return;
  }
  // tuned as the HackRF is: DAB to the block centre, the rest 300 kHz below
  if (settings.mode === "drm") {
    tuneTo(freqHz - DRM_STREAM.shiftHz, DRM_STREAM.fs);
    void listenDrm(freqHz, settings);
    return;
  }
  const dab = settings.mode === "dab";
  tuneTo(dab ? freqHz : freqHz - 300e3, dab ? 2_048_000 : 2_280_000);
  if (settings.mode === "dab") {
    void listenDab(freqHz, settings);
    return;
  }
  const fs = 2_280_000;
  const nearest = fmStations().sort((a, b) => Math.abs(a.e.mhz * 1e6 - freqHz) - Math.abs(b.e.mhz * 1e6 - freqHz))[0];
  // a few seconds at +300 kHz, played in a loop at real-time pace: the nearest FM station for wide FM, keyed AM
  // voice for the rest (the demo has nothing else to synthesise)
  onAir = next;
  // HD Radio comes in frames of a second and a half: the loop holds whole ones, or its sound would break off in each
  const hd = settings.mode === "wfm" && hasHd(nearest);
  const tx = next && transmitter(next.kind, fs, 300e3 + next.hz - freqHz);
  const buf =
    settings.mode === "wfm"
      ? synth_fm(fs, hd ? hd_radio_loop_s() : 4, Float64Array.from([300e3]), Uint32Array.from([nearest.i]), 7)
      : settings.mode === "nfm" && Math.abs(freqHz - INLAND_HZ) < 5e3
        ? synth_signed(fs, 300e3 + INLAND_HZ - freqHz, "9261189999")
        : settings.mode === "nfm" && Math.abs(freqHz - TAXI_HZ) < 5e3
          ? synth_called(fs, 300e3 + TAXI_HZ - freqHz, 6, 7)
        : settings.mode === "nfm" && Math.abs(freqHz - BUS_HZ) < 5e3
          ? synth_r09(fs, 300e3 + BUS_HZ - freqHz, 9, 7)
        : settings.mode === "lsb" && Math.abs(freqHz - SSB_HZ) < 5e3
          ? synth_ssb(fs, 300e3 + SSB_HZ - freqHz, true, 9, 7)
        : synth_am(fs, 300e3, 9, 7);
  if (hd) add_hd_radio(buf, fs, 300e3);
  const c = new ListenChain(fs, freqHz - 300e3, freqHz, settings, deemphasisUs, rds, post);
  chain = c;
  const chunk = 262_144;
  let pos = 0;
  post({ type: "listening", freqHz });
  listenTimer = setInterval(() => {
    if (tx) {
      c.push(aired(tx.next(chunk / 2), fs, freqHz - 300e3));
      return;
    }
    const end = Math.min(pos + chunk, buf.length);
    c.push(aired(buf.subarray(pos, end), fs, freqHz - 300e3));
    pos = end >= buf.length ? 0 : end;
  }, (chunk / 2 / fs) * 1000);
}

let senseTimer: ReturnType<typeof setInterval> | null = null;
let ismClient: IsmClient | null = null;

/** The device monitor's rate and how far below the frequency it is centred, as on the HackRF. */
const SENSE_FS = 4e6;
const SENSE_OFFSET = 300e3;

/** Listens for devices: the demo's weather station (every 16 s), gate remote (every 9 s), LoRa transmitters, water
 *  meter, glider and paraglider in 0.25 s pieces at real-time pace. */
function sense(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false, false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - SENSE_OFFSET, SENSE_FS);
  ismClient ??= new IsmClient((m) => post({ type: "ismEvents", events: m.events, seconds: m.seconds }));
  if (wpanRange(freqHz)) {
    void hop(freqHz);
    return;
  }
  ismClient.start(SENSE_FS, SENSE_OFFSET, freqHz);
  let t = 10; // a packet comes 6 s in
  let seed = 1;
  post({ type: "sensing", freqHz });
  senseTimer = setInterval(() => {
    const chunk =
      Math.abs(freqHz - REMOTE_HZ) < 200e3
        ? synth_remote(SENSE_FS, SENSE_OFFSET + (REMOTE_HZ - freqHz), t, 0.25, seed++)
        : synth_ism(SENSE_FS, Math.abs(freqHz - 868.3e6) < 1.5e6 ? SENSE_OFFSET + (868.3e6 - freqHz) : 1e9, t, 0.25, seed++);
    add_lora(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t, sky.lat, sky.lon);
    add_meter(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t);
    add_zwave(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t);
    // a message starts 3 s in
    add_sigfox(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t + 13);
    add_elrs(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t);
    add_gliders(chunk, SENSE_FS, freqHz - SENSE_OFFSET, t, sky.lat, sky.lon);
    ismClient!.push(aired(chunk, SENSE_FS, freqHz - SENSE_OFFSET));
    t += 0.25;
  }, 250);
}

/** The monitor over 2.4 GHz is on. */
let hopping: object | null = null;

/** The Zigbee and Bluetooth monitor, as on the HackRF: a stretch of 20 MHz, its search, the next one. */
async function hop(freqHz: number) {
  const token = (hopping = {});
  const fs = 20e6;
  const centers = wpanStretches(freqHz);
  const t0 = performance.now();
  post({ type: "sensing", freqHz });
  for (let i = 0; ; i++) {
    const center = centers[i % centers.length];
    tuneTo(center, fs);
    await new Promise((r) => setTimeout(r, WPAN_STRETCH_S * 1000));
    if (hopping !== token) return;
    const atS = (performance.now() - t0) / 1000;
    const cs8 = synth_fm(fs, WPAN_STRETCH_S, new Float64Array(), new Uint32Array(), i + 1);
    add_wpan(cs8, fs, center, atS);
    add_btc(cs8, fs, center, atS);
    add_ble(cs8, fs, center, atS, sky.lat, sky.lon);
    recent = new Recent({ fs, centerHz: center }, cs8.length);
    recent.push(cs8);
    const events = await ismClient!.wpan(cs8, fs, center, atS);
    if (hopping !== token) return;
    post({ type: "ismEvents", events, seconds: atS });
  }
}

function stopSense(resume = true, announce = true) {
  if (!senseTimer && !hopping) return;
  if (senseTimer) clearInterval(senseTimer);
  senseTimer = null;
  hopping = null;
  ismClient?.stop();
  if (announce) post({ type: "sensing", freqHz: null });
  untune(resume);
}

let trackTimer: ReturnType<typeof setInterval> | null = null;
let tracker: AdsbTracker | null = null;

/** Follows the demo's aircraft: 0.25 s of synthetic 2 MS/s Mode S at a time, at real-time pace. */
function track(freqHz: number, around: { lat: number; lon: number } | null) {
  stopListen(false);
  stopTrack(false, false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  sky = around ?? DEMO_SKY;
  const t = new AdsbTracker();
  tracker = t;
  let seed = 1;
  let last = performance.now();
  post({ type: "tracking", freqHz });
  trackTimer = setInterval(() => {
    t.push(aired(synth_adsb(2e6, 0, flightTime(), 0.25, sky.lat, sky.lon, seed++), 2e6, freqHz));
    if (performance.now() - last >= 1000) {
      last = performance.now();
      post({ type: "aircraft", aircraft: t.aircraft(60) as Aircraft[], frames: t.frames(), seconds: t.seconds() });
    }
  }, 250);
}

function stopTrack(resume = true, announce = true) {
  if (!trackTimer) return;
  clearInterval(trackTimer);
  trackTimer = null;
  tracker?.free();
  tracker = null;
  if (announce) post({ type: "tracking", freqHz: null });
  untune(resume);
}

let aprsTimer: ReturnType<typeof setInterval> | null = null;
let aprs: AprsListener | null = null;

/** The demo's APRS stations: a packet every 5 s, 0.5 s of synthetic 2 MS/s at a time, at real-time pace. */
function startAprs(freqHz: number, around: { lat: number; lon: number } | null) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false, false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - 300e3, 2e6);
  const at = around ?? DEMO_SKY;
  const a = new AprsListener(2e6, 300e3);
  aprs = a;
  let t = 3; // the first packet comes 2 s in
  let last = performance.now();
  post({ type: "aprsListening", freqHz });
  aprsTimer = setInterval(() => {
    a.push(aired(synth_aprs(2e6, 300e3, t, 0.5, at.lat, at.lon, Math.round(t * 2)), 2e6, freqHz - 300e3));
    t += 0.5;
    if (performance.now() - last >= 1000) {
      last = performance.now();
      post({ type: "aprs", stations: a.stations(86_400) as AprsStation[], log: a.log() as AprsHeard[], packets: a.packets(), seconds: a.seconds() });
    }
  }, 500);
}

let dmrTimer: ReturnType<typeof setInterval> | null = null;
let dmr: { bursts: DmrListener; voice: VoiceListener } | null = null;

/** The demo's voice channel: 12 s of synthetic DMR (or what the channel sends) at 250 kS/s, played in a loop at real-time pace. */
function startDmr(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false, false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - 300e3, 2e6);
  const fs = 250e3;
  const tape = (VOICES.find((v) => Math.abs(v.hz - freqHz) < 10e3)?.synth ?? synth_dmr)(fs, 50e3, 12, 7);
  const d = { bursts: new DmrListener(fs, 50e3), voice: new VoiceListener(fs, 50e3) };
  dmr = d;
  const chunk = Math.round(fs * 0.5) * 2;
  let at = 0;
  let last = performance.now();
  post({ type: "dmrListening", freqHz });
  dmrTimer = setInterval(() => {
    const piece = aired(tape.subarray(at, at + chunk), fs, freqHz - 50e3);
    d.bursts.push(piece);
    d.voice.push(piece);
    at = at + chunk >= tape.length ? 0 : at + chunk;
    if (performance.now() - last >= 1000) {
      last = performance.now();
      post({ type: "dmr", summary: d.bursts.summary() as DmrSummary, recent: d.bursts.recent() as DmrBurst[], voice: d.voice.summary() as VoiceReport, seconds: d.bursts.seconds() });
    }
  }, 500);
}

let sondeTimer: ReturnType<typeof setInterval> | null = null;
let sondeListener: SondeListener | null = null;

/** The demo sondes: a second of synthetic RS41 (or DFM, or a balloon) each second, starting 10 minutes into the flight. */
function startSonde(freqHz: number, around: { lat: number; lon: number } | null) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false, false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - 300e3, 2e6);
  const at = around ?? DEMO_SKY;
  const near = (hz: number) => Math.abs(freqHz - hz) < 10e3;
  const camera = Math.abs(freqHz - WENET_HZ) < 100e3;
  const fs = camera ? 600e3 : 250e3;
  const synth = camera ? synth_wenet : near(DFM_HZ) ? synth_dfm : near(HORUS_HZ) ? synth_horus : synth_rs41;
  const s = new SondeListener(fs, 50e3);
  sondeListener = s;
  const heard = sondesHeard(freqHz);
  let t = 600.7;
  post({ type: "sondeListening", freqHz });
  sondeTimer = setInterval(() => {
    s.push(aired(synth(fs, 50e3, t, 1, at.lat, at.lon, Math.round(t)), fs, freqHz - 50e3));
    t += 1;
    post(heard(s));
  }, 1000);
}

let meteorTimer: ReturnType<typeof setInterval> | null = null;
let meteor: { listener: MeteorListener; tx: MeteorTransmitter } | null = null;

/** The demo's Meteor pass: each second, a second of a made-up satellite's LRPT at 600 kS/s through the real decoder. */
function startMeteor(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false, false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - 300e3, 2e6);
  const fs = 600e3;
  const m = { listener: new MeteorListener(fs, 100e3), tx: new MeteorTransmitter(fs, 100e3, 11) };
  meteor = m;
  const heard = meteorPass();
  post({ type: "meteorListening", freqHz });
  meteorTimer = setInterval(() => {
    m.listener.push(aired(m.tx.next(1), fs, freqHz - 100e3));
    post(heard(m.listener));
  }, 1000);
}

function stopMeteor(resume = true, announce = true) {
  if (!meteorTimer) return;
  clearInterval(meteorTimer);
  meteorTimer = null;
  meteor?.listener.free();
  meteor?.tx.free();
  meteor = null;
  if (announce) post({ type: "meteorListening", freqHz: null });
  untune(resume);
}

let geosatTimer: ReturnType<typeof setInterval> | null = null;
let geosat: { listener: GeosatListener; tx: GeosatTransmitter } | null = null;

/** The demo's GOES: each second, a second of a made-up satellite's HRIT at 1.5 MS/s through the real decoder. */
function startGeosat(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false, false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 1.5e6;
  const m = { listener: new GeosatListener(fs, 0), tx: new GeosatTransmitter(fs, 0, 11) };
  geosat = m;
  const heard = geosatPictures();
  post({ type: "geosatListening", freqHz });
  geosatTimer = setInterval(() => {
    m.listener.push(aired(m.tx.next(1), fs, freqHz));
    post(heard(m.listener));
  }, 1000);
}

function stopGeosat(resume = true, announce = true) {
  if (!geosatTimer) return;
  clearInterval(geosatTimer);
  geosatTimer = null;
  geosat?.listener.free();
  geosat?.tx.free();
  geosat = null;
  if (announce) post({ type: "geosatListening", freqHz: null });
  untune(resume);
}

let pictureTimer: ReturnType<typeof setInterval> | null = null;
let picture: { chain: PictureChain; tx: PictureTransmitter } | null = null;

/** The demo's analogue TV channel or its drone's camera on air, into the chain that a radio's worker has. */
function startPicture(freqHz: number, fm: boolean) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false, false);
  const at = picturePlace(freqHz, fm, 20e6);
  tuneTo(at.centerHz, at.fs);
  const p = { chain: new PictureChain(freqHz, fm, at, post), tx: new PictureTransmitter(fm, at.fs, (fm ? FPV_HZ : ANALOGUE_TV_HZ) - at.centerHz) };
  picture = p;
  post({ type: "picturing", freqHz });
  const t0 = performance.now();
  let made = 0;
  pictureTimer = setInterval(() => {
    let due = ((performance.now() - t0) / 1000) * at.fs - made;
    // a tab in the background is woken once a second: what it could not send then is lost
    if (due > at.fs / 2) {
      made += due - at.fs / 10;
      due = at.fs / 10;
    }
    for (; due >= 131_072; due -= 131_072) {
      p.chain.push(aired(p.tx.next(131_072), at.fs, at.centerHz));
      made += 131_072;
    }
  }, 10);
}

function stopPicture(resume = true, announce = true) {
  if (!pictureTimer) return;
  clearInterval(pictureTimer);
  pictureTimer = null;
  picture?.chain.free();
  picture?.tx.free();
  picture = null;
  if (announce) post({ type: "picturing", freqHz: null });
  untune(resume);
}

let vdl2Timer: ReturnType<typeof setInterval> | null = null;
let vdl2Listener: Vdl2Listener | null = null;

/** The demo's VDL2 traffic on 136.975 MHz: 0.7 s of synthetic 250 kS/s every 0.7 s (a burst in each). */
function startVdl2(channels: number[]) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false, false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(Math.min(...channels) - 200e3, 2e6);
  const fs = 250e3;
  const v = new Vdl2Listener(fs, Float64Array.from([50e3]));
  vdl2Listener = v;
  let t = 0.6;
  post({ type: "vdl2Listening", on: true });
  vdl2Timer = setInterval(() => {
    v.push(aired(synth_vdl2(fs, 50e3, t, 0.7, Math.round(t * 10)), fs, channels[0] - 50e3));
    t += 0.7;
    post({ type: "vdl2", summary: v.summary() as Vdl2Summary, seconds: v.seconds() });
  }, 700);
}

let acarsTimer: ReturnType<typeof setInterval> | null = null;
let acarsListener: AcarsListener | null = null;

/** The demo's ACARS traffic on 131.525 and 131.725 MHz: 1.1 s of synthetic 1 MS/s every 1.1 s (a message in each). */
function startAcars(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false, false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 1e6;
  const a = new AcarsListener(fs, freqHz);
  acarsListener = a;
  let t = 1;
  post({ type: "acarsListening", freqHz });
  acarsTimer = setInterval(() => {
    a.push(aired(synth_acars(fs, freqHz, t, 1.1, Math.round(t * 10)), fs, freqHz));
    t += 1.1;
    post({ type: "acars", summary: a.summary() as AcarsSummary, seconds: a.seconds() });
  }, 1100);
}

function stopAcars(resume = true, announce = true) {
  if (!acarsTimer) return;
  clearInterval(acarsTimer);
  acarsTimer = null;
  acarsListener?.free();
  acarsListener = null;
  if (announce) post({ type: "acarsListening", freqHz: null });
  untune(resume);
}

let hfdlTimer: ReturnType<typeof setInterval> | null = null;
let hfdlListener: HfdlListener | null = null;

/** The demo's flights over the North Atlantic, wherever on short waves it was asked to listen: turns of 4 s of synthetic
 *  250 kS/s, a second at a time. */
function startHfdl(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false, false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 250e3;
  const h = new HfdlListener(fs, 8.96e6);
  hfdlListener = h;
  let turn: Uint8Array = new Uint8Array();
  let second = 0;
  post({ type: "hfdlListening", freqHz });
  hfdlTimer = setInterval(() => {
    if (second % 4 === 0) turn = synth_hfdl(fs, second / 4);
    h.push(aired(turn.subarray((second % 4) * 2 * fs, ((second % 4) + 1) * 2 * fs), fs, 8.96e6));
    second++;
    post({ type: "hfdl", freqHz, summary: h.summary() as HfdlSummary, seconds: h.seconds() });
  }, 1000);
}

function stopHfdl(resume = true, announce = true) {
  if (!hfdlTimer) return;
  clearInterval(hfdlTimer);
  hfdlTimer = null;
  hfdlListener?.free();
  hfdlListener = null;
  if (announce) post({ type: "hfdlListening", freqHz: null });
  untune(resume);
}

let aeroTimer: ReturnType<typeof setInterval> | null = null;
let aeroListener: AeroListener | null = null;
let aeroTransmitter: AeroTransmitter | null = null;
/** The middle of its channels (DEMO_HZ in aero.rs). */
const AERO_AT_HZ = 1545.11e6;

/** A satellite's channels to made-up aircraft in synthetic 250 kS/s, a second at a time. */
function startAero(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false, false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 250e3;
  const a = new AeroListener(fs, AERO_AT_HZ);
  const t = new AeroTransmitter(fs);
  [aeroListener, aeroTransmitter] = [a, t];
  post({ type: "aeroListening", freqHz });
  aeroTimer = setInterval(() => {
    a.push(aired(t.next(fs), fs, AERO_AT_HZ));
    post({ type: "aero", freqHz, summary: a.summary() as AeroSummary, seconds: a.seconds() });
  }, 1000);
}

function stopAero(resume = true, announce = true) {
  if (!aeroTimer) return;
  clearInterval(aeroTimer);
  aeroTimer = null;
  aeroListener?.free();
  aeroTransmitter?.free();
  aeroListener = aeroTransmitter = null;
  if (announce) post({ type: "aeroListening", freqHz: null });
  untune(resume);
}

let timecodeTimer: ReturnType<typeof setInterval> | null = null;
let timecodeListener: TimecodeListener | null = null;

/** DCF77, MSF, ALS162, e-CzasPL, DCF49 and HGA22 in synthetic 300 kS/s. The first begins just before a minute, the one nearest to now,
 *  so that the wait for a whole one is as short as it can be. */
function startTimecode(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false, false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 300e3;
  const t = new TimecodeListener(fs, 187.75e3);
  timecodeListener = t;
  const start = Math.round(Date.now() / 60_000) * 60 - 2;
  let second = 0;
  post({ type: "timecodeListening", freqHz });
  timecodeTimer = setInterval(() => {
    t.push(aired(synth_timecode(fs, start + second++, 1), fs, 187.75e3));
    post({ type: "timecode", summary: t.summary() as TimecodeSummary, seconds: t.seconds() });
  }, 1000);
}

function stopTimecode(resume = true, announce = true) {
  if (!timecodeTimer) return;
  clearInterval(timecodeTimer);
  timecodeTimer = null;
  timecodeListener?.free();
  timecodeListener = null;
  if (announce) post({ type: "timecodeListening", freqHz: null });
  untune(resume);
}

let navtexTimer: ReturnType<typeof setInterval> | null = null;
let navtexListener: NavtexListener | null = null;

/** Two made-up coast stations on medium waves in synthetic 96 kS/s, a second at a time. */
function startNavtex(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false, false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 96e3;
  const n = new NavtexListener(fs, 504e3);
  navtexListener = n;
  let second = 0;
  post({ type: "navtexListening", freqHz });
  navtexTimer = setInterval(() => {
    n.push(aired(synth_navtex(fs, second++, 1), fs, 504e3));
    post({ type: "navtex", freqHz, summary: n.summary() as NavtexSummary, seconds: n.seconds() });
  }, 1000);
}

function stopNavtex(resume = true, announce = true) {
  if (!navtexTimer) return;
  clearInterval(navtexTimer);
  navtexTimer = null;
  navtexListener?.free();
  navtexListener = null;
  if (announce) post({ type: "navtexListening", freqHz: null });
  untune(resume);
}

let safetynetTimer: ReturnType<typeof setInterval> | null = null;
let safetynetListener: SafetynetListener | null = null;
const SAFETYNET_AT_HZ = 1541.45e6;

/** A satellite with made-up messages in synthetic 96 kS/s, a second at a time. */
function startSafetynet(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false, false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 96e3;
  const n = new SafetynetListener(fs, SAFETYNET_AT_HZ);
  safetynetListener = n;
  let second = 0;
  post({ type: "safetynetListening", freqHz });
  safetynetTimer = setInterval(() => {
    n.push(aired(synth_safetynet(fs, second++, 1), fs, SAFETYNET_AT_HZ));
    post({ type: "safetynet", freqHz, summary: n.summary() as SafetynetSummary, seconds: n.seconds() });
  }, 1000);
}

function stopSafetynet(resume = true, announce = true) {
  if (!safetynetTimer) return;
  clearInterval(safetynetTimer);
  safetynetTimer = null;
  safetynetListener?.free();
  safetynetListener = null;
  if (announce) post({ type: "safetynetListening", freqHz: null });
  untune(resume);
}

let faxTimer: ReturnType<typeof setInterval> | null = null;
let faxListener: FaxListener | null = null;
const FAX_AT_HZ = 7.88e6;

/** A made-up station that draws a chart of a sea that isn't there, in synthetic 48 kS/s, a second at a time; the other
 *  channels are quiet. */
function startFax(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false, false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 48e3;
  const station = Math.abs(freqHz - FAX_AT_HZ) < 1e6 ? new FaxTransmitter(fs) : null;
  const f = new FaxListener(fs, station ? FAX_AT_HZ : freqHz, Float64Array.from(FAX_HZ));
  faxListener = f;
  const charts = faxCharts(freqHz);
  post({ type: "faxListening", freqHz });
  const silence = new Uint8Array(2 * fs);
  faxTimer = setInterval(() => {
    f.push(station ? station.next(1) : silence);
    post(charts(f));
  }, 1000);
}

function stopFax(resume = true, announce = true) {
  if (!faxTimer) return;
  clearInterval(faxTimer);
  faxTimer = null;
  faxListener?.free();
  faxListener = null;
  if (announce) post({ type: "faxListening", freqHz: null });
  untune(resume);
}

let hamsTimer: ReturnType<typeof setInterval> | null = null;
let hamsListener: HamsListener | null = null;
const HAMS_HZ = 14.085e6;

/** Twelve made-up radio amateurs and four beacons on 20 m in synthetic 48 kS/s, a second at a time and by the clock, as
 *  real ones are; the other bands are closed. */
function startHams(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false, false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 48e3;
  const open = Math.abs(freqHz - HAMS_HZ) < 1e6;
  const h = new HamsListener(fs, open ? HAMS_HZ : freqHz, evenMinuteIn(Date.now()));
  hamsListener = h;
  // the band repeats itself every quarter of an hour
  let second = Math.floor(Date.now() / 1000) % 900;
  post({ type: "hamsListening", freqHz });
  hamsTimer = setInterval(() => {
    if (open) h.push(aired(synth_hams(fs, second++, 1), fs, HAMS_HZ));
    post({ type: "hams", freqHz, summary: h.summary() as HamsSummary, seconds: h.seconds() });
  }, 1000);
}

function stopHams(resume = true, announce = true) {
  if (!hamsTimer) return;
  clearInterval(hamsTimer);
  hamsTimer = null;
  hamsListener?.free();
  hamsListener = null;
  if (announce) post({ type: "hamsListening", freqHz: null });
  untune(resume);
}

let sstvTimer: ReturnType<typeof setInterval> | null = null;
let sstv: { listener: SstvListener; tx: SstvDemo } | null = null;
const SSTV_HZ = 145.8e6;
/** Robot 36: 320 by 240, in 36 seconds. */
const SSTV_MODE = "Robot 36";

/** What the demo's space station sends: the Earth from above, at night. */
function sstvPicture(): Uint8Array {
  const [w, h] = [320, 240];
  const c = new OffscreenCanvas(w, h).getContext("2d", { willReadFrequently: true })!;
  c.fillStyle = "#070b1c";
  c.fillRect(0, 0, w, h);
  c.fillStyle = "#e9edf5";
  for (let k = 0; k < 70; k++) c.fillRect((k * 97) % w, (k * 53) % 150, 1 + (k % 3 === 0 ? 1 : 0), 1 + (k % 3 === 0 ? 1 : 0));
  const sea = c.createRadialGradient(160, 420, 250, 160, 420, 292);
  sea.addColorStop(0, "#1d5ba8");
  sea.addColorStop(0.85, "#4aa3dc");
  sea.addColorStop(0.93, "#bfe6ff");
  sea.addColorStop(1, "rgba(120, 190, 255, 0)");
  c.fillStyle = sea;
  c.fillRect(0, 120, w, h - 120);
  c.fillStyle = "#4c8f4a";
  for (const [x, y, a, b] of [[95, 212, 58, 14], [140, 196, 26, 9], [236, 205, 44, 12], [265, 226, 40, 15]]) {
    c.beginPath();
    c.ellipse(x, y, a, b, -0.15, 0, 2 * Math.PI);
    c.fill();
  }
  c.fillStyle = "#c9a24a";
  c.fillRect(196, 62, 34, 22);
  c.fillRect(270, 62, 34, 22);
  c.fillStyle = "#dfe3ea";
  c.fillRect(230, 70, 40, 5);
  c.fillRect(241, 56, 18, 34);
  c.fillStyle = "#ffffff";
  c.font = "bold 26px sans-serif";
  c.fillText("SSTV DEMO", 14, 38);
  c.font = "15px sans-serif";
  c.fillText("145.800 MHz", 15, 60);
  return Uint8Array.from(c.getImageData(0, 0, w, h).data.filter((_, i) => i % 4 !== 3));
}

/** The demo's space station: a picture every three quarters of a minute on 145.8 MHz in synthetic 48 kS/s, half a second at a
 *  time; the other bands are silent. */
function startSstv(freqHz: number, moreHz?: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false, false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 48e3;
  const center = SSTV_HZ - 10e3;
  const open = Math.abs(freqHz - SSTV_HZ) < 1e6;
  const s = { listener: new SstvListener(fs, open ? center : freqHz, moreHz), tx: new SstvDemo(SSTV_MODE, sstvPicture(), fs, SSTV_HZ - center, 2, 46) };
  sstv = s;
  const heard = sstvPictures(freqHz);
  post({ type: "sstvListening", freqHz });
  sstvTimer = setInterval(() => {
    if (open) s.listener.push(aired(s.tx.next(fs), fs, center));
    else s.listener.push(new Uint8Array(2 * fs));
    post(heard(s.listener));
  }, 1000);
}

function stopSstv(resume = true, announce = true) {
  if (!sstvTimer) return;
  clearInterval(sstvTimer);
  sstvTimer = null;
  sstv?.listener.free();
  sstv?.tx.free();
  sstv = null;
  if (announce) post({ type: "sstvListening", freqHz: null });
  untune(resume);
}

let dscTimer: ReturnType<typeof setInterval> | null = null;
let dscListener: DscListener | null = null;

/** The demo's ships and coast stations calling each other, in whichever band it was asked to listen. */
function startDsc(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false, false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 240e3;
  const d = new DscListener(fs, freqHz);
  dscListener = d;
  let second = 0;
  post({ type: "dscListening", freqHz });
  dscTimer = setInterval(() => {
    d.push(aired(synth_dsc_calls(fs, freqHz, second++, 1), fs, freqHz));
    post({ type: "dsc", freqHz, summary: d.summary() as DscSummary, seconds: d.seconds() });
  }, 1000);
}

function stopDsc(resume = true, announce = true) {
  if (!dscTimer) return;
  clearInterval(dscTimer);
  dscTimer = null;
  dscListener?.free();
  dscListener = null;
  if (announce) post({ type: "dscListening", freqHz: null });
  untune(resume);
}

let sarsatTimer: ReturnType<typeof setInterval> | null = null;
let sarsatListener: SarsatListener | null = null;
/** Where the demo's ship in distress is: out at sea, off Ireland. */
const DISTRESS_AT = { lat: 51.2, lon: -11.1 };

/** A distress beacon every twelve seconds rather than fifty: a ship's alert, and now and then somebody's self-test. */
function startSarsat(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false, false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 240e3;
  const center = freqHz + 20e3;
  const b = new SarsatListener(fs, center);
  sarsatListener = b;
  let second = 0;
  post({ type: "sarsatListening", freqHz });
  sarsatTimer = setInterval(() => {
    b.push(aired(synth_sarsat(fs, center, second++, 1, DISTRESS_AT.lat, DISTRESS_AT.lon), fs, center));
    post({ type: "sarsat", summary: b.summary() as SarsatSummary, seconds: b.seconds() });
  }, 1000);
}

function stopSarsat(resume = true, announce = true) {
  if (!sarsatTimer) return;
  clearInterval(sarsatTimer);
  sarsatTimer = null;
  sarsatListener?.free();
  sarsatListener = null;
  if (announce) post({ type: "sarsatListening", freqHz: null });
  untune(resume);
}

let hydrogenTimer: ReturnType<typeof setInterval> | null = null;
let hydrogenListener: HydrogenListener | null = null;

/** The noise of an antenna pointed at the Milky Way, a second at each of the two places. */
function startHydrogen() {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false, false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(HYDROGEN_HZ, 2.4e6);
  const h = new HydrogenListener();
  hydrogenListener = h;
  let turn = 0;
  post({ type: "hydrogenListening", freqHz: HYDROGEN_HZ });
  hydrogenTimer = setInterval(() => {
    const center = HYDROGEN_HZ + (turn++ % 2 ? 600e3 : -600e3);
    h.push(aired(synth_hydrogen(2.4e6, center, 1, turn), 2.4e6, center), 2.4e6, center);
    post({ type: "hydrogen", profile: (h.profile() as HydrogenProfile | undefined) ?? null });
  }, 1000);
}

function stopHydrogen(resume = true, announce = true) {
  if (!hydrogenTimer) return;
  clearInterval(hydrogenTimer);
  hydrogenTimer = null;
  hydrogenListener?.free();
  hydrogenListener = null;
  if (announce) post({ type: "hydrogenListening", freqHz: null });
  untune(resume);
}

let galileoTimer: ReturnType<typeof setInterval> | null = null;
let galileoDemo: GalileoDemo | null = null;

/** Galileo's satellites as they come, signed by a made-up operator whose keys only the demo takes for real. */
function startGalileo() {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false, false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(GALILEO_HZ, 2_048_000);
  const g = new GalileoDemo(2_048_000, Date.now() / 1000);
  galileoDemo = g;
  post({ type: "galileoListening", freqHz: GALILEO_HZ });
  let last = performance.now();
  galileoTimer = setInterval(() => {
    // what a slow computer or a sleeping tab leaves behind comes later: a satellite doesn't jump
    const seconds = Math.min(0.5, (performance.now() - last) / 1000);
    last += seconds * 1000;
    const cs8 = g.next(Math.round(seconds * 2_048_000));
    g.push(aired(cs8, 2_048_000, GALILEO_HZ));
    post({ type: "galileo", report: g.report() as GalileoReport });
  }, 250);
}

function stopGalileo(resume = true, announce = true) {
  if (!galileoTimer) return;
  clearInterval(galileoTimer);
  galileoTimer = null;
  galileoDemo?.free();
  galileoDemo = null;
  if (announce) post({ type: "galileoListening", freqHz: null });
  untune(resume);
}

let trailsTimer: ReturnType<typeof setInterval> | null = null;
let trailsListener: TrailsListener | null = null;

/** A meteor shower: ten a minute rather than ten an hour. */
function startTrails(freqHz: number) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false, false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz, 2e6);
  const fs = 240e3;
  const center = freqHz - 30e3;
  const t = new TrailsListener(fs, center, freqHz);
  trailsListener = t;
  let second = 0;
  post({ type: "trailsListening", freqHz });
  trailsTimer = setInterval(() => {
    t.push(aired(synth_trails(fs, center, freqHz, second++, 1), fs, center));
    post({ type: "trails", news: t.news() as TrailsNews, strip: t.strip(), hearing: t.hearing(), seconds: t.seconds() });
  }, 1000);
}

function stopTrails(resume = true, announce = true) {
  if (!trailsTimer) return;
  clearInterval(trailsTimer);
  trailsTimer = null;
  trailsListener?.free();
  trailsListener = null;
  if (announce) post({ type: "trailsListening", freqHz: null });
  untune(resume);
}

let aisTimer: ReturnType<typeof setInterval> | null = null;
let aisListener: AisListener | null = null;

/** The demo's ships: a second of synthetic 1 MS/s at a time, at real-time pace (a message in each). */
function startAis(freqHz: number, around: { lat: number; lon: number } | null) {
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false, false);
  stopWatch(false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  tuneTo(freqHz - 300e3, 2e6);
  sky = around ?? DEMO_SKY;
  const fs = 1e6;
  const center = freqHz - 200e3;
  const a = new AisListener(fs, center);
  aisListener = a;
  let t = Math.floor((performance.now() / 1000) % 1200) - 0.5;
  post({ type: "aisListening", freqHz });
  aisTimer = setInterval(() => {
    a.push(aired(synth_ais(fs, center, t, 1, sky.lat, sky.lon, Math.round(t)), fs, center));
    t += 1;
    post({ type: "ais", summary: a.summary() as AisSummary, seconds: a.seconds() });
  }, 1000);
}

function stopAis(resume = true, announce = true) {
  if (!aisTimer) return;
  clearInterval(aisTimer);
  aisTimer = null;
  aisListener?.free();
  aisListener = null;
  if (announce) post({ type: "aisListening", freqHz: null });
  untune(resume);
}

function stopVdl2(resume = true, announce = true) {
  if (!vdl2Timer) return;
  clearInterval(vdl2Timer);
  vdl2Timer = null;
  vdl2Listener?.free();
  vdl2Listener = null;
  if (announce) post({ type: "vdl2Listening", on: false });
  untune(resume);
}

function stopSonde(resume = true, announce = true) {
  if (!sondeTimer) return;
  clearInterval(sondeTimer);
  sondeTimer = null;
  sondeListener?.free();
  sondeListener = null;
  if (announce) post({ type: "sondeListening", freqHz: null });
  untune(resume);
}

function stopDmr(resume = true, announce = true) {
  if (!dmrTimer) return;
  clearInterval(dmrTimer);
  dmrTimer = null;
  dmr?.bursts.free();
  dmr?.voice.free();
  dmr = null;
  if (announce) post({ type: "dmrListening", freqHz: null });
  untune(resume);
}

function stopAprs(resume = true, announce = true) {
  if (!aprsTimer) return;
  clearInterval(aprsTimer);
  aprsTimer = null;
  aprs?.free();
  aprs = null;
  if (announce) post({ type: "aprsListening", freqHz: null });
  untune(resume);
}

function stopListen(resume = true, announce = true) {
  broadcastToken++;
  if (!listenTimer) return;
  clearInterval(listenTimer);
  listenTimer = null;
  chain?.free();
  chain = null;
  dabTx?.free();
  dabTx = null;
  drmTx?.free();
  drmTx = null;
  airTx?.free();
  airTx = null;
  if (announce) post({ type: "listening", freqHz: null });
  untune(resume);
}

// ---------- television ----------

/** The demo's TV clips and their sounds, by the clips' file (public/demo, scripts/tv_demo_clip.py). */
const tvClips = new Map<string, Promise<[Uint8Array, Uint8Array]>>();
let tvChain: TvChain | null = null;
let tvTx: TvDemo | null = null;
let tvTimer: ReturnType<typeof setInterval> | null = null;
let tvToken = 0;
/** Watching, the clips loading included. */
let tvOn = false;

/** Lines of text as a broadcaster's subtitles: pixels of 16 levels end to end, and the place of each line on a screen of
 *  1920 by 1080. */
function writtenOut(lines: string[]): [Uint8Array, Uint32Array] {
  const [codes, places]: number[][] = [[], []];
  for (const line of lines) {
    const canvas = new OffscreenCanvas(1920, 76);
    const g = canvas.getContext("2d")!;
    g.font = "600 52px sans-serif";
    const width = Math.ceil(g.measureText(line).width) + 48;
    g.fillStyle = "#fff";
    g.fillText(line, 24, 55);
    const { data } = g.getImageData(0, 0, width, canvas.height);
    for (let i = 3; i < data.length; i += 4) codes.push(1 + Math.round((data[i] * 14) / 255));
    places.push(Math.round((1920 - width) / 2), 930, width, canvas.height);
  }
  return [new Uint8Array(codes), new Uint32Array(places)];
}

/** A demo multiplex (DVB-T2, DVB-T or the amateurs' DVB-S2) on air into the TV chain, at the pace of the clock, its programmes playing the demo's
 *  clips; another programme of the same multiplex goes on in the same stream. */
async function startWatch({ system, freqHz, widthHz, service }: Extract<ToRadio, { type: "watch" }>) {
  if (tvChain && tvChain.freqHz === freqHz) {
    tvChain.select(service);
    post({ type: "watching", freqHz });
    return;
  }
  stopListen(false);
  stopTrack(false);
  stopSense(false);
  stopAprs(false);
  stopDmr(false);
  stopSonde(false);
  stopVdl2(false);
  stopAcars(false);
  stopHfdl(false);
  stopAero(false);
  stopTimecode(false);
  stopNavtex(false);
  stopSafetynet(false);
  stopFax(false);
  stopHams(false);
  stopSstv(false);
  stopDsc(false);
  stopSarsat(false);
  stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
  stopAis(false);
  stopWatch(false, false);
  stopMeteor(false);
  stopGeosat(false);
  stopPicture(false);
  const fs = isDvbs(system) ? dvbsRate(widthHz) : (widthHz * 8) / 7;
  tuneTo(freqHz, fs);
  tvOn = true;
  const token = ++tvToken;
  const files = system === "dvbt2" ? ["tv-hevc.bin", "tv-eac3.bin"] : ["tv-dvbt-video.bin", "tv-dvbt-mp2.bin"];
  if (!tvClips.has(files[0])) tvClips.set(files[0], Promise.all([clip(files[0]), clip(files[1])]));
  const [clips, sounds] = await tvClips.get(files[0])!;
  // stopped or replaced while the clips loaded
  if (token !== tvToken) return;
  // the multiplex the sweep finds there: the second one has a second PLP
  const tx = new TvDemo(system, freqHz, Math.max(0, T2_MUXES.findIndex((f) => Math.abs(f - freqHz) < 4e6)), clips, sounds, 13);
  tx.subtitles(...writtenOut(tv_demo_said()));
  const c = new TvChain(system, fs, freqHz, service, post);
  [tvTx, tvChain] = [tx, c];
  post({ type: "watching", freqHz });
  const t0 = performance.now();
  let made = 0;
  tvTimer = setInterval(() => {
    if (tvChain !== c) return;
    let due = ((performance.now() - t0) / 1000) * fs - made;
    // what a busy worker could not make in time is skipped, as a radio's lost transfers are
    if (due > fs) {
      made += due - fs / 4;
      due = fs / 4;
    }
    const n = Math.floor(due / 65_536) * 65_536;
    if (n <= 0) return;
    c.push(aired(tx.next(n), fs, freqHz));
    made += n;
  }, 25);
}

function stopWatch(resume = true, announce = true) {
  tvToken++;
  if (!tvOn) return;
  tvOn = false;
  if (tvTimer) clearInterval(tvTimer);
  tvTimer = null;
  tvChain?.free();
  tvChain = null;
  tvTx?.free();
  tvTx = null;
  if (announce) post({ type: "watching", freqHz: null });
  untune(resume);
}

/** The assembler of the sweep under way, for a new clock correction. */
let sweeping: HackrfSweep | null = null;

async function scan(s: ScanSettings, resume = false) {
  await ready;
  lastScan = s;
  if (timer) clearInterval(timer);
  const [lo, hi] = sweep_range_mhz(Math.max(1, Math.floor(s.loMhz)), Math.min(6000, Math.ceil(s.hiMhz)), 20);
  const n = fft_size(SWEEP.sampleRate, s.binHz);
  const asm = new HackrfSweep(lo, hi, n, SWEEP.sampleRate);
  asm.set_clock(clockPpm);
  sweeping = asm;
  const grid = { startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() };
  if (!resume) post({ type: "grid", grid });
  live.setGrid(grid);
  let sweep = 0;
  let last = performance.now();
  const steps: number[] = [];
  for (let f = lo * 1e6; f < hi * 1e6; f += SWEEP.stepHz) steps.push(f, f + SWEEP.stepHz / 4);
  const once = () => {
    if (hold) return;
    const on = SCENE.filter((e) => rand() < e.duty);
    for (const f of [...steps, lo * 1e6]) asm.push(block(f, n, on));
    const row = asm.take_row();
    if (!row) return;
    const now = performance.now();
    post({ type: "row", row, partial: false, sweep: ++sweep, sweepMs: now - last, mbps: 0 }, [row.buffer]);
    last = now;
  };
  once();
  timer = setInterval(once, 750);
}

onmessage = async (e: MessageEvent<ToRadio>) => {
  const m = e.data;
  if (m.type === "open") {
    clockPpm = 0;
    await ready;
    post({ type: "opened", name: "HackRF (demo)", detail: msg("synthetic data"), minHz: 100e3, maxHz: 6000e6 });
  } else if (m.type === "scan") {
    if (inSession()) {
      lastScan = m.settings;
      deferred = true;
    } else await scan(m.settings);
  }
  else if (m.type === "hold") hold = m.on;
  else if (m.type === "capture") capture(m.id, m.centerHz, m.sampleRate, m.seconds, m.pulses);
  else if (m.type === "listen") listen(m.freqHz, m.settings, m.deemphasisUs);
  // a stop the store asked for goes unannounced: the store has ended the session already, and a late "ended" would
  // end the next one of the same kind it may have started on this radio meanwhile
  else if (m.type === "stopListen") stopListen(true, false);
  else if (m.type === "watch") void startWatch(m);
  else if (m.type === "stopWatch") stopWatch(true, false);
  else if (m.type === "track") track(m.freqHz, m.around);
  else if (m.type === "stopTrack") stopTrack(true, false);
  else if (m.type === "sense") sense(m.freqHz);
  else if (m.type === "stopSense") stopSense(true, false);
  else if (m.type === "aprs") startAprs(m.freqHz, m.around);
  else if (m.type === "stopAprs") stopAprs(true, false);
  else if (m.type === "dmr") startDmr(m.freqHz);
  else if (m.type === "stopDmr") stopDmr(true, false);
  else if (m.type === "sonde") startSonde(m.freqHz, m.around);
  else if (m.type === "stopSonde") stopSonde(true, false);
  else if (m.type === "vdl2") startVdl2(m.channels);
  else if (m.type === "stopVdl2") stopVdl2(true, false);
  else if (m.type === "acars") startAcars(m.freqHz);
  else if (m.type === "stopAcars") stopAcars(true, false);
  else if (m.type === "hfdl") startHfdl(m.freqHz);
  else if (m.type === "stopHfdl") stopHfdl(true, false);
  else if (m.type === "aero") startAero(m.freqHz);
  else if (m.type === "stopAero") stopAero(true, false);
  else if (m.type === "timecode") startTimecode(m.freqHz);
  else if (m.type === "stopTimecode") stopTimecode(true, false);
  else if (m.type === "navtex") startNavtex(m.freqHz);
  else if (m.type === "stopNavtex") stopNavtex(true, false);
  else if (m.type === "safetynet") startSafetynet(m.freqHz);
  else if (m.type === "stopSafetynet") stopSafetynet(true, false);
  else if (m.type === "fax") startFax(m.freqHz);
  else if (m.type === "stopFax") stopFax(true, false);
  else if (m.type === "hams") startHams(m.freqHz);
  else if (m.type === "stopHams") stopHams(true, false);
  else if (m.type === "sstv") startSstv(m.freqHz, m.moreHz);
  else if (m.type === "stopSstv") stopSstv(true, false);
  else if (m.type === "dsc") startDsc(m.freqHz);
  else if (m.type === "stopDsc") stopDsc(true, false);
  else if (m.type === "sarsat") startSarsat(m.freqHz);
  else if (m.type === "stopSarsat") stopSarsat(true, false);
  else if (m.type === "trails") startTrails(m.freqHz);
  else if (m.type === "hydrogen") startHydrogen();
  else if (m.type === "stopTrails") stopTrails(true, false);
  else if (m.type === "stopHydrogen") stopHydrogen(true, false);
  else if (m.type === "galileo") startGalileo();
  else if (m.type === "stopGalileo") stopGalileo(true, false);
  else if (m.type === "ais") startAis(m.freqHz, m.around);
  else if (m.type === "stopAis") stopAis(true, false);
  else if (m.type === "meteor") startMeteor(m.freqHz);
  else if (m.type === "stopMeteor") stopMeteor(true, false);
  else if (m.type === "geosat") startGeosat(m.freqHz);
  else if (m.type === "stopGeosat") stopGeosat(true, false);
  else if (m.type === "picture") startPicture(m.freqHz, m.fm);
  else if (m.type === "stopPicture") stopPicture(true, false);
  else if (m.type === "keepLast") {
    const cs8 = recent?.last(m.bytes);
    if (recent && cs8?.length) post({ type: "capture", id: m.id, cs8: cs8.buffer, sampleRate: recent.fs, centerHz: recent.centerHz, vga: 0, rms: 0 }, [cs8.buffer]);
    else post({ type: "captureFailed", id: m.id, message: "nothing received yet" });
  }
  // nothing to power: it says what a HackRF would
  else if (m.type === "antennaPower") post({ type: "antennaPower", on: m.on });
  else if (m.type === "clock") {
    clockPpm = m.ppm;
    sweeping?.set_clock(m.ppm);
  }
  else if (m.type === "stop" || m.type === "close") {
    stopListen(false);
    stopTrack(false);
    stopSense(false);
    stopAprs(false);
    stopDmr(false);
    stopSonde(false);
    stopVdl2(false);
    stopAcars(false);
    stopHfdl(false);
    stopAero(false);
    stopTimecode(false);
    stopNavtex(false);
    stopSafetynet(false);
    stopFax(false);
    stopHams(false);
    stopSstv(false);
    stopDsc(false);
    stopSarsat(false);
    stopTrails(false);
  stopHydrogen(false);
  stopGalileo(false);
    stopAis(false);
    stopWatch(false);
    stopMeteor(false);
    stopGeosat(false);
    stopPicture(false);
    lastScan = null;
    deferred = false;
    hold = false;
    if (timer) clearInterval(timer);
    timer = null;
    post({ type: m.type === "stop" ? "stopped" : "closed" });
  }
};
