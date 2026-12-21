// The radio workers' side of ism.worker.ts.
import type { IsmEvent } from "./protocol.ts";
import type { FromIsm, ToIsm } from "./ism.worker.ts";

export class IsmClient {
  private worker = new Worker(new URL("./ism.worker.ts", import.meta.url), { type: "module" });
  private asks = 0;
  private answers = new Map<number, (events: IsmEvent[]) => void>();

  constructor(onEvents: (m: FromIsm) => void) {
    this.worker.onmessage = (e: MessageEvent<FromIsm>) => {
      const { ask, events } = e.data;
      if (ask === undefined) return onEvents(e.data);
      this.answers.get(ask)?.(events);
      this.answers.delete(ask);
    };
  }

  start(sampleRate: number, offsetHz: number, freqHz: number) {
    this.send({ type: "start", sampleRate, offsetHz, freqHz });
  }

  /** Copies the bytes: the radio's transfer buffers are reused. Stamped with the time, so the decoder can tell how
   *  far behind the radio it is. */
  push(bytes: Uint8Array) {
    const data = bytes.slice();
    this.send({ type: "cs8", data, at: Date.now() }, [data.buffer]);
  }

  stop() {
    this.send({ type: "stop" });
  }

  /** Zigbee and Thread networks in a stretch of 2.4 GHz, `atS` seconds into the monitoring. Takes the buffer over. */
  wpan(data: Uint8Array, sampleRate: number, centerHz: number, atS: number): Promise<IsmEvent[]> {
    const ask = ++this.asks;
    return new Promise((done) => {
      this.answers.set(ask, done);
      this.send({ type: "wpan", ask, data, sampleRate, centerHz, atS }, [data.buffer]);
    });
  }

  private send(m: ToIsm, transfer: Transferable[] = []) {
    this.worker.postMessage(m, transfer);
  }
}
