// HackRF's own sweep (hardware-radio.ts runs it): 20 MHz steps in at most 10 ranges, its blocks built into rows in
// Rust/WASM. With automatic gain the loud steps are swept again at lower gains (sweep-gain.ts).
import { fft_size, HackrfSweep, sweep_range_mhz } from "../dsp/pkg/sdretriever_dsp.js";
import { HACKRF_ONE, SWEEP, type Gains, type HackRF } from "./hackrf.ts";
import type { HardwareSweep, SweepOut } from "./hardware-radio.ts";
import type { Grid, HackrfGains, ScanSettings } from "./protocol.ts";
import { nearestStep } from "./spec.ts";
import { SweepBottom } from "./sweep-bottom.ts";
import { AMP_DB, REF_GAIN, SweepGain } from "./sweep-gain.ts";

/** The sweep goes on after this many ms at a lower gain, even without some of its steps. */
const TIER_MS = 1000;
const STEP_MHZ = 20;
const TOP_MHZ = 6000;
const MAX_RANGES = 10; // what HackRF's sweep mode takes

const totalDb = (g: Gains) => g.lna + g.vga + (g.amp ? AMP_DB : 0);
const gridOf = (asm: HackrfSweep): Grid => ({ startHz: asm.start_hz(), binHz: asm.bin_hz(), bins: asm.bins() });

export class HackrfSweeper implements HardwareSweep<HackRF> {
  board = HACKRF_ONE;
  private asm: HackrfSweep | null = null;
  private key = "";
  private count = 0;
  /** The automatic gain, kept for when the sweep comes back to the same range (null: set by hand). */
  private auto: SweepGain | null = null;
  private autoKey = "";
  /** The last whole row, for the bins a row comes without (bands left out, loud steps). */
  private lastRow: Float32Array | null = null;
  /** For a range that begins below what the board receives. */
  private bottom: SweepBottom | null = null;
  /** How far the radio's clock is off, ppm: the firmware sweeps its own scale, the rows are put on the true one. */
  private clockPpm = 0;

  get on(): boolean {
    return this.asm !== null;
  }

  end() {
    this.asm?.free();
    this.asm = null;
  }

  wholeGrid(): Grid {
    const [lo, hi] = this.range(0, TOP_MHZ);
    const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, 100_000), SWEEP.sampleRate);
    const grid = gridOf(asm);
    asm.free();
    return grid;
  }

  setClock(ppm: number) {
    this.clockPpm = ppm;
    this.asm?.set_clock(ppm);
  }

  above(gainDb: number, s: ScanSettings | null): number {
    if (!s) return 0;
    return gainDb - (s.hackrf.auto ? REF_GAIN : totalDb(this.byHand(s.hackrf)));
  }

  /** What the sweep covers of a range, MHz. It goes in whole MHz, so from 0 on a board that receives from 0.1 MHz. */
  private range(loMhz: number, hiMhz: number): number[] {
    const bottom = Math.floor(this.board.minHz / 1e6);
    return Array.from(sweep_range_mhz(Math.max(bottom, Math.floor(loMhz)), Math.min(TOP_MHZ, Math.ceil(hiMhz)), STEP_MHZ));
  }

  /** The gains set by hand, as this board makes them. */
  private byHand({ lna, vga, amp }: HackrfGains): Gains {
    return { lna: nearestStep(this.board.lna, lna), vga, amp };
  }

  async start(r: HackRF, s: ScanSettings, resume: boolean, to: SweepOut) {
    const [lo, hi] = this.range(s.loMhz, s.hiMhz);
    const ranges = sweepRanges(lo, hi, s.skipMhz ?? [], s.focusMhz ?? []);
    // a restart on the same grid (other bands skipped) keeps the detector's history
    const key = `${lo}|${hi}|${s.binHz}`;
    const sameGrid = this.on && this.key === key;
    this.asm?.free();
    const asm = new HackrfSweep(lo, hi, fft_size(SWEEP.sampleRate, s.binHz), SWEEP.sampleRate);
    asm.set_clock(this.clockPpm);
    this.asm = asm;
    if (this.key !== key) {
      this.lastRow = null;
      this.bottom = lo * 1e6 < this.board.minHz ? new SweepBottom(this.board.minHz, asm.bin_hz()) : null;
    }
    this.key = key;
    const g = (this.auto = this.chooseGain(s.hackrf, lo, hi));
    if (g) {
      g.swept.fill(0);
      for (const [a, b] of ranges) g.swept.fill(1, (a - lo) / STEP_MHZ, (b - lo) / STEP_MHZ);
      if (!resume) g.restart();
    }
    let waiting = !resume;
    to.grid(gridOf(asm), !resume && !sameGrid);
    let tier = 0;
    let tierAt = 0;
    let lastT = 0;
    let lastBytes = 0;

    /** Sweeps from the bottom again, at the usual gain (tier 0) or over the loud steps of a lower one. HackRF cannot
     *  change its gain while sweeping: one time in twenty it sends nothing more (Mayhem 2.4.0, any gain request). */
    const start = async (t: number) => {
      tier = t;
      tierAt = lastT = performance.now();
      lastBytes = 0;
      asm.set_tiers(g?.tiers() ?? new Uint8Array());
      asm.restart(g?.offsetDb(t) ?? 0, t);
      await r.startSweep(t ? joinSteps(g!.stepsAt(t).map((k) => lo + k * STEP_MHZ)) : ranges, g?.gains(t) ?? this.byHand(s.hackrf), onData);
      // a transfer that fails leaves the others, and when they all do nothing comes any more, which the worker notices
      r.done().catch(() => {});
    };
    /** The same from the stream itself, unless a message to come has ended the sweep. */
    let restarting = false;
    const restart = (t: number) => {
      restarting = true;
      to.between(async () => {
        if (this.asm === asm) await start(t);
        restarting = false;
      });
    };

    const onData = (d: DataView) => {
      if (this.asm !== asm) return;
      to.heard();
      const rows = asm.push(new Uint8Array(d.buffer, d.byteOffset, d.byteLength));
      const now = performance.now();
      if (tier > 0) {
        if (restarting || (!asm.tier_done() && now - tierAt < TIER_MS)) return;
        g!.visited(tier, asm.take_levels(), now);
        restart(g!.due());
        return;
      }
      const row = rows ? asm.take_row() : undefined;
      if (!row) return;
      const sweepMs = (now - lastT) / rows;
      const mbps = (r.bytes - lastBytes) / (now - lastT) / 1000;
      lastT = now;
      lastBytes = r.bytes;
      let partial = false;
      if (g && !restarting) {
        const { found, changed } = g.row(asm.take_levels(), now);
        const due = g.due();
        // steps found loud came clipped: the row goes without them. At the start it is only for show until the
        // lower gains have been to them
        blank(row, asm, found);
        partial = waiting && due > 0;
        asm.set_tiers(g.tiers());
        if (changed || due) restart(changed ? 0 : due);
      }
      if (!partial) {
        waiting = false;
        if (g || ranges.length > 1) this.lastRow = fillGaps(row, this.lastRow);
        this.count++;
      }
      this.bottom?.clear(row);
      to.post({ type: "row", row, partial, sweep: this.count, sweepMs, mbps }, [row.buffer]);
    };
    await start(g?.due() ?? 0);
  }

  /** The automatic gain (null: set by hand). What it learned about a range stays. */
  private chooseGain(g: HackrfGains, lo: number, hi: number): SweepGain | null {
    if (!g.auto) return null;
    const key = `${lo}|${hi}|${g.amp}`;
    const known = this.auto && this.autoKey === key ? this.auto : new SweepGain((hi - lo) / STEP_MHZ, g.amp, this.board.lna);
    this.autoKey = key;
    return known;
  }
}

/** Takes these 20 MHz steps out of a row. */
function blank(row: Float32Array, asm: HackrfSweep, steps: number[]) {
  const perStep = (STEP_MHZ * 1e6) / asm.bin_hz();
  for (const k of steps) row.fill(NaN, Math.floor(k * perStep), Math.ceil((k + 1) * perStep));
}

/** lo..hi in 20 MHz steps, leaving out steps that lie wholly in a skipped band or (with a focus) touch none of
 *  the focus bands. The first step always stays: the assembler starts a new row when the sweep comes back to it. */
function sweepRanges(lo: number, hi: number, skip: [number, number][], focus: [number, number][]): [number, number][] {
  const steps: number[] = [];
  for (let f = lo; f < hi; f += STEP_MHZ) {
    const outside = focus.length > 0 && !focus.some(([a, b]) => f < b && f + STEP_MHZ > a);
    const skipped = f > lo && (outside || skip.some(([a, b]) => f >= a && f + STEP_MHZ <= b));
    if (!skipped) steps.push(f);
  }
  return joinSteps(steps);
}

/** 20 MHz steps starting at these MHz as the ranges HackRF sweeps. */
function joinSteps(steps: number[]): [number, number][] {
  const out: [number, number][] = [];
  for (const f of steps) {
    const last = out.at(-1);
    if (last && last[1] === f) last[1] = f + STEP_MHZ;
    else out.push([f, f + STEP_MHZ]);
  }
  // too many pieces: close the narrowest gaps
  while (out.length > MAX_RANGES) {
    let k = 0;
    for (let i = 1; i < out.length - 1; i++) if (out[i + 1][0] - out[i][1] < out[k + 1][0] - out[k][1]) k = i;
    out.splice(k, 2, [out[k][0], out[k + 1][1]]);
  }
  return out;
}

/** Bins of skipped bands keep the last spectrum seen there (or the row's median before any): the detector needs
 *  whole rows. Returns a copy for next time. */
function fillGaps(row: Float32Array, last: Float32Array | null): Float32Array {
  if (last?.length !== row.length) last = null;
  let median: number | undefined;
  const middle = () => {
    const finite = row.filter((v) => !Number.isNaN(v)).sort();
    return finite.length ? finite[finite.length >> 1] : 0;
  };
  for (let i = 0; i < row.length; i++) {
    if (Number.isNaN(row[i])) row[i] = last ? last[i] : (median ??= middle());
  }
  return row.slice();
}
