// The sessions that hold a radio until they are stopped: listening, watching television, and the decoders of aircraft,
// devices, APRS, digital voice, radiosondes, VDL2, ACARS, HFDL, Aero, AIS, weather satellites' pictures, analogue video, time
// signals, NAVTEX, SafetyNET, the calls of ships, weather charts, distress beacons, meteors, radio amateurs and their
// pictures. A radio runs one at a time (radio-worker.ts), and a new one ends the one before. A new decoder is added here,
// for all radios.
import { AcarsListener, AdsbTracker, AeroListener, AisListener, AprsListener, DmrListener, DscListener, FaxListener, GalileoListener, GeosatListener, HamsListener, HfdlListener, HydrogenListener, MeteorListener, NavtexListener, SafetynetListener, SarsatListener, SondeListener, SstvListener, TimecodeListener, TrailsListener, Vdl2Listener, VoiceListener } from "../dsp/pkg/sdretriever_dsp.js";
import { AIRBAND_STREAM } from "../airband.ts";
import { dvbsRate, isDvbs } from "../dvbs.ts";
import { FAX_HZ } from "../fax.ts";
import { evenMinuteIn } from "../hams.ts";
import { WPAN_STRETCH_S, wpanRange, wpanStretches } from "../zigbee.ts";
import { AirChain } from "./air-chain.ts";
import { DabChain } from "./dab-chain.ts";
import { DrmChain } from "./drm-chain.ts";
import { IsmClient } from "./ism-client.ts";
import { ListenChain } from "./listen-chain.ts";
import { PictureChain, picturePlace } from "./picture-chain.ts";
import { TvChain, TvPackets } from "./tv-chain.ts";
import type {
  AcarsSummary,
  AeroSummary,
  AisSummary,
  Aircraft,
  AprsHeard,
  AprsStation,
  BalloonPicture,
  DmrBurst,
  DmrSummary,
  FaxImage,
  FaxSummary,
  FromRadio,
  GeosatSummary,
  HamsSummary,
  SstvSummary,
  HfdlSummary,
  ListenSettings,
  Drawn,
  MeteorSummary,
  NavtexSummary,
  DscSummary,
  SafetynetSummary,
  SarsatSummary,
  Sonde,
  TimecodeSummary,
  GalileoReport,
  HydrogenProfile,
  TrailsNews,
  ToRadio,
  TvSystem,
  Vdl2Summary,
  VoiceReport,
} from "./protocol.ts";
import type { RdsClient } from "./rds-client.ts";
import { DECODER_FS, PULSE_RMS, TARGET_RMS, type Band, type Place, type Rates, type Tuning } from "./reception.ts";
import { HYDROGEN_HZ } from "../hydrogen.ts";
import { GALILEO_HZ } from "../galileo.ts";

/** What tells the app that a session of each kind is on, and where, or that it ended (null). */
export const STATE = {
  listen: (freqHz: number | null): FromRadio => ({ type: "listening", freqHz }),
  watch: (freqHz: number | null): FromRadio => ({ type: "watching", freqHz }),
  track: (freqHz: number | null): FromRadio => ({ type: "tracking", freqHz }),
  sense: (freqHz: number | null): FromRadio => ({ type: "sensing", freqHz }),
  aprs: (freqHz: number | null): FromRadio => ({ type: "aprsListening", freqHz }),
  dmr: (freqHz: number | null): FromRadio => ({ type: "dmrListening", freqHz }),
  sonde: (freqHz: number | null): FromRadio => ({ type: "sondeListening", freqHz }),
  vdl2: (freqHz: number | null): FromRadio => ({ type: "vdl2Listening", on: freqHz !== null }),
  acars: (freqHz: number | null): FromRadio => ({ type: "acarsListening", freqHz }),
  hfdl: (freqHz: number | null): FromRadio => ({ type: "hfdlListening", freqHz }),
  aero: (freqHz: number | null): FromRadio => ({ type: "aeroListening", freqHz }),
  timecode: (freqHz: number | null): FromRadio => ({ type: "timecodeListening", freqHz }),
  navtex: (freqHz: number | null): FromRadio => ({ type: "navtexListening", freqHz }),
  safetynet: (freqHz: number | null): FromRadio => ({ type: "safetynetListening", freqHz }),
  fax: (freqHz: number | null): FromRadio => ({ type: "faxListening", freqHz }),
  hams: (freqHz: number | null): FromRadio => ({ type: "hamsListening", freqHz }),
  sstv: (freqHz: number | null): FromRadio => ({ type: "sstvListening", freqHz }),
  dsc: (freqHz: number | null): FromRadio => ({ type: "dscListening", freqHz }),
  sarsat: (freqHz: number | null): FromRadio => ({ type: "sarsatListening", freqHz }),
  trails: (freqHz: number | null): FromRadio => ({ type: "trailsListening", freqHz }),
  hydrogen: (freqHz: number | null): FromRadio => ({ type: "hydrogenListening", freqHz }),
  galileo: (freqHz: number | null): FromRadio => ({ type: "galileoListening", freqHz }),
  ais: (freqHz: number | null): FromRadio => ({ type: "aisListening", freqHz }),
  meteor: (freqHz: number | null): FromRadio => ({ type: "meteorListening", freqHz }),
  geosat: (freqHz: number | null): FromRadio => ({ type: "geosatListening", freqHz }),
  picture: (freqHz: number | null): FromRadio => ({ type: "picturing", freqHz }),
};

/** A kind of session: the type of the message that asks for it. */
export type Kind = keyof typeof STATE;

/** The kind a stop message ends. */
export const STOPS = {
  stopListen: "listen",
  stopWatch: "watch",
  stopTrack: "track",
  stopSense: "sense",
  stopAprs: "aprs",
  stopDmr: "dmr",
  stopSonde: "sonde",
  stopVdl2: "vdl2",
  stopAcars: "acars",
  stopHfdl: "hfdl",
  stopAero: "aero",
  stopTimecode: "timecode",
  stopNavtex: "navtex",
  stopSafetynet: "safetynet",
  stopFax: "fax",
  stopHams: "hams",
  stopSstv: "sstv",
  stopDsc: "dsc",
  stopSarsat: "sarsat",
  stopTrails: "trails",
  stopHydrogen: "hydrogen",
  stopGalileo: "galileo",
  stopAis: "ais",
  stopMeteor: "meteor",
  stopGeosat: "geosat",
  stopPicture: "picture",
} satisfies Partial<Record<ToRadio["type"], Kind>>;

type Asked = Extract<ToRadio, { type: Kind }>;
/** Whether a message asks for a session. */
export const asksSession = (m: ToRadio): m is Asked => m.type in STATE;

type Channel = { freqHz: number; settings: ListenSettings };

export type Session = {
  kind: Kind;
  /** Where to receive it and how loud: asked for each time a stream is to start. */
  tuning(): Tuning;
  /** Sets the decoder up and tells the app the session is on; `at`: where the radio really tuned. Called again when the
   *  stream had to start over: the same decoder carries on then, with what it heard. */
  begin(at: Place): void;
  push(cs8: Uint8Array): void;
  /** Every second: what it heard so far, unless it says so as it goes. */
  report?(): void;
  /** Frees the decoder. `replaced`: another session of the kind follows at once. */
  free(replaced?: boolean): void;
  /** The app ended it, and knows: a late "ended" would end the next one of the kind it may have started meanwhile. */
  stopped?: boolean;

  /** Listening: what plays, and whether it can go over to what `s` plays without a new stream (it has, if so). */
  channel?: Channel;
  retune?(s: Session): boolean;
  /** Watching television: the channel and the programme. */
  tv?: { system: TvSystem; freqHz: number; service: number | null };
  /** Watching DVB-T: what a radio with a demodulator of its own for it gives instead of samples, the transport stream of the
   *  channel `widthHz` wide. `begin` and `push` as above; `merDb`: how well it is received, where the radio says. */
  packets?: { widthHz: number; begin(): void; push(stream: Uint8Array, merDb: number | null): void };
  /** Listening: the stream broke off and the radio is opened again. It begins afresh then. */
  brokeOff?(): void;

  /** For what no computer keeps up with, or what compares two places: instead of a stream, `seconds` at a time are received
   *  whole, each at the next `tuning`, and searched before the next. */
  stretch?: { seconds: number; search(cs8: Uint8Array, at: Place): Promise<FromRadio> };
};

type Post = (m: FromRadio, transfer?: Transferable[]) => void;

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

/** What the sessions need of the worker they run in. */
export type Kit = {
  rates: Rates;
  /** The rate of `b`, tuned to one side of `hz`. */
  place(hz: number, b: Band): Place;
  post: Post;
  ism: Ism;
  rds(): RdsClient;
};

/** Pulses with quiet between them. */
const pulses = (p: Place): Tuning => ({ ...p, rms: PULSE_RMS, bursts: true });
/** Aircraft and ships beyond the horizon arrive a little over the noise and need the full level. */
const faint = (p: Place): Tuning => ({ ...p, rms: TARGET_RMS, bursts: true });

/** What a decoder of a stream comes down to. */
type Decoding<D> = {
  tuning(): Tuning;
  make(at: Place): D;
  /** What it has to say every second. */
  heard(d: D): FromRadio;
};

/** A session of one decoder. */
function decoding<D extends { push(cs8: Uint8Array): void; free(): void }>({ post }: Kit, kind: Kind, freqHz: number, { tuning, make, heard }: Decoding<D>): Session {
  let d: D | null = null;
  return {
    kind,
    tuning,
    begin(at) {
      if (d) return;
      d = make(at);
      post(STATE[kind](freqHz));
    },
    push: (b) => d?.push(b),
    report() {
      if (d) post(heard(d));
    },
    free() {
      d?.free();
      d = null;
    },
  };
}

const DAB_FS = 2_048_000; // DAB's own rate: 2048 samples a symbol

function listening(m: Extract<ToRadio, { type: "listen" }>, { rates, place, post, rds }: Kit): Session {
  const on: Channel = { freqHz: m.freqHz, settings: m.settings };
  let chain: ListenChain | DabChain | DrmChain | AirChain | null = null;
  const stop = () => {
    chain?.free();
    chain = null;
  };
  return {
    kind: "listen",
    channel: on,
    tuning() {
      const { mode } = on.settings;
      // tuned to the block centre: its middle carrier is empty, so the DC spike costs nothing
      if (mode === "dab") return { fs: DAB_FS, centerHz: on.freqHz, rms: TARGET_RMS, bursts: false };
      if (mode === "air") return { ...AIRBAND_STREAM, rms: TARGET_RMS, bursts: true };
      // a broadcast is always there, a voice comes and goes
      return { ...place(on.freqHz, mode === "wfm" ? rates.fm : rates.voice), rms: TARGET_RMS, bursts: mode !== "wfm" && mode !== "drm" };
    },
    begin({ fs, centerHz }) {
      const { freqHz, settings } = on;
      if (settings.mode === "dab") chain = new DabChain(fs, centerHz, freqHz, settings, post);
      else if (settings.mode === "drm") chain = new DrmChain(fs, centerHz, freqHz, settings, post);
      else if (settings.mode === "air") chain = new AirChain(fs, centerHz, settings, post);
      else chain = new ListenChain(fs, centerHz, freqHz, settings, m.deemphasisUs, rds, post);
      post(STATE.listen(freqHz));
    },
    push: (b) => chain?.push(b),
    retune({ channel: to }) {
      if (!to || !chain?.retune(to.freqHz, to.settings)) return false;
      Object.assign(on, to);
      post(STATE.listen(on.freqHz));
      return true;
    },
    brokeOff: stop,
    free: stop,
  };
}

/** A TV channel's elementary rate: 64/7 MS/s for 8 MHz. */
const TV_RATE_PER_HZ = 8 / 7;

/** A TV multiplex, tuned to its centre at its elementary rate (DVB-S, which has none, at one that holds it); another programme of it needs no new stream. */
function watching(m: Extract<ToRadio, { type: "watch" }>, { post }: Kit): Session {
  const tv = { system: m.system, freqHz: m.freqHz, service: m.service };
  let chain: TvChain | TvPackets | null = null;
  const stop = () => {
    chain?.free();
    chain = null;
  };
  const packets = {
    widthHz: m.widthHz,
    begin() {
      chain ??= new TvPackets(tv.service, post);
      post(STATE.watch(tv.freqHz));
    },
    push(stream: Uint8Array, merDb: number | null) {
      if (chain instanceof TvPackets) chain.push(stream, merDb);
    },
  };
  return {
    kind: "watch",
    tv,
    packets: m.system === "dvbt" ? packets : undefined,
    tuning: () => ({ fs: isDvbs(m.system) ? dvbsRate(m.widthHz) : m.widthHz * TV_RATE_PER_HZ, centerHz: m.freqHz, rms: TARGET_RMS, bursts: false }),
    begin({ fs }) {
      // a stream that started over goes on into the same chain: it finds its way again
      chain ??= new TvChain(tv.system, fs, tv.freqHz, tv.service, post);
      post(STATE.watch(tv.freqHz));
    },
    push(b) {
      if (chain instanceof TvChain) chain.push(b);
    },
    retune({ tv: to }) {
      if (!to || to.freqHz !== tv.freqHz || to.system !== tv.system || !chain) return false;
      tv.service = to.service;
      chain.select(to.service);
      return true;
    },
    free: stop,
  };
}

/** Analogue video: broadcast TV by its vision carrier, or a camera's FM by its middle. */
function picturing({ freqHz, fm }: Extract<ToRadio, { type: "picture" }>, { rates, post }: Kit): Session {
  let chain: PictureChain | null = null;
  return {
    kind: "picture",
    tuning() {
      const p = picturePlace(freqHz, fm, rates.max);
      return { ...(rates.picture?.(p) ?? p), rms: TARGET_RMS, bursts: false };
    },
    begin(at) {
      // a stream that started over goes on into the same decoder, which finds the lines again
      chain ??= new PictureChain(freqHz, fm, at, post);
      post(STATE.picture(freqHz));
    },
    push: (b) => chain?.push(b),
    free() {
      chain?.free();
      chain = null;
    },
  };
}

const SENSE_FS = 2_400_000; // ±1.08 MHz usable
const SENSE_OFFSET_HZ = 300e3;
/** Where to tune to monitor `freqHz` at that rate: 300 kHz below it, off the DC spike. On Europe's 868 MHz band higher
 *  up instead, so the window (867.8–869.9 MHz) holds both LoRaWAN's 868.1–868.5 MHz and Meshtastic's 869.525 MHz. */
const senseCenter = (freqHz: number) => (freqHz >= 863e6 && freqHz <= 870e6 ? 868.85e6 : freqHz - SENSE_OFFSET_HZ);

/** Sensors, remotes and LoRa nodes around `freqHz` (433/868 MHz…): rtl_433 and the LoRa decoder in their own
 *  worker, which reports as it decodes. */
function sensing(freqHz: number, { rates, post, ism }: Kit): Session {
  let on = false;
  return {
    kind: "sense",
    tuning: () => pulses(rates.sense?.(freqHz) ?? { fs: SENSE_FS, centerHz: senseCenter(freqHz) }),
    begin({ fs, centerHz }) {
      if (on) return;
      on = true;
      ism.client().start(fs, freqHz - centerHz, freqHz);
      post(STATE.sense(freqHz));
    },
    push: (b) => ism.client().push(b),
    free(replaced) {
      // another frequency starts the decoder over by itself
      if (!replaced) ism.stop();
    },
  };
}

/** Zigbee and Thread: a stretch of 20 MHz at a time (four channels), because no computer keeps up with 20 MS/s of it.
 *  Their networks say something every few seconds. */
function sensingWpan(freqHz: number, fs: number, { post, ism }: Kit): Session {
  const centers = wpanStretches(freqHz);
  let next = 0;
  let began = 0;
  return {
    kind: "sense",
    tuning: () => pulses({ fs, centerHz: centers[next++ % centers.length] }),
    begin() {
      ism.client();
      began = performance.now();
      post(STATE.sense(freqHz));
    },
    push() {},
    stretch: {
      seconds: WPAN_STRETCH_S,
      async search(cs8, at) {
        const seconds = (performance.now() - began) / 1000;
        return { type: "ismEvents", events: await ism.client().wpan(cs8, fs, at.centerHz, seconds), seconds };
      },
    },
    free: () => ism.stop(),
  };
}

/** Galileo's satellites, followed without a break. L1 in the middle: their signal has nothing there, where the radio has its
 *  own spike. */
function galileo({ clock }: Extract<ToRadio, { type: "galileo" }>, { post }: Kit): Session {
  let g: GalileoListener | null = null;
  return {
    kind: "galileo",
    tuning: () => ({ fs: DAB_FS, centerHz: GALILEO_HZ, rms: TARGET_RMS, bursts: false }),
    begin({ fs }) {
      // the stream had to start over: the satellites are somewhere else in it
      if (g) return g.interrupted();
      g = new GalileoListener(fs);
      post(STATE.galileo(GALILEO_HZ));
    },
    push: (b) => g?.push(b, clock ? Date.now() / 1000 : undefined),
    report() {
      if (g) post({ type: "galileo", report: g.report() as GalileoReport });
    },
    free() {
      g?.free();
      g = null;
    },
  };
}

/** The hydrogen line: 2 s with it above the middle of the band, then 2 s with it as far below, and again. At 2.4 MS/s both
 *  places hold every speed that the profile shows (hydrogen.rs). */
const HYDROGEN = { fs: 2_400_000, asideHz: 600e3, seconds: 2, filterHz: 2.5e6 };

function hydrogen({ post }: Kit): Session {
  let h: HydrogenListener | null = null;
  let turn = 0;
  return {
    kind: "hydrogen",
    tuning: () => ({ fs: HYDROGEN.fs, centerHz: HYDROGEN_HZ + (turn++ % 2 ? 1 : -1) * HYDROGEN.asideHz, rms: TARGET_RMS, bursts: false, filterHz: HYDROGEN.filterHz }),
    begin() {
      if (h) return;
      h = new HydrogenListener();
      post(STATE.hydrogen(HYDROGEN_HZ));
    },
    push() {},
    stretch: {
      seconds: HYDROGEN.seconds,
      async search(cs8, at) {
        h?.push(cs8, at.fs, at.centerHz);
        return { type: "hydrogen", profile: (h?.profile() as HydrogenProfile | undefined) ?? null };
      },
    },
    free() {
      h?.free();
      h = null;
    },
  };
}

/** The session a message asks for. */
export function sessionFor(m: Asked, kit: Kit): Session {
  const { rates, place } = kit;
  switch (m.type) {
    case "listen":
      return listening(m, kit);
    case "watch":
      return watching(m, kit);
    case "picture":
      return picturing(m, kit);
    case "sense":
      return rates.stretch && wpanRange(m.freqHz) ? sensingWpan(m.freqHz, rates.stretch, kit) : sensing(m.freqHz, kit);
    // Mode S
    case "track":
      return decoding(kit, "track", m.freqHz, {
        tuning: () => pulses({ fs: DECODER_FS, centerHz: m.freqHz }),
        make: () => new AdsbTracker(),
        heard: (t) => ({ type: "aircraft", aircraft: t.aircraft(60) as Aircraft[], frames: t.frames(), seconds: t.seconds() }),
      });
    case "aprs":
      return decoding(kit, "aprs", m.freqHz, {
        tuning: () => pulses(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new AprsListener(fs, m.freqHz - centerHz),
        heard: (a) => ({ type: "aprs", stations: a.stations(86_400) as AprsStation[], log: a.log() as AprsHeard[], packets: a.packets(), seconds: a.seconds() }),
      });
    case "dmr":
      return decoding(kit, "dmr", m.freqHz, {
        tuning: () => pulses(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new DigitalVoice(fs, m.freqHz - centerHz),
        heard: ({ bursts: b, voice }) => ({
          type: "dmr", summary: b.summary() as DmrSummary, recent: b.recent() as DmrBurst[], voice: voice.summary() as VoiceReport, seconds: b.seconds(),
        }),
      });
    case "sonde": {
      const heard = sondesHeard(m.freqHz);
      return decoding(kit, "sonde", m.freqHz, {
        tuning: () => pulses(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new SondeListener(fs, m.freqHz - centerHz),
        heard: (s) => heard(s),
      });
    }
    // all of the region's channels in one stream
    case "vdl2":
      return decoding(kit, "vdl2", m.channels[0], {
        tuning: () => faint(rates.vdl2(m.channels)),
        make: ({ fs, centerHz }) => new Vdl2Listener(fs, Float64Array.from(m.channels, (c) => c - centerHz)),
        heard: (v) => ({ type: "vdl2", summary: v.summary() as Vdl2Summary, seconds: v.seconds() }),
      });
    // every channel within 1 MHz of the frequency, which has to be on their 25 kHz raster
    case "acars":
      return decoding(kit, "acars", m.freqHz, {
        tuning: () => faint({ fs: DECODER_FS, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new AcarsListener(fs, centerHz),
        heard: (a) => ({ type: "acars", summary: a.summary() as AcarsSummary, seconds: a.seconds() }),
      });
    // whatever part of the aircraft's short waves is in the stream
    case "hfdl":
      return decoding(kit, "hfdl", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new HfdlListener(fs, centerHz),
        heard: (h) => ({ type: "hfdl", freqHz: m.freqHz, summary: h.summary() as HfdlSummary, seconds: h.seconds() }),
      });
    // every channel in the stream
    case "aero":
      return decoding(kit, "aero", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new AeroListener(fs, centerHz),
        heard: (a) => ({ type: "aero", freqHz: m.freqHz, summary: a.summary() as AeroSummary, seconds: a.seconds() }),
      });
    // every station in the stream
    case "timecode":
      return decoding(kit, "timecode", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new TimecodeListener(fs, centerHz),
        heard: (t) => ({ type: "timecode", summary: t.summary() as TimecodeSummary, seconds: t.seconds() }),
      });
    // every channel in the stream
    case "navtex":
      return decoding(kit, "navtex", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new NavtexListener(fs, centerHz),
        heard: (n) => ({ type: "navtex", freqHz: m.freqHz, summary: n.summary() as NavtexSummary, seconds: n.seconds() }),
      });
    // every channel in the stream
    case "safetynet":
      return decoding(kit, "safetynet", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new SafetynetListener(fs, centerHz),
        heard: (s) => ({ type: "safetynet", freqHz: m.freqHz, summary: s.summary() as SafetynetSummary, seconds: s.seconds() }),
      });
    // every channel in the stream
    case "fax": {
      const charts = faxCharts(m.freqHz);
      return decoding(kit, "fax", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new FaxListener(fs, centerHz, Float64Array.from(FAX_HZ)),
        heard: (f) => charts(f),
      });
    }
    // every channel in the stream
    case "hams":
      return decoding(kit, "hams", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new HamsListener(fs, centerHz, evenMinuteIn(Date.now())),
        heard: (h) => ({ type: "hams", freqHz: m.freqHz, summary: h.summary() as HamsSummary, seconds: h.seconds() }),
      });
    case "sstv": {
      const heard = sstvPictures(m.freqHz);
      return decoding(kit, "sstv", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new SstvListener(fs, centerHz, m.moreHz),
        heard: (l) => heard(l),
      });
    }
    // below 30 MHz the middle of a band has no channel, and nothing but the radio's own spike
    case "dsc":
      return decoding(kit, "dsc", m.freqHz, {
        tuning: () => faint(m.freqHz < 30e6 ? { fs: rates.decoder.fs, centerHz: m.freqHz } : place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new DscListener(fs, centerHz),
        heard: (d) => ({ type: "dsc", freqHz: m.freqHz, summary: d.summary() as DscSummary, seconds: d.seconds() }),
      });
    // the whole of their band
    case "sarsat":
      return decoding(kit, "sarsat", m.freqHz, {
        tuning: () => faint(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new SarsatListener(fs, centerHz),
        heard: (b) => ({ type: "sarsat", summary: b.summary() as SarsatSummary, seconds: b.seconds() }),
      });
    case "trails":
      return decoding(kit, "trails", m.freqHz, {
        tuning: () => faint(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new TrailsListener(fs, centerHz, m.freqHz),
        heard: (t) => ({ type: "trails", news: t.news() as TrailsNews, strip: t.strip(), hearing: t.hearing(), seconds: t.seconds() }),
      });
    case "hydrogen":
      return hydrogen(kit);
    case "galileo":
      return galileo(m, kit);
    // both channels, the frequency halfway between them
    case "ais":
      return decoding(kit, "ais", m.freqHz, {
        tuning: () => faint(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new AisListener(fs, centerHz),
        heard: (a) => ({ type: "ais", summary: a.summary() as AisSummary, seconds: a.seconds() }),
      });
    case "meteor": {
      const pass = meteorPass();
      return decoding(kit, "meteor", m.freqHz, {
        tuning: () => faint(place(m.freqHz, rates.decoder)),
        make: ({ fs, centerHz }) => new MeteorListener(fs, m.freqHz - centerHz),
        heard: (l) => pass(l),
      });
    }
    // up to 1.7 MHz wide, so in the middle of the stream: the radio's own spike there does it no harm
    case "geosat": {
      const pictures = geosatPictures();
      return decoding(kit, "geosat", m.freqHz, {
        tuning: () => faint({ fs: rates.decoder.fs, centerHz: m.freqHz }),
        make: ({ fs, centerHz }) => new GeosatListener(fs, m.freqHz - centerHz),
        heard: (l) => pictures(l),
      });
    }
  }
}

/** Seconds between pictures sent: a pass's grows by a strip about every second, and is sent whole. */
const PICTURE_EVERY_S = 3;

/** What a Meteor session says each second: the counts, and the picture when it has grown and a few seconds have passed
 *  since the one before. */
export function meteorPass(): (l: Pick<MeteorListener, "summary" | "picture">) => FromRadio {
  let lines = 0;
  let sentAt = -Infinity;
  return (l) => {
    const summary = l.summary() as MeteorSummary;
    let picture: Drawn | null = null;
    if (summary.lines > lines && performance.now() - sentAt >= PICTURE_EVERY_S * 1000) {
      const rgba = l.picture(4);
      const width = 1568 / 4;
      picture = { width, height: rgba.length / 4 / width, rgba: new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length) };
      lines = summary.lines;
      sentAt = performance.now();
    }
    return { type: "meteorPass", summary, picture };
  };
}

/** Picks the pictures that have grown since they were sent and a few seconds have passed, and each once more when it is
 *  over. `read` gives one's shades of grey. */
function grown(): (pictures: { id: number; lines: number; open: boolean; width: number }[], read: (id: number) => Uint8Array) => FaxImage[] {
  const sent = new Map<number, { lines: number; open: boolean; at: number }>();
  return (pictures, read) => {
    const images: FaxImage[] = [];
    for (const { id, lines, open, width } of pictures) {
      const old = sent.get(id);
      if (old && (open ? lines === old.lines || performance.now() - old.at < PICTURE_EVERY_S * 1000 : !old.open)) continue;
      const grey = read(id) as Uint8Array<ArrayBuffer>;
      images.push({ id, width, height: grey.length / width, grey });
      sent.set(id, { lines, open, at: performance.now() });
    }
    return images;
  };
}

/** What a session of weather charts says each second: the summary, and the charts that have grown since they were sent. */
export function faxCharts(freqHz: number): (f: Pick<FaxListener, "summary" | "picture" | "seconds">) => FromRadio {
  const news = grown();
  return (f) => {
    const summary = f.summary() as FaxSummary;
    return { type: "fax", freqHz, summary, images: news(summary.pictures, (id) => f.picture(id)), seconds: f.seconds() };
  };
}

/** The same of a geostationary satellite. */
export function geosatPictures(): (l: Pick<GeosatListener, "summary" | "picture">) => FromRadio {
  const news = grown();
  return (l) => {
    const summary = l.summary() as GeosatSummary;
    return { type: "geosat", summary, images: news(summary.pictures, (id) => l.picture(id)) };
  };
}

/** What a session of sondes says each second: who is there, and what a balloon's pictures look like when they have grown and
 *  a while has passed, or have ended. */
export function sondesHeard(freqHz: number): (l: Pick<SondeListener, "sondes" | "unnamed" | "frames" | "seconds" | "pictures" | "picture">) => FromRadio {
  const sent = new Map<number, { packets: number; open: boolean; at: number }>();
  return (l) => {
    const seconds = l.seconds();
    const pictures = l.pictures() as BalloonPicture[];
    const drawn = pictures
      .filter((p) => {
        const s = sent.get(p.id);
        return p.open ? p.packets > (s?.packets ?? 0) && seconds - (s?.at ?? -Infinity) >= PICTURE_EVERY_S : !s || s.open;
      })
      .map((p) => {
        sent.set(p.id, { packets: p.packets, open: p.open, at: seconds });
        const rgba = l.picture(p.id);
        return { id: p.id, picture: { width: p.width, height: p.height, rgba: new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length) } };
      });
    return { type: "sondes", freqHz, sondes: l.sondes() as Sonde[], unnamed: l.unnamed() ?? null, frames: l.frames(), seconds, pictures, drawn };
  };
}

/** Seconds between two states of a picture that is coming, a few rows apart. */
const ROWS_EVERY_S = 2;

/** What an SSTV session says each second: the pictures, and what they look like when they have grown and a while has passed,
 *  or have ended. */
export function sstvPictures(freqHz: number): (l: Pick<SstvListener, "summary" | "picture" | "seconds">) => FromRadio {
  const sent = new Map<number, { over: boolean; rows: number; at: number }>();
  return (l) => {
    const summary = l.summary() as SstvSummary;
    const seconds = l.seconds();
    const drawn = summary.pictures
      .filter((p) => {
        const s = sent.get(p.id);
        return p.over ? !s?.over : p.rows > (s?.rows ?? 0) && seconds - (s?.at ?? -Infinity) >= ROWS_EVERY_S;
      })
      .map((p) => {
        sent.set(p.id, { over: p.over, rows: p.rows, at: seconds });
        const rgba = l.picture(p.id);
        return { id: p.id, picture: { width: p.width, height: rgba.length / 4 / p.width, rgba: new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.length) } };
      });
    return { type: "sstv", freqHz, summary, drawn: drawn.filter((d) => d.picture.height > 0), seconds };
  };
}

/** One monitor of digital voice for DMR and the other modes: a card cannot tell beforehand which one it is. */
class DigitalVoice {
  readonly bursts: DmrListener;
  readonly voice: VoiceListener;

  constructor(fs: number, offsetHz: number) {
    this.bursts = new DmrListener(fs, offsetHz);
    this.voice = new VoiceListener(fs, offsetHz);
  }

  push(cs8: Uint8Array) {
    this.bursts.push(cs8);
    this.voice.push(cs8);
  }

  free() {
    this.bursts.free();
    this.voice.free();
  }
}
