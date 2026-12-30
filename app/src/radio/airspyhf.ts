// Airspy HF+ (Dual Port, Discovery) over WebUSB: the vendor requests of libairspyhf, bulk IN from endpoint 1.
// The radio sends IQ itself (16-bit pairs, Q first). libairspyhf corrects the IQ balance of its zero-IF rates with
// an adaptive filter; we leave that out and prefer a low-IF rate where the firmware has one.
// Works in a window, a worker and Node, hence no imports besides the declaration's.
// Request numbers and tuning after libairspyhf: BSD-3-Clause, (c) 2013-2023 Youssef Touil, (c) 2013-2017 Ian
// Gilmour, Benjamin Vernoux, (c) 2013 Michael Ossmann, (c) 2012 Jared Boone. Full text: THIRD-PARTY-NOTICES.md.
import { SOFTWARE_SWEEP, type Range, type RadioSpec } from "./spec.ts";

export const AIRSPYHF_USB_FILTERS: USBDeviceFilter[] = [
  { vendorId: 0x03eb, productId: 0x800c }, // Airspy HF+ Dual Port, HF+ Discovery
];

export const AIRSPYHF: RadioSpec = {
  name: "Airspy HF+",
  usb: AIRSPYHF_USB_FILTERS,
  // Narrow signals up to 260 MHz, in at most 912 kS/s. Not the decoders above that, and not ACARS: its channels lie
  // further apart than the band is wide, so some would be missing.
  features: new Set(["listen", "capture", "record", "aprs", "dmr", "vdl2", "hfdl", "navtex", "fax", "hams", "ais", "dsc", "trails", "meteor", "sstv", "timecode"]),
  sweep: SOFTWARE_SWEEP,
  capture: {
    // 912 kS/s is 2 × 456 kHz, so FM decimates evenly; ±345 kHz of it is good even where the firmware has only 768 kS/s
    narrow: { sampleRate: 912_000, seconds: 1.5, span: 140e3 },
    shiftHz: 150e3,
    gsmSpan: 0, // GSM is above its range
    wide: false,
    inSession: true,
  },
  maxWidthHz: 400e3,
  maxRecordFs: 912e3,
  clockSpurs: false,
  antennaPower: null,
};

const REQUEST = {
  receiverMode: 1,
  setFreq: 2,
  getSampleRates: 3,
  setSampleRate: 4,
  getVersionString: 9,
  setAgc: 10,
  setAgcThreshold: 11,
  setAtt: 12,
  setLna: 13,
  getSampleRateArchitectures: 14,
  getFilterGain: 15,
  getFreqDelta: 16,
  getAttSteps: 19,
} as const;

const MODE = { off: 0, on: 1 } as const;
const ENDPOINT = 1;
const TRANSFER_SIZE = 16_384; // 4096 IQ samples, as libairspyhf
/** The lowest LO, kHz: zero-IF and low-IF rates (MIN_ZERO_IF_LO, MIN_LOW_IF_LO). */
const MIN_LO_KHZ = { zeroIf: 180, lowIf: 84 } as const;

/** Tuning range and the gap between its HF and VHF inputs, Hz. */
export const AIRSPYHF_RANGE: Range = { minHz: 10e3, maxHz: 260e6, gap: [31e6, 60e6] };

/** A transfer (pairs of int16: Q, then I) to interleaved I/Q floats, as convert_samples without the DSP. */
export function hfToFloat(raw: DataView, out: Float32Array, at: number, gain: number): number {
  const n = Math.min(raw.byteLength >> 2, (out.length - at) >> 1);
  const scale = gain / 32768;
  for (let i = 0; i < n; i++) {
    out[at + 2 * i] = raw.getInt16(4 * i + 2, true) * scale;
    out[at + 2 * i + 1] = raw.getInt16(4 * i, true) * scale;
  }
  return 2 * n;
}

/** How loud a transfer is before that gain: the RMS on the scale of 8-bit samples (127.5 is full scale), and the share
 *  of samples at either end. */
export function hfLevel(raw: DataView): { rms: number; clip: number } {
  const n = raw.byteLength >> 1;
  let sum = 0;
  let clip = 0;
  for (let i = 0; i < n; i++) {
    const v = raw.getInt16(2 * i, true);
    sum += v * v;
    if (v === -32768 || v === 32767) clip++;
  }
  return { rms: (Math.sqrt(sum / Math.max(1, n)) * 127.5) / 32768, clip: clip / Math.max(1, n) };
}

export class AirspyHf {
  readonly usb: USBDevice;
  /** IQ sample rates, as the firmware lists them, and for each whether it is low-IF (no IQ correction needed). */
  sampleRates: number[] = [];
  lowIf: boolean[] = [];
  attSteps: number[] = [];
  sampleRate = 0;
  private isLowIf = false;
  private filterGain = 1;
  private loKhz = 0;
  private deltaHz = 0;
  private receiving = false;

  private constructor(usb: USBDevice) {
    this.usb = usb;
  }

  static async open(usb: USBDevice): Promise<AirspyHf> {
    if (!usb.opened) await usb.open();
    if (usb.configuration?.configurationValue !== 1) await usb.selectConfiguration(1);
    await usb.claimInterface(0);
    const a = new AirspyHf(usb);
    await a.setMode(MODE.off);
    await a.readCapabilities();
    return a;
  }

  get serial(): string {
    return this.usb.serialNumber ?? "";
  }

  /** "Airspy HF+ Discovery" or "Airspy HF+", from the USB product name. */
  get model(): string {
    return /discovery/i.test(this.usb.productName ?? "") ? "Airspy HF+ Discovery" : "Airspy HF+";
  }

  private async out(request: number, value = 0, index = 0, data?: Uint8Array<ArrayBuffer>): Promise<void> {
    const r = await this.usb.controlTransferOut(
      { requestType: "vendor", recipient: "device", request, value, index },
      data ?? new Uint8Array(0),
    );
    if (r.status !== "ok") throw new Error(`Airspy HF+: request ${request} returned ${r.status}`);
  }

  private async in(request: number, length: number, value = 0, index = 0): Promise<DataView> {
    const r = await this.usb.controlTransferIn({ requestType: "vendor", recipient: "device", request, value, index }, length);
    if (r.status !== "ok" || !r.data) throw new Error(`Airspy HF+: read ${request} returned ${r.status}`);
    return r.data;
  }

  /** Sample rates, their architectures and the attenuator steps, with libairspyhf's fallbacks for old firmware. */
  private async readCapabilities() {
    try {
      const count = (await this.in(REQUEST.getSampleRates, 4, 0, 0)).getUint32(0, true);
      if (count > 0 && count <= 100) {
        const d = await this.in(REQUEST.getSampleRates, 4 * count, 0, count);
        this.sampleRates = Array.from({ length: d.byteLength >> 2 }, (_, i) => d.getUint32(4 * i, true));
      }
    } catch {
      // below
    }
    if (this.sampleRates.length === 0) this.sampleRates = [768_000];
    try {
      const d = await this.in(REQUEST.getSampleRateArchitectures, this.sampleRates.length, 0, this.sampleRates.length);
      this.lowIf = this.sampleRates.map((_, i) => i < d.byteLength && d.getUint8(i) !== 0);
    } catch {
      this.lowIf = this.sampleRates.map(() => false); // zero-IF everywhere, as libairspyhf assumes
    }
    try {
      const count = (await this.in(REQUEST.getAttSteps, 4, 0, 0)).getUint32(0, true);
      if (count > 0 && count <= 32) {
        const d = await this.in(REQUEST.getAttSteps, 4 * count, 0, count);
        this.attSteps = Array.from({ length: d.byteLength >> 2 }, (_, i) => d.getFloat32(4 * i, true));
      }
    } catch {
      // below
    }
    if (this.attSteps.length === 0) this.attSteps = Array.from({ length: 9 }, (_, i) => 6 * i);
  }

  /** The rate a sweep should use: the fastest low-IF one (its image is rejected in hardware), else the fastest. */
  sweepRate(): number {
    const low = this.sampleRates.filter((_, i) => this.lowIf[i]);
    return Math.max(...(low.length > 0 ? low : this.sampleRates));
  }

  async firmware(): Promise<string> {
    const d = await this.in(REQUEST.getVersionString, 127);
    return new TextDecoder().decode(new Uint8Array(d.buffer, d.byteOffset, d.byteLength)).replace(/\0.*$/s, "");
  }

  async setMode(mode: number): Promise<void> {
    await this.out(REQUEST.receiverMode, mode);
  }

  private async sendLo(khz: number) {
    const b = new Uint8Array(4);
    new DataView(b.buffer).setUint32(0, khz, false); // big-endian, unlike the Airspy R2
    await this.out(REQUEST.setFreq, 0, 0, b);
    this.loKhz = khz;
  }

  async setSampleRate(rate: number): Promise<void> {
    const i = this.sampleRates.indexOf(rate);
    if (i < 0) throw new Error(`Airspy HF+: no ${rate / 1e3} kS/s`);
    this.isLowIf = this.lowIf[i];
    await this.usb.clearHalt("in", ENDPOINT).catch(() => {});
    if (!this.isLowIf && this.loKhz < MIN_LO_KHZ.zeroIf) {
      await this.sendLo(MIN_LO_KHZ.zeroIf);
      this.loKhz = 0; // how far off it is there nobody has read: the next tuning sends it again, also to the same kHz
    }
    await this.out(REQUEST.setSampleRate, 0, i);
    this.sampleRate = rate;
    try {
      this.filterGain = 10 ** ((await this.in(REQUEST.getFilterGain, 1)).getUint8(0) * -0.05);
    } catch {
      this.filterGain = 1;
    }
  }

  /** Tunes the LO to the nearest kHz of `hz` and returns where the stream's centre really is: the LO less the
   *  fractional offset the radio reports (libairspyhf shifts the samples by it instead). */
  async tune(hz: number): Promise<number> {
    const khz = Math.max(this.isLowIf ? MIN_LO_KHZ.lowIf : MIN_LO_KHZ.zeroIf, Math.round(hz / 1e3));
    if (khz !== this.loKhz) {
      await this.sendLo(khz);
      try {
        const d = await this.in(REQUEST.getFreqDelta, 4);
        const v = (d.getInt8(3) << 16) | (d.getUint8(2) << 8) | d.getUint8(1);
        this.deltaHz = (v * 1e3) / 2 ** d.getUint8(0);
      } catch {
        this.deltaHz = 0;
      }
    }
    return this.loKhz * 1e3 - this.deltaHz;
  }

  /** Null: the radio's AGC. Otherwise a gain in dB, 0–48: the attenuator takes the rest of 48 dB, the LNA on. */
  async setGain(db: number | null): Promise<void> {
    if (db === null) {
      await this.out(REQUEST.setAgc, 1);
      await this.out(REQUEST.setAgcThreshold, 0);
      await this.out(REQUEST.setAtt, 0);
      await this.out(REQUEST.setLna, 1);
      return;
    }
    const att = Math.max(0, 48 - db);
    let k = this.attSteps.findIndex((s) => s >= att);
    if (k < 0) k = this.attSteps.length - 1;
    await this.out(REQUEST.setAgc, 0);
    await this.out(REQUEST.setAtt, k);
    await this.out(REQUEST.setLna, 1);
  }

  async start(): Promise<void> {
    await this.setMode(MODE.off);
    await this.usb.clearHalt("in", ENDPOINT).catch(() => {});
    await this.setMode(MODE.on);
    this.receiving = true;
  }

  async stop(): Promise<void> {
    if (!this.receiving) return;
    this.receiving = false;
    await this.setMode(MODE.off);
  }

  /** A transfer of the stream as interleaved floats. */
  convert(raw: DataView): Float32Array {
    const x = new Float32Array((raw.byteLength >> 2) * 2);
    hfToFloat(raw, x, 0, this.filterGain);
    return x;
  }

  /** `n` IQ samples as interleaved floats (see Airspy.read about old samples after a pause, and `seen`). */
  async read(n: number, seen?: (raw: DataView) => void): Promise<Float32Array> {
    const out = new Float32Array(2 * n);
    let got = 0;
    while (got < out.length) {
      const want = Math.min(TRANSFER_SIZE, Math.ceil(((out.length - got) * 2) / 512) * 512);
      const r = await this.usb.transferIn(ENDPOINT, want);
      if (r.status !== "ok" || !r.data) throw new Error(`Airspy HF+: stream returned ${r.status}`);
      seen?.(r.data);
      got += hfToFloat(r.data, out, got, this.filterGain);
    }
    return out;
  }

  async close(): Promise<void> {
    await this.stop().catch(() => {});
    await this.usb.releaseInterface(0).catch(() => {});
    await this.usb.close().catch(() => {});
  }
}
