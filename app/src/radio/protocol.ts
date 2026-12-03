// Messages between the main thread and the radio / analysis workers.

export type RadioKind = "hackrf" | "rtlsdr";

export type HackrfGains = { lna: number; vga: number; amp: boolean };

export type ScanSettings = {
  loMhz: number;
  hiMhz: number;
  binHz: number;
  hackrf: HackrfGains;
  /** Tuner gain in dB, null = AGC. */
  rtlGain: number | null;
};

/** Bin grid of one radio's sweep rows. */
export type Grid = { startHz: number; binHz: number; bins: number };

export type ToRadio =
  | { type: "open"; vendorId: number; productId: number; serial: string }
  | { type: "scan"; settings: ScanSettings }
  | { type: "stop" }
  | { type: "close" };

export type FromRadio =
  | { type: "opened"; name: string; detail: string; minHz: number; maxHz: number }
  | { type: "grid"; grid: Grid }
  /** `partial`: a software sweep still in progress (preview only, not fed to the detector). */
  | { type: "row"; row: Float32Array; partial: boolean; sweep: number; sweepMs: number; mbps: number }
  | { type: "stopped" }
  | { type: "closed" }
  | { type: "error"; message: string };

export type SignalKind = "continuous" | "intermittent" | "bursts";

/** Mirrors `detector::Signal` in dsp/src/detector.rs. */
export type DetectedSignal = {
  freq: number;
  freq_lo: number;
  freq_hi: number;
  peak_db: number;
  mean_db: number;
  activity: number;
  kind: SignalKind;
  bursts: number;
  sweeps: number;
  level_db: number;
  clock_spur: boolean;
};

export type ToAnalysis =
  /** `minSweeps`: no analysis before that many sweeps (single-FFT rows are too noisy on their own). */
  | { type: "grid"; grid: Grid; capacity: number; minSweeps: number }
  | { type: "row"; row: Float32Array }
  /** The radio's own fingerprint for the current grid and gains (null: none). */
  | { type: "baseline"; mean: Float32Array | null }
  | { type: "clear" };

export type FromAnalysis = {
  type: "analysis";
  mean: Float32Array;
  max: Float32Array;
  floor: Float32Array;
  signals: DetectedSignal[];
  sweeps: number;
};

/** Finds a device this origin already has permission for (workers cannot show the chooser). */
export async function findDevice(vendorId: number, productId: number, serial: string): Promise<USBDevice> {
  const all = await navigator.usb.getDevices();
  const dev = all.find(
    (d) => d.vendorId === vendorId && d.productId === productId && (d.serialNumber ?? "") === serial,
  );
  if (!dev) throw new Error("device not found or no permission");
  return dev;
}
