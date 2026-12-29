// Decodes a programme's pictures for tv-video.ts where the browser alone does not: MPEG-2 and AVS, which it has no decoder
// for (dsp/src/mpeg2.rs, avs.rs), and H.264 of two fields a frame, which it decodes but does not deinterlace.
import init, { TvPictures } from "./dsp/pkg/sdretriever_dsp.js";

/** An access unit (`pts` in µs, NaN where the stream gave none), or a new beginning. Units of an earlier beginning than the
 *  last (`run`) are of no use any more. */
export type ToTvPicture = { type: "unit"; run: number; codec: string; key: boolean; pts: number; data: Uint8Array } | { type: "reset"; run: number };
/** Pictures in the order they are shown, how many units were dealt with, or an error that ended the decoding. */
export type FromTvPicture = { type: "picture"; run: number; frame: VideoFrame } | { type: "done"; run: number; units: number } | { type: "failed"; run: number };

const ready = init();
const post = (m: FromTvPicture, t: Transferable[] = []) => self.postMessage(m, { transfer: t });
let run = 0;
let pictures: TvPictures | null = null;
/** The browser's decoder, the units in it, and its pictures one after another. */
let decoder: VideoDecoder | null = null;
let inside = 0;
let turn = Promise.resolve();

function begin(r: number) {
  run = r;
  pictures?.reset();
  if (decoder && decoder.state !== "closed") decoder.close();
  decoder = null;
  inside = 0;
}

/** Sends on the pictures that are ready. */
function send(p: TvPictures) {
  for (let data = p.take(); data; data = p.take()) {
    const [width, height, aspect, pts] = p.meta();
    if (Number.isNaN(pts)) continue;
    // the shape is reached by making one side longer, never shorter
    const displayWidth = Math.round(Math.max(width, height * aspect));
    const hd = height > 576;
    const frame = new VideoFrame(data as Uint8Array<ArrayBuffer>, {
      format: "I420",
      codedWidth: width,
      codedHeight: height,
      timestamp: pts,
      displayWidth,
      displayHeight: Math.round(displayWidth / aspect),
      colorSpace: { matrix: hd ? "bt709" : "smpte170m", primaries: hd ? "bt709" : height > 480 ? "bt470bg" : "smpte170m", transfer: "bt709", fullRange: false },
    });
    post({ type: "picture", run, frame }, [frame]);
  }
}

/** A picture of two fields out of the browser's decoder. */
async function woven(f: VideoFrame, r: number, p: TvPictures) {
  try {
    if (r !== run) return;
    if (f.format !== "I420" && f.format !== "NV12") {
      // it does not let its samples be read: as it is, then
      const frame = f.clone();
      return post({ type: "picture", run, frame }, [frame]);
    }
    const data = new Uint8Array(f.allocationSize());
    await f.copyTo(data);
    if (r !== run) return;
    const { width, height } = f.visibleRect!;
    p.push_decoded(data, width, height, f.format === "NV12", f.displayWidth, f.displayHeight, f.timestamp);
    send(p);
  } finally {
    f.close();
  }
}

function open(codec: string, p: TvPictures): VideoDecoder {
  const r = run;
  const d = new VideoDecoder({
    output: (f) => (turn = turn.then(() => woven(f, r, p)).catch(() => {})),
    error: () => r === run && post({ type: "failed", run }),
  });
  d.ondequeue = () => {
    if (r !== run) return;
    const units = inside - d.decodeQueueSize;
    inside = d.decodeQueueSize;
    if (units > 0) post({ type: "done", run, units });
  };
  // the graphics card's decoders do without fields
  d.configure({ codec, optimizeForLatency: true, hardwareAcceleration: "prefer-software" });
  return d;
}

self.onmessage = async (e: MessageEvent<ToTvPicture>) => {
  await ready;
  const m = e.data;
  if (m.type === "reset") return begin(m.run);
  if (m.run !== run) return;
  pictures ??= new TvPictures(m.codec);
  try {
    if (m.codec === "mpeg2" || m.codec === "avs") {
      pictures.push(m.data, m.pts);
      send(pictures);
      post({ type: "done", run, units: 1 });
      return;
    }
    decoder ??= open(m.codec, pictures);
    inside++;
    decoder.decode(new EncodedVideoChunk({ type: m.key ? "key" : "delta", timestamp: m.pts, data: m.data as Uint8Array<ArrayBuffer> }));
  } catch {
    post({ type: "failed", run });
  }
};
