// Decodes analogue video (dsp/src/picture.rs) in a worker of its own: a camera's 20 MS/s take about half a core, and the
// radio's worker has its transfers to keep up with.
import init, { PictureListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { PictureStatus } from "./protocol.ts";

export type ToPicture =
  | { type: "start"; fs: number; offsetHz: number; widthHz: number }
  /** `skipped`: samples left out just before these. */
  | { type: "cs8"; data: Uint8Array<ArrayBuffer>; skipped: number };
/** After every block: how many bytes it had, and what came out of it. */
export type FromPicture = {
  bytes: number;
  pictures: { width: number; height: number; rgba: Uint8ClampedArray<ArrayBuffer>; atS: number }[];
  sound: { samples: Float32Array<ArrayBuffer>; rate: number; atS: number } | null;
  status: PictureStatus | null;
};

const STATUS_MS = 500;
const ready = init();
let listener: PictureListener | null = null;
let said = 0;

onmessage = async ({ data: m }: MessageEvent<ToPicture>) => {
  await ready;
  if (m.type === "start") {
    listener?.free();
    listener = new PictureListener(m.fs, m.offsetHz, m.widthHz);
    return;
  }
  if (!listener) return;
  if (m.skipped) listener.skip(m.skipped);
  const pictures: FromPicture["pictures"] = [];
  for (let left = listener.push(m.data); left > 0; left--) {
    const rgba = listener.picture();
    if (!rgba) break;
    const [width, height, atS] = listener.picture_meta();
    pictures.push({ width, height, rgba: new Uint8ClampedArray(rgba.buffer as ArrayBuffer), atS });
  }
  const [atS, rate] = [listener.sound_at(), listener.sound_rate()];
  const samples = listener.sound() as Float32Array<ArrayBuffer>;
  const now = performance.now();
  const status = now - said >= STATUS_MS ? (listener.status() as PictureStatus) : null;
  if (status) said = now;
  const out: FromPicture = { bytes: m.data.length, pictures, sound: samples.length ? { samples, rate, atS } : null, status };
  postMessage(out, { transfer: [...pictures.map((p) => p.rgba.buffer), ...(samples.length ? [samples.buffer] : [])] });
};
