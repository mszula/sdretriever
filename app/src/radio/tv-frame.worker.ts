// One of the workers that decode the T2-frames of live television (tv-chain.ts): each frame it is handed on its own,
// one at a time, back as bytes for TvWatch. A multiplex takes more than one core, and frames need nothing of each other.
import init, { TvFrames } from "../dsp/pkg/sdretriever_dsp.js";

/** A frame cut by TvCutter: its samples, where its P1 starts in them, the P1's S1, S2 and frequency offset. */
export type ToTvFrame = { seq: number; cs8: Uint8Array; fs: number; at: number; s1: number; s2: number; offsetHz: number };
/** `frame` is empty for one that did not decode; `ms` what decoding it took. */
export type FromTvFrame = { seq: number; frame: Uint8Array; ms: number };

const ready = init();
let frames: TvFrames | null = null;

self.onmessage = async (e: MessageEvent<ToTvFrame>) => {
  await ready;
  const m = e.data;
  frames ??= new TvFrames();
  const t = performance.now();
  const frame = frames.frame(m.cs8, m.fs, m.at, m.s1, m.s2, m.offsetHz);
  const out: FromTvFrame = { seq: m.seq, frame, ms: performance.now() - t };
  self.postMessage(out, { transfer: [frame.buffer] });
};
