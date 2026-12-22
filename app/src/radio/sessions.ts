// The decoders that follow a stream from a radio without a hardware sweep: aircraft, devices, APRS, digital voice,
// radiosondes, VDL2, ACARS, AIS. software-radio.ts runs one at a time, as on HackRF; a new one ends the one before.
import { AcarsListener, AdsbTracker, AisListener, AprsListener, DmrListener, SondeListener, Vdl2Listener, VoiceListener } from "../dsp/pkg/sdretriever_dsp.js";
import { IsmClient } from "./ism-client.ts";
import type {
  AcarsSummary,
  AisSummary,
  Aircraft,
  AprsHeard,
  AprsStation,
  DmrBurst,
  DmrSummary,
  FromRadio,
  Sonde,
  ToRadio,
  Vdl2Summary,
  VoiceReport,
} from "./protocol.ts";
import { DECODER_FS, type Band, type Rates } from "./tuner.ts";

/** The device monitor's rate: ±1.08 MHz usable around where the radio tunes (see senseCenter). */
const SENSE_FS = 2_400_000;
const SENSE_OFFSET_HZ = 300e3;

type Post = (m: FromRadio) => void;
/** The decoders of devices, in a worker that starts when it is first needed. */
export class Ism {
  private worker: IsmClient | null = null;
  private readonly post: Post;

  constructor(post: Post) {
    this.post = post;
  }

  client(): IsmClient {
    return (this.worker ??= new IsmClient((m) => this.post({ type: "ismEvents", events: m.events, seconds: m.seconds })));
  }

  stop() {
    this.worker?.stop();
  }
}

/** How fast to sample, and where to tune. */
type Place = { fs: number; centerHz: number };

export type Session = Place & {
  kind: "track" | "sense" | "aprs" | "dmr" | "sonde" | "vdl2" | "acars" | "ais";
  /** Sets the decoder up and tells the UI the session is on; `tunedHz`: where the radio really tuned. Only the first
   *  time: after a stall the radio is reopened and the same decoder carries on with what it heard. */
  begin(tunedHz: number): void;
  push(cs8: Uint8Array): void;
  /** Every second: what it heard so far. */
  report(): void;
  /** Frees the decoder; `announce`: tells the UI it is off (not when a session of the same kind replaced it, which
   *  the UI already shows). */
  end(announce: boolean): void;
};

/** Aircraft on 1090 MHz (ADS-B). */
function trackSession(freqHz: number, post: Post): Session {
  let t: AdsbTracker | null = null;
  return {
    kind: "track",
    centerHz: freqHz,
    fs: DECODER_FS,
    begin() {
      if (t) return;
      t = new AdsbTracker();
      post({ type: "tracking", freqHz });
    },
    push: (b) => t?.push(b),
    report() {
      if (t) post({ type: "aircraft", aircraft: t.aircraft(60) as Aircraft[], frames: t.frames(), seconds: t.seconds() });
    },
    end(announce) {
      t?.free();
      t = null;
      if (announce) post({ type: "tracking", freqHz: null });
    },
  };
}

/** Where the radio tunes to monitor `freqHz`: 300 kHz below it, off the DC spike. On Europe's 868 MHz band higher
 *  up instead, so the window (867.8–869.9 MHz) holds both LoRaWAN's 868.1–868.5 MHz and Meshtastic's 869.525 MHz,
 *  which HackRF's 4 MS/s around 868.0 MHz reaches too. */
const senseCenter = (freqHz: number) => (freqHz >= 863e6 && freqHz <= 870e6 ? 868.85e6 : freqHz - SENSE_OFFSET_HZ);

/** Sensors, remotes and LoRa nodes around `freqHz` (433/868 MHz…): rtl_433 and the LoRa decoder in their own
 *  worker, which reports as it decodes. */
function senseSession(freqHz: number, post: Post, ism: Ism): Session {
  let on = false;
  return {
    kind: "sense",
    centerHz: senseCenter(freqHz),
    fs: SENSE_FS,
    begin(tunedHz) {
      if (on) return;
      on = true;
      ism.client().start(SENSE_FS, freqHz - tunedHz, freqHz);
      post({ type: "sensing", freqHz });
    },
    push: (b) => ism.client().push(b),
    report() {},
    end(announce) {
      // another frequency starts the decoder over by itself
      if (!announce) return;
      ism.stop();
      post({ type: "sensing", freqHz: null });
    },
  };
}

/** APRS packets (144.800 MHz in Europe). */
function aprsSession(freqHz: number, { fs, centerHz }: Place, post: Post): Session {
  let a: AprsListener | null = null;
  return {
    kind: "aprs",
    centerHz,
    fs,
    begin(tunedHz) {
      if (a) return;
      a = new AprsListener(fs, freqHz - tunedHz);
      post({ type: "aprsListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "aprs", stations: a.stations(86_400) as AprsStation[], log: a.log() as AprsHeard[], packets: a.packets(), seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "aprsListening", freqHz: null });
    },
  };
}

/** DMR bursts on one channel. */
function dmrSession(freqHz: number, { fs, centerHz }: Place, post: Post): Session {
  let d: { bursts: DmrListener; voice: VoiceListener } | null = null;
  return {
    kind: "dmr",
    centerHz,
    fs,
    begin(tunedHz) {
      if (d) return;
      d = { bursts: new DmrListener(fs, freqHz - tunedHz), voice: new VoiceListener(fs, freqHz - tunedHz) };
      post({ type: "dmrListening", freqHz });
    },
    push(b) {
      d?.bursts.push(b);
      d?.voice.push(b);
    },
    report() {
      if (d) post({ type: "dmr", summary: d.bursts.summary() as DmrSummary, recent: d.bursts.recent() as DmrBurst[], voice: d.voice.summary() as VoiceReport, seconds: d.bursts.seconds() });
    },
    end(announce) {
      d?.bursts.free();
      d?.voice.free();
      d = null;
      if (announce) post({ type: "dmrListening", freqHz: null });
    },
  };
}

/** Radiosondes (400–406 MHz). */
function sondeSession(freqHz: number, { fs, centerHz }: Place, post: Post): Session {
  let so: SondeListener | null = null;
  return {
    kind: "sonde",
    centerHz,
    fs,
    begin(tunedHz) {
      if (so) return;
      so = new SondeListener(fs, freqHz - tunedHz);
      post({ type: "sondeListening", freqHz });
    },
    push: (b) => so?.push(b),
    report() {
      if (so) post({ type: "sondes", sondes: so.sondes() as Sonde[], unnamed: so.unnamed() ?? null, frames: so.frames(), seconds: so.seconds() });
    },
    end(announce) {
      so?.free();
      so = null;
      if (announce) post({ type: "sondeListening", freqHz: null });
    },
  };
}

/** VDL2 on the region's channels (136.65–136.975 MHz in Europe), all in one stream. */
function vdl2Session(channels: number[], { fs, centerHz }: Place, post: Post): Session {
  let v: Vdl2Listener | null = null;
  return {
    kind: "vdl2",
    centerHz,
    fs,
    begin(tunedHz) {
      if (v) return;
      v = new Vdl2Listener(fs, Float64Array.from(channels, (c) => c - tunedHz));
      post({ type: "vdl2Listening", on: true });
    },
    push: (b) => v?.push(b),
    report() {
      if (v) post({ type: "vdl2", summary: v.summary() as Vdl2Summary, seconds: v.seconds() });
    },
    end(announce) {
      v?.free();
      v = null;
      if (announce) post({ type: "vdl2Listening", on: false });
    },
  };
}

/** ACARS on every channel within 1 MHz of `freqHz`, which is on their 25 kHz raster, as on HackRF. */
function acarsSession(freqHz: number, post: Post): Session {
  let a: AcarsListener | null = null;
  return {
    kind: "acars",
    centerHz: freqHz,
    fs: DECODER_FS,
    begin(tunedHz) {
      if (a) return;
      a = new AcarsListener(DECODER_FS, tunedHz);
      post({ type: "acarsListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "acars", summary: a.summary() as AcarsSummary, seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "acarsListening", freqHz: null });
    },
  };
}

/** AIS on both channels, `freqHz` halfway between them. */
function aisSession(freqHz: number, { fs, centerHz }: Place, post: Post): Session {
  let a: AisListener | null = null;
  return {
    kind: "ais",
    centerHz,
    fs,
    begin(tunedHz) {
      if (a) return;
      a = new AisListener(fs, tunedHz);
      post({ type: "aisListening", freqHz });
    },
    push: (b) => a?.push(b),
    report() {
      if (a) post({ type: "ais", summary: a.summary() as AisSummary, seconds: a.seconds() });
    },
    end(announce) {
      a?.free();
      a = null;
      if (announce) post({ type: "aisListening", freqHz: null });
    },
  };
}

/** The session a message asks for, if it asks for one; `place`: the rate for a channel, and where to tune for it. */
export function sessionFor(m: ToRadio, rates: Rates, place: (hz: number, b: Band) => Place, post: Post, ism: Ism): Session | null {
  switch (m.type) {
    case "track":
      return trackSession(m.freqHz, post);
    case "sense":
      return senseSession(m.freqHz, post, ism);
    case "aprs":
      return aprsSession(m.freqHz, place(m.freqHz, rates.decoder), post);
    case "dmr":
      return dmrSession(m.freqHz, place(m.freqHz, rates.decoder), post);
    case "sonde":
      return sondeSession(m.freqHz, place(m.freqHz, rates.decoder), post);
    case "vdl2":
      return vdl2Session(m.channels, rates.vdl2(m.channels), post);
    case "acars":
      return acarsSession(m.freqHz, post);
    case "ais":
      return aisSession(m.freqHz, place(m.freqHz, rates.decoder), post);
    default:
      return null;
  }
}

/** The session kind a stop message ends. */
export const STOPS: Partial<Record<ToRadio["type"], Session["kind"]>> = {
  stopTrack: "track",
  stopSense: "sense",
  stopAprs: "aprs",
  stopDmr: "dmr",
  stopSonde: "sonde",
  stopVdl2: "vdl2",
  stopAcars: "acars",
  stopAis: "ais",
};
