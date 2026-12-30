// The listening chain shared by the radio workers: IQ in, audio and the channel's level out. Wide FM goes
// through the broadcast demodulator (stereo pilot, de-emphasis, RDS and HD Radio in their own worker); everything else through
// the narrow receiver. A new frequency inside the tuned band, or new settings, only swap the demodulator.
import { FmListener, HdRadioListener, NarrowListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { RdsClient } from "./rds-client.ts";
import type { FromRadio, ListenSettings } from "./protocol.ts";

const CHUNK_S = 0.1;
const STATUS_MS = 250;

export class ListenChain {
  private l: FmListener | NarrowListener;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private lastStatus = 0;
  /** The stream holds the station's HD Radio sidebands, if it has any. */
  private hd = false;
  private readonly fs: number;
  readonly centerHz: number;
  private readonly deemphasisUs: number;
  private readonly rds: () => RdsClient;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  freqHz: number;
  settings: ListenSettings;

  constructor(
    fs: number,
    centerHz: number,
    freqHz: number,
    settings: ListenSettings,
    deemphasisUs: number,
    rds: () => RdsClient,
    post: (m: FromRadio, t?: Transferable[]) => void,
  ) {
    this.fs = fs;
    this.centerHz = centerHz;
    this.deemphasisUs = deemphasisUs;
    this.rds = rds;
    this.post = post;
    this.freqHz = freqHz;
    this.settings = settings;
    this.l = this.make();
  }

  /** Whether `freqHz` with `bandwidthHz` fits the tuned band clear of the DC spike. */
  static fits(fs: number, centerHz: number, freqHz: number, bandwidthHz: number): boolean {
    const off = Math.abs(freqHz - centerHz);
    return off - bandwidthHz / 2 > 10e3 && off + bandwidthHz / 2 < 0.4 * fs;
  }

  private make(): FmListener | NarrowListener {
    const off = this.freqHz - this.centerHz;
    const s = this.settings;
    if (s.mode === "wfm") {
      const l = new FmListener(this.fs, off, this.deemphasisUs);
      this.hd = HdRadioListener.fits(this.fs, off);
      this.rds().start(l.mpx_rate(), this.hd ? { fs: this.fs, offsetHz: off } : null);
      return l;
    }
    this.hd = false;
    return new NarrowListener(this.fs, off, s.mode, s.bandwidthHz, s.squelch, s.squelchDb);
  }

  /** Takes a new channel or settings without a new stream; false: it does not fit, the radio has to retune. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode === "dab" || settings.mode === "air") return false;
    const bw = settings.mode === "wfm" ? 200e3 : settings.bandwidthHz;
    if (!ListenChain.fits(this.fs, this.centerHz, freqHz, bw)) return false;
    const old = this.settings;
    const same = freqHz === this.freqHz && settings.mode === old.mode && settings.bandwidthHz === old.bandwidthHz;
    this.freqHz = freqHz;
    this.settings = settings;
    if (same) {
      if (this.l instanceof NarrowListener) this.l.set_squelch(settings.squelch, settings.squelchDb);
      return true;
    }
    this.flush();
    this.free();
    this.l = this.make();
    return true;
  }

  push(cs8: Uint8Array) {
    const l = this.l;
    const a = l.push(cs8);
    if (l instanceof FmListener) this.rds().push(l.take_mpx());
    if (this.hd) this.rds().pushIq(cs8);
    this.pending.push(a);
    this.pendingLen += a.length;
    if (this.pendingLen >= l.audio_rate() * CHUNK_S) this.flush();
    const now = performance.now();
    if (now - this.lastStatus > STATUS_MS) {
      this.lastStatus = now;
      const fm = l instanceof FmListener;
      this.post({
        type: "listenRds",
        station: fm ? this.rds().station : null,
        ...(fm && this.rds().hd && { hd: this.rds().hd! }),
        powerDb: l.power_db(),
        open: fm || l.is_open(),
      });
    }
  }

  private flush() {
    if (!this.pendingLen) return;
    const out = new Float32Array(this.pendingLen);
    let o = 0;
    for (const p of this.pending) {
      out.set(p, o);
      o += p.length;
    }
    this.pending = [];
    this.pendingLen = 0;
    this.post({ type: "audio", samples: out, rate: this.l.audio_rate() }, [out.buffer]);
  }

  free() {
    if (this.l instanceof FmListener) this.rds().stop();
    this.l.free();
  }
}
