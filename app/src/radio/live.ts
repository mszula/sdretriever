// The spectrum of what a radio receives while it does something other than sweep (a capture for recognition,
// listening, a decoder), laid on the grid of its sweep, so the map and the waterfall go on whatever the radio does.
// For the radio workers, after the WASM module is initialised.
import { RtlSweep } from "../dsp/pkg/sdretriever_dsp.js";
import type { FromRadio, Grid } from "./protocol.ts";

/** How often a spectrum goes out, and from how many samples (128 FFTs of 256, as a step of the RTL sweep). */
const LIVE_MS = 250;
const LIVE_SAMPLES = 32_768;
const FFT = 256;

export class LiveSpectrum {
  private grid: Grid | null = null;
  private asm: RtlSweep | null = null;
  private at = 0;
  private readonly post: (m: FromRadio, transfer: Transferable[]) => void;

  constructor(post: (m: FromRadio, transfer: Transferable[]) => void) {
    this.post = post;
  }

  /** The grid the radio last sent: spectra land on it. */
  setGrid(g: Grid) {
    const old = this.grid;
    if (old && old.startHz === g.startHz && old.binHz === g.binHz && old.bins === g.bins) return;
    this.grid = g;
    this.asm?.free();
    this.asm = null;
  }

  hasGrid(): boolean {
    return this.grid !== null;
  }

  /** Before any sweep there is no grid, and the map and the waterfall would stay empty: the one `make` gives, sent to
   *  the UI as a sweep's would be. A sweep later moves the picture onto its own. */
  needGrid(make: () => Grid) {
    if (this.grid) return;
    const g = make();
    this.post({ type: "grid", grid: g }, []);
    this.setGrid(g);
  }

  /** A spectrum of `iq` (u8 around 127.5, as an RTL-SDR gives it) tuned to `centerHz` at `fs`, at most every
   *  LIVE_MS unless `now`. `offsetDb`: how much more gain it was received at than the sweep's rows are shown at. */
  push(iq: Uint8Array, centerHz: number, fs: number, offsetDb: number, now = false) {
    const g = this.grid;
    const t = performance.now();
    if (!g || (!now && t - this.at < LIVE_MS) || iq.length < 2 * FFT) return;
    this.at = t;
    // the end of the grid as RtlSweep computes its bins: round((hi - lo) / bin) gives back g.bins
    const asm = (this.asm ??= new RtlSweep(g.startHz, g.startHz + g.bins * g.binHz, g.binHz, FFT));
    asm.set_offset_db(offsetDb);
    asm.push(iq.subarray(0, 2 * LIVE_SAMPLES), centerHz, fs);
    const edge = (asm.usable() * fs) / 2;
    const start = Math.max(0, Math.floor((centerHz - edge - g.startHz) / g.binHz));
    const end = Math.min(g.bins, Math.ceil((centerHz + edge - g.startHz) / g.binHz));
    const row = asm.take_row();
    if (end <= start) return;
    const values = row.slice(start, end);
    this.post({ type: "live", start, values }, [values.buffer]);
  }

  /** Whether a spectrum is due now (to skip copying a chunk that would not be used). */
  due(): boolean {
    return this.grid !== null && performance.now() - this.at >= LIVE_MS;
  }

  /** The same for int8 IQ (HackRF's): a copy of the part used, moved to u8. */
  pushCs8(iq: Uint8Array, centerHz: number, fs: number, offsetDb: number, now = false) {
    if (!now && !this.due()) return;
    const u8 = iq.slice(0, 2 * LIVE_SAMPLES);
    for (let i = 0; i < u8.length; i++) u8[i] ^= 0x80;
    this.push(u8, centerHz, fs, offsetDb, now);
  }
}
