// DRM listening in a radio worker: the station's samples to DrmListener (Rust: the signal followed symbol by symbol, the
// service's frames out of the multiplex). AAC goes to the browser's decoder here, as DAB+ does (coded-sound.ts); xHE-AAC
// goes to the page, whose media element decodes it (element-sound.ts).
import { DrmListener } from "../dsp/pkg/sdretriever_dsp.js";
import { CodedSound } from "./coded-sound.ts";
import type { DrmStatus, FromRadio, ListenSettings, SoundCodec } from "./protocol.ts";

const STATUS_MS = 500;

export class DrmChain {
  private l: DrmListener;
  private sound: CodedSound;
  private codec: SoundCodec | null = null;
  private lastStatus = 0;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  freqHz: number;
  settings: ListenSettings;

  constructor(fs: number, centerHz: number, freqHz: number, settings: ListenSettings, post: (m: FromRadio, t?: Transferable[]) => void) {
    this.post = post;
    this.sound = new CodedSound(post);
    this.freqHz = freqHz;
    this.settings = settings;
    this.l = new DrmListener(fs, freqHz - centerHz);
    this.l.select(settings.drmId);
  }

  /** Another service of the same station needs no new stream; anything else does. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode !== "drm" || freqHz !== this.freqHz) return false;
    if (settings.drmId !== this.settings.drmId) {
      this.l.select(settings.drmId);
      this.sound.reset();
      this.codec = null;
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
    if (due || lens.length) {
      const status = this.l.status() as DrmStatus;
      this.codec = status.codec;
      if (due) {
        this.lastStatus = now;
        this.post({ type: "drmStatus", status, audioError: this.sound.error });
      }
    }
    if (!lens.length || !this.codec) return;
    if (this.codec.kind === "usac") this.post({ type: "codedSound", id: this.settings.drmId, bytes, lens, codec: this.codec }, [bytes.buffer, lens.buffer]);
    else this.sound.decode(bytes, lens, this.codec);
  }

  free() {
    this.sound.close();
    this.l.free();
  }
}
