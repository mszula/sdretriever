// RDS for a station being listened to. Decoding a few seconds of MPX takes hundreds of milliseconds, which on the
// listening thread starved the speaker and the USB transfers (a gap every two seconds); here it costs nothing.
import init, { RdsDecoder } from "../dsp/pkg/sdretriever_dsp.js";
import type { RdsStation } from "./protocol.ts";

export type ToRds = { type: "start"; rate: number } | { type: "mpx"; samples: Float32Array } | { type: "stop" };
export type FromRds = { station: RdsStation | null };

const ready = init();
let decoder: RdsDecoder | null = null;
let last = 0;

onmessage = async (e: MessageEvent<ToRds>) => {
  await ready;
  const m = e.data;
  if (m.type === "start") {
    decoder?.free();
    decoder = new RdsDecoder(m.rate);
    last = performance.now();
  } else if (m.type === "stop") {
    decoder?.free();
    decoder = null;
  } else if (decoder) {
    decoder.push(m.samples);
    const now = performance.now();
    if (now - last >= 2000) {
      last = now;
      (postMessage as (msg: FromRds) => void)({ station: decoder.decode() as RdsStation | null });
    }
  }
};
