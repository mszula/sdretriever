// The listening chain shared by the radio workers: IQ in, audio and the channel's level out. Wide FM goes
// through the broadcast demodulator (stereo pilot, de-emphasis, RDS in its own worker); everything else through
// the narrow receiver. A new frequency inside the tuned band, or new settings, only swap the demodulator.
import { FmListener, NarrowListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { RdsClient } from "./rds-client.ts";
import type { FromRadio, ListenSettings, RttyText, SameAlert, SstvPicture, WwvTime } from "./protocol.ts";

const CHUNK_S = 0.1;
const STATUS_MS = 250;
/** How often a picture that is coming in is drawn. */
const PICTURE_MS = 2000;
/** Where Morse code on the dial's frequency is heard (dsp/src/receiver.rs). */
const CW_TONE_HZ = 700;
/** How often a text that is coming in is passed on. */
const TEXT_MS = 1000;

/** When something of a decoder's began, by its id: the same each time it is told of. */
class Beginning {
  private id = 0;
  private at = 0;

  of(x: { id: number; age_s: number }): number {
    if (x.id !== this.id) {
      this.id = x.id;
      this.at = Math.round(Date.now() - x.age_s * 1000);
    }
    return this.at;
  }
}

export class ListenChain {
  private l: FmListener | NarrowListener;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private lastStatus = 0;
  private lastPicture = 0;
  private lastText = 0;
  private pictureBegan = new Beginning();
  private textBegan = new Beginning();
  private readonly fs: number;
  readonly centerHz: number;
  private readonly deemphasisUs: number;
  private readonly rds: () => RdsClient;
  private readonly post: (m: FromRadio, t?: Transferable[]) => void;
  freqHz: number;
  settings: ListenSettings;

  constructor(
    fs: number,
    centerHz: number,
    freqHz: number,
    settings: ListenSettings,
    deemphasisUs: number,
    rds: () => RdsClient,
    post: (m: FromRadio, t?: Transferable[]) => void,
  ) {
    this.fs = fs;
    this.centerHz = centerHz;
    this.deemphasisUs = deemphasisUs;
    this.rds = rds;
    this.post = post;
    this.freqHz = freqHz;
    this.settings = settings;
    this.l = this.make();
  }

  /** Whether `freqHz` with `bandwidthHz` fits the tuned band clear of the DC spike. */
  static fits(fs: number, centerHz: number, freqHz: number, bandwidthHz: number): boolean {
    const off = Math.abs(freqHz - centerHz);
    return off - bandwidthHz / 2 > 10e3 && off + bandwidthHz / 2 < 0.4 * fs;
  }

  private make(): FmListener | NarrowListener {
    const off = this.freqHz - this.centerHz;
    const s = this.settings;
    if (s.mode === "wfm") {
      const l = new FmListener(this.fs, off, this.deemphasisUs);
      this.rds().start(l.mpx_rate());
      return l;
    }
    return new NarrowListener(this.fs, off, s.mode, s.bandwidthHz, s.squelch, s.squelchDb);
  }

  /** Takes a new channel or settings without a new stream; false: it does not fit, the radio has to retune. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode === "dab" || settings.mode === "air") return false;
    const bw = settings.mode === "wfm" ? 200e3 : settings.bandwidthHz;
    if (!ListenChain.fits(this.fs, this.centerHz, freqHz, bw)) return false;
    const old = this.settings;
    const same = freqHz === this.freqHz && settings.mode === old.mode && settings.bandwidthHz === old.bandwidthHz;
    if (!same) {
      this.flush();
      this.free();
    }
    this.freqHz = freqHz;
    this.settings = settings;
    if (same) {
      if (this.l instanceof NarrowListener) this.l.set_squelch(settings.squelch, settings.squelchDb);
      return true;
    }
    this.l = this.make();
    this.pictureBegan = new Beginning();
    this.textBegan = new Beginning();
    return true;
  }

  push(cs8: Uint8Array) {
    const l = this.l;
    const a = l.push(cs8);
    if (l instanceof FmListener) this.rds().push(l.take_mpx());
    const alerts = l.take_alerts() as SameAlert[] | undefined;
    if (alerts) this.post({ type: "same", alerts });
    if (l instanceof NarrowListener) {
      this.pictures(l);
      this.texts(l);
      const ids = l.take_signed();
      if (ids.length) this.post({ type: "signed", ids });
      const time = l.take_time() as WwvTime | undefined;
      if (time) this.post({ type: "timeHeard", freqHz: this.freqHz, time });
    }
    this.pending.push(a);
    this.pendingLen += a.length;
    if (this.pendingLen >= l.audio_rate() * CHUNK_S) this.flush();
    const now = performance.now();
    if (now - this.lastStatus > STATUS_MS) {
      this.lastStatus = now;
      const fm = l instanceof FmListener;
      this.post({
        type: "listenRds",
        station: fm ? this.rds().station : null,
        powerDb: l.power_db(),
        open: fm || l.is_open(),
      });
    }
  }

  /** Passes on the pictures that have ended, and now and then the one that is coming in. */
  private pictures(l: NarrowListener) {
    const now = performance.now();
    const due = now - this.lastPicture > PICTURE_MS;
    if (due) this.lastPicture = now;
    for (;;) {
      const picture = l.take_picture(due) as SstvPicture | undefined;
      if (!picture) return;
      const rgba = new Uint8ClampedArray(l.picture());
      this.post({ type: "sstv", freqHz: this.freqHz, at: this.pictureBegan.of(picture), picture, rgba }, [rgba.buffer]);
      if (picture.open) return;
    }
  }

  /** The same of radioteletype. */
  private texts(l: NarrowListener) {
    const now = performance.now();
    const due = now - this.lastText > TEXT_MS;
    if (due) this.lastText = now;
    for (;;) {
      const text = l.take_text(due) as RttyText | undefined;
      if (!text) return;
      const { mode } = this.settings;
      const stationHz = this.freqHz + (mode === "lsb" ? -text.middle_hz : mode === "cw" ? text.middle_hz - CW_TONE_HZ : text.middle_hz);
      this.post({ type: "teletype", freqHz: this.freqHz, stationHz, at: this.textBegan.of(text), text });
      if (text.open) return;
    }
  }

  private flush() {
    if (!this.pendingLen) return;
    const out = new Float32Array(this.pendingLen);
    let o = 0;
    for (const p of this.pending) {
      out.set(p, o);
      o += p.length;
    }
    this.pending = [];
    this.pendingLen = 0;
    this.post({ type: "audio", samples: out, rate: this.l.audio_rate() }, [out.buffer]);
  }

  free() {
    if (this.l instanceof FmListener) this.rds().stop();
    else {
      this.l.end();
      this.pictures(this.l);
      this.texts(this.l);
    }
    this.l.free();
  }
}
