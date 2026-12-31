// HackRF driver over WebUSB: the same vendor requests as libhackrf, bulk IN from endpoint 0x81.
// Works in a window, a worker and Node (the `usb` package exposes a WebUSB-compatible API), hence no imports besides the
// declaration's.
import { CannotSweep, GSM_SPAN, NARROW, type RadioSpec } from "./spec.ts";

export const HACKRF_USB_FILTERS: USBDeviceFilter[] = [
  { vendorId: 0x1d50, productId: 0x6089 }, // HackRF One, also a PortaPack in HackRF mode
  { vendorId: 0x1d50, productId: 0x604b }, // Jawbreaker
  { vendorId: 0x1d50, productId: 0xcc15 }, // rad1o
];

/** The steps of the LNA, dB, on all boards but the Pro. */
export const LNA_STEPS = [0, 8, 16, 24, 32, 40] as const;

export const HACKRF: RadioSpec = {
  name: "HackRF",
  usb: HACKRF_USB_FILTERS,
  features: new Set(["listen", "capture", "record", "track", "sense", "aprs", "dmr", "sonde", "vdl2", "acars", "ais", "dsc", "sarsat", "trails", "hydrogen", "galileo", "meteor", "geosat", "sstv", "safetynet", "aero", "hfdl", "navtex", "fax", "hams", "timecode", "tv", "dvbs", "picture", "camera", "airband"]),
  sweep: {
    software: false,
    // rows hold one FFT per bin, so a bin's mean over n sweeps is Gamma-distributed: over 61k bins the "6 dB above the
    // floor" test lets through ~127 noise bins at n = 8, ~0.02 at 16, ~0.0002 at 20
    minSweeps: 20,
    // it sweeps the whole band in about a second: half a minute finds most of what there is, also what is not on all
    // the time, so one round gets to it all
    lookMs: 30_000,
    // with one FFT per bin, below 10 dB much of what the detector finds is noise
    checkDb: 10,
    detectorSweeps: 120,
    fingerprintSweeps: 20,
    spareOrder: 1,
    // automatic rows are on the scale of 32 + 20 dB (REF_GAIN): a fingerprint recorded there still fits
    gainKey: ({ hackrf: h }) => (!h.auto ? `${h.lna}/${h.vga}/${h.amp ? 1 : 0}` : h.amp ? "auto/1" : "32/20/0"),
  },
  capture: { narrow: NARROW, gsmSpan: GSM_SPAN, wide: true, inSession: false },
  maxRecordFs: 20e6,
  clockSpurs: true,
  lna: LNA_STEPS,
  // antenna port power: 3.0–3.3 V, up to 50 mA
  antennaPower: { volts: 3.3 },
};

const REQUEST = {
  setTransceiverMode: 1,
  setSampleRate: 6,
  setBasebandFilter: 7,
  boardIdRead: 14,
  versionStringRead: 15,
  setFreq: 16,
  ampEnable: 17,
  setLnaGain: 19,
  setVgaGain: 20,
  antennaEnable: 23,
  initSweep: 26,
} as const;

export const MODE = { off: 0, receive: 1, receiveSweep: 5 } as const;

/** What the boards differ in. `lna`: the gains its LNA has, dB. `offsetTuning`: it sets its oscillators beside the frequency
 *  it is given, how far depends on the sample rate. */
export type Board = { name: string; minHz: number; lna: readonly number[]; offsetTuning?: boolean };

const older = (name: string): Board => ({ name, minHz: 1e6, lna: LNA_STEPS });

/** By the id the firmware gives (platform_detect.h). A Pro has another transceiver (MAX2831), whose LNA has three gains:
 *  asked for 0 or 8 dB it gives the first, for 16 or 24 the second, for 32 or 40 the third (max2831.c). */
const BOARDS: Record<number, Board> = {
  0: older("Jellybean"),
  1: older("Jawbreaker"),
  2: older("HackRF One"),
  3: older("rad1o"),
  4: older("HackRF One r9"),
  5: { name: "HackRF Pro", minHz: 0.1e6, lna: [0, 17, 33], offsetTuning: true },
};

/** What a HackRF is taken for until it says. */
export const HACKRF_ONE = BOARDS[2];

/** MAX2837 baseband filters, Hz. */
const BASEBAND_FILTERS = [
  1_750_000, 2_500_000, 3_500_000, 5_000_000, 5_500_000, 6_000_000, 7_000_000, 8_000_000, 9_000_000, 10_000_000,
  12_000_000, 14_000_000, 15_000_000, 20_000_000, 24_000_000, 28_000_000,
];

/** Widest filter not wider than `hz` (as hackrf_compute_baseband_filter_bw). */
export function basebandFilter(hz: number): number {
  let best = BASEBAND_FILTERS[0];
  for (const f of BASEBAND_FILTERS) if (f <= hz) best = f;
  return best;
}

export const SWEEP = {
  sampleRate: 20_000_000,
  stepHz: 20_000_000,
  offsetHz: 7_500_000,
  bytesPerStep: 16384,
  filterHz: 15_000_000,
  interleaved: 1,
} as const;

const TRANSFER_SIZE = 262_144; // 16 blocks of 16384 B, as libhackrf
const IN_FLIGHT = 6; // transfers queued at once so the radio never waits for the host

/** `lna`: one of the board's. */
export type Gains = { lna: number; vga: number; amp: boolean };

export class HackRF {
  readonly usb: USBDevice;
  /** The reception under way, if any. */
  private stream: object | null = null;
  private loops: Promise<void>[] = [];
  /** Bytes received since the start of reception, for throughput stats. */
  bytes = 0;
  /** DC on the antenna port, as `hackrf_transfer -p 1`. */
  private antenna = false;

  private constructor(usb: USBDevice) {
    this.usb = usb;
  }

  static async open(usb: USBDevice): Promise<HackRF> {
    if (!usb.opened) await usb.open();
    if (usb.configuration?.configurationValue !== 1) await usb.selectConfiguration(1);
    await usb.claimInterface(0);
    const h = new HackRF(usb);
    await h.setMode(MODE.off);
    return h;
  }

  /** USB API version from bcdDevice, e.g. 0x0111. Sweep mode needs at least 0x0102. */
  get api(): number {
    const u = this.usb;
    return (u.deviceVersionMajor << 8) | (u.deviceVersionMinor << 4) | u.deviceVersionSubminor;
  }

  get serial(): string {
    return this.usb.serialNumber ?? "";
  }

  private async out(request: number, value = 0, index = 0, data?: Uint8Array<ArrayBuffer>): Promise<void> {
    const r = await this.usb.controlTransferOut(
      { requestType: "vendor", recipient: "device", request, value, index },
      data ?? new Uint8Array(0),
    );
    if (r.status !== "ok") throw new Error(`HackRF: request ${request} returned ${r.status}`);
  }

  private async in(request: number, length: number, value = 0, index = 0): Promise<DataView> {
    const r = await this.usb.controlTransferIn(
      { requestType: "vendor", recipient: "device", request, value, index },
      length,
    );
    if (r.status !== "ok" || !r.data) throw new Error(`HackRF: read ${request} returned ${r.status}`);
    return r.data;
  }

  async board(): Promise<Board> {
    const id = (await this.in(REQUEST.boardIdRead, 1)).getUint8(0);
    return BOARDS[id] ?? older(`board ${id}`);
  }

  async firmware(): Promise<string> {
    const d = await this.in(REQUEST.versionStringRead, 255);
    return new TextDecoder().decode(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)).replace(/\0.*$/, "");
  }

  async setMode(mode: number): Promise<void> {
    await this.out(REQUEST.setTransceiverMode, mode);
  }

  /** Sample rate in whole Hz (divider 1). */
  async setSampleRate(hz: number): Promise<void> {
    const d = new DataView(new ArrayBuffer(8));
    d.setUint32(0, Math.round(hz), true);
    d.setUint32(4, 1, true);
    await this.out(REQUEST.setSampleRate, 0, 0, new Uint8Array(d.buffer));
  }

  async setBasebandFilter(hz: number): Promise<void> {
    const bw = basebandFilter(hz);
    await this.out(REQUEST.setBasebandFilter, bw & 0xffff, bw >>> 16);
  }

  async setFrequency(hz: number): Promise<void> {
    const mhz = Math.floor(hz / 1e6);
    const d = new DataView(new ArrayBuffer(8));
    d.setUint32(0, mhz, true);
    d.setUint32(4, Math.round(hz - mhz * 1e6), true);
    await this.out(REQUEST.setFreq, 0, 0, new Uint8Array(d.buffer));
  }

  async setGains(g: Gains): Promise<void> {
    const lna = Math.max(0, Math.min(40, g.lna)) & ~7; // a Pro gives its 17 dB for 16, its 33 for 32
    const vga = Math.max(0, Math.min(62, g.vga)) & ~1;
    if ((await this.in(REQUEST.setLnaGain, 1, 0, lna)).getUint8(0) === 0) throw new Error("HackRF rejected LNA gain");
    if ((await this.in(REQUEST.setVgaGain, 1, 0, vga)).getUint8(0) === 0) throw new Error("HackRF rejected VGA gain");
    await this.out(REQUEST.ampEnable, g.amp ? 1 : 0);
  }

  /** Powers the antenna port (or stops), and keeps it so through every reception after this: the firmware turns it off
   *  when the radio goes idle. Not in the middle of a sweep, which a request can stop (see hardware-radio.ts). */
  async setAntennaPower(on: boolean): Promise<void> {
    await this.out(REQUEST.antennaEnable, on ? 1 : 0);
    this.antenna = on;
  }

  /** Once the radio receives: the port's power again, if it was asked for. */
  private async antennaBack(): Promise<void> {
    if (this.antenna) await this.out(REQUEST.antennaEnable, 1);
  }

  /** Ranges in MHz (up to 10), each a whole number of 20 MHz steps long. */
  private async initSweep(rangesMhz: [number, number][]): Promise<void> {
    if (this.api < 0x0102) throw new CannotSweep(`firmware too old for sweep mode (API ${this.api.toString(16)})`);
    const d = new DataView(new ArrayBuffer(9 + rangesMhz.length * 4));
    d.setUint32(0, SWEEP.stepHz, true);
    d.setUint32(4, SWEEP.offsetHz, true);
    d.setUint8(8, SWEEP.interleaved);
    rangesMhz.forEach(([lo, hi], i) => {
      d.setUint16(9 + i * 4, lo, true);
      d.setUint16(11 + i * 4, hi, true);
    });
    const n = SWEEP.bytesPerStep;
    await this.out(REQUEST.initSweep, n & 0xffff, n >>> 16, new Uint8Array(d.buffer));
  }

  /** Sweeps like `hackrf_sweep`; data (16384 B blocks with a 0x7F7F header) goes to `onData`. */
  async startSweep(rangesMhz: [number, number][], g: Gains, onData: (d: DataView) => void): Promise<void> {
    await this.stop();
    await this.setSampleRate(SWEEP.sampleRate);
    await this.setBasebandFilter(SWEEP.filterHz);
    await this.setGains(g);
    await this.initSweep(rangesMhz);
    await this.setMode(MODE.receiveSweep);
    await this.antennaBack();
    this.startLoops(onData);
  }

  /** Plain IQ reception (int8 I/Q) at a fixed frequency; the baseband filter is 3/4 of the rate unless given. */
  /** The stream under way, to tell it from one started after it; null when none. */
  get streaming(): object | null {
    return this.stream;
  }

  async startReceive(freqHz: number, sampleRate: number, g: Gains, onData: (d: DataView) => void, filterHz?: number): Promise<void> {
    await this.stop();
    await this.setSampleRate(sampleRate);
    await this.setBasebandFilter(filterHz ?? sampleRate * 0.75);
    await this.setFrequency(freqHz);
    await this.setGains(g);
    await this.setMode(MODE.receive);
    await this.antennaBack();
    this.startLoops(onData);
  }

  private startLoops(onData: (d: DataView) => void): void {
    const stream = (this.stream = {});
    this.bytes = 0;
    const loop = async () => {
      while (this.stream === stream) {
        let r: USBInTransferResult;
        try {
          r = await this.usb.transferIn(1, TRANSFER_SIZE);
        } catch (e) {
          if (this.stream !== stream) return; // cancelled by stop()
          throw e;
        }
        if (this.stream !== stream) return;
        if (r.status !== "ok") throw new Error(`HackRF: transfer returned ${r.status}`);
        if (r.data) {
          this.bytes += r.data.byteLength;
          onData(r.data);
        }
      }
    };
    this.loops = Array.from({ length: IN_FLIGHT }, loop);
  }

  /** Resolves when reception stops; rejects if a loop fails (e.g. the device was unplugged). */
  async done(): Promise<void> {
    await Promise.all(this.loops);
  }

  async stop(): Promise<void> {
    if (!this.stream) return;
    this.stream = null;
    await this.setMode(MODE.off).catch(() => {});
    // releasing the interface cancels in-flight transfers; otherwise stale data would reach the next reception
    await this.usb.releaseInterface(0).catch(() => {});
    // a transfer that never comes back must not hold everything up: in Chrome one stop in a hundred does not see
    // them all cancelled
    await Promise.race([Promise.allSettled(this.loops), new Promise((r) => setTimeout(r, 250))]);
    this.loops = [];
    await this.usb.claimInterface(0);
  }

  async close(): Promise<void> {
    await this.stop().catch(() => {});
    if (this.antenna) await this.setAntennaPower(false).catch(() => {});
    await this.usb.close().catch(() => {});
  }
}
