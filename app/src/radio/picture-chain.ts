// Analogue video on its way from a radio's stream to the app, through picture.worker.ts.
import { Backlog } from "./backlog.ts";
import type { FromPicture, ToPicture } from "./picture.worker.ts";
import type { FromRadio } from "./protocol.ts";
import type { Place } from "./reception.ts";

/** What a broadcaster's channel holds about its vision carrier, Hz: the rest of the lower sideband, and the sound of the
 *  widest system (D/K, 6.5 MHz up). */
const CHANNEL_HZ = [-1.25e6, 6.75e6] as const;
/** What a camera's FM takes about its middle. */
const CAMERA_HZ = [-9e6, 9e6] as const;
/** The share of a stream that the radio's filter leaves whole. */
const WHOLE = 0.94;

/** Rates that hold all of it. A radio that gives less gets the vision carrier near the lower edge of what it does give:
 *  the brightness is next to it, the colour and the sound far off. */
const CHANNEL_FS = 10e6;
const CAMERA_FS = 20e6;
const CARRIER_FROM_EDGE_HZ = 580e3;

/** Where to receive a signal from, on a radio that streams `max` at most. */
export function picturePlace(freqHz: number, fm: boolean, max: number): Place {
  if (fm) return { fs: Math.min(max, CAMERA_FS), centerHz: freqHz };
  const fs = Math.min(max, CHANNEL_FS);
  return { fs, centerHz: freqHz + (fs < CHANNEL_FS ? fs / 2 - CARRIER_FROM_EDGE_HZ : (CHANNEL_HZ[0] + CHANNEL_HZ[1]) / 2) };
}

/** The part of a stream that the signal takes: its middle from the stream's centre, and its width. */
export function pictureBand(freqHz: number, fm: boolean, { fs, centerHz }: Place): { offsetHz: number; widthHz: number } {
  const edge = (fs / 2) * WHOLE;
  const [lo, hi] = (fm ? CAMERA_HZ : CHANNEL_HZ).map((hz) => Math.max(-edge, Math.min(edge, freqHz - centerHz + hz)));
  return { offsetHz: (lo + hi) / 2, widthHz: hi - lo };
}

export class PictureChain {
  private readonly worker = new Worker(new URL("./picture.worker.ts", import.meta.url), { type: "module" });
  private readonly backlog: Backlog;

  constructor(freqHz: number, fm: boolean, at: Place, post: (m: FromRadio, t?: Transferable[]) => void) {
    this.backlog = new Backlog(at.fs);
    this.worker.onmessage = ({ data: m }: MessageEvent<FromPicture>) => {
      this.backlog.done(m.bytes / 2);
      for (const p of m.pictures) post({ type: "pictureFrame", ...p }, [p.rgba.buffer]);
      if (m.sound) post({ type: "pictureSound", ...m.sound }, [m.sound.samples.buffer]);
      if (m.status) post({ type: "pictureStatus", status: m.status, dropped: this.backlog.dropped() });
    };
    this.send({ type: "start", fs: at.fs, ...pictureBand(freqHz, fm, at) });
  }

  /** Copies the bytes: the radio's transfer buffers are reused. */
  push(cs8: Uint8Array) {
    const skipped = this.backlog.take(cs8.length / 2);
    if (skipped === null) return;
    const data = cs8.slice();
    this.send({ type: "cs8", data, skipped }, [data.buffer]);
  }

  free() {
    this.worker.terminate();
  }

  private send(m: ToPicture, transfer: Transferable[] = []) {
    this.worker.postMessage(m, transfer);
  }
}
