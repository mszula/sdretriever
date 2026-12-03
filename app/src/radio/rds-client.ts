// The listening workers' side of rds.worker.ts: hand over the MPX, keep the latest station.
import type { FromRds, ToRds } from "./rds.worker.ts";
import type { RdsStation } from "./protocol.ts";

export class RdsClient {
  private worker = new Worker(new URL("./rds.worker.ts", import.meta.url), { type: "module" });
  station: RdsStation | null = null;

  constructor() {
    this.worker.onmessage = (e: MessageEvent<FromRds>) => {
      if (e.data.station) this.station = e.data.station;
    };
  }

  start(rate: number) {
    this.station = null;
    this.send({ type: "start", rate });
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
