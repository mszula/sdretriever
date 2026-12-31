// Coded sound that only the browser's media element decodes. That is so for xHE-AAC (DRM): Chrome says that its
// AudioDecoder takes it, but it hands the frames to a decoder that can't (tried with Chrome 159 on a Mac), while the same
// frames in an <audio> element go to the system's own, which can. So the frames become a file without an end
// (MediaSource, mp4.ts), and what the element plays comes back as samples, to go the way of every other sound: the
// volume, the recording, the speakers.
//
// A lost frame leaves a hole in that file. The element stops at a hole, which is the silence that belongs there, and
// after as long as it lasts goes on behind it.
import { mp4Head, mp4Piece } from "./mp4.ts";
import type { SoundCodec } from "./radio/protocol.ts";

const USAC = 'audio/mp4; codecs="mp4a.40.42"';

/** Whether this browser plays xHE-AAC: it needs the system's decoder, which Linux hasn't. */
export const playsUsac = (): boolean => typeof MediaSource !== "undefined" && MediaSource.isTypeSupported(USAC);

/** How much sound waits before it begins to play: a station sends 400 ms at a time. */
const WAIT_S = 0.8;
/** More than this waiting means that the sound card's clock runs behind the station's. */
const MOST_S = 4;
/** How much of what was played stays in the browser's memory. */
const KEEP_S = 10;
const LOOK_MS = 50;

/** This close to the end of all sound, an element that stands still has run dry. */
const DRY_S = 0.3;

/** A stretch of time that has sound without a hole. */
export type Stretch = { from: number; to: number };

/** What to do with an element at `t` that has these stretches: let it play, move it to another place, or have it wait for
 *  more. `stood`: for how long it has stood still. It does that a little before a stretch ends. */
export function nextStep(t: number, playing: boolean, stretches: Stretch[], stood: number): { play: boolean; seek?: number } {
  const last = stretches.at(-1);
  if (!last) return { play: false };
  const next = stretches.find((s) => s.from > t);
  if (!playing) {
    const here = stretches.some((s) => s.from <= t && t < s.to);
    const from = here || !next ? t : next.from;
    return last.to - from < WAIT_S ? { play: false } : from > t ? { play: true, seek: from } : { play: true };
  }
  if (last.to - t > MOST_S) return { play: true, seek: Math.max(last.from, last.to - WAIT_S) };
  if (next) return stood >= next.from - t && last.to - next.from >= WAIT_S ? { play: true, seek: next.from } : { play: true };
  return { play: last.to - t > DRY_S || stood < 2 * LOOK_MS / 1000 };
}

export class ElementSound {
  private readonly onSound: (samples: Float32Array, rate: number, channels: number) => void;
  private key = "";
  private element: HTMLAudioElement | null = null;
  private context: AudioContext | null = null;
  private buffer: SourceBuffer | null = null;
  private url = "";
  private timer: ReturnType<typeof setInterval> | null = null;
  /** Pieces of the file that wait for the browser to take them. */
  private pieces: Uint8Array<ArrayBuffer>[] = [];
  private count = 0;
  /** Where the next frame belongs, samples. */
  private at = 0;
  /** The frames build on those before them, back to one that stands on its own. After a lost one they are noise until the
   *  next of those, and the element would play that over a short hole. */
  private begun = false;
  /** Where there is sound, seconds. `buffered` of the element says it too, but closes short holes that it stops at. */
  private stretches: Stretch[] = [];
  private stoodAt = 0;
  private stoodSince = 0;
  error: string | null = null;

  constructor(onSound: (samples: Float32Array, rate: number, channels: number) => void) {
    this.onSound = onSound;
  }

  /** Frames end to end, `lens` telling them apart (0: a lost one). */
  push(bytes: Uint8Array, lens: Uint32Array, c: SoundCodec) {
    const key = `${c.codec}/${c.sample_rate}/${c.channels}/${c.description.join(",")}`;
    if (key !== this.key) {
      this.close();
      this.open(c);
      this.key = key;
    }
    let run: Uint8Array[] = [];
    const store = () => {
      if (!run.length) return;
      const start = this.at - run.length * c.frame_samples;
      this.pieces.push(mp4Piece(++this.count, start, run, c.frame_samples, standsAlone));
      const [from, to] = [start / c.sample_rate, this.at / c.sample_rate];
      const last = this.stretches.at(-1);
      if (last?.to === from) last.to = to;
      else this.stretches.push({ from, to });
      run = [];
    };
    let from = 0;
    for (const n of lens) {
      const frame = bytes.slice(from, from + n);
      from += n;
      this.begun = n > 0 && (this.begun || standsAlone(frame));
      if (n > 0 && this.begun) run.push(frame);
      else store();
      this.at += c.frame_samples;
    }
    store();
    this.feed();
  }

  private open(c: SoundCodec) {
    const media = new MediaSource();
    const element = new Audio();
    this.element = element;
    this.pieces = [mp4Head(c)];
    this.url = URL.createObjectURL(media);
    element.src = this.url;
    element.addEventListener("error", () => this.fail(element, element.error?.message));
    media.addEventListener("sourceopen", () => {
      if (this.element !== element) return;
      this.buffer = media.addSourceBuffer(USAC);
      this.buffer.addEventListener("updateend", () => this.feed());
      this.feed();
    });
    void this.connect(element, c).catch((e: unknown) => this.fail(element, e));
  }

  /** What the element plays comes back as samples (tap-worklet.js). */
  private async connect(element: HTMLAudioElement, c: SoundCodec) {
    const context = new AudioContext({ sampleRate: c.sample_rate });
    this.context = context;
    await context.audioWorklet.addModule("/tap-worklet.js");
    if (this.element !== element) return;
    const tap = new AudioWorkletNode(context, "sdretriever-tap", { processorOptions: { channels: c.channels } });
    tap.port.onmessage = (e: MessageEvent<Float32Array>) => this.element === element && this.onSound(e.data, c.sample_rate, c.channels);
    // the way to the speakers is silent; without it nothing would run
    context.createMediaElementSource(element).connect(tap).connect(context.destination);
    await context.resume();
    if (this.element === element) this.timer = setInterval(() => this.step(), LOOK_MS);
  }

  private feed() {
    const b = this.buffer;
    const element = this.element;
    if (!b || !element || b.updating) return;
    try {
      const old = element.currentTime - KEEP_S;
      if (b.buffered.length && b.buffered.start(0) < old - KEEP_S) return b.remove(0, old);
      const next = this.pieces.shift();
      if (next) b.appendBuffer(next);
    } catch (e) {
      this.fail(element, e);
    }
  }

  private step() {
    const element = this.element;
    if (!element || !this.buffer) return;
    const t = element.currentTime;
    const now = performance.now() / 1000;
    if (t !== this.stoodAt) [this.stoodAt, this.stoodSince] = [t, now];
    while (this.stretches.length > 1 && this.stretches[0].to < t) this.stretches.shift();
    const { play, seek } = nextStep(t, !element.paused, this.stretches, now - this.stoodSince);
    if (seek !== undefined) element.currentTime = seek;
    if (play && element.paused) void element.play().then(() => (this.error = null), (e: unknown) => this.fail(element, e));
    else if (!play && !element.paused) element.pause();
  }

  private fail(element: HTMLAudioElement, e: unknown) {
    // a pause that comes before the element has begun to play is no failure
    if (this.element !== element || (e instanceof DOMException && e.name === "AbortError")) return;
    // the next frames open a new one
    this.close();
    this.error = e instanceof Error ? e.message : String(e || "xHE-AAC");
  }

  stop() {
    this.close();
    this.error = null;
  }

  private close() {
    const { element, context } = this;
    this.element = null;
    this.context = null;
    this.buffer = null;
    this.key = "";
    this.pieces = [];
    this.stretches = [];
    this.count = 0;
    this.at = 0;
    this.begun = false;
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    if (!element) return;
    element.pause();
    element.removeAttribute("src");
    element.load();
    URL.revokeObjectURL(this.url);
    void context?.close();
  }
}

/** The first bit of a frame of USAC says that it needs none before it. */
const standsAlone = (frame: Uint8Array) => frame[0] >= 0x80;
