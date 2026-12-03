// Runs the detector (Rust/WASM) for one radio. Separate from the radio worker so a slow analysis never
// stalls USB reads.
import init, { Detector, Identifier, ism_cu8 } from "../dsp/pkg/eter_dsp.js";
import { decode433 } from "./rtl433.ts";
import { scope } from "./scope.ts";
import type { DetectedSignal, FromAnalysis, Identified, ToAnalysis } from "./protocol.ts";

const MIN_INTERVAL_MS = 1000;

const ready = init();
let detector: Detector | null = null;
let identifier: Identifier | null = null;
let dirty = false;
let timer: ReturnType<typeof setTimeout> | null = null;
let lastRun = 0;
let minSweeps = 1;

/** Classes a decoder of ours already confirmed; rtl_433 is for the rest. */
const DECODED = new Set(["lte", "ble", "adsb", "tetra", "dect", "fm_broadcast", "am_voice", "ofdm_lte_nr", "ofdm_dab", "ofdm_dvbt", "ofdm_wifi", "wifi", "wifi_dsss", "dab", "dvbt2"]);

/** Worth an rtl_433 attempt: narrower than 600 kHz, not on all the time, not claimed by another decoder. */
function ismCandidate(r: Identified): boolean {
  const f = r.features;
  return !!f && f.width_hz < 600e3 && f.envelope.duty < 0.9 && !DECODED.has(r.classification.class);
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
    // the recogniser lives as long as the worker, so RDS keeps filling in across captures
    identifier ??= new Identifier();
    const t0 = performance.now();
    const cs8 = new Uint8Array(m.cs8);
    const results = identifier.identify(
      cs8,
      m.sampleRate,
      m.centerHz,
      Float64Array.from(m.targets, (t) => t.freqHz - m.centerHz),
      Float64Array.from(m.targets, (t) => t.widthHz),
      m.targets.map((t) => t.key),
    ) as Identified[];
    // packets that nothing else claimed: rtl_433 knows a couple of hundred device protocols
    for (let i = 0; i < results.length; i++) {
      const r = results[i];
      if (!ismCandidate(r)) continue;
      const t = m.targets[i];
      const events = await decode433(ism_cu8(cs8, m.sampleRate, t.freqHz - m.centerHz), t.freqHz);
      if (!events.length) continue;
      r.ism = events;
      const models = [...new Set(events.map((ev) => ev.model))];
      r.classification = {
        class: "ism_device",
        family: "data",
        confidence: 0.99,
        evidence: [...r.classification.evidence, { key: "rtl433", value: events.length, detail: models.join(", ") }],
      };
    }
    const msg: FromAnalysis = { type: "identified", id: m.id, results, ms: performance.now() - t0 };
    scope.postMessage(msg);
  }
};
