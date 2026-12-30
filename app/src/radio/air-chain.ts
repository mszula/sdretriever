// The whole airband in a radio worker: a stream of 20 MS/s in, the channel somebody speaks on out, like the other
// listeners (listen-chain.ts).
import { AIRBAND } from "../airband.ts";
import { AirbandListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { AirHeard, FromRadio, ListenSettings } from "./protocol.ts";

const CHUNK_S = 0.1;
const STATUS_MS = 250;

export class AirChain {
  private readonly l: AirbandListener;
  private readonly rate: number;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private lastStatus = 0;

  constructor(fs: number, centerHz: number, settings: ListenSettings, post: (m: FromRadio, t?: Transferable[]) => void) {
    this.post = post;
    this.l = new AirbandListener(fs, centerHz, AIRBAND.loHz, AIRBAND.hiHz);
    this.rate = this.l.audio_rate();
    this.skip(settings);
  }

  private skip({ skip }: ListenSettings) {
    this.l.skip(Float64Array.from(skip ?? []));
  }

  /** Other channels to skip need no new stream; another way of listening does. */
  retune(_freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode !== "air") return false;
    this.skip(settings);
    this.status();
    return true;
  }

  push(cs8: Uint8Array) {
    const a = this.l.push(cs8);
    if (a.length) {
      this.pending.push(a);
      this.pendingLen += a.length;
    }
    if (this.pendingLen >= this.rate * CHUNK_S) this.flush();
    if (performance.now() - this.lastStatus > STATUS_MS) this.status();
  }

  private status() {
    this.lastStatus = performance.now();
    const heard = this.l.take_heard() as AirHeard[];
    this.post({ type: "airStatus", hz: this.l.playing() ?? null, open: this.l.is_open(), powerDb: this.l.power_db() ?? null, heard });
  }

  private flush() {
    const out = new Float32Array(this.pendingLen);
    let o = 0;
    for (const p of this.pending) {
      out.set(p, o);
      o += p.length;
    }
    this.pending = [];
    this.pendingLen = 0;
    this.post({ type: "audio", samples: out, rate: this.rate }, [out.buffer]);
  }

  free() {
    this.l.free();
  }
}
