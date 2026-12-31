// DAB listening in a radio worker: the ensemble's samples to DabListener (Rust: sync, FIC, the station's
// sub-channel), its encoded audio to the browser's own decoder (WebCodecs: HE-AAC with 960-sample frames for
// DAB+, MPEG Layer II through the "mp3" decoder for DAB; coded-sound.ts).
import { DabListener } from "../dsp/pkg/sdretriever_dsp.js";
import { CodedSound } from "./coded-sound.ts";
import type { DabStatus, FromRadio, ListenSettings, SoundCodec } from "./protocol.ts";

const STATUS_MS = 500;

export class DabChain {
  private l: DabListener;
  private sound: CodedSound;
  private codec: SoundCodec | null = null;
  private lastStatus = 0;
  /** Pictures sent ahead of their time (`at`, ms since the epoch). */
  private ahead: { at: number; image: ArrayBuffer; mime: string }[] = [];
  readonly centerHz: number;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  freqHz: number;
  settings: ListenSettings;

  constructor(
    fs: number,
    centerHz: number,
    freqHz: number,
    settings: ListenSettings,
    post: (m: FromRadio, t?: Transferable[]) => void,
  ) {
    this.centerHz = centerHz;
    this.post = post;
    this.sound = new CodedSound(post);
    this.freqHz = freqHz;
    this.settings = settings;
    this.l = new DabListener(fs, freqHz - centerHz);
    this.l.select(settings.dabSid ?? null);
  }

  /** Another station of the same ensemble needs no new stream; anything else does. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode !== "dab" || freqHz !== this.freqHz) return false;
    if (settings.dabSid !== this.settings.dabSid) {
      this.l.select(settings.dabSid ?? null);
      this.sound.reset();
      this.codec = null;
      this.ahead = [];
    }
    this.settings = settings;
    return true;
  }

  push(cs8: Uint8Array) {
    this.l.push(cs8);
    const bytes = this.l.take_frames();
    const lens = this.l.frame_lengths();
    const now = performance.now();
    const due = now - this.lastStatus > STATUS_MS;
    // the codec comes with the status; asked for only when due or when the first frames need it
    if (due || (lens.length && !this.codec)) {
      const status = this.l.status() as DabStatus;
      this.codec = status.codec;
      if (due) {
        this.lastStatus = now;
        this.post({ type: "dabStatus", status, audioError: this.sound.error });
      }
    }
    if (lens.length && this.codec) this.sound.decode(bytes, lens, this.codec);
    this.pictures();
  }

  /** Sends on the station's pictures, each when the station wants it shown. */
  private pictures() {
    for (let s = this.l.take_slide(); s; s = this.l.take_slide()) {
      this.ahead.push({ at: s.at() * 1000, image: s.image().buffer as ArrayBuffer, mime: s.mime() });
      s.free();
    }
    const now = Date.now();
    const due = this.ahead.filter((p) => p.at <= now);
    if (!due.length) return;
    this.ahead = this.ahead.filter((p) => p.at > now);
    // of several at once the last counts
    const { image, mime } = due[due.length - 1];
    if (this.settings.dabSid) this.post({ type: "dabSlide", sid: this.settings.dabSid, image, mime }, [image]);
  }

  free() {
    this.sound.close();
    this.l.free();
  }
}
