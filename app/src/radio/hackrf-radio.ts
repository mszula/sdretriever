// A HackRF for hardware-radio.ts: how it streams and at what gain. Its sweep is in hackrf-sweep.ts, its driver in
// hackrf.ts. Some sequences of requests hang it, so what is sent to it, and in which order, is pinned by
// hackrf-worker.test.ts.
import { HackRF, type Gains } from "./hackrf.ts";
import { HackrfSweeper } from "./hackrf-sweep.ts";
import type { HardwareRadio } from "./hardware-radio.ts";
import type { Tuned } from "./radio-worker.ts";
import { WIDE_RATES, type Level } from "./reception.ts";

const MAX_LNA = 40;
const MAX_VGA = 62;

/** A total gain as LNA (8 dB steps, kept high for the noise figure) and VGA (2 dB steps). */
function splitGain(total: number): Gains {
  const lna = Math.max(0, Math.min(MAX_LNA, Math.floor(total / 8) * 8));
  return { lna, vga: Math.max(0, Math.min(MAX_VGA, Math.floor((total - lna) / 2) * 2)), amp: false };
}

const tenMhz = (hz: number) => Math.round(hz / 10e6);

export class HackrfRadio implements HardwareRadio<HackRF> {
  readonly label = "HackRF";
  readonly rates = {
    ...WIDE_RATES,
    max: 20e6,
    // around 868.3 MHz: 866–870 MHz, LoRaWAN's channels and Meshtastic's 869.525 MHz too
    sense: (freqHz: number) => ({ fs: 4_000_000, centerHz: freqHz - 300e3 }),
    stretch: 20e6,
  };
  readonly radarRms = 5; // room for pulses 28 dB over the noise
  readonly sweep = new HackrfSweeper();

  /** LNA + VGA that gave a good level last time, per 10 MHz, so captures start close to the right gain. */
  private readonly memory = new Map<number, number>();
  /** The highest that did not clip, per 10 MHz: strong bursts (a Wi-Fi router next door, 3% of the time) slip past the
   *  short probes, which then set the gain for the noise between them. */
  private readonly ceiling = new Map<number, number>();

  open(usb: USBDevice) {
    return HackRF.open(usb);
  }

  async about(r: HackRF) {
    const [name, detail] = await Promise.all([r.board(), r.firmware()]);
    return { name, detail, minHz: 1e6, maxHz: 6000e6 };
  }

  receive(r: HackRF, at: Tuned, onData: (d: DataView) => void, filterHz?: number) {
    return r.startReceive(at.centerHz, at.fs, splitGain(at.gainDb), onData, filterHz);
  }

  vga(gainDb: number) {
    return splitGain(gainDb).vga;
  }

  /** VGA first, next to a strong transmitter LNA too. */
  async findGain(centerHz: number, rms: number, probe: (gainDb: number) => Promise<Level>): Promise<number> {
    const key = tenMhz(centerHz);
    const ceiling = this.ceiling.get(key) ?? MAX_LNA + MAX_VGA;
    let total = Math.min(ceiling, this.memory.get(key) ?? MAX_LNA + 30);
    for (let i = 0; i < 4; i++) {
      const now = await probe(total);
      let next = total + 20 * Math.log10(rms / Math.max(now.rms, 0.5));
      if (now.clip > 0.002) next = Math.min(next, total - 6);
      next = Math.max(0, Math.min(ceiling, Math.round(next / 2) * 2));
      if (Math.abs(next - total) < 3) break;
      total = next;
    }
    this.memory.set(key, total);
    return total;
  }

  /** By how much it clipped. */
  lowerGain({ centerHz, gainDb }: Tuned, clip: number, tries: number): number | null {
    if (tries === 3 || gainDb <= 0) return null;
    const total = Math.max(0, gainDb - (clip > 0.2 ? 30 : clip > 0.02 ? 20 : 12));
    this.ceiling.set(tenMhz(centerHz), total);
    return total;
  }
}
