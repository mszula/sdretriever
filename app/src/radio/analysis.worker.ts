// Runs the detector (Rust/WASM) for one radio, and in a second copy of this worker its recognition. Separate from
// the radio worker so a slow analysis never stalls USB reads.
import init, { Detector, Identifier, ism_cu8 } from "../dsp/pkg/sdretriever_dsp.js";
import { auracastEvents } from "../auracast.ts";
import { btcEvents } from "../btc.ts";
import { droneEvents } from "../drones.ts";
import { adslEvents } from "../gliders.ts";
import { loraEvents } from "../lora.ts";
import { meterEvents } from "../meters.ts";
import { PULSES } from "../pulses.ts";
import { wpanEvents } from "../zigbee.ts";
import { elrsEvents } from "../elrs.ts";
import { sigfoxEvents } from "../sigfox.ts";
import { zwaveEvents } from "../zwave.ts";
import { decode433 } from "./rtl433.ts";
import { scope } from "./scope.ts";
import type { BroadcastPage, DetectedSignal, FromAnalysis, Identified, ToAnalysis } from "./protocol.ts";

const MIN_INTERVAL_MS = 1000;

const ready = init();
let detector: Detector | null = null;
let identifier: Identifier | null = null;
let dirty = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let lastRun = 0;
let minSweeps = 1;

/** Classes a decoder of ours already confirmed; rtl_433 is for the rest. */
const DECODED = new Set(["lte", "ble", "adsb", "tetra", "dect", "fm_broadcast", "am_voice", "am_broadcast", "analog_tv", "fm_video", "ofdm_lte_nr", "ofdm_dab", "ofdm_dvbt", "ofdm_wifi", "wifi", "wifi_dsss", "dab", "dvbt2", "dvbt", "isdbt", "atsc", "atsc3", "dtmb", "dvbs", "dvbs2", "vor", "ils_loc", "ils_gs", "marker", "ndb", "gsm", "dmr", "dstar", "ysf", "p25", "nxdn", "dpmr", "m17", "sstv", "nbiot", "btc", "adsl", "radiosonde", "vdl2", "lora", "wmbus", "nr", "umts", "acars", "ais", "wpan", "zwave", "sigfox", "elrs", "pocsag", "flex", "eot", "uat", "meteor_lrpt", "geosat", "orbcomm", "fm_voice", "ssb_voice", "dme", "tacan", "iridium", "v2x", "mpt1327", "r09", "tetrapol", "dsc", "sarsat", "argos", "homing", "packet", "drm", "cdr", "hd_radio"]);

/** Worth an rtl_433 attempt: narrower than 600 kHz, not on all the time, not claimed by another decoder. */
/** Where rtl_433's devices are allowed anywhere in the world: 27 and 40 MHz remotes, 169 MHz wM-Bus, 300–470 MHz
 *  (315, 345, 390, 418, 433.92 MHz) and 860–930 MHz (868, 915, 920 MHz). Elsewhere a match is noise taken for a
 *  device (it happened on interference in the VOR band). */
const ISM_BANDS: [number, number][] = [
  [26.9e6, 27.3e6],
  [40.6e6, 40.8e6],
  [169.3e6, 169.6e6],
  [300e6, 470e6],
  [860e6, 930e6],
];

function ismCandidate(r: Identified, freqHz: number): boolean {
  const f = r.features;
  return (
    !!f &&
    f.width_hz < 600e3 &&
    f.envelope.duty < 0.9 &&
    !DECODED.has(r.classification.class) &&
    ISM_BANDS.some(([lo, hi]) => freqHz >= lo && freqHz <= hi)
  );
}

function analyze() {
  timer = null;
  if (!detector || !dirty || detector.sweeps() < minSweeps) return;
  dirty = false;
  lastRun = performance.now();
  const a = detector.analyze();
  const msg: FromAnalysis = {
    type: "analysis",
    mean: a.mean(),
    max: a.max(),
    floor: a.floor(),
    signals: a.signals() as DetectedSignal[],
    sweeps: a.sweeps(),
  };
  a.free();
  scope.postMessage(msg, [msg.mean.buffer, msg.max.buffer, msg.floor.buffer]);
}

function schedule() {
  if (timer) return;
  timer = setTimeout(analyze, Math.max(0, MIN_INTERVAL_MS - (performance.now() - lastRun)));
}

onmessage = async (e: MessageEvent<ToAnalysis>) => {
  await ready;
  const m = e.data;
  if (m.type === "grid") {
    detector?.free();
    detector = new Detector(m.grid.bins, m.grid.startHz, m.grid.binHz, m.capacity);
    minSweeps = m.minSweeps;
  } else if (m.type === "row") {
    detector?.push(m.row);
    dirty = true;
    schedule();
  } else if (m.type === "baseline") {
    if (m.mean) detector?.set_baseline(m.mean);
    else detector?.clear_baseline();
    dirty = true;
    schedule();
  } else if (m.type === "clear") {
    detector?.clear();
  } else if (m.type === "identify") {
    const t0 = performance.now();
    // an answer whatever happens: recognition waits for it
    let results: Identified[] = [];
    let failed = false;
    try {
      results = await identify(m);
    } catch (err) {
      console.error("recognition failed", err);
      failed = true;
    }
    const msg: FromAnalysis = { type: "identified", id: m.id, results, ms: performance.now() - t0, failed, cs8: m.back ? m.cs8 : undefined };
    scope.postMessage(msg, m.back ? [m.cs8] : []);
  }
};

/** So much of a long capture of an LTE carrier tells what it is, s; the rest is for its warnings. */
const LTE_LOOK_S = 0.08;

async function identify(m: Extract<ToAnalysis, { type: "identify" }>): Promise<Identified[]> {
  if (m.warningsHz !== undefined) {
    const results = await identify({ ...m, warningsHz: undefined, cs8: m.cs8.slice(0, 2 * Math.round(LTE_LOOK_S * m.sampleRate)) });
    const pages = identifier!.lte_warnings(new Uint8Array(m.cs8), m.sampleRate, m.warningsHz - m.centerHz, String(Math.round(m.warningsHz / 1e5))) as BroadcastPage[];
    for (const r of results) if (r.lte.length) r.broadcasts = pages;
    return results;
  }
  // the recogniser lives as long as the worker, so RDS keeps filling in across captures
  identifier ??= new Identifier();
  const cs8 = new Uint8Array(m.cs8);
  // a radar's pulses, not IQ
  if (m.pulses)
    return identifier.identify_pulses(
      cs8,
      m.sampleRate,
      m.centerHz,
      Float64Array.from(m.targets, (t) => t.freqHz - m.centerHz),
      Float64Array.from(m.targets, (t) => t.widthHz),
      m.targets.map((t) => t.key),
    ) as Identified[];
  // nor is a transport stream
  if (m.dvbt?.tps)
    return identifier.identify_packets(
      cs8,
      Uint8Array.from(m.dvbt.tps),
      m.dvbt.seconds,
      m.centerHz,
      m.dvbt.widthHz,
      Float64Array.from(m.targets, (t) => t.widthHz),
      m.targets.map((t) => t.key),
    ) as Identified[];
  const results = identifier.identify(
    cs8,
    m.sampleRate,
    m.centerHz,
    Float64Array.from(m.targets, (t) => t.freqHz - m.centerHz),
    Float64Array.from(m.targets, (t) => t.widthHz),
    m.targets.map((t) => t.key),
  ) as Identified[];
  // LoRa transmitters, meters, aircraft on ADS-L, Zigbee, Z-Wave, Sigfox, ExpressLRS and Bluetooth join the device list the way rtl_433's devices do
  for (const r of results) {
    if (r.lora?.packets.length) r.ism = loraEvents(r.lora.packets, m.centerHz);
    if (r.meters?.telegrams.length) r.ism = meterEvents(r.meters.telegrams, m.centerHz);
    if (r.wpan?.networks.length) r.ism = wpanEvents(r.wpan, m.centerHz);
    if (r.zwave?.networks.length) r.ism = zwaveEvents(r.zwave);
    if (r.sigfox?.messages.length) r.ism = sigfoxEvents(r.sigfox);
    if (r.elrs?.links.length) r.ism = elrsEvents(r.elrs);
    if (r.adsl?.aircraft.length) r.ism = adslEvents(r.adsl);
    // on one Wi-Fi channel there can be both
    if (r.btc?.piconets.length) r.ism = [...(r.ism ?? []), ...btcEvents(r.btc)];
    if (r.announced) r.ism = [...(r.ism ?? []), ...auracastEvents(r.announced), ...droneEvents(r.announced)];
  }
  // packets that nothing else claimed: rtl_433 knows a couple of hundred device protocols
  for (let i = 0; i < results.length; i++) {
    const r = results[i];
    const t = m.targets[i];
    if (!ismCandidate(r, t.freqHz)) continue;
    const events = await decode433(ism_cu8(cs8, m.sampleRate, t.freqHz - m.centerHz), t.freqHz);
    if (!events.length) continue;
    r.ism = events;
    const decoded = events.filter((ev) => ev.model !== PULSES);
    const models = [...new Set(decoded.map((ev) => ev.model))];
    // a code that repeats is a transmitter for sure, only not one rtl_433 can name
    const pulses = events.filter((ev) => ev.model === PULSES);
    r.classification = {
      class: "ism_device",
      family: "data",
      confidence: decoded.length ? 0.99 : 0.7,
      evidence: [
        ...r.classification.evidence,
        decoded.length
          ? { key: "rtl433", value: decoded.length, detail: models.join(", ") }
          : { key: "pulse_code", value: pulses.reduce((n, ev) => n + Number(ev.repeats), 0), detail: [...new Set(pulses.map((ev) => String(ev.modulation)))].join(", ") },
      ],
    };
  }
  return results;
}
