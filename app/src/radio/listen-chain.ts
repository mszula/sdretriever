// The listening chain shared by the radio workers: IQ in, audio and the channel's level out. Wide FM goes
// through the broadcast demodulator (stereo pilot, de-emphasis, RDS and HD Radio in their own worker); everything else through
// the narrow receiver. A new frequency inside the tuned band, or new settings, only swap the demodulator.
import { FmListener, HdRadioListener, NarrowListener } from "../dsp/pkg/sdretriever_dsp.js";
import type { RdsClient } from "./rds-client.ts";
import type { FromRadio, ListenSettings, SameAlert, Selcall, WrittenPicture, Telegram, WrittenText, WwvTime } from "./protocol.ts";

const CHUNK_S = 0.1;
const STATUS_MS = 250;
/** Where Morse code on the dial's frequency is heard (dsp/src/receiver.rs). */
const CW_TONE_HZ = 700;
/** How often a text that is coming in is passed on. */
const TEXT_MS = 1000;
/** The same for a picture. */
const PICTURE_MS = 5000;

/** When the texts or pictures of a decoder began, by their ids: the same each time one is told of. */
class Beginnings {
  private readonly at = new Map<number, number>();

  of(x: { id: number; age_s: number; open: boolean }): number {
    const at = this.at.get(x.id) ?? Math.round(Date.now() - x.age_s * 1000);
    if (x.open) this.at.set(x.id, at);
    else this.at.delete(x.id);
    return at;
  }
}

export class ListenChain {
  private l: FmListener | NarrowListener;
  private pending: Float32Array[] = [];
  private pendingLen = 0;
  private lastStatus = 0;
  private lastText = 0;
  private textsBegan = new Beginnings();
  /** The pictures passed on: when each began, how many rows it had, whether it had ended, and when that was. */
  private drawn = new Map<number, { began: number; rows: number; open: boolean; at: number }>();
  /** The stream holds the station's HD Radio sidebands, if it has any. */
  private hd = false;
  /** The programme of HD Radio that was chosen plays now. */
  private hdPlays = false;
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
      this.hd = HdRadioListener.fits(this.fs, off);
      this.rds().start(l.mpx_rate(), this.hd ? { fs: this.fs, offsetHz: off } : null);
      this.playHd(l);
      return l;
    }
    this.hd = false;
    return new NarrowListener(this.fs, off, s.mode, s.bandwidthHz, s.squelch, s.squelchDb);
  }

  private playHd(l: FmListener) {
    this.hdPlays = false;
    this.rds().play(this.settings.hdProgram ?? null, l.audio_rate());
  }

  /** Takes a new channel or settings without a new stream; false: it does not fit, the radio has to retune. */
  retune(freqHz: number, settings: ListenSettings): boolean {
    if (settings.mode === "dab" || settings.mode === "drm" || settings.mode === "air") return false;
    // the sidebands of HD Radio lie on both sides of the FM signal
    const bw = settings.mode === "wfm" ? (settings.hdProgram === undefined ? 200e3 : 410e3) : settings.bandwidthHz;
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
      else if (settings.hdProgram !== old.hdProgram) this.playHd(this.l);
      return true;
    }
    this.l = this.make();
    this.textsBegan = new Beginnings();
    this.drawn.clear();
    return true;
  }

  push(cs8: Uint8Array) {
    const l = this.l;
    let a = l.push(cs8);
    if (l instanceof FmListener) this.rds().push(l.take_mpx());
    const alerts = l.take_alerts() as SameAlert[] | undefined;
    if (alerts) this.post({ type: "same", alerts });
    if (l instanceof NarrowListener) {
      this.texts(l);
      const ids = l.take_signed();
      if (ids.length) this.post({ type: "signed", ids });
      const call = l.take_called() as Selcall | undefined;
      if (call) this.post({ type: "called", freqHz: this.freqHz, call });
      const telegrams = l.take_telegrams() as Telegram[] | undefined;
      if (telegrams) this.post({ type: "telegrams", freqHz: this.freqHz, telegrams });
      const time = l.take_time() as WwvTime | undefined;
      if (time) this.post({ type: "timeHeard", freqHz: this.freqHz, time });
    }
    if (this.hd) this.rds().pushIq(cs8);
    const { hdProgram } = this.settings;
    if (l instanceof FmListener && hdProgram !== undefined) {
      const digital = this.rds().takeSound(a.length);
      this.hdPlays = digital !== null;
      // the first programme is the one on FM, which goes on where the digital sound is missing; no other has that
      a = digital ?? (hdProgram === 1 ? a : new Float32Array(a.length));
    }
    this.pending.push(a);
    this.pendingLen += a.length;
    if (this.pendingLen >= l.audio_rate() * this.channels * CHUNK_S) this.flush();
    const now = performance.now();
    if (now - this.lastStatus > STATUS_MS) {
      this.lastStatus = now;
      const fm = l instanceof FmListener;
      this.post({
        type: "listenRds",
        station: fm ? this.rds().station : null,
        ...(fm && this.rds().hd && { hd: this.rds().hd! }),
        powerDb: l.power_db(),
        open: fm || l.is_open(),
        ...(fm && (this.hdPlays ? this.rds().hdStereo : l.stereo()) && { stereo: true }),
        ...(fm && hdProgram !== undefined && { hdSound: { program: hdProgram, plays: this.hdPlays, error: this.rds().hdError } }),
      });
    }
  }

  /** Passes on the texts that have ended, and now and then those that are coming in. */
  private texts(l: NarrowListener) {
    const now = performance.now();
    const due = now - this.lastText > TEXT_MS;
    if (due) this.lastText = now;
    const texts = l.take_texts(due) as WrittenText[] | undefined;
    if (texts) this.post({ type: "written", freqHz: this.freqHz, texts: texts.map((text) => ({ stationHz: this.stationHz(text.middle_hz), at: this.textsBegan.of(text), text })) });
    if (due) this.pictures(l);
  }

  /** Passes on the pictures that have grown and a while has passed, or that have ended. */
  private pictures(l: NarrowListener) {
    const now = performance.now();
    const pictures = ((l.pictures() ?? []) as WrittenPicture[]).flatMap((about) => {
      const had = this.drawn.get(about.id);
      if (had && (!had.open || (about.open && (about.rows === had.rows || now - had.at < PICTURE_MS)))) return [];
      const began = had?.began ?? Math.round(Date.now() - about.age_s * 1000);
      this.drawn.set(about.id, { began, rows: about.rows, open: about.open, at: now });
      const rgba = l.picture(about.id);
      return [{ stationHz: this.stationHz(about.middle_hz), at: began, about, picture: { width: about.width, height: about.rows, rgba: new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length) } }];
    });
    if (pictures.length) this.post({ type: "drawn", pictures });
  }

  /** Where a station is that is heard as `tone`; in AM that is the sound of the station listened to. */
  private stationHz(tone: number): number {
    const { mode } = this.settings;
    if (mode === "am") return this.freqHz;
    return this.freqHz + (mode === "lsb" ? -tone : mode === "cw" ? tone - CW_TONE_HZ : tone);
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
    this.post({ type: "audio", samples: out, rate: this.l.audio_rate(), channels: this.channels }, [out.buffer]);
  }

  /** Wide FM always comes in stereo, also from a mono station, so that a recording stays one file when its pilot fades. */
  private get channels(): number {
    return this.l instanceof FmListener ? 2 : 1;
  }

  free() {
    if (this.l instanceof FmListener) this.rds().stop();
    else {
      this.l.end();
      this.texts(this.l);
      this.pictures(this.l);
    }
    this.l.free();
  }
}
