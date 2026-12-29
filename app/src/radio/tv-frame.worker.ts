// One of the workers that decode the frames of live television (tv-chain.ts): each frame it is handed on its own, one at
// a time, back as bytes for TvWatch. A multiplex takes more than one core, and frames need nothing of each other.
import init, { TvFrames } from "../dsp/pkg/sdretriever_dsp.js";
import type { TvSystem } from "./protocol.ts";

/** A frame cut by TvCutter: its samples and what the cutter says about it. */
export type ToTvFrame = { seq: number; system: TvSystem; fs: number; cs8: Uint8Array; meta: Float64Array };
/** `frame` is empty for one that did not decode; `ms` what decoding it took. */
export type FromTvFrame = { seq: number; frame: Uint8Array; ms: number };

const ready = init();
let frames: TvFrames | null = null;

self.onmessage = async (e: MessageEvent<ToTvFrame>) => {
  await ready;
  const m = e.data;
  frames ??= new TvFrames(m.system, m.fs);
  const t = performance.now();
  const frame = frames.frame(m.cs8, m.meta);
  const out: FromTvFrame = { seq: m.seq, frame, ms: performance.now() - t };
  self.postMessage(out, { transfer: [frame.buffer] });
};
