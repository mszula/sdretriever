// Runs the detector (Rust/WASM) for one radio. Separate from the radio worker so a slow analysis never
// stalls USB reads.
import init, { Detector, Identifier } from "../dsp/pkg/eter_dsp.js";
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
    const results = identifier.identify(
      new Uint8Array(m.cs8),
      m.sampleRate,
      m.centerHz,
      Float64Array.from(m.targets, (t) => t.freqHz - m.centerHz),
      Float64Array.from(m.targets, (t) => t.widthHz),
      m.targets.map((t) => t.key),
    ) as Identified[];
    const msg: FromAnalysis = { type: "identified", id: m.id, results, ms: performance.now() - t0 };
    scope.postMessage(msg);
  }
};
