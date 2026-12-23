// A HackRF made up for tests, at the level of USB: it understands the vendor requests of libhackrf, receives a made-up
// band at the rate, frequency and gain they set, and sweeps on its own over the ranges it was given, in blocks with the
// header the firmware puts there.
import { FakeUsb, noise } from "./fake-usb.ts";
import type { VirtualTime } from "./virtual-time.ts";

const BLOCK = 16_384;
/** What the firmware takes for a block of a sweep, retuning included: about 8 GHz a second, two blocks for 20 MHz. */
const BLOCK_MS = 1.25;
const AMP_DB = 11;
/** Loudness is given at this gain, dB. */
const AT_DB = 52;

/** A signal at a place in the band: int8 IQ, over and over, heard when the radio is tuned to `centerHz` at `fs`. */
export type OnAir = { centerHz: number; fs: number; cs8: Uint8Array };

/** Something loud that begins this long after the radio started receiving within 5 MHz of it. */
export type Burst = { hz: number; afterMs: number; rms: number };

/** Noise of an RMS in int8 levels, made once. */
const tables = new Map<number, Uint8Array>();
function table(rms: number): Uint8Array {
  const key = Math.round(rms * 100) / 100;
  let t = tables.get(key);
  if (!t) {
    t = new Uint8Array(1 << 17);
    for (let i = 0; i < t.length; i++) t[i] = Math.max(-128, Math.min(127, Math.round(noise(i) * key))) & 0xff;
    tables.set(key, t);
  }
  return t;
}

export class FakeHackRf extends FakeUsb {
  deviceVersionMajor = 1;
  deviceVersionMinor = 0;
  deviceVersionSubminor = 8;
  /** RMS of the samples (int8 levels) at a gain of 52 dB. */
  loudness: (hz: number) => number = () => 3;
  onAir: OnAir[] = [];
  bursts: Burst[] = [];
  /** Steps of the sweep (MHz) that never arrive. */
  missing = new Set<number>();
  /** How many times slower it samples than it says: a minute of its work costs less. */
  slower = 1;
  /** How many of the next claims of its interface fail: another tab has it. */
  held = 0;
  /** How many of the next settings of the gain it turns down. */
  turnsDown = 0;
  /** How many of the next writes to it end with an error. */
  balks = 0;
  /** How many of the next releases leave the transfers without an answer. */
  loses = 0;
  private gone = false;
  private mode = 0;
  private fs = 0;
  private hz = 0;
  private lna = 0;
  private vga = 0;
  private amp = false;
  /** The blocks of one sweep, Hz, and the one it is at. */
  private steps: number[] = [];
  private step = 0;
  /** Bytes since it started receiving, and since it was made. */
  private since = 0;
  private n = 0;

  constructor(clock: VirtualTime) {
    super(clock);
    this.vendorId = 0x1d50;
    this.productId = 0x6089;
    this.productName = "HackRF One";
    this.configuration = null;
  }

  /** Pulled out: whatever is asked of it from now on fails. */
  pull() {
    this.gone = true;
    this.cancel();
  }

  private there() {
    if (this.gone) throw new DOMException("The device was disconnected.", "NotFoundError");
  }

  override async claimInterface(n: number) {
    await super.claimInterface(n);
    this.there();
    if (this.held > 0) {
      this.held--;
      throw new DOMException("Failed to execute 'claimInterface' on 'USBDevice': Unable to claim interface.", "NetworkError");
    }
  }

  override async releaseInterface(n: number) {
    await super.releaseInterface(n);
    this.there();
    this.cancel(this.loses > 0);
    if (this.loses > 0) this.loses--;
  }

  override async controlTransferOut(setup: USBControlTransferParameters, data?: BufferSource): Promise<USBOutTransferResult> {
    const r = await super.controlTransferOut(setup, data);
    this.there();
    if (this.balks <= 0) return r;
    this.balks--;
    return { status: "stall", bytesWritten: 0 } as USBOutTransferResult;
  }

  override async controlTransferIn(setup: USBControlTransferParameters, length: number): Promise<USBInTransferResult> {
    const r = await super.controlTransferIn(setup, length);
    this.there();
    return r;
  }

  override async transferIn(n: number, length: number): Promise<USBInTransferResult> {
    const r = super.transferIn(n, length);
    if (this.gone) this.cancel();
    return r;
  }

  protected control({ request, value, index }: USBControlTransferParameters, out: Uint8Array | null, length: number): Uint8Array {
    const d = out && new DataView(out.buffer);
    if (request === 1) {
      this.mode = value;
      this.since = 0;
      this.step = 0;
      this.pump();
    } else if (request === 6 && d) this.fs = d.getUint32(0, true) / d.getUint32(4, true);
    else if (request === 16 && d) this.hz = d.getUint32(0, true) * 1e6 + d.getUint32(4, true);
    else if (request === 17) this.amp = value === 1;
    else if (request === 26 && d) {
      this.steps = [];
      for (let i = 9; i < d.byteLength; i += 4) {
        for (let f = d.getUint16(i, true); f < d.getUint16(i + 2, true); f += 20) if (!this.missing.has(f)) this.steps.push(f * 1e6, (f + 5) * 1e6);
      }
    } else if (request === 14) return Uint8Array.of(2);
    else if (request === 15) return new TextEncoder().encode("made up 1.0\0\0");
    else if (request === 19 || request === 20) {
      if (this.turnsDown > 0) {
        this.turnsDown--;
        return Uint8Array.of(0);
      }
      if (request === 19) this.lna = index;
      else this.vga = index;
      return Uint8Array.of(1);
    }
    return new Uint8Array(length);
  }

  protected bytesPerMs(): number {
    if (this.mode === 1) return (2 * this.fs) / 1000 / this.slower;
    return this.mode === 5 && this.steps.length ? BLOCK / BLOCK_MS / this.slower : 0;
  }

  protected samples(length: number): Uint8Array {
    const b = new Uint8Array(length);
    const gain = 10 ** ((this.lna + this.vga + (this.amp ? AMP_DB : 0) - AT_DB) / 20);
    for (let at = 0; at < length; at += BLOCK) {
      const to = Math.min(length, at + BLOCK);
      if (this.mode !== 5) {
        this.receive(b.subarray(at, to), gain);
        continue;
      }
      const f = this.steps[this.step];
      this.step = (this.step + 1) % this.steps.length;
      this.hiss(b.subarray(at, to), this.loudness(f) * gain);
      b[at] = b[at + 1] = 0x7f;
      new DataView(b.buffer).setBigUint64(at + 2, BigInt(f), true);
    }
    return b;
  }

  private receive(b: Uint8Array, gain: number) {
    const ms = this.since / ((2 * this.fs) / 1000);
    const burst = this.bursts.find((x) => Math.abs(x.hz - this.hz) < 5e6 && ms >= x.afterMs);
    const from = this.n;
    this.since += b.length;
    this.hiss(b, (burst?.rms ?? this.loudness(this.hz)) * gain);
    const s = this.onAir.find((x) => Math.abs(x.centerHz - this.hz) < 1000 && Math.abs(x.fs - this.fs) < 100);
    if (!s) return;
    for (let i = 0; i < b.length; i++) {
      const v = ((b[i] << 24) >> 24) + ((s.cs8[(from + i) % s.cs8.length] << 24) >> 24) * gain;
      b[i] = Math.max(-128, Math.min(127, Math.round(v))) & 0xff;
    }
  }

  /** Fills `b` with noise, from another place in the table each time. */
  private hiss(b: Uint8Array, rms: number) {
    const t = table(Math.min(rms, 1000));
    const k = (Math.imul(this.n / 2, 40_503) >>> 0) % (t.length - b.length);
    b.set(t.subarray(k, k + b.length));
    this.n += b.length;
  }
}
