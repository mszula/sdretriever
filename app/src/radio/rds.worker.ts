// RDS and HD Radio for a station being listened to. Decoding a few seconds of MPX takes hundreds of milliseconds, which on the
// listening thread starved the speaker and the USB transfers (a gap every two seconds); here it costs nothing.
import init, { HdRadioListener, RdsDecoder } from "../dsp/pkg/sdretriever_dsp.js";
import type { HdStation, RdsStation } from "./protocol.ts";

/** `iq`: the stream HD Radio is read from, when it holds the station's sidebands. */
export type ToRds = { type: "start"; rate: number; iq: { fs: number; offsetHz: number } | null } | { type: "iq"; cs8: Uint8Array } | { type: "mpx"; samples: Float32Array } | { type: "stop" };
export type FromRds = { station: RdsStation | null; hd: HdStation | null };

const ready = init();
let decoder: RdsDecoder | null = null;
let hd: HdRadioListener | null = null;
let last = 0;

onmessage = async (e: MessageEvent<ToRds>) => {
  await ready;
  const m = e.data;
  if (m.type === "start") {
    decoder?.free();
    decoder = new RdsDecoder(m.rate);
    hd?.free();
    hd = m.iq && new HdRadioListener(m.iq.fs, m.iq.offsetHz);
    last = performance.now();
  } else if (m.type === "stop") {
    decoder?.free();
    decoder = null;
    hd?.free();
    hd = null;
  } else if (m.type === "iq") {
    hd?.push(m.cs8);
  } else if (decoder) {
    decoder.push(m.samples);
    const now = performance.now();
    if (now - last >= 2000) {
      last = now;
      (postMessage as (msg: FromRds) => void)({ station: decoder.decode() as RdsStation | null, hd: (hd?.station() ?? null) as HdStation | null });
    }
  }
};
