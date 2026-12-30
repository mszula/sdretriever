// An RTL-SDR stick for software-radio.ts, on the driver of @jtarrio/webrtlsdr. The stick is easily wedged: what is
// sent to it, and in which order, is pinned by rtlsdr-worker.test.ts.
import { RTL2832U } from "@jtarrio/webrtlsdr/rtlsdr/rtl2832u.js";
import type { RtlDevice } from "@jtarrio/webrtlsdr/rtlsdr/rtldevice.js";

import { WIDE_RATES, type Level } from "./reception.ts";
import { Rtl2832Dvbt } from "./rtl2832-dvbt.ts";
import type { Range } from "./spec.ts";
import { deadline, level, type SoftwareRadio, type Step, type Tuner } from "./tuner.ts";

const SWEEP_FS = 2_400_000;
const FFT = 256;
const SETTLE_SAMPLES = 16_384; // dropped after each retune: still the old frequency
const STEP_SAMPLES = 32_768;
/** The R820T/R828D gain in the 3.5 dB steps webrtlsdr sets (LNA and mixer together), 0–52.5 dB. */
const GAIN_STEP = 3.5;

export const RTLSDR_RADIO: SoftwareRadio = {
  label: "RTL-SDR",
  // the highest rate the RTL2832U delivers without dropping samples
  rates: { ...WIDE_RATES, max: 2_560_000 },
  gain: {
    step: GAIN_STEP,
    max: 15 * GAIN_STEP,
    // the old default
    reference: 30,
    // past it the R820T's noise rises with the signal and strong transmitters a few MHz away start to overload it
    sweepMax: 42,
    // The probes see only what is inside the band, not the strong transmitters beside it that overload the R820T past
    // this: on a roof antenna with a mast amplifier a DAB block was best at 38.6 dB, its null symbol fading at 42 dB
    // and gone in clipping at 49.6 dB, where the probes had taken a quiet block.
    streamMax: 11 * GAIN_STEP,
  },
  // A weak FM station on a crowded band stands only a few dB over its neighbours' hump in a 25 kHz bin and drowns in a
  // 100 kHz one (recorded 2026-12-06). The stick's FFT bins are ~9 kHz anyway, so finer rows cost nothing on the
  // radio, only a larger detector.
  maxBinHz: 25_000,
  // its FIFO is small
  transfer: { bytes: 131_072, queued: 4 },
  async open(usb) {
    // a stick wedged by a transfer cut short (a page closed mid-sweep) stops answering even its first register write
    const dev = await RTL2832U.open(usb);
    skipUnchangedWrites(dev);
    return new RtlSdrTuner(usb, dev);
  },
};

/** The R820T/R828D driver writes all its mux registers on every retune, changed or not, each write a round trip
 *  through Chrome's USB service. A write that leaves a register as it is gets skipped. Safe because every write
 *  goes through the driver's own copy of the registers, which this compares against. */
function skipUnchangedWrites(dev: RtlDevice) {
  type Chip = { shadowRegs?: Uint8Array; _writeRegMask?: (addr: number, value: number, mask: number) => Promise<void> };
  const chip = (dev as unknown as { tuner?: Chip }).tuner;
  const write = chip?._writeRegMask;
  if (!chip?.shadowRegs || typeof write !== "function") return;
  chip._writeRegMask = (addr, value, mask) => {
    // the copy is replaced when the tuner starts again: read it now
    const cur = chip.shadowRegs?.[addr - 5];
    if (cur !== undefined && ((cur & ~mask) | (value & mask)) === cur) return Promise.resolve();
    return write.call(chip, addr, value, mask);
  };
}

class RtlSdrTuner implements Tuner {
  readonly name: string;
  readonly detail: string;
  readonly range: Range;
  readonly fft = FFT;
  /** Its samples are 8 bits as they come. */
  readonly scaledDb = 0;
  readonly dvbt: Rtl2832Dvbt;
  private readonly dev: RtlDevice;
  private fs = SWEEP_FS;
  /** The bias tee and a Blog V4's upconverter (when tuning crosses 28.8 MHz) are bits of one GPIO register, each set by
   *  reading it and writing it back: one at a time, or a bit can be lost. */
  private gpio: Promise<unknown> = Promise.resolve();

  constructor(usb: USBDevice, dev: RtlDevice) {
    this.dev = dev;
    this.dvbt = new Rtl2832Dvbt(dev, (f) => this.oneAtATime(f));
    // the Blog V4 has a built-in upconverter for HF; plain R820T/R828D sticks start around 24 MHz
    const v4 = usb.manufacturerName === "RTLSDRBlog" && usb.productName === "Blog V4";
    this.name = v4 ? "RTL-SDR Blog V4" : "RTL-SDR";
    this.detail = usb.productName ?? "";
    this.range = { minHz: v4 ? 0.5e6 : 24e6, maxHz: 1766e6 };
  }

  async startSweep(): Promise<number> {
    const fs = await deadline(this.dev.setSampleRate(SWEEP_FS));
    await this.flush();
    return fs;
  }

  async setRate(fs: number) {
    await deadline(this.dev.setSampleRate(fs));
    this.fs = fs;
  }

  setGain(db: number): Promise<void> {
    return deadline(this.dev.setGain(db));
  }

  async tune(hz: number): Promise<number> {
    await deadline(this.oneAtATime(() => this.dev.setCenterFrequency(hz)));
    return hz;
  }

  /** GPIO 0, as librtlsdr's rtlsdr_set_bias_tee: 4.5 V on sticks with a bias tee, nothing on the others. */
  setAntennaPower(on: boolean): Promise<void> {
    return deadline(this.oneAtATime(() => this.dev.enableBiasTee(on)));
  }

  private oneAtATime<T>(f: () => Promise<T>): Promise<T> {
    const p = this.gpio.then(f, f);
    this.gpio = p.catch(() => {});
    return p;
  }

  async readStep(measure: boolean): Promise<Step | null> {
    // one read: the first part is still the old frequency and gain
    const data = await this.read(SETTLE_SAMPLES + STEP_SAMPLES);
    if (data.length <= SETTLE_SAMPLES * 2) return null;
    const iq = data.subarray(SETTLE_SAMPLES * 2);
    return { iq, bytes: iq.length, level: measure ? level(iq) : null };
  }

  flush(): Promise<void> {
    return deadline(this.dev.resetBuffer());
  }

  async probe(): Promise<Level> {
    // one read per probe, 30 ms after 10 ms that are still unsettled; a stream would take three times as long
    const settle = Math.round(this.fs * 0.01);
    return level((await this.read(settle + Math.round(this.fs * 0.03))).subarray(settle * 2));
  }

  convert(raw: DataView): Uint8Array {
    return new Uint8Array(raw.buffer, raw.byteOffset, raw.byteLength);
  }

  /** At least `samples` of IQ in one read, rounded up to whole 512-byte USB packets (a read that ends inside one
   *  fails). Right after a buffer reset the endpoint may still be stalled and webrtlsdr hands back zeros: read again. */
  private async read(samples: number): Promise<Uint8Array> {
    const n = Math.ceil(samples / 256) * 256;
    for (let i = 0; ; i++) {
      const b = new Uint8Array((await deadline(this.dev.readSamples(n))).data);
      if (i === 2 || !b.subarray(0, 64).every((v) => v === 0)) return b;
    }
  }

  close(): Promise<void> {
    return this.dev.close();
  }
}
