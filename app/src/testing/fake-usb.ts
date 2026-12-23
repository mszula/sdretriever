// A USB device made up for tests: control transfers answered at once, a bulk endpoint that fills at the speed the
// radio samples, and the ways a real one fails. What a particular radio does with its registers is in the classes
// that extend this one (fake-rtlsdr.ts, fake-airspy.ts, fake-hackrf.ts).
import type { VirtualTime } from "./virtual-time.ts";

/** How a bulk transfer can go wrong: never coming back (until it is cancelled), a stalled endpoint, a status
 *  that is an error, Chrome's NetworkError, nothing but zeros, half of what was asked for. */
export type Fault = "hang" | "stall" | "babble" | "fail" | "zeros" | "short";

type Pending = { length: number; resolve: (r: USBInTransferResult) => void; reject: (e: unknown) => void };

const CONTROL_MS = 0.25;

const hex = (b: Uint8Array) => [...b].map((v) => v.toString(16).padStart(2, "0")).join("");

export abstract class FakeUsb {
  opened = false;
  configuration: { configurationValue: number } | null = { configurationValue: 1 };
  vendorId = 0;
  productId = 0;
  serialNumber = "fake";
  manufacturerName = "";
  productName = "";
  /** What happens to the next bulk transfers, one each. */
  faults: Fault[] = [];
  /** How many times opening it fails from now on. */
  refuses = 0;
  /** Every call, for comparing two drivers. */
  log: (line: string) => void = () => {};
  protected readonly clock: VirtualTime;
  private pending: Pending[] = [];
  private busy = false;
  private hung = false;
  /** When the endpoint's last transfer ended: the next one goes on from there. */
  private end = 0;

  constructor(clock: VirtualTime) {
    this.clock = clock;
  }

  /** Answers a control transfer: the bytes read, or nothing for a write; null stalls it. */
  protected abstract control(setup: USBControlTransferParameters, out: Uint8Array | null, length: number): Uint8Array | null;
  /** Bytes a millisecond the endpoint gives now; 0 while the radio does not stream. */
  protected abstract bytesPerMs(): number;
  /** The samples of a transfer. */
  protected abstract samples(length: number): Uint8Array;

  async open() {
    this.log("open");
    await this.after(1);
    if (this.refuses > 0) {
      this.refuses--;
      throw new DOMException("Unable to claim interface.", "NetworkError");
    }
    this.opened = true;
    this.hung = false;
  }

  async close() {
    this.log("close");
    this.opened = false;
    this.cancel();
    await this.after(1);
  }

  /** The transfers under way end without their data, or (`lost`) are never heard of again. */
  protected cancel(lost = false) {
    this.busy = false;
    this.hung = false;
    this.end = 0;
    for (const p of this.pending.splice(0)) if (!lost) p.reject(new DOMException("The transfer was cancelled.", "AbortError"));
  }

  async selectConfiguration(n: number) {
    this.log(`configuration ${n}`);
  }

  async claimInterface(n: number) {
    this.log(`claim ${n}`);
  }

  async releaseInterface(n: number) {
    this.log(`release ${n}`);
  }

  async clearHalt(direction: USBDirection, n: number) {
    this.log(`clearHalt ${direction} ${n}`);
    await this.after(CONTROL_MS);
  }

  async controlTransferOut(setup: USBControlTransferParameters, data?: BufferSource): Promise<USBOutTransferResult> {
    const b = !data ? new Uint8Array(0) : ArrayBuffer.isView(data) ? new Uint8Array(data.buffer, data.byteOffset, data.byteLength) : new Uint8Array(data);
    this.log(`out ${setup.request} ${setup.value.toString(16)} ${setup.index.toString(16)} ${hex(b)}`);
    await this.after(CONTROL_MS);
    if (!this.control(setup, b.slice(), 0)) return { status: "stall", bytesWritten: 0 } as USBOutTransferResult;
    return { status: "ok", bytesWritten: b.length } as USBOutTransferResult;
  }

  async controlTransferIn(setup: USBControlTransferParameters, length: number): Promise<USBInTransferResult> {
    this.log(`in ${setup.request} ${setup.value.toString(16)} ${setup.index.toString(16)} ${length}`);
    await this.after(CONTROL_MS);
    const b = this.control(setup, null, length)?.slice(0, length);
    if (!b) return { status: "stall" } as USBInTransferResult;
    return { status: "ok", data: new DataView(b.buffer) } as USBInTransferResult;
  }

  transferIn(n: number, length: number): Promise<USBInTransferResult> {
    this.log(`bulk ${n} ${length}`);
    return new Promise((resolve, reject) => {
      if (!this.opened) return reject(new DOMException("The device must be opened first.", "InvalidStateError"));
      this.pending.push({ length, resolve, reject });
      this.pump();
    });
  }

  /** What waits for the radio to stream goes on (after a change of its mode). */
  protected pump() {
    const rate = this.bytesPerMs();
    const p = this.pending[0];
    if (!p || this.busy || this.hung || rate <= 0) return;
    const fault = this.faults.shift();
    if (fault === "hang") {
      this.hung = true;
      return;
    }
    this.busy = true;
    const start = Math.max(this.clock.now, this.end);
    const length = fault === "short" ? p.length >> 1 : p.length;
    const ms = fault === "stall" || fault === "babble" || fault === "fail" ? 0.1 : length / rate;
    this.end = start + ms;
    this.clock.add(this.end - this.clock.now, () => {
      if (this.pending[0] !== p) return; // the device was closed meanwhile
      this.pending.shift();
      this.busy = false;
      if (fault === "fail") p.reject(new DOMException("A transfer error has occurred.", "NetworkError"));
      else if (fault === "stall" || fault === "babble") p.resolve({ status: fault } as USBInTransferResult);
      else {
        const b = fault === "zeros" ? new Uint8Array(length) : this.samples(length);
        p.resolve({ status: "ok", data: new DataView(b.buffer) } as USBInTransferResult);
      }
      this.pump();
    });
  }

  private after(ms: number): Promise<void> {
    return new Promise((r) => this.clock.add(ms, r));
  }
}

/** Gaussian noise of RMS 1 from a table, the same for the same `at`. */
const TABLE = (() => {
  const t = new Float32Array(1 << 16);
  let s = 0x2545f491;
  const uniform = () => {
    s ^= s << 13;
    s ^= s >>> 17;
    s ^= s << 5;
    return ((s >>> 0) + 1) / 4294967297;
  };
  for (let i = 0; i < t.length; i++) t[i] = Math.sqrt(-2 * Math.log(uniform())) * Math.cos(2 * Math.PI * uniform());
  return t;
})();

/** Noise that does not repeat with the table: another way through it each time round. */
export const noise = (at: number) => TABLE[(at * 40_503 + (at >> 16) * 7919) & 0xffff];
