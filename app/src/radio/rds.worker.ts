// RDS and HD Radio for a station being listened to. Decoding a few seconds of MPX takes hundreds of milliseconds, which on the
// listening thread starved the speaker and the USB transfers (a gap every two seconds); here it costs nothing.
import init, { HdRadioListener, RdsDecoder } from "../dsp/pkg/sdretriever_dsp.js";
import { HdSound } from "./hd-sound.ts";
import type { SoundCodec, HdStation, RdsStation } from "./protocol.ts";

/** `iq`: the stream HD Radio is read from, when it holds the station's sidebands. `program`: the programme of HD Radio to
 *  play, from 1, or none, and the rate its sound is wanted at. */
export type ToRds =
  | { type: "start"; rate: number; iq: { fs: number; offsetHz: number } | null }
  | { type: "iq"; cs8: Uint8Array }
  | { type: "mpx"; samples: Float32Array }
  | { type: "program"; program: number | null; rate: number }
  | { type: "stop" };
/** `sound` of `program`: interleaved stereo; `stereo`: whether its channels differ. */
export type FromRds =
  | { type: "stations"; station: RdsStation | null; hd: HdStation | null; hdError: string | null }
  | { type: "sound"; program: number; samples: Float32Array; stereo: boolean };

const ready = init();
let decoder: RdsDecoder | null = null;
let hd: HdRadioListener | null = null;
let sound: HdSound | null = null;
let last = 0;

const post = postMessage as (msg: FromRds, transfer?: Transferable[]) => void;

/** The frames of the programme that plays, to its decoder. */
function play() {
  if (!hd || !sound) return;
  const frames = hd.take_frames();
  const lengths = hd.frame_lengths();
  if (lengths.length) sound.push(frames, lengths, hd.codec() as SoundCodec);
}

function stopSound() {
  sound?.close();
  sound = null;
}

onmessage = async (e: MessageEvent<ToRds>) => {
  await ready;
  const m = e.data;
  if (m.type === "start") {
    decoder?.free();
    decoder = new RdsDecoder(m.rate);
    hd?.free();
    stopSound();
    hd = m.iq && new HdRadioListener(m.iq.fs, m.iq.offsetHz);
    last = performance.now();
  } else if (m.type === "stop") {
    decoder?.free();
    decoder = null;
    hd?.free();
    hd = null;
    stopSound();
  } else if (m.type === "program") {
    const { program, rate } = m;
    stopSound();
    hd?.select(program ?? undefined);
    if (program !== null) sound = new HdSound(rate, (samples) => post({ type: "sound", program, samples, stereo: (hd?.codec() as SoundCodec | null)?.channels === 2 }, [samples.buffer]));
  } else if (m.type === "iq") {
    hd?.push(m.cs8);
    play();
  } else if (decoder) {
    decoder.push(m.samples);
    const now = performance.now();
    if (now - last >= 2000) {
      last = now;
      post({ type: "stations", station: decoder.decode() as RdsStation | null, hd: (hd?.station() ?? null) as HdStation | null, hdError: sound?.error ?? null });
    }
  }
};
