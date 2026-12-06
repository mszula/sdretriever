// The radio workers' side of ism.worker.ts.
import type { FromIsm, ToIsm } from "./ism.worker.ts";

export class IsmClient {
  private worker = new Worker(new URL("./ism.worker.ts", import.meta.url), { type: "module" });

  constructor(onEvents: (m: FromIsm) => void) {
    this.worker.onmessage = (e: MessageEvent<FromIsm>) => onEvents(e.data);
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

  private send(m: ToIsm, transfer: Transferable[] = []) {
    this.worker.postMessage(m, transfer);
  }
}
