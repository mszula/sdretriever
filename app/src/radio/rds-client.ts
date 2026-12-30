// The listening workers' side of rds.worker.ts: hand over the MPX and the IQ, keep the latest station.
import type { FromRds, ToRds } from "./rds.worker.ts";
import type { HdStation, RdsStation } from "./protocol.ts";

export class RdsClient {
  private worker = new Worker(new URL("./rds.worker.ts", import.meta.url), { type: "module" });
  station: RdsStation | null = null;
  hd: HdStation | null = null;

  constructor() {
    this.worker.onmessage = (e: MessageEvent<FromRds>) => {
      if (e.data.station) this.station = e.data.station;
      if (e.data.hd) this.hd = e.data.hd;
    };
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
    this.send({ type: "stop" });
  }

  private send(m: ToRds, transfer: Transferable[] = []) {
    this.worker.postMessage(m, transfer);
  }
}
