// The listening workers' side of rds.worker.ts: hand over the MPX and the IQ, keep the latest station and the sound of the
// HD Radio programme that was chosen.
import { HdQueue } from "./hd-queue.ts";
import type { FromRds, ToRds } from "./rds.worker.ts";
import type { HdStation, RdsStation } from "./protocol.ts";

export class RdsClient {
  private worker = new Worker(new URL("./rds.worker.ts", import.meta.url), { type: "module" });
  station: RdsStation | null = null;
  hd: HdStation | null = null;
  /** Why the browser can't decode the programme that was chosen. */
  hdError: string | null = null;
  /** Whether that programme is stereo. */
  hdStereo = false;
  private program: { number: number; queue: HdQueue } | null = null;

  constructor() {
    this.worker.onmessage = ({ data: m }: MessageEvent<FromRds>) => {
      if (m.type === "sound") {
        // one that was chosen before may still have been on its way
        if (m.program !== this.program?.number) return;
        this.hdStereo = m.stereo;
        this.program.queue.push(m.samples);
        return;
      }
      if (m.station) this.station = m.station;
      if (m.hd) this.hd = m.hd;
      this.hdError = m.hdError;
    };
  }

  /** The programme of HD Radio to play, from 1, or none; its sound comes at `rate`, in stereo. */
  play(program: number | null, rate: number) {
    if (program === null && !this.program) return;
    this.program = program === null ? null : { number: program, queue: new HdQueue(rate) };
    this.hdError = null;
    this.send({ type: "program", program, rate });
  }

  /** The next `n` values of its sound; null while it has none. */
  takeSound(n: number): Float32Array | null {
    return this.program?.queue.take(n) ?? null;
  }

  /** `iq`: the stream that `pushIq` will bring, if there is a point in reading HD Radio from it. */
  start(rate: number, iq: { fs: number; offsetHz: number } | null) {
    this.station = null;
    this.hd = null;
    this.send({ type: "start", rate, iq });
  }

  pushIq(cs8: Uint8Array) {
    // a copy: the radio's buffer is used again
    const copy = cs8.slice();
    this.send({ type: "iq", cs8: copy }, [copy.buffer]);
  }

  push(samples: Float32Array) {
    if (samples.length) this.send({ type: "mpx", samples }, [samples.buffer]);
  }

  stop() {
    this.program = null;
    this.send({ type: "stop" });
  }

  private send(m: ToRds, transfer: Transferable[] = []) {
    this.worker.postMessage(m, transfer);
  }
}
