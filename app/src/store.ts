// Main-thread state: radio and analysis workers, the inventory and GPS. React reads it via useSyncExternalStore;
// the canvas reads the large arrays straight from here and redraws when `version` changes.
import { useSyncExternalStore } from "react";

import { Geo, type GeoState } from "./geo.ts";
import { Inventory } from "./inventory.ts";
import { HACKRF_USB_FILTERS } from "./radio/hackrf.ts";
import type {
  DetectedSignal,
  FromAnalysis,
  FromRadio,
  Grid,
  RadioKind,
  ScanSettings,
  ToAnalysis,
  ToRadio,
} from "./radio/protocol.ts";

export const RTL_USB_FILTERS: USBDeviceFilter[] = [
  { vendorId: 0x0bda, productId: 0x2832 },
  { vendorId: 0x0bda, productId: 0x2838 },
];

const FILTERS: Record<RadioKind, USBDeviceFilter[]> = { hackrf: HACKRF_USB_FILTERS, rtlsdr: RTL_USB_FILTERS };
const HISTORY = 64; // rows kept for the activity strip
const DETECTOR_SWEEPS: Record<RadioKind, number> = { hackrf: 120, rtlsdr: 20 };
// HackRF rows hold one FFT per bin, so a bin's mean over n sweeps is Gamma-distributed: over 61k bins the
// "6 dB above the floor" test lets through ~127 noise bins at n = 8, ~0.02 at 16, ~0.0002 at 20.
// RTL rows already average ~128 FFTs per step.
const MIN_SWEEPS: Record<RadioKind, number> = { hackrf: 20, rtlsdr: 2 };
const FINGERPRINT_SWEEPS: Record<RadioKind, number> = { hackrf: 20, rtlsdr: 3 };

export type RadioStatus = "absent" | "connecting" | "ready" | "scanning" | "error";

export type RadioState = {
  kind: RadioKind;
  status: RadioStatus;
  name: string;
  detail: string;
  error?: string;
  minHz: number;
  maxHz: number;
  grid?: Grid;
  /** Latest row (complete or, for RTL, the sweep in progress). */
  row?: Float32Array;
  history: Float32Array[];
  mean?: Float32Array;
  max?: Float32Array;
  floor?: Float32Array;
  signals: DetectedSignal[];
  sweeps: number;
  sweepMs: number;
  mbps: number;
  /** A fingerprint exists for the current grid and gains. */
  fingerprint?: { created: number };
  /** Recording a fingerprint (antenna off) is in progress. */
  recording?: { done: number; target: number };
};

export type Preset = { id: string; label: string; settings: ScanSettings };

export const PRESETS: Preset[] = [
  {
    id: "all",
    label: "Całe pasmo 1–6000 MHz",
    settings: { loMhz: 1, hiMhz: 6000, binHz: 100_000, hackrf: { lna: 32, vga: 20, amp: false }, rtlGain: 30 },
  },
  {
    id: "low",
    label: "Do 1100 MHz, czulej",
    settings: { loMhz: 1, hiMhz: 1100, binHz: 100_000, hackrf: { lna: 40, vga: 30, amp: true }, rtlGain: 40 },
  },
  {
    id: "ism",
    label: "ISM i krótkofalówki 400–900 MHz",
    settings: { loMhz: 400, hiMhz: 900, binHz: 25_000, hackrf: { lna: 40, vga: 30, amp: true }, rtlGain: 40 },
  },
];

function emptyRadio(kind: RadioKind): RadioState {
  return {
    kind,
    status: "absent",
    name: kind === "hackrf" ? "HackRF" : "RTL-SDR",
    detail: "",
    minHz: 0,
    maxHz: 0,
    history: [],
    signals: [],
    sweeps: 0,
    sweepMs: 0,
    mbps: 0,
  };
}

type Snapshot = {
  version: number;
  radios: Record<RadioKind, RadioState>;
  settings: ScanSettings;
  presetId: string;
  scanning: boolean;
  geo: GeoState;
  inventoryVersion: number;
  sessionStart: number;
  usbSupported: boolean;
};

class Store {
  readonly inventory = new Inventory();
  readonly geo = new Geo();
  private workers = {} as Record<RadioKind, { radio: Worker; analysis: Worker }>;
  private listeners = new Set<() => void>();
  private sessionId: number | null = null;
  private recordings: Partial<Record<RadioKind, { sum: Float64Array; count: Uint16Array; done: number; target: number }>> = {};

  snap: Snapshot = {
    version: 0,
    radios: { hackrf: emptyRadio("hackrf"), rtlsdr: emptyRadio("rtlsdr") },
    settings: PRESETS[0].settings,
    presetId: PRESETS[0].id,
    scanning: false,
    geo: { status: "off" },
    inventoryVersion: 0,
    sessionStart: Date.now(),
    usbSupported: typeof navigator !== "undefined" && "usb" in navigator,
  };

  async init() {
    await this.inventory.open();
    this.geo.subscribe((g) => this.set({ geo: g }));
    this.geo.resume();
    this.bump({ inventoryVersion: 1 });
    if (new URLSearchParams(location.search).has("demo")) this.attachDemo();
    if (!this.snap.usbSupported) return;
    // reopen radios this origin already has permission for
    for (const d of await navigator.usb.getDevices()) this.attach(d);
    navigator.usb.addEventListener("connect", (e) => this.attach((e as USBConnectionEvent).device));
    navigator.usb.addEventListener("disconnect", (e) => {
      const kind = kindOf((e as USBConnectionEvent).device);
      if (kind) this.detach(kind);
    });
  }

  subscribe = (l: () => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  private set(patch: Partial<Snapshot>) {
    this.snap = { ...this.snap, ...patch, version: this.snap.version + 1 };
    for (const l of this.listeners) l();
  }

  private bump(patch: Partial<Snapshot> = {}) {
    this.set(patch);
  }

  private setRadio(kind: RadioKind, patch: Partial<RadioState>) {
    this.set({ radios: { ...this.snap.radios, [kind]: { ...this.snap.radios[kind], ...patch } } });
  }

  /** Shows Chrome's device chooser; needs a click. */
  async connect(kind: RadioKind) {
    const d = await navigator.usb.requestDevice({ filters: FILTERS[kind] });
    this.attach(d);
  }

  private attach(d: USBDevice) {
    const kind = kindOf(d);
    if (!kind || this.workers[kind]) return;
    const radio =
      kind === "hackrf"
        ? new Worker(new URL("./radio/hackrf.worker.ts", import.meta.url), { type: "module" })
        : new Worker(new URL("./radio/rtlsdr.worker.ts", import.meta.url), { type: "module" });
    this.spawn(kind, radio, { type: "open", vendorId: d.vendorId, productId: d.productId, serial: d.serialNumber ?? "" });
  }

  /** ?demo: a synthetic HackRF, for working on the app without hardware. */
  private attachDemo() {
    const radio = new Worker(new URL("./radio/demo.worker.ts", import.meta.url), { type: "module" });
    this.spawn("hackrf", radio, { type: "open", vendorId: 0, productId: 0, serial: "" });
  }

  private spawn(kind: RadioKind, radio: Worker, open: ToRadio) {
    const analysis = new Worker(new URL("./radio/analysis.worker.ts", import.meta.url), { type: "module" });
    this.workers[kind] = { radio, analysis };
    radio.onmessage = (e: MessageEvent<FromRadio>) => this.onRadio(kind, e.data);
    analysis.onmessage = (e: MessageEvent<FromAnalysis>) => this.onAnalysis(kind, e.data);
    this.setRadio(kind, { ...emptyRadio(kind), status: "connecting" });
    this.toRadio(kind, open);
  }

  private detach(kind: RadioKind) {
    const w = this.workers[kind];
    if (!w) return;
    w.radio.terminate();
    w.analysis.terminate();
    delete this.workers[kind];
    this.setRadio(kind, emptyRadio(kind));
    if (!Object.keys(this.workers).length && this.snap.scanning) this.stop();
  }

  private toRadio(kind: RadioKind, m: ToRadio) {
    this.workers[kind]?.radio.postMessage(m);
  }

  private toAnalysis(kind: RadioKind, m: ToAnalysis, transfer: Transferable[] = []) {
    this.workers[kind]?.analysis.postMessage(m, transfer);
  }

  private onRadio(kind: RadioKind, m: FromRadio) {
    const r = this.snap.radios[kind];
    switch (m.type) {
      case "opened":
        this.setRadio(kind, { status: "ready", name: m.name, detail: m.detail, minHz: m.minHz, maxHz: m.maxHz });
        if (this.snap.scanning) this.toRadio(kind, { type: "scan", settings: this.snap.settings });
        break;
      case "grid":
        delete this.recordings[kind]; // a fingerprint only fits the grid it was recorded on
        this.setRadio(kind, {
          grid: m.grid,
          row: undefined,
          history: [],
          mean: undefined,
          max: undefined,
          floor: undefined,
          signals: [],
          sweeps: 0,
          recording: undefined,
          fingerprint: undefined,
        });
        this.toAnalysis(kind, { type: "grid", grid: m.grid, capacity: DETECTOR_SWEEPS[kind], minSweeps: MIN_SWEEPS[kind] });
        void this.loadFingerprint(kind);
        break;
      case "row": {
        const patch: Partial<RadioState> = { row: m.row, sweepMs: m.sweepMs, status: "scanning" };
        if (!m.partial) {
          patch.history = [m.row, ...r.history].slice(0, HISTORY);
          patch.sweeps = m.sweep;
          patch.mbps = m.mbps;
          // rows recorded without the antenna go to the fingerprint, not to the detector or the inventory
          if (this.recordings[kind]) this.addToFingerprint(kind, m.row);
          else this.toAnalysis(kind, { type: "row", row: m.row.slice() });
        }
        this.setRadio(kind, patch);
        break;
      }
      case "stopped":
        this.setRadio(kind, { status: r.status === "error" ? "error" : "ready" });
        break;
      case "error":
        this.setRadio(kind, { status: "error", error: m.message });
        break;
      case "closed":
        break;
    }
  }

  private onAnalysis(kind: RadioKind, m: FromAnalysis) {
    this.setRadio(kind, { mean: m.mean, max: m.max, floor: m.floor, signals: m.signals });
    void this.inventory.record(kind, m.signals, this.geo.position).then((saved) => {
      if (saved) this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    });
  }

  private fingerprintKey(kind: RadioKind): string | null {
    const g = this.snap.radios[kind].grid;
    if (!g) return null;
    const s = this.snap.settings;
    const gain = kind === "hackrf" ? `${s.hackrf.lna}/${s.hackrf.vga}/${s.hackrf.amp ? 1 : 0}` : `${s.rtlGain ?? "agc"}`;
    return `${kind}|${Math.round(g.startHz)}|${g.binHz.toFixed(2)}|${g.bins}|${gain}`;
  }

  private async loadFingerprint(kind: RadioKind) {
    const key = this.fingerprintKey(kind);
    if (!key) return;
    const f = await this.inventory.getFingerprint(key);
    this.toAnalysis(kind, { type: "baseline", mean: f ? f.mean.slice() : null });
    this.setRadio(kind, { fingerprint: f ? { created: f.created } : undefined });
  }

  /** Starts collecting sweeps for the radio's fingerprint; the antenna must be off. Needs a running scan. */
  recordFingerprint(kind: RadioKind) {
    const g = this.snap.radios[kind].grid;
    if (!g || !this.snap.scanning) return;
    const target = FINGERPRINT_SWEEPS[kind];
    this.recordings[kind] = { sum: new Float64Array(g.bins), count: new Uint16Array(g.bins), done: 0, target };
    this.setRadio(kind, { recording: { done: 0, target } });
  }

  cancelFingerprint(kind: RadioKind) {
    delete this.recordings[kind];
    this.setRadio(kind, { recording: undefined });
  }

  private addToFingerprint(kind: RadioKind, row: Float32Array) {
    const rec = this.recordings[kind]!;
    for (let i = 0; i < rec.sum.length; i++) {
      const v = row[i];
      if (v === v) {
        rec.sum[i] += 10 ** (v / 10);
        rec.count[i]++;
      }
    }
    rec.done++;
    this.setRadio(kind, { recording: { done: rec.done, target: rec.target } });
    if (rec.done >= rec.target) void this.saveFingerprint(kind);
  }

  private async saveFingerprint(kind: RadioKind) {
    const rec = this.recordings[kind];
    const key = this.fingerprintKey(kind);
    delete this.recordings[kind];
    if (!rec || !key) return;
    const mean = new Float32Array(rec.sum.length);
    for (let i = 0; i < mean.length; i++) mean[i] = rec.count[i] ? 10 * Math.log10(rec.sum[i] / rec.count[i]) : NaN;
    const created = Date.now();
    await this.inventory.putFingerprint({ key, radio: kind, created, mean });
    this.toAnalysis(kind, { type: "baseline", mean: mean.slice() });
    this.setRadio(kind, { recording: undefined, fingerprint: { created } });
  }

  async deleteFingerprint(kind: RadioKind) {
    const key = this.fingerprintKey(kind);
    if (!key) return;
    await this.inventory.deleteFingerprint(key);
    this.toAnalysis(kind, { type: "baseline", mean: null });
    this.setRadio(kind, { fingerprint: undefined });
  }

  choosePreset(id: string) {
    const p = PRESETS.find((x) => x.id === id);
    if (p) this.applySettings(p.settings, id);
  }

  applySettings(settings: ScanSettings, presetId = "custom") {
    this.set({ settings, presetId });
    if (this.snap.scanning) this.restart();
  }

  private readyRadios(): RadioKind[] {
    return (Object.keys(this.workers) as RadioKind[]).filter((k) => {
      const s = this.snap.radios[k].status;
      return s === "ready" || s === "scanning" || s === "error";
    });
  }

  async start() {
    const radios = this.readyRadios();
    if (!radios.length) return;
    this.set({ scanning: true, sessionStart: Date.now() });
    for (const k of radios) {
      this.setRadio(k, { error: undefined });
      this.toRadio(k, { type: "scan", settings: this.snap.settings });
    }
    this.sessionId = await this.inventory.startSession({
      start: Date.now(),
      radios,
      settings: this.snap.settings,
      place: this.geo.position ?? undefined,
    });
  }

  private restart() {
    for (const k of this.readyRadios()) this.toRadio(k, { type: "scan", settings: this.snap.settings });
  }

  stop() {
    this.set({ scanning: false });
    for (const k of Object.keys(this.workers) as RadioKind[]) this.toRadio(k, { type: "stop" });
    if (this.sessionId !== null) void this.inventory.endSession(this.sessionId);
    this.sessionId = null;
  }

  async forgetInventory() {
    await this.inventory.forgetAll();
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  async exportInventory() {
    const blob = new Blob([await this.inventory.exportJson()], { type: "application/json" });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `eter-${new Date().toISOString().slice(0, 16).replace(":", "")}.json`;
    a.click();
    URL.revokeObjectURL(a.href);
  }
}

function kindOf(d: USBDevice): RadioKind | null {
  const hit = (fs: USBDeviceFilter[]) => fs.some((f) => f.vendorId === d.vendorId && f.productId === d.productId);
  if (hit(HACKRF_USB_FILTERS)) return "hackrf";
  if (hit(RTL_USB_FILTERS)) return "rtlsdr";
  return null;
}

export const store = new Store();

// handy for poking at live data from the console during development
if (import.meta.env.DEV) (globalThis as { eter?: Store }).eter = store;

export function useStore(): Snapshot {
  return useSyncExternalStore(store.subscribe, () => store.snap);
}
