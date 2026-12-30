// DVB-T by the RTL2832U itself. An RTL-SDR stick is a television receiver first: its samples are a side door, at most
// 2.56 MS/s wide, but its own demodulator takes a whole channel of 6, 7 or 8 MHz and streams the transport stream over
// the same endpoint. While it does there are no samples, so no spectrum either, and the stick has to be opened again
// before it samples (SoftwareWorker.reopen).
//
// The registers and their values come from the Linux drivers rtl2832.c, rtl2832_priv.h and rtl2832_sdr.c, the tuner's
// filters from librtlsdr's tuner_r82xx.c (all GPL-2.0-or-later, see THIRD-PARTY-NOTICES.md):
// Copyright (C) 2012 Thomas Mair, (C) 2012-2014 Antti Palosaari; (C) 2013 Mauro Carvalho Chehab, (C) 2013 Steve
// Markgraf.
import type { RtlDevice } from "@jtarrio/webrtlsdr/rtlsdr/rtldevice.js";

import { deadline, type DvbtReceiver, type DvbtSignal } from "./tuner.ts";

const XTAL = 28_800_000;
/** The intermediate frequency that webrtlsdr's tuner driver always aims at. */
const SDR_IF_HZ = 3_570_000;
/** How long the demodulator may take to find a signal, and how often it is asked. */
const LOCK_MS = 1500;
const POLL_MS = 100;
/** The state of its machine in which it decodes. */
const LOCKED = 11;

/** A field of a register: page << 8 | address, its top and bottom bits (over as many bytes as they need, the highest
 *  first), and what to put there. */
type Field = readonly [reg: number, msb: number, lsb: number, value: number];

const SOFT_RESET = [0x101, 2, 2] as const;

/** What webrtlsdr sets for samples, back at what the chip starts with: page and address, then the bytes. */
const FROM_SDR: [number, number[]][] = [
  [0x061, [0xe0]],
  [0x019, [0x20]],
  [0x017, [0x11, 0x10]],
  [0x192, [0x00, 0x0f, 0xff]],
  [0x13e, [0x40, 0x00]],
  [0x115, [0x06, 0x3f, 0xce, 0xcc]],
  [0x104, [0xd0]],
];

const DEMODULATOR: Field[] = [
  [0x111, 0, 0, 1], // the digital gain control, which webrtlsdr turns off
  [0x008, 7, 7, 1], // the converter for I
  [0x008, 6, 6, 1], // and for Q
  [0x18f, 15, 0, 0x2800],
  [0x195, 7, 0, 0x10],
  [0x196, 7, 0, 0x20],
  [0x197, 7, 0, 0x20],
  [0x198, 7, 0, 0x40],
  [0x199, 7, 0, 0x22],
  [0x19a, 7, 0, 0x32],
  [0x19b, 7, 0, 0x37],
  [0x19c, 7, 0, 0x39],
  [0x1a6, 7, 7, 0],
  [0x161, 4, 4, 0],
  [0x009, 6, 0, 0x2a],
  [0x00a, 2, 0, 6],
  [0x021, 3, 3, 0],
  [0x17d, 3, 0, 8],
  [0x17d, 7, 4, 8],
  [0x292, 7, 0, 0x04],
  [0x293, 7, 0, 0xb0],
  [0x2a7, 7, 0, 0x78],
  [0x2a9, 7, 0, 0x28],
  [0x2aa, 7, 0, 0x59],
  [0x2ab, 7, 0, 0x83],
  [0x2ac, 7, 0, 0xd4],
  [0x2b0, 7, 0, 0x65],
  [0x2b1, 7, 0, 0x43],
  [0x164, 3, 1, 1],
  [0x164, 6, 4, 4],
  [0x165, 2, 0, 7],
  [0x2ad, 9, 4, 0xa],
  [0x00d, 7, 7, 1],
  // the transport stream: in parallel, to the USB side
  [0x17c, 4, 4, 0],
  [0x17d, 3, 0, 9],
  [0x17d, 7, 4, 9],
  [0x006, 7, 7, 0],
  [0x007, 7, 6, 0],
  // tracking the carrier and the clock
  [0x16f, 2, 0, 4],
  [0x170, 5, 3, 7],
  [0x172, 3, 0, 6],
  [0x175, 2, 0, 5],
  [0x176, 7, 6, 1],
  // the gain loops, for an R820T or R828D
  [0x112, 7, 0, 0x39],
  [0x102, 0, 0, 0],
  [0x103, 7, 0, 0x40],
  [0x1c7, 5, 1, 0x16],
  [0x104, 4, 1, 8],
  [0x105, 7, 7, 1],
  [0x1c8, 4, 0, 0x18],
  [0x106, 5, 0, 0x35],
  [0x1c9, 5, 0, 0x21],
  [0x1ca, 5, 0, 0x21],
  [0x1cb, 7, 0, 0x00],
  [0x107, 7, 0, 0x40],
  [0x1cd, 7, 0, 0x10],
  [0x1ce, 7, 0, 0x10],
  [0x108, 7, 0, 0x80],
  [0x109, 7, 0, 0x7f],
  [0x10a, 7, 0, 0x80],
  [0x10b, 7, 0, 0x7f],
  [0x00e, 1, 1, 0],
  [0x00e, 0, 0, 0],
  [0x011, 15, 0, 0xe9f4],
  [0x115, 0, 0, 1],
];

/** What a width of channel takes: the demodulator's low-pass filter (from 0x11c on), the tuner's intermediate frequency
 *  and its registers 0x0a and 0x0b. */
type Width = { ifHz: number; filter: string; tuner: [number, number] };
const WIDTHS: Record<number, Width> = {
  6: { ifHz: 3_570_000, tuner: [0x10, 0x6b], filter: "f5ff15385d6d5207fa2f53f53fca0b91ea3063b213da0bc4187e1666086719e0" },
  7: { ifHz: 4_570_000, tuner: [0x10, 0x2a], filter: "e7ccb5bae82f676100af86f2bf590411b633a43015100a4218f817d907221910" },
  8: { ifHz: 4_570_000, tuner: [0x10, 0x0b], filter: "09f6d2a79ac9277706bfecf44f0bfc01633554a7166608b4196e196505c819e0" },
};

/** log10 of the noise's raw measure at 0 dB, by constellation and hierarchy. */
const CNR_AT_0_DB = [
  [85_387_325, 85_387_325, 85_387_325, 85_387_325],
  [86_676_178, 86_676_178, 87_167_949, 87_795_660],
  [87_659_938, 87_659_938, 87_885_178, 88_241_743],
].map((row) => row.map((v) => v / 2 ** 24));

/** The driver's inner calls that this needs: whole registers of the demodulator, and the tuner's own. */
type Com = {
  _setRegBuffer(block: number, reg: number, b: ArrayBuffer): Promise<void>;
  _getRegBuffer(block: number, reg: number, length: number): Promise<ArrayBuffer>;
  _getReg(block: number, reg: number, length: number): Promise<number>;
  openI2C(): Promise<void>;
  closeI2C(): Promise<void>;
};
type Chip = {
  setFrequency(hz: number): Promise<number>;
  _writeRegMask(addr: number, value: number, mask: number): Promise<void>;
};

const wait = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export class Rtl2832Dvbt implements DvbtReceiver {
  private readonly com: Com;
  private readonly chip: Chip;
  private readonly alone: (f: () => Promise<void>) => Promise<void>;

  /** `alone`: runs what may switch a GPIO, apart from the others that do. */
  constructor(dev: RtlDevice, alone: (f: () => Promise<void>) => Promise<void>) {
    ({ com: this.com, tuner: this.chip } = dev as unknown as { com: Com; tuner: Chip });
    this.alone = alone;
  }

  async tune(hz: number, widthHz: number): Promise<boolean> {
    const width = WIDTHS[Math.round(widthHz / 1e6)];
    if (!width) throw new Error(`DVB-T is not ${widthHz / 1e6} MHz wide`);
    await deadline(this.alone(() => this.setUp(hz, Math.round(widthHz / 1e6), width)));
    for (let t = 0; t < LOCK_MS; t += POLL_MS) {
      await wait(POLL_MS);
      if (await this.locked()) return true;
    }
    return false;
  }

  private async setUp(hz: number, mhz: number, { ifHz, filter, tuner }: Width) {
    await this.field(...SOFT_RESET, 0);
    for (const [reg, bytes] of FROM_SDR) await this.write(reg, bytes);
    for (const f of DEMODULATOR) await this.field(...f);

    // the tuner: its filter as wide as the channel, and its gain left to itself and to the demodulator
    await this.com.openI2C();
    await this.chip._writeRegMask(0x0a, tuner[0], 0x10);
    await this.chip._writeRegMask(0x0b, tuner[1], 0xef);
    await this.chip._writeRegMask(0x05, 0x00, 0x10);
    await this.chip._writeRegMask(0x07, 0x10, 0x10);
    await this.chip._writeRegMask(0x0c, 0x90, 0x9f);
    // its driver adds the intermediate frequency for samples
    await this.chip.setFrequency(hz + ifHz - SDR_IF_HZ);
    await this.com.closeI2C();

    await this.field(0x1b1, 0, 0, 0); // not at zero
    await this.field(0x119, 21, 0, -Math.floor((ifHz * 2 ** 22) / XTAL));
    for (let i = 0; i < 32; i++) await this.write(0x11c + i, [parseInt(filter.slice(2 * i, 2 * i + 2), 16)]);
    // the clock of the channel's samples, 8/7 of its width, and how far a carrier may be off
    const rate = mhz * 8e6;
    await this.field(0x19f, 27, 2, Math.floor((XTAL * 7 * 2 ** 22) / rate));
    await this.field(0x19d, 23, 4, -Math.floor((rate * 2 ** 20) / (XTAL * 7)));
    await this.field(...SOFT_RESET, 1);
    await this.field(...SOFT_RESET, 0);
  }

  private async locked(): Promise<boolean> {
    return (((await this.read(0x351, 1))[0] >> 3) & 15) === LOCKED;
  }

  async signal(): Promise<DvbtSignal | null> {
    return deadline(
      (async () => {
        const [stage] = await this.read(0x351, 1);
        if (((stage >> 3) & 15) !== LOCKED) return null;
        const [a, b] = await this.read(0x33c, 2);
        const [hi, lo] = await this.read(0x40c, 2);
        const [constellation, hierarchy, raw] = [(a >> 2) & 3, (a >> 4) & 7, (hi << 8) | lo];
        const at0 = CNR_AT_0_DB[constellation]?.[hierarchy];
        return {
          tps: [constellation, hierarchy, (b >> 3) & 7, b & 7, stage & 3, (stage >> 2) & 1],
          cnrDb: raw && at0 !== undefined ? (at0 - Math.log10(raw)) * 10 : null,
        };
      })(),
    );
  }

  /** The bytes of a register, page << 8 | address. */
  private async read(reg: number, length: number): Promise<Uint8Array> {
    return new Uint8Array(await this.com._getRegBuffer(reg >> 8, ((reg & 0xff) << 8) | 0x20, length));
  }

  private async write(reg: number, bytes: number[]) {
    await this.com._setRegBuffer(reg >> 8, ((reg & 0xff) << 8) | 0x20, Uint8Array.from(bytes).buffer);
    // each write is followed by a read, as webrtlsdr's own
    await this.com._getReg(0x0a, 0x0120, 1);
  }

  /** Puts `value` in a field and leaves the bits beside it. */
  private async field(reg: number, msb: number, lsb: number, value: number) {
    const length = (msb >> 3) + 1;
    const now = (await this.read(reg, length)).reduce((v, b) => v * 256 + b, 0);
    const mask = 2 ** (msb - lsb + 1) - 1;
    // unsigned 32 bits throughout
    const to = ((now & ~(mask << lsb)) | ((value & mask) << lsb)) >>> 0;
    await this.write(reg, Array.from({ length }, (_, i) => (to >>> (8 * (length - 1 - i))) & 0xff));
  }
}
