// Main-thread state: radio and analysis workers, recognition captures, listening, aircraft tracking, the inventory
// and GPS.
// React reads it via useSyncExternalStore; the canvas reads the large arrays straight from here and redraws when
// `version` changes.
import { useSyncExternalStore } from "react";

import { ALERT_KINDS, aircraftAlerts, alertsIn, beaconAlert, dabAlerts, dscAlerts, inJournal, isAlertKind, shipAlerts, stationAlerts, type Alert, type AlertKind } from "./alerts.ts";
import { lastingEmergencies, recent, type AdsbHeard } from "./aircraft.ts";
import { ARGOS, isArgos } from "./argos.ts";
import { AudioPlayer } from "./audio.ts";
import { mergeRds, stationName } from "./bulletins.ts";
import { Geo, type GeoState, type Position } from "./geo.ts";
import { GpsSerial, type GpsState } from "./gps.ts";
import { classLabel, evidenceText } from "./classes.ts";
import { DECODED } from "./confirmed.ts";
import { isAuracast } from "./auracast.ts";
import { bleChannelHz, followHz } from "./ble-channels.ts";
import { isBtc } from "./btc.ts";
import { isDrone } from "./drones.ts";
import { isGlider } from "./gliders.ts";
import { cardAndBeside, ismIdentity, ismModel } from "./ism.ts";
import { isLora, mergeMessage } from "./lora.ts";
import { isMeter } from "./meters.ts";
import { inNavaidBand } from "./navaids.ts";
import { PULSES } from "./pulses.ts";
import { CALM_MS, foundInWhole, keysOf, lookProgress, needsCapture, nextCaptures, notWorth, quick, unseen, urges, wholeOf, type Candidate, type Look } from "./recognition.ts";
import { PortaPack, type PortaPackState } from "./portapack.ts";
import { openRecording as readRecording } from "./recordings.ts";
import { firstBytes, KeptRecordings, type Kept } from "./kept.ts";
import { readNow, readPicked, type Picked } from "./announce.ts";
import { kindIn, kindLabel, kindsHeard, kindsIn, personal } from "./kinds.ts";
import { recordingName, sigmfArchive, type RecordingInfo } from "./sigmf.ts";
import { SoundTape } from "./sound.ts";
import { overlay, regrid, sameGrid } from "./spectrum.ts";
import type { Entry } from "./signals.ts";
import { dabBlockCentre, SCREENS, tvChannelCentre, type ScreenId } from "./screens.ts";
import { audioServices } from "./dab.ts";
import { drmPlayable, serviceName } from "./drm.ts";
import { ElementSound } from "./element-sound.ts";
import { ABSENT_MS, Inventory, RECOGNITION_VERSION, type AprsSaved, type DmrHeard, type Emitter, type Flag, type JournalEvent, type Recorded, type SavedDevice, type VoiceHeard } from "./inventory.ts";
import { ACARS_HZ } from "./acars.ts";
import { AERO_HZ, AERO_QUIET_S, aeroName, aeroStops } from "./aero.ts";
import { addAir, AIRBAND, airSettings, skipAir, type AirChannel } from "./airband.ts";
import { modeInfo, settingsFor } from "./listen.ts";
import { HFDL_HZ, HFDL_QUIET_S, hfdlStops, planeName } from "./hfdl.ts";
import { TIMECODE_HZ, timecodeTuning, wwvReading, type TimecodeHeard } from "./timecode.ts";
import { FAX_HZ, faxQuietS, faxStops } from "./fax.ts";
import { doppler } from "./orbits.ts";
import { Awake } from "./awake.ts";
import { FRESH_MS, HEARD_DEG, loadElements, lookNow, madeUpSky, nextPasses, readPlace, readPlan, REST_MS, satellite, STALE_MS, type PassPlan, type Satellite, type SatellitePass } from "./passes.ts";
import { dvbsCapture, dvbsFeature, isDvbs, mayBeDvbs, SLOW_MAX_HZ } from "./dvbs.ts";
import { GEOSAT_WIDTH_HZ, isGeosat, pictureOfGeosat } from "./geosat.ts";
import { chartOf, encoded, pictureKey, pictureOfBalloon, rgbaOf, type HeardPicture } from "./pictures.ts";
import { addWeather } from "./synop.ts";
import { addTeletype, lastWords } from "./teletype.ts";
import { addDsc, DSC_HZ, type DscSaved } from "./dsc.ts";
import { addNavtex, NAVTEX_HZ, NAVTEX_QUIET_S, navtexStops, type NavtexMessage } from "./navtex.ts";
import { addHams, HAMS_HZ, hadItsTurn, hamsStops, type HamStation } from "./hams.ts";
import { endsAt, isDrill, sameKey, sameText } from "./same.ts";
import { GNSS_BANDS, gnssCaptures, LRPT_WIDTH_HZ, type GnssBand } from "./satellites.ts";
import { readSignature, signedName } from "./atis.ts";
import { BESIDE_HZ, joinSstv, MIN_ROWS, received, SSTV_HZ, SSTV_QUIET_S, sstvStops, type SstvPicture } from "./sstv.ts";
import { addSafetynet, SAFETYNET_HZ, SAFETYNET_QUIET_S, safetynetStops, type SafetyMessage } from "./safetynet.ts";
import { addSarsat, beaconFacts, beaconName, beaconState, isAlert, isSarsat, joinSarsat, SARSAT, SARSAT_HZ, type BeaconSaved } from "./sarsat.ts";
import { addTrails, longer, type TrailsHeard } from "./trails.ts";
import { HYDROGEN_HZ, type HydrogenSaved } from "./hydrogen.ts";
import { GALILEO_HZ, type GalileoSaved } from "./galileo.ts";
import { AIS_HZ, flagName, mergeAis, shipKind, type AisHeard } from "./ais.ts";
import { joinAis, readCopy } from "./copy.ts";
import { stationWhat } from "./aprs.ts";
import { latestOnAir, recordingKey, visitFor, type Visit } from "./visits.ts";
import { bandAt, formatFreq } from "./bands.ts";
import { hdProgramName, mergeHd, type HdHeard } from "./hdradio.ts";
import { getLang, locale, msg, num, setLang as applyLang, tr, type Lang } from "./i18n.ts";
import { dvbsWidth } from "./tv.ts";
import { aprsHz, setAprsHz, guessFromNetworks, guessFromTimeZone, region, setActiveRegion, TV_RATE_PER_HZ, tvChannelAt, tvChannelRecorded, type RegionGuess, type RegionId, deemphasisUs } from "./region.ts";
import { DEFAULT_RADIO, DEMO, kindOf, kindOfId, RADIO_KINDS, RADIOS, sweepsFrom, type RadioKind } from "./radio/radios.ts";
import { aside, NARROW, nearest, reaches, type CaptureSpec, type Feature, type RadioSpec, type ShortWaves } from "./radio/spec.ts";
import { isDemo } from "./router.ts";
import { carriersAt, constellationAt, nrCentres, nrNames } from "./carriers.ts";
import { clockOwner, clockPpm, clockReading, ownedClocks, withReading, type ClockReading } from "./clock.ts";
import { sondeName } from "./sonde.ts";
import { mergeTelegrams, telegramName } from "./r09.ts";
import { dmrCallText, dmrPart, voiceCallText } from "./voice.ts";
import { isWpan } from "./zigbee.ts";
import { isElrs } from "./elrs.ts";
import { isSigfox } from "./sigfox.ts";
import { isZwave } from "./zwave.ts";
import type {
  Aircraft,
  AisSummary,
  AprsHeard,
  AprsStation,
  BalloonPicture,
  DmrBurst,
  DmrSummary,
  VoiceReport,
  Drawn,
  MeteorSummary,
  GeosatSummary,
  Sonde,
  PictureStatus,
  Vdl2Summary,
  AcarsMessage,
  AeroSummary,
  HfdlSummary,
  TimecodeSummary,
  FaxImage,
  FaxSummary,
  NavtexSummary,
  SafetynetSummary,
  HamsSummary,
  GalileoReport,
  HydrogenProfile,
  SstvSummary,
  DscSummary,
  SarsatSummary,
  CaptureTarget,
  DetectedSignal,
  FromAnalysis,
  FromRadio,
  Grid,
  Identified,
  IsmDevice,
  IsmEvent,
  ListenSettings,
  LteCellInfo,
  DabStatus,
  DrmStatus,
  RadioId,
  RdsStation,
  ScanSettings,
  ToAnalysis,
  ToRadio,
  TvStatus,
  TvSystem,
} from "./radio/protocol.ts";

/** Waterfall lines kept (and shown), one at most every LINE_MS: about a quarter of a minute. */
const LINES = 64;
const LINE_MS = 250;
/** A recognised transmitter the analyses stop finding stays listed until HOLD_MISSES analyses that covered its
 *  frequency missed it and HOLD_MS went by since it was last found. Time spent not sweeping (a stop, listening, a
 *  round of captures) counts no misses, so it stays through those. */
const HOLD_MISSES = 3;
const HOLD_MS = 10 * 60_000;
/** Why a detection nothing recognised yet stays so: it waits its turn, it is too weak or was on too briefly to
 *  be worth a capture, or no connected radio records it whole (an RTL-SDR's 2.4 MHz holds neither a TV multiplex
 *  nor an LTE carrier). */
export type Unchecked = "queued" | "weak" | "brief" | "wide";

// Recognition captures. Narrow candidates share captures, at a rate and over a span that depend on the radio
// (CaptureSpec); wide ones (OFDM) get short 20 MS/s captures.
const NARROW_MAX_HZ = 1.2e6;
/** A narrow target counts as at least this wide: a channel of broadcast FM. */
const NARROW_MIN_HZ = 250e3;
/** A narrow capture with nothing in it to wait for (recognition.ts `quick`). */
const QUICK_S = 0.4;
const WIDE = { sampleRate: 20_000_000, seconds: 0.08, span: 12e6 };
/** 2.4 GHz Wi-Fi: a whole channel, long enough for two beacons of every access point (one per 102.4 ms). */
const WIFI = { sampleRate: 20_000_000, seconds: 0.25 };
/** DAB: its own rate (2.048 MS/s, 2048 samples a symbol) and about ten 96 ms frames, enough for the labels to
 *  come round in the FIC. */
const DAB = { sampleRate: 2_048_000, seconds: 1.0 };
/** How wide a DAB ensemble is: playing one takes a radio that receives all of it. */
export const DAB_WIDTH_HZ = 1.536e6;
/** DVB-T2: the channel's elementary rate (64/7 MS/s for 8 MHz, 8 MS/s for 7 MHz) and long enough for two P1
 *  symbols (a T2-frame lasts up to 250 ms). */
/** DVB-T's elementary rate is 8/7 of the channel width (64/7 MS/s in 8 MHz, 8 MS/s in 7, 48/7 in 6). */
const TV = { ratePerHz: TV_RATE_PER_HZ, seconds: 0.5 };
/** DVB-T by the radio's own demodulator, which gives the transport stream: the names of the programmes come round every two
 *  seconds at most. A channel where it finds nothing (DVB-T2, most often) is not tried again for hours: it takes a
 *  couple of seconds, with no spectrum meanwhile. */
const DVBT = { seconds: 2.5, againMs: 6 * 3_600_000 };
/** A multiplex known to be DTMB, for its names: its interleaver holds the first packet back for a third of a second. */
const DTMB_S = 1;
/** Classes of a whole TV channel: a capture of the channel answers for every piece the sweep broke it into. */
const TV_CLASSES = new Set(["ofdm_dvbt", "dvbt2", "dvbt", "isdbt", "atsc", "atsc3", "dtmb"]);
/** VOR, ILS and the other navigation beacons: 20 s for a couple of Morse names and a steady 30 Hz phase, narrowed in the
 *  radio worker to ±62 kHz around the target (the sweep's bin is ~100 kHz, the beacons sit 50 kHz apart). */
const VOR = { sampleRate: 125_000, seconds: 20 };
/** Pulse radars: 10 s, of which only the pulses are kept (dsp/src/radar.rs), for what they repeat and two turns of an
 *  approach radar's antenna (4–5 s); at 2.4 MS/s radars a few MHz away stay out. */
const PULSE = { sampleRate: 2_400_000, seconds: 10 };
/** V2X: a 10 MHz ITS channel at its own rate, half a second for five messages of every vehicle; the filter keeps the
 *  channel's edges. */
const V2X = { sampleRate: 10_000_000, seconds: 0.5, filterHz: 9e6 };
/** Where C-V2X has one channel of 20 MHz (5905–5925 MHz, in North America and China), all of it at once: a car's message
 *  may be on any part of it, or across the middle. 802.11p's two channels there are whole in it as well. */
const CV2X = { centerHz: 5915e6, sampleRate: 20_000_000, seconds: 0.3, filterHz: 20e6 };
/** ACARS and AIS are read from the narrow captures, analysed about this long after they began. */
const HEARD_AGO_MS = 3_000;
/** GSM (narrow carriers in the base station bands): exactly 8 samples a symbol and 2 s, over eight 51-frame
 *  multiframes, so SI2–SI4 all come round. How far apart the carriers of one capture may be depends on the radio
 *  (CaptureSpec). */
const GSM = { sampleRate: 13e6 / 6, seconds: 2 };
/** LTE: a capture centred on a confirmed carrier, so all of it (up to 10 MHz; 15 and 20 MHz carriers lose their
 *  edges to the 15 MHz filter) is there for SIB1; 80 ms holds four of its transmissions. Warnings come round more
 *  slowly: up to `warningsS` for them, which is 80 MB. */
const LTE = { sampleRate: 20_000_000, seconds: 0.08, warningsS: 2 };
/** 5G: a capture centred on a cell's synchronisation block, wide enough for the channel with SIB1 beside it; long
 *  enough for one that sends SIB1 only every 160 ms. */
const NR = { sampleRate: 20_000_000, seconds: 0.17, filterHz: 20e6 };
/** 3G: a capture of one carrier, long enough for what a cell says of itself to come round (up to 640 ms, a repeat in
 *  case one part is lost). */
const UMTS = { sampleRate: 8_000_000, seconds: 1.3, widthHz: 4.5e6, filterHz: 5e6 };
/** Bluetooth LE's advertisements that go on on other channels (Bluetooth 5): a capture wide enough for ten channels, after
 *  the narrow one that heard them begin. Each time they go on on another of 37, so a quarter of them are in it: of a
 *  broadcast that comes every tenth of a second a second all but surely has one. */
const BLE_FOLLOW = { sampleRate: 20_000_000, seconds: 1, widthHz: 1e6, filterHz: 20e6 };
/** How long a carrier that would not give its SIB1 waits before the next capture of its own. */
const LTE_RETRY_MS = 600_000;
/** Navigation satellites lie under the noise, where the sweep finds nothing, so a radio whose scan covers one of their
 *  bands (GNSS_BANDS) looks there now and then and finds them by their codes (dsp/src/gnss.rs). 60 ms hold the 55 ms it
 *  needs. Often enough to keep them listed (HOLD_MS): the sweep never does. The others are looked for once GPS was heard
 *  this lately: an antenna that does not hear it hears none. */
const GNSS = { seconds: 0.06, everyMs: 5 * 60_000, afterGpsMs: 20 * 60_000 };
/** A target captured lately is not picked again this soon: its result may still be on the way, or may not have
 *  found a transmitter to stay with. */
const RETRY_MS = 120_000;
/** Captures of one radio analysed at a time, the one being analysed and the next: each takes tens of megabytes. */
const MAX_ANALYZING = 2;
/** An analysis that has not answered by now is not going to: its worker starts over. */
const ANALYSIS_TIMEOUT_MS = 60_000;
/** A target whose analysis failed or never answered waits this long, so that it does not hold up every round. */
const FAILED_RETRY_MS = 30 * 60_000;

/** How long a radio may stay "connecting" before it counts as not answering. */
const CONNECT_TIMEOUT_MS = 30_000;
/** How long one asked to close may take: a transfer under way comes to its end first. */
const CLOSE_TIMEOUT_MS = 2_500;

/** A message that shows a radio in error works again: it plays, decodes or captured something. */
function alive(m: FromRadio): boolean {
  switch (m.type) {
    case "capture":
    case "audio":
    case "aircraft":
    case "ismEvents":
    case "aprs":
    case "dmr":
    case "sondes":
    case "meteorPass":
    case "geosat":
    case "vdl2":
    case "acars":
    case "hfdl":
    case "aero":
    case "timecode":
    case "navtex":
    case "safetynet":
    case "fax":
    case "hams":
    case "sstv":
    case "dsc":
    case "sarsat":
    case "trails":
    case "hydrogen":
    case "galileo":
    case "ais":
    case "tvStatus":
    case "tvGuide":
    case "tvVideo":
    case "tvAudio":
    case "pictureFrame":
    case "pictureStatus":
    case "tvCoded":
    case "tvPages":
    case "tvCues":
      return true;
    case "listening":
    case "watching":
    case "tracking":
    case "sensing":
    case "aprsListening":
    case "dmrListening":
    case "sondeListening":
    case "meteorListening":
    case "geosatListening":
    case "picturing":
    case "acarsListening":
    case "hfdlListening":
    case "aeroListening":
    case "timecodeListening":
    case "navtexListening":
    case "safetynetListening":
    case "faxListening":
    case "hamsListening":
    case "sstvListening":
    case "dscListening":
    case "sarsatListening":
    case "trailsListening":
    case "hydrogenListening":
    case "galileoListening":
    case "aisListening":
      return m.freqHz !== null;
    case "vdl2Listening":
      return m.on;
    default:
      return false;
  }
}

export type RadioStatus = "connecting" | "ready" | "scanning" | "error";

export type RadioState = {
  id: RadioId;
  kind: RadioKind;
  status: RadioStatus;
  name: string;
  detail: string;
  error?: string;
  minHz: number;
  maxHz: number;
  /** A stretch between the two that it cannot tune to. */
  gap?: [number, number];
  /** The steps of its LNA, dB, where it has others than its kind. */
  lna?: readonly number[];
  grid?: Grid;
  /** The latest level of every bin: the last sweep, with the steps of a software sweep in progress and what the
   *  radio receives meanwhile (captures, listening, decoders) laid over it. */
  row?: Float32Array;
  /** Waterfall lines, newest first: `row` as it was, one at most every LINE_MS, whatever the radio was doing. */
  lines: Float32Array[];
  mean?: Float32Array;
  max?: Float32Array;
  floor?: Float32Array;
  signals: DetectedSignal[];
  /** Recognised transmitters this radio found lately that the latest analysis missed (a weak sweep, the block cut
   *  into other pieces, a restart on another range): still listed, with when they were last found (see HOLD_MS). */
  held: { s: DetectedSignal; emitterId: number; at: number }[];
  sweeps: number;
  sweepMs: number;
  /** Share of the software sweep in progress done so far (RTL), 0–1, and where it is. */
  progress: number;
  atHz?: number;
  /** The band the radio hears outside the sweep (a session), and when it last came, ms; none while it sweeps. */
  live?: { lo: number; hi: number; at: number };
  /** How much of the look around before the next round of recognition is done, 0–1. */
  look: number;
  mbps: number;
  /** A fingerprint exists for the current grid and gains. */
  fingerprint?: { created: number };
  /** Recording a fingerprint (antenna off) is in progress. */
  recording?: { done: number; target: number };
  /** How far its clock was found off, oldest first (kept per radio across visits, see clock.ts). */
  clock: ClockReading[];
  /** DC on its antenna socket (RadioSpec.antennaPower): as asked, then as the radio says. Off when it is plugged in. */
  antennaPower: boolean;
  /** How it gets short waves, if the user said it does (RadioSpec.shortWaves). */
  shortWaves?: ShortWaves;
};

/** A scan preset; `label` is English, tr() where shown. */
export type Preset = { id: string; label: string; settings: ScanSettings };

/** From 0: each radio begins where it can, HackRF One at 1 MHz, a Pro at 0.1. */
export const PRESETS: Preset[] = [
  {
    id: "all",
    label: msg("Whole band, 1–6000 MHz"),
    settings: { loMhz: 0, hiMhz: 6000, binHz: 100_000, hackrf: { lna: 32, vga: 20, amp: false, auto: true }, rtlGain: null },
  },
  {
    id: "low",
    label: msg("Up to 1100 MHz, more sensitive"),
    settings: { loMhz: 0, hiMhz: 1100, binHz: 100_000, hackrf: { lna: 40, vga: 30, amp: true, auto: true }, rtlGain: null },
  },
  {
    id: "ism",
    label: msg("400–900 MHz, finer"),
    settings: { loMhz: 400, hiMhz: 900, binHz: 25_000, hackrf: { lna: 40, vga: 30, amp: true, auto: true }, rtlGain: null },
  },
];

/** Band-plan hints on the list and the map (the plan itself follows the region). Recognition never depends on
 *  it. */
export type BandPlan = "on" | "off";

/** The region in use: the user's choice, or the guess when they left it on automatic. */
export type RegionState = { choice: RegionId | "auto"; id: RegionId; country: number | null; source: "user" | RegionGuess["source"] };

/** An IQ recording of one signal, as a SigMF archive to download. */
export type Recording = {
  /** The signal it was made of (Entry.key). */
  key: string;
  state: "recording" | "ready" | "failed";
  seconds: number;
  sampleRate: number;
  file?: string;
  url?: string;
  bytes?: number;
  error?: string;
};

/** A recording kept in the browser, with a link to download it. `stored`: it survives a reload; without it there was no room. */
export type KeptFile = Kept & { url: string; stored: boolean };

/** A recording of IQ on its way from a radio, and what is to become of it: the signal's card waits for it (`key`), or it is
 *  the last seconds of a session, asked for (`last`) or kept for its `kind`. */
type Awaited = Omit<RecordingInfo, "start" | "name"> & { radio: RadioId } & ({ key: string; seconds: number } | { last: true } | { kind: string });

/** Where a capture was made, when it ended, and the signals looked for in it. */
type Captured = { sampleRate: number; centerHz: number; end: number; targets: CaptureTarget[] };

export type Listening = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  settings: ListenSettings;
  station: RdsStation | null;
  powerDb: number | null;
  /** The squelch lets audio through. */
  open: boolean;
  /** The radio confirmed it is tuned and playing. */
  live: boolean;
  /** Wide FM: the channels differ. */
  stereo?: boolean;
  /** Wide FM: the station's HD Radio, and whether the programme of it that was chosen plays, or why it can't. */
  hd?: HdHeard;
  hdSound?: { program: number; plays: boolean; error: string | null };
  /** DAB: the ensemble and what plays, from the radio twice a second. */
  dab?: DabStatus | null;
  /** The latest picture the station `sid` sent with its sound. */
  slide?: { sid: string; file: Blob };
  /** The same of a DRM station. */
  drm?: DrmStatus | null;
  /** DAB and DRM: why the browser's decoder refused the station's audio. */
  soundError?: string | null;
  /** The last warning whose data came with the sound, and until when it holds (ms). */
  warning?: { text: string; until: number };
  /** The ship that spoke last, by the signature after its words, and when (ms). */
  signed?: { ship: string; country: string | null; at: number };
  /** By which system the last selective call was made, and when (ms). */
  called?: { system: string; at: number };
  /** The bus or tram that asked for green last, and when (ms). */
  bus?: { name: string; at: number };
  /** The clock of WWV or WWVH, as it was read last. */
  clock?: TimecodeHeard;
  /** The end of the text that is coming in. */
  typed?: string;
  /** The whole airband: the channel that plays, Hz. */
  air?: number | null;
};

/** A finished recording of what the receiver played, to download. */
export type SoundFile = {
  /** What played when it began, where it said its name. */
  name: string | null;
  freqHz: number;
  seconds: number;
  file: string;
  url: string;
  bytes: number;
};

/** Watching a multiplex: its channel, the programme shown, and what the radio says twice a second. */
export type Watching = {
  radio: RadioId;
  system: TvSystem;
  /** The channel's centre and width. */
  freqHz: number;
  widthHz: number;
  emitterId?: number;
  service: number | null;
  status: TvStatus | null;
  /** A frame's decoding on average, the time a frame stands for (ms), and how many workers decode them. */
  decodeMs: number | null;
  frameMs: number | null;
  workers: number;
  /** The radio confirmed it is tuned and receiving. */
  live: boolean;
};

/** Analogue video being shown: a TV channel by its vision carrier, or a camera's FM (`fm`) by its middle. */
export type Picturing = {
  radio: RadioId;
  freqHz: number;
  fm: boolean;
  emitterId?: number;
  status: PictureStatus | null;
  /** The share of the stream the decoder had no time for lately. */
  dropped: number;
  /** The radio confirmed it is tuned and receiving. */
  live: boolean;
};

/** Its pictures and sound as the radio sends them on. */
export type PictureChunk = Extract<FromRadio, { type: "pictureFrame" | "pictureSound" }>;

/** The programme's video and sound as the radio sends them on (`tvVideo`; `tvAudio` or `tvCoded`), and what is written:
 *  teletext, and subtitles that are pictures. */
export type TvVideoChunk = Extract<FromRadio, { type: "tvVideo" }>;
export type TvAudioChunk = Extract<FromRadio, { type: "tvAudio" }>;
export type TvCodedChunk = Extract<FromRadio, { type: "tvCoded" }>;
export type TvPagesChunk = Extract<FromRadio, { type: "tvPages" }>;
export type TvCuesChunk = Extract<FromRadio, { type: "tvCues" }>;
export type TvChunk = TvVideoChunk | TvAudioChunk | TvCodedChunk | TvPagesChunk | TvCuesChunk;

export type Tracking = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  aircraft: Aircraft[];
  frames: number;
  seconds: number;
  /** The radio confirmed it is tuned and decoding. */
  live: boolean;
};

export type AprsSession = {
  radio: RadioId;
  freqHz: number;
  stations: AprsStation[];
  log: AprsHeard[];
  packets: number;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch: a station's seconds plus this is when it was heard. */
  startedAt: number;
};

export type Vdl2Session = {
  radio: RadioId;
  summary: Vdl2Summary | null;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** Decoding ACARS; the messages go on the visit's list (inventory.visit.acars). */
export type AcarsSession = {
  radio: RadioId;
  freqHz: number;
  /** Messages in this session. */
  count: number;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** Decoding HFDL, one stop after another; what was heard goes on the visit's list (inventory.visit.hfdl). */
export type HfdlSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  /** Bursts read at this stop, and the second of the latest one. */
  bursts: number;
  heardS: number;
  /** Seconds at this stop, and at those before it. */
  seconds: number;
  before: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Reading what satellites send to aircraft, one stop after another; it goes on the visit's list (inventory.visit.aero). */
export type AeroSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  summary: AeroSummary;
  /** Seconds at this stop, when a channel was last on there, and seconds since any was. */
  seconds: number;
  heardS: number;
  totalS: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Listening to time signals on long waves; what they gave goes on the visit's list (inventory.visit.timecode). */
export type TimecodeSession = {
  radio: RadioId;
  freqHz: number;
  summary: TimecodeSummary;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** Reading SafetyNET, one stop after another; the messages go on the visit's list (inventory.visit.safetynet). */
export type SafetynetSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  summary: SafetynetSummary;
  /** Seconds at this stop, when a satellite was last heard there, and seconds since any was. */
  seconds: number;
  heardS: number;
  totalS: number;
  live: boolean;
  startedAt: number;
};

/** Reading NAVTEX, one stop after another; the messages go on the visit's list (inventory.visit.navtex). */
export type NavtexSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  summary: NavtexSummary;
  /** Seconds at this stop, and when a station was last on the air there. */
  seconds: number;
  heardS: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Receiving weather charts, one stop after another; those that are over are the visit's (inventory.pictures). */
export type FaxSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  summary: FaxSummary;
  /** Charts not saved yet, by their id in the summary. */
  images: ReadonlyMap<number, FaxImage>;
  /** Seconds at this stop, when a station was last on the air there, and the seconds at the stops before it. */
  seconds: number;
  heardS: number;
  before: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Reading radio amateurs' FT8, FT4, JS8 and WSPR, one band after another or one alone; who was heard goes on the visit's list
 *  (inventory.visit.hams). */
export type HamsSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  summary: HamsSummary;
  /** Seconds at this stop, and at those before it. */
  seconds: number;
  before: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Receiving SSTV pictures, one band after another or one alone; they go on the visit's list (inventory.visit.sstv). */
export type SstvSession = {
  radio: RadioId;
  /** Where it tunes in turn, and where it is now. */
  stops: number[];
  freqHz: number;
  /** The signal it was started for. */
  moreHz?: number;
  summary: SstvSummary;
  /** What the pictures look like so far, by their ids. */
  drawn: Record<number, Drawn>;
  /** Seconds at this stop, and when a picture was last coming there. */
  seconds: number;
  heardS: number;
  live: boolean;
  /** When the stream of this stop started, ms since the epoch. */
  startedAt: number;
};

/** Following a Meteor-M pass for its pictures; the picture goes on the card it was started from. */
export type MeteorSession = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  summary: MeteorSummary | null;
  picture: Drawn | null;
  live: boolean;
  startedAt: number;
  /** Which satellite passes, where that is known. */
  from?: string;
};

/** Receiving a geostationary weather satellite; its pictures go to the visit (inventory.pictures), and what else it sent on
 *  the card. */
export type GeosatSession = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  summary: GeosatSummary | null;
  /** Pictures not saved yet, by their id in the summary. */
  images: ReadonlyMap<number, FaxImage>;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** Reading the calls of ships in one band; they go on the visit's list (inventory.visit.dsc). */
export type DscSession = {
  radio: RadioId;
  freqHz: number;
  summary: DscSummary;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** A pass being received: the session it opened (meteor, aprs or listening) runs on `radio` at `hz` until `set`. */
export type Passing = { id: number; radio: RadioId; hz: number; set: number; since: number };

/** Reading distress beacons; they go on the visit's list (inventory.visit.sarsat). */
export type SarsatSession = {
  radio: RadioId;
  freqHz: number;
  summary: SarsatSummary;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

/** Checking Galileo's signatures; what came of it goes to the visit (inventory.visit.galileo) every minute, and at once when
 *  there is something new to say. */
export type GalileoSession = {
  radio: RadioId;
  freqHz: number;
  live: boolean;
  /** The visit it belongs to, when it began, what it says so far, and the seconds of listening it was last saved with. */
  visit: number;
  at: number;
  report: GalileoReport | null;
  savedS: number;
};

/** Listening for hydrogen; what came goes to the visit (inventory.visit.hydrogen) every minute. */
export type HydrogenSession = {
  radio: RadioId;
  freqHz: number;
  live: boolean;
  /** The visit it belongs to, what came so far, and the seconds of listening it was last saved with. */
  visit: number;
  heard: { at: number; profile: HydrogenProfile | null };
  savedS: number;
};

/** Counting meteors; they go to the visit (inventory.visit.trails) every minute and with every echo. */
export type TrailsSession = {
  radio: RadioId;
  freqHz: number;
  seconds: number;
  live: boolean;
  /** An echo is on the air. */
  hearing: boolean;
  /** The last minute of the spectrum, a column after another (trails.ts). */
  strip: Uint8Array;
  /** The visit they belong to, its meteors with this session's, and the seconds of listening they were last saved with. */
  visit: number;
  heard: TrailsHeard | undefined;
  savedS: number;
  /** When the echoes of the stream were, by its seconds: samples may get lost on the way. */
  times: Map<number, number>;
};

/** Decoding AIS; the ships go on the visit's list (inventory.visit.ais). */
export type AisSession = {
  radio: RadioId;
  freqHz: number;
  summary: AisSummary;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

export type SondeSession = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  sondes: Sonde[];
  /** The kind of a sonde that has not said its serial number yet. */
  unnamed: string | null;
  frames: number;
  seconds: number;
  /** A balloon's pictures, and what those look like that aren't saved for good yet. */
  pictures: BalloonPicture[];
  drawn: Map<number, Drawn>;
  live: boolean;
  startedAt: number;
};

export type DmrSession = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  summary: DmrSummary | null;
  recent: DmrBurst[];
  /** D-STAR, YSF, M17, P25, NXDN and dPMR, looked for at the same time. */
  voice: VoiceReport | null;
  seconds: number;
  live: boolean;
  /** When the stream started, ms since the epoch. */
  startedAt: number;
};

export type Sensing = {
  radio: RadioId;
  freqHz: number;
  emitterId?: number;
  devices: IsmDevice[];
  messages: number;
  seconds: number;
  live: boolean;
};

/** `owner`: whose clock readings it gets (clock.ts). */
function newRadio(id: RadioId, kind: RadioKind, owner: string): RadioState {
  return {
    id,
    kind,
    status: "connecting",
    name: radioName(id, RADIOS[kind].name),
    detail: "",
    minHz: 0,
    maxHz: 0,
    lines: [],
    signals: [],
    held: [],
    sweeps: 0,
    sweepMs: 0,
    look: 0,
    progress: 0,
    mbps: 0,
    clock: savedClocks()[owner] ?? [],
    antennaPower: false,
    shortWaves: savedShortWaves()[owner],
  };
}

/** How each radio gets short waves, as the user said, by the radio itself (clockOwner). */
function savedShortWaves(): Record<string, ShortWaves> {
  try {
    return typeof localStorage === "undefined" ? {} : (JSON.parse(localStorage.getItem(SHORT_WAVES_KEY) ?? "{}") as Record<string, ShortWaves>);
  } catch {
    return {};
  }
}

/** Every radio's clock readings, by the radio they were measured on (clockOwner). */
function savedClocks(): Record<string, ClockReading[]> {
  try {
    return typeof localStorage === "undefined" ? {} : ownedClocks(JSON.parse(localStorage.getItem(CLOCK_KEY) ?? "{}") as Record<string, ClockReading[]>);
  } catch {
    return {};
  }
}

/** "RTL-SDR" for the first of a kind, "RTL-SDR 2" for "rtlsdr-2". */
function radioName(id: RadioId, name: string): string {
  const n = id.match(/-(\d+)$/)?.[1];
  return n ? `${name} ${n}` : name;
}

/** The same from the id alone, for a radio that may not be connected now. */
export function radioLabel(id: RadioId): string {
  const kind = kindOfId(id);
  return radioName(id, kind ? tr(RADIOS[kind].name) : id);
}

/** Where the listener is, for what is measured from there: null when it is not known, and while a recording plays, which
 *  was made somewhere else. */
export const listenerAt = ({ geo, playback }: Pick<Snapshot, "geo" | "playback">): { lat: number; lon: number } | null =>
  geo.status === "ok" && !playback ? { lat: geo.position.lat, lon: geo.position.lon } : null;

/** A recognition capture. `carrierKhz`: the LTE carrier it is centred on. `warningsHz`: the one to read warnings from. */
type CapturePlan = { centerHz: number; sampleRate: number; seconds: number; targets: CaptureTarget[]; narrow?: boolean; filterHz?: number; carrierKhz?: number; pulses?: boolean; warningsHz?: number; dvbtHz?: number };
/** `signals`: how many of the round's signals are done with once it is. */
type CaptureJob = CapturePlan & { signals: number };

export type Snapshot = {
  version: number;
  /** Connected radios by id, in the order they came. */
  radios: Record<RadioId, RadioState>;
  settings: ScanSettings;
  presetId: string;
  scanning: boolean;
  geo: GeoState;
  /** The recording opened in place of the radios. */
  playback: { name: string } | null;
  gps: GpsState;
  /** A HackRF that can't be used yet, because its PortaPack shows a menu of its own. */
  portapack: PortaPackState;
  inventoryVersion: number;
  sessionStart: number;
  usbSupported: boolean;
  bandPlan: BandPlan;
  region: RegionState;
  /** The interface language. */
  lang: Lang;
  recognition: {
    enabled: boolean;
    queued: number;
    busy: boolean;
    done: number;
    /** Target keys ("e12", emitter ids) being recorded, being analysed, and waiting. */
    capturing: string[];
    analyzing: string[];
    waiting: string[];
    /** Per radio: the frequency it is capturing now, and how many captures it has waiting. */
    now: Record<RadioId, number>;
    waitingBy: Record<RadioId, number>;
    /** Signals of the round under way: done, and on its list altogether. */
    round: { done: number; total: number };
  };
  listening: Listening | null;
  watching: Watching | null;
  picturing: Picturing | null;
  recording: Recording | null;
  /** What plays is being recorded: whole seconds in the file under way. */
  taping: number | null;
  /** The recordings of sound made since the page opened, oldest first, until the user removes them. */
  sounds: SoundFile[];
  /** The recordings of IQ in this browser, the newest first; `justKept`: the last seconds that the user has asked for since
   *  the page opened, shown where they were asked for until closed. */
  kept: KeptFile[];
  justKept: number[];
  /** Keep a recording of each kind of signal from when it is first read. `keptFull`: there is no more room for them. */
  keepFirst: boolean;
  /** The computer is not to fall asleep while a radio works. */
  awake: boolean;
  /** The browser said no to that. */
  awakeRefused: boolean;
  keptFull: boolean;
  /** The kinds of signals to notify the user of (announce.ts). */
  announced: string[];
  /** Speaker volume, 0–1. */
  volume: number;
  tracking: Tracking | null;
  sensing: Sensing | null;
  aprs: AprsSession | null;
  dmr: DmrSession | null;
  sonde: SondeSession | null;
  vdl2: Vdl2Session | null;
  /** What the last VDL2 session heard (it stays after stopping, until the page reloads). */
  vdl2Heard: Vdl2Session | null;
  acars: AcarsSession | null;
  hfdl: HfdlSession | null;
  aero: AeroSession | null;
  timecode: TimecodeSession | null;
  navtex: NavtexSession | null;
  safetynet: SafetynetSession | null;
  fax: FaxSession | null;
  hams: HamsSession | null;
  sstv: SstvSession | null;
  dsc: DscSession | null;
  sarsat: SarsatSession | null;
  trails: TrailsSession | null;
  hydrogen: HydrogenSession | null;
  galileo: GalileoSession | null;
  ais: AisSession | null;
  meteor: MeteorSession | null;
  geosat: GeosatSession | null;
  /** The passes of satellites, once asked for (passes.ts), and how fetching their orbits goes. */
  passes: PassPlan & { fetching: boolean; /** When it failed, and whether CelesTrak refused. */ failed: { at: number; refused: boolean } | null };
  /** The satellite a radio follows while it passes. */
  passing: Passing | null;
  /** The sky when aircraft tracking last ended (ms since the epoch): it stays after stopping, also when no ADS-B
   *  signal's card took it. */
  skyHeard: { aircraft: Aircraft[]; at: number } | null;
  /** Bumped when the journal gets a line. */
  journalVersion: number;
  /** Leave the bands of known steady transmitters out of the sweep. */
  skipKnown: boolean;
  /** What the system notifies of, besides the signals watched one by one. */
  tellMe: AlertKind[];
  /** The screen whose bands alone are swept (null: the settings' whole range). */
  focus: ScreenId | null;
};

const BAND_PLAN_KEY = "sdretriever.bandPlan";
const REGION_KEY = "sdretriever.region";
const RECOGNITION_KEY = "sdretriever.recognition";
const SKIP_KNOWN_KEY = "sdretriever.skipKnown";
const DSC_KEY = "sdretriever.dscHz";
const TELL_ME_KEY = "sdretriever.tellMe";
const PASSES_KEY = "sdretriever.passes";
const KEEP_FIRST_KEY = "sdretriever.keepFirst";
const AWAKE_KEY = "sdretriever.awake";
const ANNOUNCED_KEY = "sdretriever.announced";
const VOLUME_KEY = "sdretriever.volume";
const CLOCK_KEY = "sdretriever.clock";
const SHORT_WAVES_KEY = "sdretriever.shortWaves";
/** Set once a radio has been used here: it may open again by itself, so index.html waits before it shows the landing page. */
const RADIO_KEY = "sdretriever.radio";

class Store {
  readonly inventory = new Inventory();
  readonly geo = new Geo();
  readonly gps = new GpsSerial();
  readonly portapack = new PortaPack((s) => this.set({ portapack: s }));
  readonly audio = new AudioPlayer();
  private readonly elementSound = new ElementSound((samples, rate, channels) => this.sounds(samples, rate, channels));
  private tuneTimer: ReturnType<typeof setTimeout> | null = null;
  /** When each alert was last heard, by its key. */
  private told = new Map<string, number>();
  /** Dev only: the last few captures, for dumpCaptures(). */
  private dumps: { name: string; cs8: ArrayBuffer }[] = [];
  /** Each radio's workers. Recognition (`identifier`) has one of its own, from the first capture on: it can take
   *  seconds, and one that fails can start over without the detector losing its sweeps. `owner`: whose clock readings
   *  the radio gets and adds to (clockOwner). */
  private workers = new Map<RadioId, { kind: RadioKind; radio: Worker; analysis: Worker; identifier?: Worker; owner: string }>();
  /** USB devices given a worker, and their radio ids. */
  private devices = new Map<USBDevice, RadioId>();
  /** Radios asked to close, and what to call once they have. */
  private closing = new Map<RadioId, () => void>();
  private leaving: Promise<void> | null = null;
  private listeners = new Set<() => void>();
  private wake = new Awake((awakeRefused) => this.set({ awakeRefused }));
  private sessionId: number | null = null;
  private recordings: Partial<Record<RadioId, { sum: Float64Array; count: Uint16Array; done: number; target: number }>> = {};
  /** Recognition captures waiting, per radio. */
  private jobs = new Map<RadioId, CaptureJob[]>();
  private inFlight = new Map<RadioId, CaptureJob & { id: number }>();
  /** The signals of the round under way that nobody has captured yet, by target key. */
  private pool = new Map<string, Candidate>();
  /** Radios going through them. */
  private rounds = new Set<RadioId>();
  /** When a radio last finished a round. */
  private roundEnd = -Infinity;
  /** What each radio has swept since its last round. */
  private looks = new Map<RadioId, Look>();
  /** Every capture sent to a radio, by id, so a late reply still finds its targets. */
  private sent = new Map<number, CaptureJob>();
  /** When each target was last captured. */
  private tried = new Map<string, number>();
  /** Radios told to hold their sweep for captures. */
  private held = new Set<RadioId>();
  private round = { done: 0, total: 0 };
  /** LTE carriers (kHz) given a capture of their own, and when: one that will not give its SIB1 is not captured
   *  over and over. */
  private lteTried = new Map<number, number>();
  /** IQ recordings asked for, by capture id (their own range, apart from recognition jobs). */
  private iqRecordings = new Map<number, Awaited>();
  private readonly keptFiles = new KeptRecordings();
  /** The kinds of signals that have a recording, or are about to. */
  private readonly keptKinds = new Set<string>();
  /** The kinds in `announced`, with when each was last read, and when that was last stored. */
  private picked: Picked = readPicked(typeof localStorage !== "undefined" ? localStorage.getItem(ANNOUNCED_KEY) : null);
  private pickedSavedAt = 0;
  private nextRecordingId = 1_000_000;
  /** Captures handed to a radio's recognition worker and not answered yet: their target keys, since when, and the clock
   *  correction they were tuned with, ppm. */
  private analyzing = new Map<number, { radio: RadioId; keys: string[]; at: number; visit?: number; ppm: number; capture: Captured }>();
  /** Analyses come back and are being written down. */
  private applying = 0;
  private nextJobId = 1;
  /** How far HD Radio had been read when the station listened to was last updated. */
  private hdBlocks = 0;
  private jobTimers = new Map<RadioId, ReturnType<typeof setTimeout>>();
  /** Radios about to begin a round, once what they found is on record. */
  private beginning = new Set<RadioId>();
  /** When each radio's waterfall got its last line (performance.now()). */
  private lineAt = new Map<RadioId, number>();
  /** Recognised transmitters each radio's analyses found, by emitter id: the last detection, when, and how many
   *  analyses covering it missed it since. */
  private heard = new Map<RadioId, Map<number, { s: DetectedSignal; at: number; missed: number }>>();

  snap: Snapshot = {
    version: 0,
    radios: {},
    settings: PRESETS[0].settings,
    presetId: PRESETS[0].id,
    scanning: false,
    geo: { status: "off" },
    playback: null,
    gps: { status: "off" },
    portapack: null,
    inventoryVersion: 0,
    sessionStart: Date.now(),
    usbSupported: typeof navigator !== "undefined" && "usb" in navigator,
    // "pl" was the only plan before regions; it now means hints on
    bandPlan: typeof localStorage !== "undefined" && localStorage.getItem(BAND_PLAN_KEY) === "off" ? "off" : "on",
    region: { choice: "auto", id: "europe", country: null, source: "default" },
    lang: getLang(),
    recognition: {
      enabled: typeof localStorage === "undefined" || localStorage.getItem(RECOGNITION_KEY) !== "off",
      queued: 0,
      busy: false,
      done: 0,
      capturing: [],
      analyzing: [],
      waiting: [],
      now: {},
      waitingBy: {},
      round: { done: 0, total: 0 },
    },
    listening: null,
    watching: null,
    picturing: null,
    recording: null,
    taping: null,
    sounds: [],
    kept: [],
    justKept: [],
    keepFirst: typeof localStorage !== "undefined" && localStorage.getItem(KEEP_FIRST_KEY) === "on",
    awake: typeof localStorage !== "undefined" && localStorage.getItem(AWAKE_KEY) === "on",
    awakeRefused: false,
    keptFull: false,
    announced: [],
    volume: Number(localStorage.getItem(VOLUME_KEY) ?? 0.8),
    tracking: null,
    sensing: null,
    aprs: null,
    dmr: null,
    sonde: null,
    vdl2: null,
    vdl2Heard: null,
    acars: null,
    hfdl: null,
    aero: null,
    timecode: null,
    navtex: null,
    safetynet: null,
    fax: null,
    hams: null,
    sstv: null,
    dsc: null,
    sarsat: null,
    trails: null,
    hydrogen: null,
    galileo: null,
    ais: null,
    meteor: null,
    geosat: null,
    passes: { ...readPlan(typeof localStorage === "undefined" || isDemo() ? null : localStorage.getItem(PASSES_KEY)), fetching: false, failed: null },
    passing: null,
    skyHeard: null,
    journalVersion: 0,
    skipKnown: typeof localStorage !== "undefined" && localStorage.getItem(SKIP_KNOWN_KEY) === "on",
    tellMe: typeof localStorage === "undefined" ? [] : (localStorage.getItem(TELL_ME_KEY) ?? "").split(",").filter(isAlertKind),
    focus: null,
  };
  /** The settings to go back to when a screen's focus ends. */
  private beforeFocus: ScanSettings | null = null;
  /** The newest journal events, newest first. */
  journal: JournalEvent[] = [];

  async init() {
    this.audio.setVolume(this.snap.volume);
    this.set({ announced: Object.keys(this.picked) });
    await this.inventory.open();
    this.journal = await this.inventory.recentEvents(JOURNAL_KEEP);
    this.updateRegion();
    this.settleVisit();
    this.geo.subscribe((g) => {
      const had = this.snap.geo.status === "ok";
      this.set({ geo: g });
      // now it is known whether this is another place
      if (g.status === "ok" && !had) this.settleVisit();
    });
    this.geo.resume();
    this.watchPasses();
    // a page left open overnight, or carried somewhere
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) this.settleVisit();
    });
    this.gps.subscribe((g) => {
      this.set({ gps: g });
      this.geo.fromGps(g.status === "fix" ? g.fix : null);
    });
    void this.gps.resume();
    this.bump({ inventoryVersion: 1 });
    // what the demo makes is not worth the room
    if (!isDemo()) void this.openKept();
    // the demo stands in for the HackRF: leave real radios alone (another tab or tool may be using them)
    if (isDemo()) this.attachDemo();
    if (!this.snap.usbSupported) return;
    navigator.usb.addEventListener("connect", (e) => {
      if (!isDemo() && !this.snap.playback) void this.attach((e as USBConnectionEvent).device);
    });
    navigator.usb.addEventListener("disconnect", (e) => {
      const d = (e as USBConnectionEvent).device;
      const id = this.devices.get(d);
      this.devices.delete(d);
      if (id) this.detach(id);
    });
    if (!isDemo()) await this.reopen();
    if (!isDemo()) await this.portapack.watch();
  }

  /** Opens the radios this origin already has permission for. */
  private async reopen() {
    await Promise.all((await navigator.usb.getDevices()).map((d) => this.attach(d)));
  }

  /** Where the listener is; null while a recording plays, which was made somewhere else. */
  private get here(): Position | null {
    return this.snap.playback ? null : this.geo.position;
  }

  subscribe = (l: () => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  private set(patch: Partial<Snapshot>) {
    this.snap = { ...this.snap, ...patch, version: this.snap.version + 1 };
    const { awake, scanning, passes, radios } = this.snap;
    this.wake.want(awake && Object.values(radios).some((r) => scanning || passes.auto || this.busyWith(r.id) !== null));
    for (const l of this.listeners) l();
  }

  private bump(patch: Partial<Snapshot> = {}) {
    this.set(patch);
  }

  private setRadio(id: RadioId, patch: Partial<RadioState>) {
    const r = this.snap.radios[id];
    if (!r) return;
    this.set({ radios: { ...this.snap.radios, [id]: { ...r, ...patch } } });
  }

  private setRecognition(patch: Partial<Snapshot["recognition"]> = {}) {
    const keys = (jobs: CaptureJob[]) => jobs.flatMap((j) => j.targets.flatMap(keysOf));
    const waiting = [...keys([...this.jobs.values()].flat()), ...this.pool.keys()];
    this.set({
      recognition: {
        ...this.snap.recognition,
        ...patch,
        queued: waiting.length,
        busy: this.inFlight.size > 0,
        capturing: keys([...this.inFlight.values()]),
        analyzing: [...this.analyzing.values()].flatMap((a) => a.keys),
        waiting,
        now: Object.fromEntries([...this.inFlight].map(([id, j]) => [id, j.targets[0]?.freqHz ?? j.centerHz])),
        waitingBy: Object.fromEntries([...this.workers.keys()].map((id) => [id, (this.jobs.get(id)?.length ?? 0) + (this.rounds.has(id) ? this.pool.size : 0)])),
        round: { ...this.round },
      },
    });
  }

  /** Shows Chrome's device chooser (one kind, or every radio SDRetriever knows); needs a click. Any number of radios of
   *  any kind can be connected. */
  async connect(kind?: RadioKind) {
    const picked = navigator.usb.requestDevice({ filters: kind ? RADIOS[kind].usb : RADIO_KINDS.flatMap((k) => RADIOS[k].usb) });
    picked.catch(() => this.portapack.nothingPicked());
    await this.attach(await picked);
  }

  /** The first free id for a kind: the kind itself, then "rtlsdr-2", "rtlsdr-3"… */
  private newId(kind: RadioKind): RadioId {
    const taken = new Set([...this.workers.keys(), ...this.devices.values()]);
    if (!taken.has(kind)) return kind;
    for (let n = 2; ; n++) if (!taken.has(`${kind}-${n}`)) return `${kind}-${n}`;
  }

  private async attach(d: USBDevice) {
    if (this.snap.playback) return;
    const kind = kindOf(d);
    if (!kind || this.devices.has(d)) return;
    const id = this.newId(kind);
    this.devices.set(d, id);
    this.portapack.connected();
    localStorage.setItem(RADIO_KEY, "yes");
    // identical sticks share ids and often the serial too: the worker picks the same one by its place in the list
    const same = (await navigator.usb.getDevices()).filter(
      (x) => x.vendorId === d.vendorId && x.productId === d.productId && x.serialNumber === d.serialNumber,
    );
    if (this.devices.get(d) !== id) return; // unplugged meanwhile, or a recording took its place
    const nth = Math.max(0, same.indexOf(d));
    const serial = d.serialNumber ?? "";
    const owner = clockOwner(kind, d.vendorId, d.productId, serial, nth);
    this.spawn(id, kind, RADIOS[kind].worker(), { type: "open", vendorId: d.vendorId, productId: d.productId, serial, nth, shortWaves: savedShortWaves()[owner] }, owner);
  }

  /** ?demo: a synthetic radio, for working on the app without hardware. */
  attachDemo() {
    if (this.workers.has(DEMO.kind)) return;
    this.spawn(DEMO.kind, DEMO.kind, DEMO.worker(), { type: "open", vendorId: 0, productId: 0, serial: "" }, clockOwner("demo", 0, 0, ""));
  }

  // ---------- a recording in place of the radios ----------

  /** Opens an IQ recording and plays it as if a radio received it. The radios are let go meanwhile, and what is heard in it
   *  goes to a visit of its own. Throws CannotOpen when the files are no recording. */
  async openRecording(files: readonly File[]) {
    const recording = await readRecording(files);
    const mine = ++this.switching;
    if (this.working()) this.stop();
    await this.analysed();
    if (mine !== this.switching) return;
    this.set({ playback: { name: recording.name } });
    await this.letGo();
    if (mine !== this.switching) return;
    const inv = this.inventory;
    const key = recordingKey(recording);
    const before = [...inv.visits.values()].find((v) => v.recording === key);
    if (before) inv.enter(before);
    else inv.beginVisit(null, { recording: key, name: recording.name });
    this.clearView();
    // no owner: its clock is that of the radio it was recorded with
    this.spawn("recording", "recording", RADIOS.recording.worker(), { type: "open", vendorId: 0, productId: 0, serial: "", recording }, "");
    this.setRadio("recording", { name: recording.name });
  }

  /** Back to the radios, and to the visit they are in. */
  async closeRecording() {
    if (!this.snap.playback) return;
    const mine = ++this.switching;
    if (this.working()) this.stop();
    await this.analysed();
    if (mine !== this.switching) return;
    await this.letGo();
    if (mine !== this.switching) return;
    this.set({ playback: null });
    this.settleVisit(true);
    if (isDemo()) this.attachDemo();
    else if (this.snap.usbSupported) await this.reopen();
  }

  /** Closes all radios, each once it has finished with its device: one cut off in the middle of a transfer may hang. */
  private letGo(): Promise<void> {
    return (this.leaving ??= this.closeAll().finally(() => (this.leaving = null)));
  }

  private async closeAll() {
    this.devices.clear();
    await this.close([...this.workers.keys()]);
  }

  private async close(radios: RadioId[]) {
    await Promise.all(
      radios.map(
        (id) =>
          new Promise<void>((r) => {
            this.closing.set(id, r);
            this.toRadio(id, { type: "close" });
            setTimeout(r, CLOSE_TIMEOUT_MS);
          }),
      ),
    );
    for (const id of radios) {
      this.closing.delete(id);
      this.detach(id);
    }
  }

  private spawn(id: RadioId, kind: RadioKind, radio: Worker, open: ToRadio, owner: string) {
    const analysis = new Worker(new URL("./radio/analysis.worker.ts", import.meta.url), { type: "module" });
    this.workers.set(id, { kind, radio, analysis, owner });
    radio.onmessage = (e: MessageEvent<FromRadio>) => this.onRadio(id, e.data);
    analysis.onmessage = (e: MessageEvent<FromAnalysis>) => this.onAnalysis(id, e.data);
    // a worker that fails to load or throws outside its own handlers would otherwise leave the radio "connecting"
    // (or silently not recognising) for good
    const failed = (what: string) => (e: ErrorEvent) => {
      if (this.workers.get(id)?.radio === radio) this.setRadio(id, { status: "error", error: `${what}: ${e.message || "failed to load"}` });
    };
    radio.onerror = failed("radio worker");
    analysis.onerror = failed("analysis worker");
    this.set({ radios: { ...this.snap.radios, [id]: newRadio(id, kind, owner) } });
    this.toRadio(id, open);
    // opening takes a few seconds (RTL-SDR retries for a while when the page before still holds it); a radio that
    // has not answered by then is not going to
    setTimeout(() => {
      if (this.workers.get(id)?.radio === radio && this.snap.radios[id]?.status === "connecting") this.setRadio(id, { status: "error", error: "no answer" });
    }, CONNECT_TIMEOUT_MS);
  }

  private detach(id: RadioId) {
    const w = this.workers.get(id);
    if (!w) return;
    w.radio.terminate();
    w.analysis.terminate();
    w.identifier?.terminate();
    this.workers.delete(id);
    for (const [n, a] of this.analyzing) if (a.radio === id) this.analyzing.delete(n);
    // a recording under way would say "Recording…" for ever, and no other could start
    for (const [n, rec] of this.iqRecordings) {
      if (rec.radio !== id) continue;
      this.iqRecordings.delete(n);
      const r = this.snap.recording;
      if ("kind" in rec) this.keptKinds.delete(rec.kind);
      if ("key" in rec && r?.state === "recording" && r.key === rec.key) this.set({ recording: { ...r, state: "failed", error: tr("the radio was disconnected") } });
    }
    this.looks.delete(id);
    this.dropJobs(id);
    const { [id]: _gone, ...rest } = this.snap.radios;
    this.set({ radios: rest });
    // what it was doing ends with it; what it heard stays, as when the session is stopped
    const s = this.snap;
    if (s.listening?.radio === id) {
      this.endSound();
      this.set({ listening: null });
      void this.silence();
    }
    if (s.watching?.radio === id) this.set({ watching: null });
    if (s.picturing?.radio === id) this.set({ picturing: null });
    if (s.tracking?.radio === id) {
      void this.keepSky(s.tracking);
      this.set({ tracking: null });
    }
    if (s.sensing?.radio === id) {
      void this.keepDevices(s.sensing);
      this.set({ sensing: null });
    }
    if (s.aprs?.radio === id) {
      void this.keepAprs(s.aprs);
      this.set({ aprs: null });
    }
    if (s.dmr?.radio === id) {
      void this.keepDmr(s.dmr);
      this.set({ dmr: null });
    }
    if (s.sonde?.radio === id) {
      void this.keepSonde(s.sonde);
      this.set({ sonde: null });
    }
    if (s.meteor?.radio === id) {
      void this.keepMeteor(s.meteor);
      this.set({ meteor: null });
    }
    if (s.geosat?.radio === id) {
      this.keepGeosat(s.geosat);
      this.set({ geosat: null });
    }
    if (s.vdl2?.radio === id) this.set({ vdl2Heard: s.vdl2, vdl2: null });
    if (s.acars?.radio === id) this.set({ acars: null });
    if (s.hfdl?.radio === id) this.set({ hfdl: null });
    if (s.aero?.radio === id) this.set({ aero: null });
    if (s.timecode?.radio === id) this.set({ timecode: null });
    if (s.navtex?.radio === id) {
      void this.keepNavtex(s.navtex);
      this.set({ navtex: null });
    }
    if (s.safetynet?.radio === id) {
      void this.keepSafetynet(s.safetynet);
      this.set({ safetynet: null });
    }
    if (s.fax?.radio === id) {
      this.keepFax(s.fax);
      this.set({ fax: null });
    }
    if (s.hams?.radio === id) {
      void this.keepHams(s.hams);
      this.set({ hams: null });
    }
    if (s.sstv?.radio === id) {
      void this.keepSstv(s.sstv);
      this.set({ sstv: null });
    }
    if (s.dsc?.radio === id) {
      void this.keepDsc(s.dsc);
      this.set({ dsc: null });
    }
    if (s.sarsat?.radio === id) {
      void this.keepSarsat(s.sarsat);
      this.set({ sarsat: null });
    }
    if (s.trails?.radio === id) {
      void this.keepTrails(s.trails);
      this.set({ trails: null });
    }
    if (s.hydrogen?.radio === id) {
      void this.keepHydrogen(s.hydrogen);
      this.set({ hydrogen: null });
    }
    if (s.galileo?.radio === id) {
      void this.keepGalileo(s.galileo);
      this.set({ galileo: null });
    }
    if (s.ais?.radio === id) {
      void this.keepAis(s.ais);
      this.set({ ais: null });
    }
    if (!this.workers.size && this.snap.scanning) this.stop();
  }

  private toRadio(id: RadioId, m: ToRadio, transfer: Transferable[] = []) {
    this.workers.get(id)?.radio.postMessage(m, transfer);
  }

  private toAnalysis(id: RadioId, m: ToAnalysis, transfer: Transferable[] = []) {
    this.workers.get(id)?.analysis.postMessage(m, transfer);
  }

  // ---------- listening sessions (visits.ts) ----------

  /** A radio sweeps, plays or decodes. */
  working(): boolean {
    return this.snap.scanning || [...this.workers.keys()].some((id) => this.busyWith(id) !== null);
  }

  /** Whether the app is still where (and when) the current visit was: if not, goes to the one that fits or begins
   *  another. Never under the user's hands: while a radio works or signals are on the list, the next scan decides
   *  (`now`). */
  private settleVisit(now = false) {
    if (this.snap.playback || this.working()) return;
    // what the captures of this visit find still goes on its cards
    if (!now && this.analysing()) return;
    if (!now && Object.values(this.snap.radios).some((r) => r.signals.length > 0)) return;
    const inv = this.inventory;
    const { here } = this;
    const t = Date.now();
    const { v, blank } = this.visitNow();
    if (v && v === inv.visit) {
      if (blank) void inv.updateVisit(v, { start: t, last: t, place: here ? { ...here } : v.place });
      else if (here && !v.place) void inv.updateVisit(v, { place: { ...here } });
      return;
    }
    if (v) inv.enter(v);
    else inv.beginVisit(here);
    this.clearView();
  }

  /** The visit the app is in by place and time: the current one, an earlier one that fits, or null for a new one.
   *  `blank`: the current one has nothing in it yet. */
  private visitNow(): { v: Visit | null; blank: boolean } {
    const inv = this.inventory;
    const visits = [...inv.visits.values()];
    // after a recording: as if it had not been there
    const current = inv.visit?.recording !== undefined ? latestOnAir(visits) : inv.visit;
    const blank = current !== null && !inv.heardIn(current.id);
    return { v: visitFor(visits, current, this.here, Date.now(), blank), blank };
  }

  /** Whether captures of the current visit are being analysed, or what they found written down. */
  private analysing(): boolean {
    const here = this.inventory.visit?.id;
    return this.applying > 0 || [...this.analyzing.values()].some((a) => a.visit === here);
  }

  /** Waits a little for the captures of the current visit: what they find belongs to it, and after a switch it would
   *  be dropped. */
  private async analysed(ms = 3000) {
    const end = Date.now() + ms;
    while (this.analysing() && Date.now() < end) await new Promise((r) => setTimeout(r, 100));
  }

  private switching = 0;

  /** The user begins a visit, or goes back to an earlier one; a scan under way goes on in it. */
  async switchVisit(id: number | null) {
    const v = id !== null ? this.inventory.visits.get(id) : null;
    // a recording's goes on when the recording is opened
    if (v === undefined || v?.recording !== undefined || v === this.inventory.visit) return;
    await this.closeRecording();
    if (v === this.inventory.visit) return;
    const scanning = this.snap.scanning;
    // what is heard so far is saved to the visit it was heard in
    if (this.working()) this.stop();
    const mine = ++this.switching;
    await this.analysed();
    // the user chose another one meanwhile
    if (mine !== this.switching || v === this.inventory.visit) return;
    if (v) this.inventory.enter(v);
    else this.inventory.beginVisit(this.here);
    void this.inventory.updateVisit(this.inventory.visit!, { opened: Date.now() });
    this.clearView();
    if (scanning) void this.start();
  }

  async renameVisit(id: number, name: string) {
    const v = this.inventory.visits.get(id);
    if (!v) return;
    await this.inventory.updateVisit(v, { name: name.trim() || undefined });
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** Deletes an earlier visit with everything heard in it. */
  async deleteVisit(id: number) {
    if (id === this.inventory.visit?.id) return;
    await this.inventory.deleteVisit(id);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** Clears what the radios show of the visit before. */
  private clearView() {
    this.dropJobs();
    // captures on their way from the visit before are not analysed in this one
    this.sent.clear();
    this.heard.clear();
    this.tried.clear();
    this.lteTried.clear();
    this.devicesBase.clear();
    this.aprsBase.clear();
    this.aisBase = undefined;
    this.aisLogged.clear();
    this.signedLogged.clear();
    this.freshLook();
    for (const r of Object.values(this.snap.radios)) {
      this.setRadio(r.id, { signals: [], held: [], row: undefined, lines: [], mean: undefined, max: undefined, floor: undefined, sweeps: 0, progress: 0 });
      // the detector starts over too: a scan of the same range would go on from the sweeps it has
      if (r.grid) {
        this.toAnalysis(r.id, { type: "grid", grid: r.grid, capacity: RADIOS[r.kind].sweep.detectorSweeps, minSweeps: RADIOS[r.kind].sweep.minSweeps });
        void this.loadFingerprint(r.id);
      }
    }
    this.set({ skyHeard: null, vdl2Heard: null, inventoryVersion: this.snap.inventoryVersion + 1 });
    this.updateRegion();
  }

  // ---------- which radio does what ----------

  /** What holds a radio instead of the sweep, if anything. */
  busyWith(id: RadioId): Feature | null {
    const s = this.snap;
    if (s.listening?.radio === id) return "listen";
    if (s.watching?.radio === id) return "tv";
    if (s.picturing?.radio === id) return s.picturing.fm ? "camera" : "picture";
    if (s.tracking?.radio === id) return "track";
    if (s.sensing?.radio === id) return "sense";
    if (s.aprs?.radio === id) return "aprs";
    if (s.dmr?.radio === id) return "dmr";
    if (s.sonde?.radio === id) return "sonde";
    if (s.meteor?.radio === id) return "meteor";
    if (s.geosat?.radio === id) return "geosat";
    if (s.vdl2?.radio === id) return "vdl2";
    if (s.acars?.radio === id) return "acars";
    if (s.hfdl?.radio === id) return "hfdl";
    if (s.aero?.radio === id) return "aero";
    if (s.timecode?.radio === id) return "timecode";
    if (s.navtex?.radio === id) return "navtex";
    if (s.safetynet?.radio === id) return "safetynet";
    if (s.fax?.radio === id) return "fax";
    if (s.hams?.radio === id) return "hams";
    if (s.sstv?.radio === id) return "sstv";
    if (s.dsc?.radio === id) return "dsc";
    if (s.sarsat?.radio === id) return "sarsat";
    if (s.trails?.radio === id) return "trails";
    if (s.hydrogen?.radio === id) return "hydrogen";
    if (s.galileo?.radio === id) return "galileo";
    if (s.ais?.radio === id) return "ais";
    return null;
  }

  /** Radios that can do `f` at `hz` (on a signal `widthHz` wide), best first: free ones before busy ones, then the one
   *  whose sweep is missed least. */
  radiosFor(f: Feature, hz: number, widthHz = 0): RadioId[] {
    // a radio tunes to a signal on the edge of its range; a recording has only what is inside
    const half = (r: RadioState) => (RADIOS[r.kind].file ? widthHz / 2 : 0);
    return Object.values(this.snap.radios)
      .filter((r) => this.workers.has(r.id) && r.status !== "connecting" && does(r.kind, f, widthHz) && reaches(r, hz - half(r)) && reaches(r, hz + half(r)))
      .sort(
        (a, b) =>
          Number(this.busyWith(a.id) !== null) - Number(this.busyWith(b.id) !== null) ||
          Number(a.status === "error") - Number(b.status === "error") ||
          RADIOS[a.kind].sweep.spareOrder - RADIOS[b.kind].sweep.spareOrder,
      )
      .map((r) => r.id);
  }

  /** Some connected radio can do `f` at `hz`. */
  canDo(f: Feature, hz: number, widthHz = 0): boolean {
    return this.radiosFor(f, hz, widthHz).length > 0;
  }

  /** Why no connected radio can do `f` (nor `or`) at `hz`, in words for a greyed-out button; null when one can. */
  whyNot(f: Feature, hz: number, widthHz = 0, or: Feature = f): string | null {
    if (this.canDo(f, hz, widthHz) || this.canDo(or, hz, widthHz)) return null;
    const radios = Object.values(this.snap.radios);
    if (!radios.length) return tr("Connect a radio first.");
    if (radios.every((r) => r.status === "connecting")) return tr("The radio is still connecting.");
    if (this.snap.playback) return tr("{freq} is outside the recording.", { freq: formatFreq(hz) });
    const able = (k: RadioKind) => does(k, f, widthHz) || does(k, or, widthHz);
    if (!radios.some((r) => able(r.kind))) {
      const kinds = RADIO_KINDS.filter((k) => !RADIOS[k].file && able(k)).map((k) => RADIOS[k].name);
      return tr("The connected radios can't do this yet. It needs {radios}.", { radios: new Intl.ListFormat(locale(), { type: "disjunction" }).format(kinds) });
    }
    return tr("{freq} is outside what the connected radios receive.", { freq: formatFreq(hz) });
  }

  /** A radio for a session at `hz`, freed of everything else (captures, other sessions); the one the session
   *  already runs on stays if it reaches `hz`. Null if no radio can. */
  private takeRadio(f: Feature, hz: number, current?: RadioId, widthHz = 0): RadioId | null {
    const all = this.radiosFor(f, hz, widthHz);
    const id = current && all.includes(current) ? current : all[0];
    if (!id) return null;
    this.settleVisit();
    this.dropJobs(id);
    if (this.snap.listening?.radio === id && f !== "listen" && f !== "airband") void this.endListening();
    if (this.snap.watching?.radio === id && f !== "tv" && f !== "dvbt" && f !== "dvbs") this.endWatching();
    if (this.snap.picturing?.radio === id && f !== "picture" && f !== "camera") this.endPicture();
    if (this.snap.tracking?.radio === id && f !== "track") this.endTracking();
    if (this.snap.sensing?.radio === id && f !== "sense") this.endSensing();
    if (this.snap.aprs?.radio === id && f !== "aprs") this.endAprs();
    if (this.snap.dmr?.radio === id && f !== "dmr") this.endDmr();
    if (this.snap.sonde?.radio === id && f !== "sonde") this.endSonde();
    if (this.snap.meteor?.radio === id && f !== "meteor") this.endMeteor();
    if (this.snap.geosat?.radio === id && f !== "geosat") this.endGeosat();
    if (this.snap.vdl2?.radio === id && f !== "vdl2") this.endVdl2();
    if (this.snap.acars?.radio === id && f !== "acars") this.endAcars();
    if (this.snap.hfdl?.radio === id && f !== "hfdl") this.endHfdl();
    if (this.snap.aero?.radio === id && f !== "aero") this.endAero();
    if (this.snap.timecode?.radio === id && f !== "timecode") this.endTimecode();
    if (this.snap.navtex?.radio === id && f !== "navtex") this.endNavtex();
    if (this.snap.safetynet?.radio === id && f !== "safetynet") this.endSafetynet();
    if (this.snap.fax?.radio === id && f !== "fax") this.endFax();
    if (this.snap.hams?.radio === id && f !== "hams") this.endHams();
    if (this.snap.sstv?.radio === id && f !== "sstv") this.endSstv();
    if (this.snap.dsc?.radio === id && f !== "dsc") this.endDsc();
    if (this.snap.sarsat?.radio === id && f !== "sarsat") this.endSarsat();
    if (this.snap.trails?.radio === id && f !== "trails") this.endTrails();
    if (this.snap.hydrogen?.radio === id && f !== "hydrogen") this.endHydrogen();
    if (this.snap.galileo?.radio === id && f !== "galileo") this.endGalileo();
    if (this.snap.ais?.radio === id && f !== "ais") this.endAis();
    return id;
  }

  /** A session ended on a radio: it goes back to the sweep, or first to the signals still waiting. */
  private freed(id: RadioId | undefined) {
    if (id) setTimeout(() => this.beginRound(id, true), 0);
  }

  private onRadio(id: RadioId, m: FromRadio) {
    const r = this.snap.radios[id];
    if (!r) return;
    const kind = r.kind;
    // an error stays on the radio's line until it works again, not for good: a stall it recovered from or a
    // failed capture would otherwise hide that it plays or decodes now
    if (r.status === "error" && alive(m)) this.setRadio(id, { status: "ready", error: undefined });
    const kinds = kindsHeard(m);
    if (this.keepsFirst(id)) for (const kind of kinds) this.keepLastFor(id, kind);
    this.announce(kinds, this.sessionHz(id));
    switch (m.type) {
      case "opened":
        this.setRadio(id, { status: "ready", name: radioName(id, m.name), detail: m.detail, minHz: m.minHz, maxHz: m.maxHz, gap: m.gap, lna: m.lna });
        // its clock as measured before, from the first sweep on
        this.sendClock(id, r.clock);
        if (this.snap.scanning) this.toRadio(id, { type: "scan", settings: this.sweepSettings() });
        // whoever opens a recording wants to hear it
        else if (this.snap.playback) void this.start();
        break;
      case "grid": {
        // the sweep started again on the same range (after a stop, say): what was measured and detected still fits
        if (r.grid && sameGrid(r.grid, m.grid)) break;
        delete this.recordings[id]; // a fingerprint only fits the grid it was recorded on
        this.freshLook(id);
        // another range: the picture moves onto it rather than going blank, and the signals stay listed until the
        // first analysis on the new grid (recognised ones longer, see `held`)
        const from = r.grid;
        const move = (row?: Float32Array) => (row && from ? regrid(row, from, m.grid) : undefined);
        this.setRadio(id, {
          grid: m.grid,
          row: move(r.row),
          lines: from ? r.lines.map((l) => regrid(l, from, m.grid)) : [],
          mean: move(r.mean),
          max: move(r.max),
          floor: move(r.floor),
          sweeps: 0,
          progress: 0,
          recording: undefined,
          fingerprint: undefined,
        });
        this.toAnalysis(id, { type: "grid", grid: m.grid, capacity: RADIOS[kind].sweep.detectorSweeps, minSweeps: RADIOS[kind].sweep.minSweeps });
        void this.loadFingerprint(id);
        break;
      }
      case "row": {
        // a software sweep's preview holds the steps done so far: the rest of the band keeps what was there before
        const row = m.partial ? overlay(r.row, m.row, 0, m.row.length) : m.row;
        const patch: Partial<RadioState> = { row, status: "scanning", error: undefined, live: undefined, ...this.line(id, row) };
        if (m.partial) {
          patch.progress = m.progress ?? 0;
          patch.atHz = m.atHz;
        } else {
          // a partial row's time is how long the sweep has run so far, not how long a sweep takes
          patch.sweepMs = m.sweepMs;
          patch.progress = 0;
          patch.sweeps = m.sweep;
          patch.mbps = m.mbps;
          // rows recorded without the antenna go to the fingerprint, not to the detector or the inventory
          if (this.recordings[id]) this.addToFingerprint(id, m.row);
          else {
            patch.look = this.lookedOnce(id, kind);
            this.toAnalysis(id, { type: "row", row: m.row.slice() });
          }
        }
        this.setRadio(id, patch);
        break;
      }
      case "live": {
        // what the radio receives while it does not sweep: the map and the waterfall go on there
        if (!r.grid) break;
        const row = overlay(r.row, m.values, m.start, r.grid.bins);
        const lo = r.grid.startHz + m.start * r.grid.binHz;
        this.setRadio(id, { row, live: { lo, hi: lo + m.values.length * r.grid.binHz, at: Date.now() }, ...this.line(id, row) });
        break;
      }
      case "stopped":
        this.setRadio(id, { status: r.status === "error" ? "error" : "ready" });
        break;
      case "error":
        this.setRadio(id, { status: "error", error: m.message });
        break;
      case "closed":
        this.closing.get(id)?.();
        break;
      case "antennaPower":
        this.setRadio(id, { antennaPower: m.on });
        break;
      case "capture": {
        const rec = this.iqRecordings.get(m.id);
        if (rec) {
          this.iqRecordings.delete(m.id);
          this.recorded(rec, m);
          break;
        }
        const job = this.sent.get(m.id);
        this.sent.delete(m.id);
        // the radio's own demodulator found no DVB-T on the channel
        if (m.dvbt && !m.dvbt.tps) {
          this.noDvbt.set(m.centerHz, Date.now());
          this.captureDone(id, m.id);
          break;
        }
        // a pulse capture is a list of pulses, not IQ, and this one a transport stream
        if (import.meta.env.DEV && !job?.pulses && !m.dvbt) {
          this.dumps.push({ name: `${Math.round(m.centerHz / 1e3)}kHz_${m.sampleRate}sps_${m.id}.cs8`, cs8: m.cs8.slice(0) });
          if (this.dumps.length > 6) this.dumps.shift();
        }
        if (job) {
          // what it is made of is of use again if a decoder reads something new in it
          const back = this.keepsFirst(id) && !job.pulses && !m.dvbt;
          this.analyzing.set(m.id, { radio: id, keys: job.targets.flatMap(keysOf), at: Date.now(), visit: this.inventory.visit?.id, ppm: m.ppm ?? 0, capture: { sampleRate: m.sampleRate, centerHz: m.centerHz, end: Date.now(), targets: job.targets } });
          this.identifierOf(id)?.postMessage(
            { type: "identify", id: m.id, cs8: m.cs8, sampleRate: m.sampleRate, centerHz: m.centerHz, targets: job.targets, pulses: job.pulses, warningsHz: job.warningsHz, dvbt: m.dvbt, back } satisfies ToAnalysis,
            [m.cs8],
          );
        }
        this.captureDone(id, m.id);
        break;
      }
      case "captureFailed": {
        const rec = this.iqRecordings.get(m.id);
        if (rec) {
          this.iqRecordings.delete(m.id);
          if ("kind" in rec) this.keptKinds.delete(rec.kind);
          else if ("key" in rec && this.snap.recording) this.set({ recording: { ...this.snap.recording, state: "failed", error: m.message } });
          break;
        }
        this.sent.delete(m.id);
        this.captureDone(id, m.id);
        break;
      }
      case "listening":
        // only this radio's listening (another radio may have taken it over meanwhile)
        if (this.snap.listening?.radio !== id) break;
        if (m.freqHz === null) {
          this.endSound();
          this.set({ listening: null });
          void this.silence();
          this.freed(id);
        } else {
          this.set({ listening: { ...this.snap.listening, live: true } });
        }
        break;
      case "audio":
        if (this.snap.listening?.radio !== id) break;
        this.sounds(m.samples, m.rate, m.channels ?? 1);
        break;
      case "codedSound":
        if (this.snap.listening?.radio === id && this.snap.listening.settings.drmId === m.id) this.elementSound.push(m.bytes, m.lens, m.codec);
        break;
      case "watching":
        if (this.snap.watching?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ watching: null });
          this.freed(id);
        } else {
          this.set({ watching: { ...this.snap.watching, live: true } });
        }
        break;
      case "tvStatus": {
        const w = this.snap.watching;
        if (w?.radio !== id) break;
        this.set({ watching: { ...w, status: m.status, decodeMs: m.decodeMs, frameMs: m.frameMs, workers: m.workers } });
        break;
      }
      case "tvGuide":
        if (this.snap.watching?.radio !== id || !this.inventory.visit) break;
        void this.inventory.addGuide(m.news).then(() => this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 }));
        break;
      case "tvVideo":
      case "tvAudio":
      case "tvCoded":
      case "tvPages":
      case "tvCues":
        if (this.snap.watching?.radio === id) for (const f of this.tvSinks) f(m);
        break;
      case "picturing":
        if (this.snap.picturing?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ picturing: null });
          this.freed(id);
        } else {
          this.set({ picturing: { ...this.snap.picturing, live: true } });
        }
        break;
      case "pictureStatus": {
        const p = this.snap.picturing;
        if (p?.radio === id) this.set({ picturing: { ...p, status: m.status, dropped: m.dropped } });
        break;
      }
      case "pictureFrame":
      case "pictureSound":
        if (this.snap.picturing?.radio === id) for (const f of this.pictureSinks) f(m);
        break;
      case "tracking":
        if (this.snap.tracking?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepSky(this.snap.tracking);
          this.set({ tracking: null });
          this.freed(id);
        } else {
          this.set({ tracking: { ...this.snap.tracking, live: true } });
        }
        break;
      case "sensing":
        if (this.snap.sensing?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepDevices(this.snap.sensing);
          this.set({ sensing: null });
          this.freed(id);
        } else {
          this.set({ sensing: { ...this.snap.sensing, live: true } });
        }
        break;
      case "vdl2Listening":
        if (this.snap.vdl2?.radio !== id) break;
        if (!m.on) {
          this.set({ vdl2Heard: this.snap.vdl2, vdl2: null });
          this.freed(id);
        } else {
          this.set({ vdl2: { ...this.snap.vdl2, live: true, startedAt: Date.now() } });
        }
        break;
      case "vdl2": {
        const v = this.snap.vdl2;
        if (v?.radio !== id) break;
        // a new aircraft in the journal once it is named (registration or flight)
        for (const st of m.summary.stations) {
          if (st.kind !== "aircraft" || !(st.reg || st.flight)) continue;
          const had = v.summary?.stations.find((x) => x.addr === st.addr);
          if (had && (had.reg || had.flight)) continue;
          const name = [st.reg, st.flight].filter(Boolean).join(", ");
          void this.log({ at: Date.now(), kind: "aircraft", count: 1, detail: `VDL2: ${name}`, family: "aviation" });
        }
        this.set({ vdl2: { ...v, summary: m.summary, seconds: m.seconds } });
        break;
      }
      case "acarsListening":
        if (this.snap.acars?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ acars: null });
          this.freed(id);
        } else {
          this.set({ acars: { ...this.snap.acars, live: true, startedAt: Date.now() } });
        }
        break;
      case "acars": {
        const a = this.snap.acars;
        if (a?.radio !== id) break;
        // the summary keeps the last hundred: only what came since the one before
        const news = m.summary.count > a.count ? m.summary.messages.slice(a.count - m.summary.count) : [];
        this.set({ acars: { ...a, count: m.summary.count, seconds: m.seconds } });
        if (news.length) void this.keepAcars(news, a.startedAt);
        break;
      }
      case "hfdlListening":
        if (this.snap.hfdl?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ hfdl: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.hfdl.freqHz) {
          this.set({ hfdl: { ...this.snap.hfdl, live: true, startedAt: Date.now() } });
        }
        break;
      case "hfdl": {
        const h = this.snap.hfdl;
        // a last word from the stop before may still come
        if (h?.radio !== id || !h.live || m.freqHz !== h.freqHz) break;
        const news = m.summary.bursts - h.bursts;
        const next = { ...h, bursts: m.summary.bursts, heardS: news > 0 ? m.seconds : h.heardS, seconds: m.seconds };
        if (news > 0) void this.keepHfdl(m.summary, h.startedAt, news);
        if (h.stops.length > 1 && next.seconds - next.heardS > HFDL_QUIET_S) this.nextHfdlStop(next);
        else this.set({ hfdl: next });
        break;
      }
      case "aeroListening":
        if (this.snap.aero?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ aero: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.aero.freqHz) {
          this.set({ aero: { ...this.snap.aero, live: true, startedAt: Date.now() } });
        }
        break;
      case "aero": {
        const a = this.snap.aero;
        // a last word from the stop before may still come
        if (a?.radio !== id || !a.live || m.freqHz !== a.freqHz) break;
        const on = m.summary.on_air.length > 0;
        const next = { ...a, summary: m.summary, seconds: m.seconds, heardS: on ? m.seconds : a.heardS, totalS: on ? 0 : a.totalS + Math.max(0, m.seconds - a.seconds) };
        if (m.summary.news !== a.summary.news || m.summary.satellite_deg !== a.summary.satellite_deg) void this.keepAero(m.summary, a.startedAt);
        if (a.stops.length > 1 && next.seconds - next.heardS > AERO_QUIET_S) this.nextAeroStop(next);
        else this.set({ aero: next });
        break;
      }
      case "timecodeListening":
        if (this.snap.timecode?.radio !== id) break;
        if (m.freqHz === null) {
          this.set({ timecode: null });
          this.freed(id);
        } else {
          this.set({ timecode: { ...this.snap.timecode, live: true, startedAt: Date.now() } });
        }
        break;
      case "timecode": {
        const t = this.snap.timecode;
        if (t?.radio !== id) break;
        const count = (x: TimecodeSummary) => x.stations.reduce((n, s) => n + s.count, 0);
        this.set({ timecode: { ...t, summary: m.summary, seconds: m.seconds } });
        if (count(m.summary) > count(t.summary)) void this.keepTimecode(m.summary, t.startedAt);
        break;
      }
      case "navtexListening":
        if (this.snap.navtex?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepNavtex(this.snap.navtex);
          this.set({ navtex: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.navtex.freqHz) {
          this.set({ navtex: { ...this.snap.navtex, live: true, startedAt: Date.now() } });
        }
        break;
      case "navtex": {
        const n = this.snap.navtex;
        // a last word from the stop before may still come
        if (n?.radio !== id || !n.live || m.freqHz !== n.freqHz) break;
        const next = { ...n, summary: m.summary, seconds: m.seconds, heardS: m.summary.on_air.length ? m.seconds : n.heardS };
        this.set({ navtex: next });
        const ended = (s: NavtexSummary) => s.messages.filter((x) => !x.open).length;
        // each message as it ends, and one that is still coming now and then
        if (ended(m.summary) !== ended(n.summary) || Date.now() - this.navtexSavedAt > 15_000) void this.keepNavtex(next);
        if (n.stops.length > 1 && next.seconds - next.heardS > NAVTEX_QUIET_S) this.nextNavtexStop(next);
        break;
      }
      case "safetynetListening":
        if (this.snap.safetynet?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepSafetynet(this.snap.safetynet);
          this.set({ safetynet: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.safetynet.freqHz) {
          this.set({ safetynet: { ...this.snap.safetynet, live: true, startedAt: Date.now() } });
        }
        break;
      case "safetynet": {
        const n = this.snap.safetynet;
        // a last word from the stop before may still come
        if (n?.radio !== id || !n.live || m.freqHz !== n.freqHz) break;
        const on = m.summary.on_air.length > 0;
        const next = { ...n, summary: m.summary, seconds: m.seconds, heardS: on ? m.seconds : n.heardS, totalS: on ? 0 : n.totalS + Math.max(0, m.seconds - n.seconds) };
        this.set({ safetynet: next });
        // each message as it is complete, and what is still coming now and then
        const whole = (s: SafetynetSummary) => s.messages.filter((x) => x.whole).length;
        if (whole(m.summary) !== whole(n.summary) || Date.now() - this.safetynetSavedAt > 15_000) void this.keepSafetynet(next);
        if (n.stops.length > 1 && next.seconds - next.heardS > SAFETYNET_QUIET_S) this.nextSafetynetStop(next);
        break;
      }
      case "faxListening":
        if (this.snap.fax?.radio !== id) break;
        if (m.freqHz === null) {
          this.keepFax(this.snap.fax);
          this.set({ fax: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.fax.freqHz) {
          this.set({ fax: { ...this.snap.fax, live: true, startedAt: Date.now() } });
        }
        break;
      case "fax": {
        const f = this.snap.fax;
        // a last word from the stop before may still come
        if (f?.radio !== id || !f.live || m.freqHz !== f.freqHz) break;
        const images = new Map(f.images);
        for (const i of m.images) images.set(i.id, i);
        const next = { ...f, summary: m.summary, images, seconds: m.seconds, heardS: m.summary.on_air.length ? m.seconds : f.heardS };
        this.set({ fax: next });
        const over = m.images.filter((i) => !m.summary.pictures.find((p) => p.id === i.id)?.open).map((i) => i.id);
        // each chart as it ends, and one that is still coming now and then
        if (over.length) this.keepFax(next, over);
        else if (Date.now() - this.faxSavedAt > 60_000) this.keepFax(next);
        if (f.stops.length > 1 && next.seconds - next.heardS > faxQuietS(m.summary)) this.nextFaxStop(next);
        break;
      }
      case "hamsListening":
        if (this.snap.hams?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepHams(this.snap.hams);
          this.set({ hams: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.hams.freqHz) {
          this.set({ hams: { ...this.snap.hams, live: true, startedAt: Date.now() } });
        }
        break;
      case "hams": {
        const h = this.snap.hams;
        // a last word from the band before may still come
        if (h?.radio !== id || !h.live || m.freqHz !== h.freqHz) break;
        const next = { ...h, summary: m.summary, seconds: m.seconds };
        this.set({ hams: next });
        if (m.summary.read !== h.summary.read) void this.keepHams(next);
        if (h.stops.length > 1 && hadItsTurn(h.startedAt, Date.now())) this.nextHamsStop(next);
        break;
      }
      case "sstvListening":
        if (this.snap.sstv?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepSstv(this.snap.sstv);
          this.set({ sstv: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.sstv.freqHz) {
          this.set({ sstv: { ...this.snap.sstv, live: true, startedAt: Date.now() } });
        }
        break;
      case "sstv": {
        const v = this.snap.sstv;
        // a last word from the band before may still come
        if (v?.radio !== id || !v.live || m.freqHz !== v.freqHz) break;
        const { pictures } = m.summary;
        const drawn: SstvSession["drawn"] = { ...v.drawn, ...Object.fromEntries(m.drawn.map((d) => [d.id, d.picture])) };
        const next: SstvSession = {
          ...v,
          summary: m.summary,
          drawn: Object.fromEntries(pictures.filter((p) => p.id in drawn).map((p) => [p.id, drawn[p.id]])),
          seconds: m.seconds,
          heardS: pictures.some((p) => !p.over) ? m.seconds : v.heardS,
        };
        this.set({ sstv: next });
        // each as it ends, and one that is still coming now and then
        const ended = m.drawn.filter((d) => pictures.find((p) => p.id === d.id)?.over).map((d) => d.id);
        if (ended.length) void this.keepSstv(next, ended);
        if (Date.now() - this.sstvSavedAt > 20_000) void this.keepSstv(next);
        if (v.stops.length > 1 && next.seconds - next.heardS > SSTV_QUIET_S) this.nextSstvStop(next);
        break;
      }
      case "dscListening":
        if (this.snap.dsc?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepDsc(this.snap.dsc);
          this.set({ dsc: null });
          this.freed(id);
        } else if (m.freqHz === this.snap.dsc.freqHz) {
          this.set({ dsc: { ...this.snap.dsc, live: true, startedAt: Date.now() } });
        }
        break;
      case "dsc": {
        const d = this.snap.dsc;
        // the last word of the band before may still be on its way
        if (d?.radio !== id || d.freqHz !== m.freqHz) break;
        const next = { ...d, summary: m.summary, seconds: m.seconds };
        this.set({ dsc: next });
        const fresh = m.summary.calls.filter((c) => !d.summary.calls.some((o) => o.at_s === c.at_s && o.hz === c.hz));
        for (const c of fresh) this.tell(dscAlerts([c]), undefined, c.hz);
        if (fresh.length) void this.keepDsc(next);
        break;
      }
      case "sarsatListening":
        if (this.snap.sarsat?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepSarsat(this.snap.sarsat);
          this.set({ sarsat: null });
          this.freed(id);
        } else {
          this.set({ sarsat: { ...this.snap.sarsat, live: true, startedAt: Date.now() } });
        }
        break;
      case "sarsat": {
        const b = this.snap.sarsat;
        if (b?.radio !== id) break;
        const next = { ...b, summary: m.summary, seconds: m.seconds };
        this.set({ sarsat: next });
        // one is too rare to lose
        if (m.summary.bursts > b.summary.bursts) void this.keepSarsat(next);
        break;
      }
      case "trailsListening":
        if (this.snap.trails?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepTrails(this.snap.trails);
          this.set({ trails: null });
          this.freed(id);
        } else {
          // the stream begins, or begins anew
          this.set({ trails: { ...this.snap.trails, live: true, seconds: 0, savedS: 0, times: new Map() } });
        }
        break;
      case "trails": {
        const t = this.snap.trails;
        const visit = this.inventory.visit;
        if (t?.radio !== id || !visit) break;
        const now = Date.now();
        for (const e of m.news.echoes) t.times.set(e.at_s, Math.round(now - (m.seconds - e.at_s) * 1000));
        // another session of the user's may have been opened meanwhile
        const heard = addTrails(t.visit === visit.id ? t.heard : visit.trails, t.freqHz, m.news, Math.max(0, m.seconds - t.seconds), now, (s) => t.times.get(s) ?? NaN);
        const next = { ...t, visit: visit.id, heard, seconds: m.seconds, hearing: m.hearing, strip: longer(t.strip, m.strip) };
        const save = m.news.echoes.length + m.news.gone.length > 0 || m.seconds - t.savedS >= 60;
        if (save) next.savedS = m.seconds;
        this.set({ trails: next });
        if (save) void this.keepTrails(next);
        break;
      }
      case "hydrogenListening":
        if (this.snap.hydrogen?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepHydrogen(this.snap.hydrogen);
          this.set({ hydrogen: null });
          this.freed(id);
        } else this.set({ hydrogen: { ...this.snap.hydrogen, live: true } });
        break;
      case "hydrogen": {
        const h = this.snap.hydrogen;
        if (h?.radio !== id || !m.profile) break;
        const next = { ...h, heard: { ...h.heard, profile: m.profile } };
        const save = m.profile.seconds - h.savedS >= 60;
        if (save) next.savedS = m.profile.seconds;
        this.set({ hydrogen: next });
        if (save) void this.keepHydrogen(next);
        break;
      }
      case "galileoListening":
        if (this.snap.galileo?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepGalileo(this.snap.galileo);
          this.set({ galileo: null });
          this.freed(id);
        } else this.set({ galileo: { ...this.snap.galileo, live: true } });
        break;
      case "galileo": {
        const g = this.snap.galileo;
        if (g?.radio !== id) break;
        const save = m.report.seconds - g.savedS >= 60 || m.report.verdict !== (g.report?.verdict ?? "unknown");
        const next = { ...g, report: m.report, savedS: save ? m.report.seconds : g.savedS };
        this.set({ galileo: next });
        if (save) void this.keepGalileo(next);
        break;
      }
      case "aisListening":
        if (this.snap.ais?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepAis(this.snap.ais);
          this.set({ ais: null });
          this.freed(id);
        } else {
          this.set({ ais: { ...this.snap.ais, live: true, startedAt: Date.now() } });
        }
        break;
      case "ais": {
        const a = this.snap.ais;
        if (a?.radio !== id) break;
        const next = { ...a, summary: m.summary, seconds: m.seconds };
        this.set({ ais: next });
        this.logShips(m.summary, this.aisBase);
        if (Date.now() - this.aisSavedAt > 15_000) {
          this.aisSavedAt = Date.now();
          void this.keepAis(next);
        }
        break;
      }
      case "meteorListening":
        if (this.snap.meteor?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepMeteor(this.snap.meteor);
          this.set({ meteor: null });
          this.freed(id);
        } else {
          this.set({ meteor: { ...this.snap.meteor, live: true, startedAt: Date.now() } });
        }
        break;
      case "meteorPass": {
        const me = this.snap.meteor;
        if (me?.radio !== id) break;
        const next = { ...me, summary: m.summary, picture: m.picture ?? me.picture };
        this.set({ meteor: next });
        // the picture so far replaces the one saved before: a reload in the middle of a pass keeps it
        if (m.picture && Date.now() - this.meteorSavedAt > 20_000) {
          this.meteorSavedAt = Date.now();
          void this.keepMeteor(next);
        }
        break;
      }
      case "geosatListening":
        if (this.snap.geosat?.radio !== id) break;
        if (m.freqHz === null) {
          this.keepGeosat(this.snap.geosat);
          this.set({ geosat: null });
          this.freed(id);
        } else {
          this.set({ geosat: { ...this.snap.geosat, live: true, startedAt: Date.now() } });
        }
        break;
      case "geosat": {
        const g = this.snap.geosat;
        if (g?.radio !== id || !g.live) break;
        const images = new Map(g.images);
        for (const i of m.images) images.set(i.id, i);
        const next = { ...g, summary: m.summary, images };
        this.set({ geosat: next });
        const over = m.images.filter((i) => !m.summary.pictures.find((p) => p.id === i.id)?.open).map((i) => i.id);
        // each picture as it ends, and those that are still coming now and then
        if (over.length) this.keepGeosat(next, over);
        else if (Date.now() - this.geosatSavedAt > 60_000) this.keepGeosat(next);
        break;
      }
      case "sondeListening":
        if (this.snap.sonde?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepSonde(this.snap.sonde);
          this.keepBalloonPictures(this.snap.sonde);
          this.set({ sonde: null });
          this.freed(id);
        } else {
          this.set({ sonde: { ...this.snap.sonde, live: true, startedAt: Date.now() } });
        }
        break;
      case "sondes": {
        const so = this.snap.sonde;
        // the last word of a channel left a moment ago is not this one's
        if (so?.radio !== id || so.freqHz !== m.freqHz) break;
        for (const x of m.sondes) {
          if (so.sondes.some((y) => y.kind === x.kind && y.serial === x.serial)) continue;
          const alt = x.last.alt_m !== null ? `, ${num(Math.round(x.last.alt_m))} m` : "";
          void this.log({ at: Date.now(), kind: "sonde", emitterId: so.emitterId, freq: so.freqHz, name: `${sondeName(x)}${alt}`, family: "aviation" });
        }
        const drawn = new Map(so.drawn);
        for (const d of m.drawn) drawn.set(d.id, d.picture);
        const next = { ...so, sondes: m.sondes, unnamed: m.unnamed, frames: m.frames, seconds: m.seconds, pictures: m.pictures, drawn };
        this.set({ sonde: next });
        // each picture as it ends, and the one that is still coming now and then
        const over = m.drawn.filter((d) => !m.pictures.find((p) => p.id === d.id)?.open).map((d) => d.id);
        if (over.length) this.keepBalloonPictures(next, over);
        else if (drawn.size && Date.now() - this.balloonSavedAt > 60_000) this.keepBalloonPictures(next);
        // the latest state replaces the one saved before: a reload in the middle keeps it
        if (Date.now() - this.sondeSavedAt > 15_000) {
          this.sondeSavedAt = Date.now();
          void this.keepSonde(next);
        }
        break;
      }
      case "dmrListening":
        if (this.snap.dmr?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepDmr(this.snap.dmr);
          this.set({ dmr: null });
          this.freed(id);
        } else {
          this.set({ dmr: { ...this.snap.dmr, live: true, startedAt: Date.now() } });
        }
        break;
      case "dmr": {
        const d = this.snap.dmr;
        if (d?.radio !== id) break;
        // a new call in the journal once its header (with who calls whom) came through
        const before = d.summary?.calls.length ?? 0;
        for (const c of m.summary.calls.slice(before)) {
          void this.log({ at: Date.now(), kind: "call", emitterId: d.emitterId, freq: d.freqHz, name: `DMR, ${dmrCallText(c)}`, family: "voice" });
        }
        for (const c of m.voice.calls.slice(d.voice?.calls.length ?? 0)) {
          void this.log({ at: Date.now(), kind: "call", emitterId: d.emitterId, freq: d.freqHz, name: [c.mode, voiceCallText(c)].filter(Boolean).join(", "), family: "voice" });
        }
        const next = { ...d, summary: dmrPart(m.summary, m.voice), recent: m.recent, voice: m.voice, seconds: m.seconds };
        this.set({ dmr: next });
        if (Date.now() - this.dmrSavedAt > 15_000) {
          this.dmrSavedAt = Date.now();
          void this.keepDmr(next);
        }
        break;
      }
      case "aprsListening":
        if (this.snap.aprs?.radio !== id) break;
        if (m.freqHz === null) {
          void this.keepAprs(this.snap.aprs);
          this.set({ aprs: null });
          this.freed(id);
        } else {
          this.set({ aprs: { ...this.snap.aprs, live: true, startedAt: Date.now() } });
        }
        break;
      case "aprs": {
        const a = this.snap.aprs;
        if (a?.radio !== id) break;
        const next = { ...a, stations: m.stations, log: m.log, packets: m.packets, seconds: m.seconds };
        this.set({ aprs: next });
        for (const st of m.stations) {
          if (this.aprsBase.has(st.call) || this.aprsLogged.has(st.call)) continue;
          this.aprsLogged.add(st.call);
          void this.log({ at: Date.now(), kind: "station", name: st.call, detail: stationWhat(st), freq: a.freqHz, family: "voice" });
        }
        if (Date.now() - this.aprsSavedAt > 15_000) {
          this.aprsSavedAt = Date.now();
          void this.keepAprs(next);
        }
        break;
      }
      case "ismEvents": {
        const sn = this.snap.sensing;
        if (sn?.radio !== id) break;
        const devices = [...sn.devices];
        for (const ev of m.events) {
          const key = `${ev.model}|${ev.id ?? ""}|${ev.channel ?? ""}`;
          const at = Date.now();
          const i = devices.findIndex((d) => d.key === key);
          if (i >= 0) devices[i] = { ...devices[i], count: devices[i].count + 1, last: at, message: mergeMessage(devices[i].message, ev) };
          else {
            devices.push({ key, model: ev.model, count: 1, first: at, last: at, message: ev });
            // heard in an earlier session (on this card or the Devices page): not news
            const known =
              this.devicesBase.has(key) ||
              (sn.emitterId !== undefined && this.inventory.emitters.get(sn.emitterId)?.identity?.ism?.devices.some((d) => d.key === key));
            if (!known) void this.log({ at, kind: "device", emitterId: sn.emitterId, freq: heardHz(ev, sn), name: deviceName(ev), family: deviceFamily(ev) });
          }
        }
        this.tell(alertsIn({ ism: m.events }, Date.now()), undefined, sn.freqHz);
        devices.sort((a, b) => b.last - a.last);
        const next = { ...sn, devices, messages: sn.messages + m.events.length, seconds: m.seconds };
        this.set({ sensing: next });
        // saved as it goes, so a reload or a radio that hangs does not lose what was heard
        if (Date.now() - this.devicesSavedAt > 15_000) {
          this.devicesSavedAt = Date.now();
          void this.saveDevices(next);
        }
        break;
      }
      case "aircraft": {
        const t = this.snap.tracking;
        if (t?.radio !== id) break;
        const next = { ...t, aircraft: m.aircraft, frames: m.frames, seconds: m.seconds };
        this.set({ tracking: next });
        this.tell(aircraftAlerts(lastingEmergencies(this.emergencies, m.aircraft), listenerAt(this.snap)), undefined, t.freqHz);
        if (Date.now() - this.skySavedAt > 15_000) {
          this.skySavedAt = Date.now();
          void this.keepSky(next, false);
        }
        break;
      }
      case "dabStatus": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.settings.mode !== "dab") break;
        this.set({ listening: { ...l, dab: m.status, soundError: m.audioError } });
        this.tell(dabAlerts(m.status, listenerAt(this.snap)), l.emitterId === undefined ? undefined : this.inventory.emitters.get(l.emitterId), l.freqHz);
        // started without a station (the ensemble's names were not read yet): the first with audio, once known
        const first = l.settings.dabSid ? null : audioServices(m.status.services)[0];
        if (first) this.tune({ settings: { ...l.settings, dabSid: first.sid } });
        break;
      }
      case "drmStatus": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.settings.mode !== "drm") break;
        this.set({ listening: { ...l, drm: m.status, soundError: m.audioError ?? this.elementSound.error } });
        // started before the station said what it has: the first service that can be played, once its coding is known
        const first = l.settings.drmId === undefined && drmPlayable(m.status.services).find((s) => s.codec);
        if (first) this.tune({ settings: { ...l.settings, drmId: first.id } });
        break;
      }
      case "same": {
        const l = this.snap.listening;
        if (l?.radio !== id) break;
        const now = Date.now();
        const e = l.emitterId === undefined ? undefined : this.inventory.emitters.get(l.emitterId);
        for (const a of m.alerts) {
          const text = sameText(a, now);
          this.set({ listening: { ...this.snap.listening!, warning: { text, until: endsAt(a, now) } } });
          if (!isDrill(a)) this.tell([{ kind: "warning", key: sameKey(a), title: tr("Public warning"), text }], e);
        }
        break;
      }
      case "timeHeard": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.freqHz !== m.freqHz) break;
        const clock = { ...wwvReading(m.time, m.freqHz), last: Math.round(Date.now() - m.time.age_s * 1000) };
        this.set({ listening: { ...l, clock } });
        const { last, ...station } = clock;
        void this.keepTimecode({ stations: [{ ...station, count: 1, at_s: 0 }], beats: [] }, last);
        break;
      }
      case "signed": {
        const l = this.snap.listening;
        if (l?.radio !== id) break;
        for (const sign of m.ids) {
          const signed = { ship: signedName(sign, this.inventory.visit?.ais), country: readSignature(sign).country, at: Date.now() };
          this.set({ listening: { ...this.snap.listening!, signed } });
          if (this.signedLogged.has(sign)) continue;
          this.signedLogged.add(sign);
          void this.log({ at: Date.now(), kind: "ship", name: signed.ship, detail: ["ATIS", signed.country].filter(Boolean).join(", "), freq: l.freqHz, family: "voice" });
        }
        break;
      }
      case "called": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.freqHz !== m.freqHz) break;
        this.set({ listening: { ...l, called: { system: m.call.system, at: Date.now() } } });
        const e = l.emitterId === undefined ? undefined : this.inventory.emitters.get(l.emitterId);
        if (e?.identity?.fmVoice) void this.inventory.update({ ...e, identity: { ...e.identity, fmVoice: { ...e.identity.fmVoice, selcall: m.call } } });
        break;
      }
      case "telegrams": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.freqHz !== m.freqHz) break;
        const now = Date.now();
        this.set({ listening: { ...l, bus: { name: telegramName(mergeTelegrams(undefined, m.telegrams, now).telegrams[0]), at: now } } });
        // one after another, so that a channel tuned to by hand gets one card
        this.telegramSaves = this.telegramSaves
          .then(async () => {
            const card = this.cardFor(l.emitterId, l.freqHz) ?? (await this.inventory.found(id, unseen(l.freqHz, l.settings.bandwidthHz), this.here)).id;
            if (card === undefined) return;
            await this.inventory.setTelegrams(card, m.telegrams);
            // the sweep may never have met a vehicle there, and it waits now: the list has the channel at once
            const held = this.snap.radios[id]?.held;
            if (held && !held.some((h) => h.emitterId === card)) {
              const s = unseen(l.freqHz, l.settings.bandwidthHz);
              this.keepListed(id, card, s);
              this.setRadio(id, { held: [...held, { s, emitterId: card, at: Date.now() }] });
            }
            this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
          })
          .catch((e) => console.error("telegrams were not saved", e));
        break;
      }
      case "written": {
        const l = this.snap.listening;
        if (l?.radio === id && l.freqHz === m.freqHz) {
          // of several stations the one nearest to the dial
          const [nearest] = m.texts.filter((t) => t.text.open).sort((a, b) => Math.abs(a.stationHz - l.freqHz) - Math.abs(b.stationHz - l.freqHz));
          this.set({ listening: { ...l, typed: nearest && lastWords(nearest.text) } });
        }
        // the last ones come after the listening
        const before = this.inventory.visit?.teletype;
        const teletype = m.texts.reduce((all, t) => addTeletype(all, t.text, t.stationHz, t.at, Date.now()), before);
        if (!teletype || teletype === before) break;
        const weather = m.texts.filter((t) => t.text.kind === "rtty").reduce((all, t) => addWeather(all, t.text.text, Date.now()), this.inventory.visit?.weather);
        void this.inventory.saveTeletype(teletype, weather);
        this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
        break;
      }
      case "drawn":
        void this.keepSent(
          m.pictures.map((p) => ({ picture: p.picture, at: p.at, last: Date.now(), hz: p.stationHz, mode: p.about.mode, width: p.about.width, rows: p.about.rows })),
        );
        break;
      case "dabSlide": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.settings.dabSid !== m.sid) break;
        this.set({ listening: { ...l, slide: { sid: m.sid, file: new Blob([m.image], { type: m.mime }) } } });
        break;
      }
      case "airStatus": {
        const l = this.snap.listening;
        if (l?.radio !== id || l.settings.mode !== "air") break;
        this.set({ listening: { ...l, air: m.hz, open: m.open, powerDb: m.powerDb } });
        if (!m.heard.length) break;
        void this.inventory.saveAir(addAir(this.airHeard(), m.heard, Date.now()));
        this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
        break;
      }
      case "listenRds": {
        const l = this.snap.listening;
        if (l?.radio !== id) break;
        const station = m.station && mergeRds(l.station, m.station);
        // the decoder has something new every two seconds, the messages come more often
        const news = m.hd && m.hd.blocks !== this.hdBlocks ? m.hd : null;
        if (m.hd) this.hdBlocks = m.hd.blocks;
        this.set({
          listening: { ...l, station: station ?? l.station, powerDb: m.powerDb, open: m.open, stereo: m.stereo, hd: news ? mergeHd(l.hd, news, Date.now()) : l.hd, hdSound: m.hdSound?.program === l.settings.hdProgram ? m.hdSound : undefined },
        });
        const e = l.emitterId !== undefined ? this.inventory.emitters.get(l.emitterId) : undefined;
        this.tell(stationAlerts(station), e, l.freqHz);
        if (!e) break;
        const hd = news && e.identity ? mergeHd(e.identity.hd, news, Date.now()) : null;
        if (m.station || hd) void this.inventory.update({ ...e, ...(m.station && { rds: mergeRds(e.rds, m.station) }), ...(hd && { identity: { ...e.identity!, hd } }) });
        break;
      }
    }
  }

  private onAnalysis(id: RadioId, m: FromAnalysis) {
    if (m.type === "identified") {
      // the next one starts now
      for (const a of this.analyzing.values()) if (a.radio === id) a.at = Date.now();
      // a capture from the visit before would put another place's stations on this one's cards
      const a = this.analyzing.get(m.id);
      const elsewhere = a !== undefined && a.visit !== this.inventory.visit?.id;
      if (m.failed) this.restartIdentifier(id, m.id);
      else this.analyzing.delete(m.id);
      if (m.cs8 && a) this.keepRead(id, m.results, a.capture, m.cs8);
      if (a) for (const r of m.results) this.announce(kindsIn(r), r.channel_hz ?? r.freq_hz ?? a.capture.targets.find((t) => t.key === r.key)?.freqHz ?? a.capture.centerHz);
      if (!elsewhere) {
        this.applying++;
        void this.applyIdentified(m.results, id, a?.ppm ?? null).finally(() => this.applying--);
      }
      // the round may have been waiting for the analysis to catch up
      if (this.rounds.has(id)) this.runNextJob(id);
      return;
    }
    const r = this.snap.radios[id];
    // an analysis of the grid before (it crossed the switch to another range) does not fit this one
    if (r?.grid && m.mean.length !== r.grid.bins) return;
    // nor one of the sweeps before another visit began (clearView)
    if (r && r.sweeps === 0) return;
    // the detector's clock-line guess (a narrow steady line on a multiple of 10 MHz) is about the radio's own clock: on
    // one whose clock does not show, such a line is a transmitter, not to be hidden or put last. So it is near 0 Hz,
    // which the detector takes for a multiple too
    const own = (s: DetectedSignal) => r && RADIOS[r.kind].clockSpurs && s.freq > 5e6;
    const signals = m.signals.map((s) => (s.clock_spur && !own(s) ? { ...s, clock_spur: false } : s));
    this.setRadio(id, { mean: m.mean, max: m.max, floor: m.floor, signals, held: this.keepHeard(id, signals) });
    // a round is about to begin: every signal goes on record, for its result to have somewhere to go
    const round = !this.beginning.has(id) && this.due(id) !== null;
    if (round) this.beginning.add(id);
    void this.inventory
      .record(id, signals, this.here, round, r?.grid ? [r.grid.startHz, r.grid.startHz + r.grid.bins * r.grid.binHz] : undefined)
      .then((rec) => {
        if (rec.saved) {
          this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
          void this.journalRecorded(rec);
        }
      })
      .finally(() => {
        if (!round) return;
        this.beginning.delete(id);
        this.beginRound(id);
      });
  }

  /** A waterfall line from `row` once the last one is LINE_MS old, so the waterfall moves on whatever the radio
   *  does: sweeps, captures, listening. */
  private line(id: RadioId, row: Float32Array): Partial<RadioState> {
    const now = performance.now();
    if (now - (this.lineAt.get(id) ?? -Infinity) < LINE_MS) return {};
    this.lineAt.set(id, now);
    return { lines: [row, ...(this.snap.radios[id]?.lines ?? [])].slice(0, LINES) };
  }

  /** Remembers the recognised transmitters in an analysis; returns those found before that it missed and that are
   *  still to be listed (HOLD_MISSES, HOLD_MS). A detector looks at the last sweeps only: a block cut into other
   *  pieces, a sweep at a lower gain, a restart on another range drop a station from its list for a while, not from
   *  the air. */
  private keepHeard(id: RadioId, signals: DetectedSignal[]): RadioState["held"] {
    let heard = this.heard.get(id);
    if (!heard) this.heard.set(id, (heard = new Map()));
    const now = Date.now();
    const seen = new Set<number>();
    for (const s of signals) {
      const e = this.inventory.match(s);
      if (e?.id === undefined || !e.identity) continue;
      seen.add(e.id);
      heard.set(e.id, { s, at: now, missed: 0 });
    }
    const g = this.snap.radios[id]?.grid;
    const covered = (hz: number) => !!g && hz >= g.startHz && hz <= g.startHz + g.bins * g.binHz;
    const held: RadioState["held"] = [];
    for (const [emitterId, h] of heard) {
      if (seen.has(emitterId)) continue;
      if (!this.inventory.emitters.get(emitterId)?.identity) {
        heard.delete(emitterId);
        continue;
      }
      if (covered(h.s.freq)) h.missed++;
      if (h.missed >= HOLD_MISSES && now - h.at >= HOLD_MS) {
        heard.delete(emitterId);
        continue;
      }
      held.push({ s: h.s, emitterId, at: h.at });
    }
    return held;
  }

  /** Lists a transmitter that something else than the sweep heard, for as long as one that the sweep found. */
  private keepListed(id: RadioId, emitterId: number, s: DetectedSignal) {
    if (!this.heard.has(id)) this.heard.set(id, new Map());
    this.heard.get(id)!.set(emitterId, { s, at: Date.now(), missed: 0 });
  }

  // ---------- recognition ----------
  // In rounds (recognition.ts). A radio sweeps until it has had a good look around; what is worth a capture by then
  // goes on the round's list (`pool`), and the sweep holds while the list is gone through to its end, one capture
  // right after another. Several radios share a list: each adds what it found once its own look is over and takes
  // what it can capture. `jobs` holds what goes first: a signal the user asked about, the rest of a set of captures.

  private canCapture(id: RadioId): boolean {
    const r = this.snap.radios[id];
    return (
      !!r &&
      this.workers.has(id) &&
      RADIOS[r.kind].features.has("capture") &&
      this.snap.recognition.enabled &&
      this.snap.scanning &&
      r.status === "scanning" &&
      !r.recording &&
      this.busyWith(id) === null
    );
  }

  private queue(id: RadioId): CaptureJob[] {
    let q = this.jobs.get(id);
    if (!q) this.jobs.set(id, (q = []));
    return q;
  }

  /** The look before a round starts over (a radio's, or all): after a round, on another range. */
  private freshLook(id?: RadioId) {
    for (const k of id ? [id] : [...this.looks.keys()]) {
      this.looks.delete(k);
      this.setRadio(k, { look: 0 });
    }
  }

  /** Counts a whole sweep; returns how much of the look before a round is done. */
  private lookedOnce(id: RadioId, kind: RadioKind): number {
    const now = Date.now();
    const look = this.looks.get(id) ?? { since: now, sweeps: 0 };
    look.sweeps++;
    this.looks.set(id, look);
    return lookProgress(kind, look, now);
  }

  /** The radio could begin a round now: it has looked around enough, or (`now`) need not. */
  private mayBegin(id: RadioId, now = false): boolean {
    if (!this.canCapture(id) || this.held.has(id)) return false;
    return now || lookProgress(this.snap.radios[id].kind, this.looks.get(id), Date.now()) >= 1;
  }

  /** The radio can capture this signal. */
  private takes(id: RadioId, { s, e, probe }: Candidate): boolean {
    const r = this.snap.radios[id];
    const spec: RadioSpec = RADIOS[r.kind];
    if (!spec.features.has("capture") || !reaches(r, s.freq)) return false;
    if (probe === "gnss") return spec.capture.narrow.sampleRate >= s.freq_hi - s.freq_lo + 0.1e6;
    return spec.capture.dvbt && mayBeDvbt(s, e) ? this.worthDvbt(s) : capturable(s, e, spec);
  }

  /** The channels where a radio's own demodulator found no DVB-T, by their centre, and when. */
  private readonly noDvbt = new Map<number, number>();

  /** Whether it did for the channel of `s` lately: rounds then leave the channel out, and only the user asks again. */
  private lacksDvbt(id: RadioId, s: DetectedSignal, e?: Emitter): boolean {
    if (!(RADIOS[this.snap.radios[id].kind].capture as CaptureSpec).dvbt || !mayBeDvbt(s, e)) return false;
    return Date.now() - (this.noDvbt.get(tvChannelCentre(s.freq)!) ?? -Infinity) < DVBT.againMs;
  }

  /** Whether a radio with a demodulator of its own should look for DVB-T on the channel of `s`: a radio that records the
   *  whole channel tells more, of the other systems too. */
  private worthDvbt(s: DetectedSignal): boolean {
    return !Object.values(this.snap.radios).some((r) => this.workers.has(r.id) && RADIOS[r.kind].capture.wide && reaches(r, s.freq));
  }

  /** The detections of all radios that need a capture this one can make and that no list has yet, by target key. */
  private candidates(id: RadioId): Map<string, Candidate> {
    const now = Date.now();
    const claimed = new Set([...this.jobs.values(), [...this.inFlight.values()]].flat().flatMap((j) => j.targets.flatMap(keysOf)));
    // a transmitter several radios hear counts once, as the strongest of them
    const found = new Map<string, Candidate>();
    for (const x of Object.values(this.snap.radios)) {
      for (const s of x.signals) {
        if (notWorth(s, x.kind)) continue;
        const e = this.inventory.match(s);
        const key = targetOf(s, e).key;
        if (claimed.has(key) || this.pool.has(key) || now - (this.tried.get(key) ?? 0) < RETRY_MS) continue;
        if (!needsCapture(e, now, RECOGNITION_VERSION) || !this.takes(id, { s, e }) || this.lacksDvbt(id, s, e)) continue;
        const had = found.get(key);
        if (!had || s.peak_db > had.s.peak_db) found.set(key, { s, e });
      }
    }
    // satellites under the noise: a look at each of their bands now and then, if the scan covers it
    const st = this.snap.settings;
    const known = [...this.inventory.emitters.values()].filter((e) => e.identity?.gnss);
    const gpsAt = known.find((e) => e.identity!.class === "gps")?.identity!.gnss!.at ?? -Infinity;
    for (const band of GNSS_BANDS) {
      if (!this.snap.playback && (band.hz < st.loMhz * 1e6 || band.hz > st.hiMhz * 1e6 || (band.class !== "gps" && now - gpsAt > GNSS.afterGpsMs))) continue;
      const look: Candidate = { s: gnssSignal(band), e: known.find((e) => e.identity!.class === band.class), probe: "gnss" };
      const key = targetOf(look.s, look.e).key;
      if (!claimed.has(key) && !this.pool.has(key) && now - (this.tried.get(key) ?? 0) >= GNSS.everyMs && this.takes(id, look)) found.set(key, look);
    }
    // a recording: all of it at once, as often, so that what only this look finds stays listed
    const r = this.snap.radios[id];
    if (RADIOS[r.kind].file && !claimed.has(WHOLE_KEY) && !this.pool.has(WHOLE_KEY) && now - (this.tried.get(WHOLE_KEY) ?? 0) >= GNSS.everyMs)
      found.set(WHOLE_KEY, { s: wholeOf(r.minHz, r.maxHz), probe: "whole" });
    return found;
  }

  /** What the radio would put on the list in a round begun now; null when there is nothing to begin one for. */
  private due(id: RadioId, now = false): Map<string, Candidate> | null {
    if (!this.mayBegin(id, now)) return null;
    const found = this.candidates(id);
    // another radio's round is on: this one helps
    if (this.rounds.size) return found.size || [...this.pool.values()].some((c) => this.takes(id, c)) ? found : null;
    // bursts and signals checked before are no reason to leave the sweep again at once
    const calm = Date.now() - this.roundEnd >= CALM_MS;
    return [...found.values()].some((c) => calm || urges(c)) ? found : null;
  }

  /** Puts what there is to recognise on the list and has the radio go through it, its sweep on hold. `now`: without
   *  looking around first. */
  private beginRound(id: RadioId, now = false) {
    const found = this.due(id, now);
    if (!found) return;
    this.addToRound(found.size);
    for (const [key, c] of found) this.pool.set(key, c);
    const jobs = this.pull(id);
    if (!jobs.length) return;
    this.rounds.add(id);
    this.queue(id).push(...jobs);
    this.hold(id, true);
    this.setRecognition();
    this.runNextJob(id);
  }

  /** The list is done with, or the radio is needed elsewhere: back to the sweep. */
  private endRound(id: RadioId) {
    this.hold(id, false);
    if (!this.rounds.delete(id)) return;
    this.freshLook(id);
    this.roundEnd = Date.now();
    // left over: what only a radio busy with something else could capture
    if (!this.rounds.size) this.pool.clear();
    this.setRecognition();
  }

  /** The radio's next captures off the round's list. */
  private pull(id: RadioId): CaptureJob[] {
    const now = Date.now();
    const mine: Candidate[] = [];
    for (const [key, c] of this.pool) {
      // the result of another capture may have settled it meanwhile: one for a whole block speaks for its pieces
      const e = key.startsWith("e") ? this.inventory.emitters.get(Number(key.slice(1))) : this.inventory.match(c.s);
      if (e && !c.probe && !needsCapture(e, now, RECOGNITION_VERSION)) {
        this.pool.delete(key);
        this.round.done++;
      } else if (this.takes(id, c)) mine.push(c);
    }
    const plans = nextCaptures(this.jobsFor(id, mine), this.pool);
    return counted(plans, plans.flatMap((p) => p.targets.flatMap(keysOf)).filter((k) => this.pool.delete(k)).length);
  }

  /** `n` more signals to get through, in the round under way or a new one. */
  private addToRound(n: number) {
    if (!this.rounds.size && !this.inFlight.size) this.round = { done: 0, total: 0 };
    this.round.total += n;
  }

  /** Captures for the candidates, in the radio's way: narrow ones clustered into shared captures, DAB, TV, Wi-Fi,
   *  LTE, navaids and GSM each at their own rate. */
  private jobsFor(id: RadioId, candidates: Candidate[]): CapturePlan[] {
    if (!candidates.length) return [];
    // all of a recording: the way of whatever a signal as wide would be there
    const whole = candidates.find((c) => c.probe === "whole");
    if (whole) {
      const rest = this.jobsFor(id, candidates.filter((c) => c !== whole));
      return [...rest, ...this.jobsFor(id, [{ s: whole.s }]).map((j) => ({ ...j, targets: j.targets.map((t) => ({ ...t, key: WHOLE_KEY })) }))];
    }
    const p: CaptureSpec = RADIOS[this.snap.radios[id].kind].capture;
    if (p.dvbt) {
      const own = candidates.filter((c) => !c.probe && mayBeDvbt(c.s, c.e));
      const dvbt = this.tvJobs(id, own.map((c) => targetOf(c.s, c.e)));
      if (own.length) return [...this.jobsFor(id, candidates.filter((c) => !own.includes(c))), ...dvbt.map((j) => ({ ...j, seconds: DVBT.seconds, dvbtHz: j.sampleRate / TV.ratePerHz }))];
    }
    // radars: a pulse capture each; vehicles on 5.9 GHz above Wi-Fi's channels: one of their own on each ITS channel
    // (below, Wi-Fi's captures read them too)
    const radar = candidates.filter((c) => isRadar(c.s, c.e)).map((c) => targetOf(c.s, c.e));
    const v2x = candidates.filter((c) => !isRadar(c.s, c.e) && isV2x(c.s)).map((c) => targetOf(c.s, c.e));
    // a flash where only distress beacons are: their whole band, for as long as one takes to come round again
    const sarsat = candidates.filter((c) => !c.probe && isSarsat(c.s)).map((c) => targetOf(c.s, c.e));
    // and one in the band of Argos
    const argos = candidates.filter((c) => !c.probe && isArgos(c.s)).map((c) => targetOf(c.s, c.e));
    candidates = candidates.filter((c) => c.probe || !(isSarsat(c.s) || isArgos(c.s)));
    candidates = candidates.filter((c) => !isRadar(c.s, c.e) && !isV2x(c.s));
    // the fast weather satellites of 1.69 GHz fill a narrow capture, and 80 ms of a wide one hold a few frames at most
    const geosat = candidates.filter((c) => isGeosat(c.s)).map((c) => ({ ...targetOf(c.s, c.e), freqHz: (c.s.freq_lo + c.s.freq_hi) / 2 }));
    candidates = candidates.filter((c) => !isGeosat(c.s));
    // Mode S on 1090 MHz is wider than a narrow capture's targets, but 80 ms of a wide capture hold a few frames and
    // no code of the replies to modes A and C three times: a narrow capture of its own, centred on the channel
    const modeS = candidates.filter((c) => !c.probe && isModeS(c.s)).map((c) => ({ ...targetOf(c.s, c.e), freqHz: MODE_S_HZ }));
    // navigation satellites: a look of its own at each band
    const gnss = candidates
      .filter((c) => c.probe === "gnss")
      .flatMap((c) =>
        gnssCaptures(GNSS_BANDS.find((b) => b.hz === c.s.freq)!, p.narrow.sampleRate, p.wide).map(({ centerHz, sampleRate, freqHz, widthHz }) => ({
          centerHz,
          sampleRate,
          seconds: GNSS.seconds,
          targets: [{ ...targetOf(c.s, c.e), freqHz, widthHz }],
        })),
      );
    candidates = candidates.filter((c) => !c.probe && !isModeS(c.s));
    // DVB-S and DVB-S2 known already, for what their programmes are called; a radio that takes in only 2 MHz looks for
    // them this way too
    const dvbs = candidates.filter((c) => dvbsOwn(c.e) || (!p.wide && c.s.freq_hi - c.s.freq_lo > NARROW_MAX_HZ && mayBeDvbs(c.s)));
    candidates = candidates.filter((c) => !dvbs.includes(c));
    const all = Object.values(this.snap.radios).flatMap((r) => r.signals);
    // the sweep breaks a Wi-Fi channel into narrow pieces: off the BLE advertising channels they go with Wi-Fi
    // DAB ensembles (or pieces of them) in Band III get a capture of their own: whole frames at DAB's rate
    const dab = candidates.filter((c) => isDab(c.s)).map((c) => targetOf(c.s, c.e));
    const tv = candidates.filter((c) => !isDab(c.s) && isTv(c.s, c.e)).map((c) => targetOf(c.s, c.e));
    // steady carriers in the navaid band: a long narrow capture each (a VOR's name comes every ~10 s)
    const vor = candidates.filter((c) => !isDab(c.s) && !isTv(c.s, c.e) && isNavaid(c.s)).map((c) => targetOf(c.s, c.e));
    // narrow carriers in the base stations' bands: GSM, read at its own rate
    const gsm = candidates.filter((c) => !isDab(c.s) && !isTv(c.s, c.e) && !isNavaid(c.s) && isGsm(c.s)).map((c) => targetOf(c.s, c.e));
    // LTE carriers confirmed earlier: a capture centred on each, for all the pieces the sweep breaks it into
    const lte = new Map<number, CapturePlan>();
    for (const c of candidates.filter((c) => lteOwn(c.e))) {
      const hz = c.e!.identity!.lte!.freq_hz;
      const k = Math.round(hz / 1e5);
      const plan = lte.get(k);
      if (plan) plan.targets.push(targetOf(c.s, c.e));
      else lte.set(k, this.lteJob(targetOf(c.s, c.e), hz, c.e!.identity!.lte!.cell));
    }
    // 5G cells known by their number only: the same, centred on the synchronisation block
    const nr = new Map<number, CapturePlan>();
    for (const c of candidates.filter((c) => !lteOwn(c.e) && nrOwn(c.e))) {
      const hz = c.e!.identity!.nr!.freq_hz;
      const k = Math.round(hz / 1e5);
      if (!nr.has(k)) nr.set(k, this.nrJob(targetOf(c.s, c.e), hz));
    }
    // and 3G ones that have not said who they are
    const umts = new Map<number, CapturePlan>();
    for (const c of candidates.filter((c) => umtsOwn(c.e))) {
      const hz = c.e!.identity!.umts!.freq_hz;
      const k = Math.round(hz / 1e5);
      const plan = umts.get(k);
      if (plan) plan.targets.push(targetOf(c.s, c.e));
      else umts.set(k, this.umtsJob(targetOf(c.s, c.e), hz));
    }
    const others = candidates.filter((c) => !isDab(c.s) && !isTv(c.s, c.e) && !isNavaid(c.s) && !isGsm(c.s) && !lteOwn(c.e) && !nrOwn(c.e) && !umtsOwn(c.e));
    const narrowCands = others.filter((c) => c.s.freq_hi - c.s.freq_lo <= NARROW_MAX_HZ);
    const narrowAll = narrowCands.map((c) => targetOf(c.s, c.e));
    const narrow = narrowAll.filter((t) => !wifiPiece(t));
    const brief = new Set(narrowCands.filter((c) => quick(c.s)).map((c) => targetOf(c.s, c.e).key));
    const narrowSeconds = (ts: CaptureTarget[]) => (ts.every((t) => brief.has(t.key)) ? QUICK_S : p.narrow.seconds);
    const wide = mergeWide(others.filter((c) => c.s.freq_hi - c.s.freq_lo > NARROW_MAX_HZ), all);
    return [
      ...radar.map((t) => this.pulseJob(t)),
      ...this.v2xJobs(v2x),
      ...[...modeS, ...geosat].map((t) => this.job(id, [t], p.narrow.sampleRate, p.narrow.seconds, false)),
      ...gnss,
      ...cluster(narrow, p.narrow.span).map((ts) => this.job(id, ts, p.narrow.sampleRate, narrowSeconds(ts), true)),
      ...this.dabJobs(dab),
      ...vor.map((t) => this.vorJob(t)),
      ...([[SARSAT, sarsat], [ARGOS, argos]] as const).filter(([, ts]) => ts.length).map(([{ hz, sampleRate, seconds }, targets]) => ({ centerHz: hz, sampleRate, seconds, targets, narrow: true })),
      ...cluster(gsm, p.gsmSpan).map((ts) => this.job(id, ts, GSM.sampleRate, GSM.seconds, true)),
      ...lte.values(),
      ...nr.values(),
      ...umts.values(),
      ...dvbs.map((c) => dvbsJob(targetOf(c.s, c.e), c.e?.identity?.freqHz ?? (c.s.freq_lo + c.s.freq_hi) / 2, dvbsHz(c), p.narrow)),
      ...this.tvJobs(id, tv),
      ...this.wifiJobs([...wide.filter(isWifi), ...narrowAll.filter(wifiPiece)]),
      ...wide.flatMap((t) => this.nrBlockJobs(t)),
      ...cluster(wide.filter((t) => !isWifi(t) && !nrCentres(t.freqHz, t.widthHz)), WIDE.span).map((ts) => this.job(id, ts, WIDE.sampleRate, WIDE.seconds, false)),
    ];
  }

  /** A 5G cell: a capture centred on its synchronisation block. */
  private nrJob(t: CaptureTarget, blockHz: number): CapturePlan {
    return { centerHz: blockHz, sampleRate: NR.sampleRate, seconds: NR.seconds, targets: [{ ...t, freqHz: blockHz, widthHz: Math.min(t.widthHz, NR.filterHz) }], filterHz: NR.filterHz, carrierKhz: Math.round(blockHz / 1e3) };
  }

  /** A 3G carrier: a capture of it alone. */
  private umtsJob(t: CaptureTarget, carrierHz: number): CapturePlan {
    return { centerHz: carrierHz, sampleRate: UMTS.sampleRate, seconds: UMTS.seconds, targets: [{ ...t, freqHz: carrierHz, widthHz: UMTS.widthHz }], filterHz: UMTS.filterHz, carrierKhz: Math.round(carrierHz / 1e3) };
  }

  /** How the advertisements heard on one channel of Bluetooth LE go on. */
  private bleJob(t: CaptureTarget, centerHz: number, channelHz: number): CapturePlan {
    return { centerHz, sampleRate: BLE_FOLLOW.sampleRate, seconds: BLE_FOLLOW.seconds, targets: [{ ...t, freqHz: channelHz, widthHz: BLE_FOLLOW.widthHz }], filterHz: BLE_FOLLOW.filterHz };
  }

  /** A block too wide for one capture, in a band 5G uses in such blocks: captures side by side, each looking at its own
   *  part of it. */
  private nrBlockJobs(t: CaptureTarget): CapturePlan[] {
    return (nrCentres(t.freqHz, t.widthHz) ?? []).map((centerHz) => ({
      centerHz,
      sampleRate: WIDE.sampleRate,
      seconds: WIDE.seconds,
      targets: [{ ...t, freqHz: centerHz, widthHz: NR.filterHz }],
      filterHz: NR.filterHz,
    }));
  }

  /** One capture per TV channel, centred on it, at its elementary rate. */
  private tvJobs(id: RadioId, targets: CaptureTarget[]): CapturePlan[] {
    if (!targets.length) return [];
    const { kind, minHz, maxHz } = this.snap.radios[id];
    const recorded = RADIOS[kind].file ? tvChannelRecorded(minHz, maxHz) : null;
    const dtmb = (t: CaptureTarget) => !!(t.key.startsWith("e") && this.inventory.emitters.get(Number(t.key.slice(1)))?.identity?.dtmb);
    const seconds = (ts: CaptureTarget[]) => (ts.some(dtmb) ? DTMB_S : TV.seconds);
    if (recorded) return [{ centerHz: recorded.centreHz, sampleRate: recorded.widthHz * TV.ratePerHz, seconds: seconds(targets), targets }];
    const by = new Map<number, CaptureTarget[]>();
    for (const t of targets) {
      const c = tvChannelCentre(t.freqHz)!;
      by.set(c, [...(by.get(c) ?? []), t]);
    }
    return [...by].map(([centerHz, ts]) => ({
      centerHz,
      sampleRate: (tvChannelAt(centerHz)?.widthHz ?? 8e6) * TV.ratePerHz,
      seconds: seconds(ts),
      targets: ts,
    }));
  }

  /** An LTE carrier: a capture centred on it; one known (from its MIB) to be 15 or 20 MHz wide gets the 20 MHz
   *  filter, which lets a little of the neighbours fold onto its edges but no longer cuts them off. One whose cell has
   *  warnings on the air gets a capture that holds a few of their rounds. */
  private lteJob(t: CaptureTarget, carrierHz: number, cell?: LteCellInfo | null): CapturePlan {
    const filterHz = (cell?.mib?.n_rb ?? 0) >= 75 ? 20e6 : undefined;
    const round = cell?.sib1?.warnings_ms;
    const seconds = round ? Math.min(LTE.warningsS, LTE.seconds + (4 * round) / 1e3) : LTE.seconds;
    return { centerHz: carrierHz, sampleRate: LTE.sampleRate, seconds, targets: [t], filterHz, carrierKhz: Math.round(carrierHz / 1e3), warningsHz: round ? carrierHz : undefined };
  }

  /** A navaid: one long narrow capture centred on it. */
  /** A radar: its pulses for several seconds, tuned to it. */
  private pulseJob(t: CaptureTarget): CapturePlan {
    return { centerHz: t.freqHz, sampleRate: PULSE.sampleRate, seconds: PULSE.seconds, targets: [t], pulses: true };
  }

  /** One capture per ITS channel (10 MHz, 5860–5900 MHz), centred on it, and one of all 20 MHz above them. */
  private v2xJobs(targets: CaptureTarget[]): CapturePlan[] {
    const by = new Map<number, CaptureTarget[]>();
    const upper = targets.filter((t) => t.freqHz >= CV2X.centerHz - 10e6);
    for (const t of targets.filter((t) => !upper.includes(t))) {
      const c = 5860e6 + 10e6 * Math.max(0, Math.min(6, Math.round((t.freqHz - 5860e6) / 10e6)));
      by.set(c, [...(by.get(c) ?? []), t]);
    }
    const jobs = [...by].map(([centerHz, ts]) => ({ centerHz, sampleRate: V2X.sampleRate, seconds: V2X.seconds, targets: ts, filterHz: V2X.filterHz }));
    return upper.length ? [...jobs, { ...CV2X, targets: upper }] : jobs;
  }

  private vorJob(t: CaptureTarget): CapturePlan {
    return { centerHz: t.freqHz, sampleRate: VOR.sampleRate, seconds: VOR.seconds, targets: [t], narrow: true };
  }

  /** One capture per DAB block, centred on it. */
  private dabJobs(targets: CaptureTarget[]): CapturePlan[] {
    const by = new Map<number, CaptureTarget[]>();
    for (const t of targets) {
      const c = dabBlockCentre(t.freqHz)!;
      by.set(c, [...(by.get(c) ?? []), t]);
    }
    return [...by].map(([centerHz, ts]) => ({ centerHz, sampleRate: DAB.sampleRate, seconds: DAB.seconds, targets: ts }));
  }

  /** One capture per 2.4 GHz channel, centred on it (targets on the same channel share it). */
  private wifiJobs(targets: CaptureTarget[]): CapturePlan[] {
    const by = new Map<number, CaptureTarget[]>();
    for (const t of targets) for (const c of wifiCentres(t)) by.set(c, [...(by.get(c) ?? []), t]);
    return [...by].map(([centerHz, ts]) => ({ centerHz, sampleRate: WIFI.sampleRate, seconds: WIFI.seconds, targets: ts }));
  }

  private job(id: RadioId, targets: CaptureTarget[], sampleRate: number, seconds: number, avoidDc: boolean): CapturePlan {
    const lo = Math.min(...targets.map((t) => t.freqHz));
    const hi = Math.max(...targets.map((t) => t.freqHz));
    let centerHz = (lo + hi) / 2;
    // HackRF's DC spike sits at the centre: keep narrow targets off it
    const r = this.snap.radios[id];
    if (avoidDc && targets.some((t) => Math.abs(t.freqHz - centerHz) < 120e3)) centerHz = aside(r, centerHz, shiftOf(RADIOS[r.kind]));
    return { centerHz, sampleRate, seconds, targets };
  }

  private runNextJob(id: RadioId) {
    if (this.inFlight.has(id)) return;
    clearTimeout(this.jobTimers.get(id));
    // in trouble, or doing something else: the sweep brings it back
    if (!this.canCapture(id)) return this.endRound(id);
    if (this.analyzingBy(id) >= MAX_ANALYZING) {
      // "identified" goes on from here; the timer is for an analysis that never answers
      this.jobTimers.set(id, setTimeout(() => this.runNextJob(id), 2_000));
      return;
    }
    const q = this.queue(id);
    if (!q.length && this.rounds.has(id)) q.push(...this.pull(id));
    const next = q.shift();
    if (!next) return this.endRound(id);
    const job = { ...next, id: this.nextJobId++ };
    this.inFlight.set(id, job);
    this.sent.set(job.id, job);
    for (const t of job.targets) for (const k of keysOf(t)) this.tried.set(k, Date.now());
    if (job.carrierKhz !== undefined) this.lteTried.set(job.carrierKhz, Date.now());
    this.setRecognition();
    this.toRadio(id, { type: "capture", id: job.id, centerHz: job.centerHz, sampleRate: job.sampleRate, seconds: job.seconds, narrow: job.narrow, filterHz: job.filterHz, pulses: job.pulses, dvbtHz: job.dvbtHz });
  }

  /** How many captures the radio's recognition worker has still to answer. */
  private analyzingBy(id: RadioId): number {
    const mine = [...this.analyzing].filter(([, a]) => a.radio === id);
    // they are analysed in turn: the first is the one that never answers
    if (!mine.length || Date.now() - mine[0][1].at <= ANALYSIS_TIMEOUT_MS) return mine.length;
    this.restartIdentifier(id, mine[0][0]);
    return 0;
  }

  /** The radio's recognition worker. */
  private identifierOf(id: RadioId): Worker | undefined {
    const w = this.workers.get(id);
    if (!w || w.identifier) return w?.identifier;
    const worker = new Worker(new URL("./radio/analysis.worker.ts", import.meta.url), { type: "module" });
    worker.onmessage = (e: MessageEvent<FromAnalysis>) => this.onAnalysis(id, e.data);
    worker.onerror = (e) => {
      console.error("recognition worker", e.message);
      const first = [...this.analyzing].find(([, a]) => a.radio === id);
      if (w.identifier === worker) this.restartIdentifier(id, first?.[0]);
      if (this.rounds.has(id)) this.runNextJob(id);
    };
    return (w.identifier = worker);
  }

  /** The radio's recognition worker failed, or does not answer (capture `culprit`): a new one for the next capture.
   *  What else it had is lost with it, and comes up again in a later round. */
  private restartIdentifier(id: RadioId, culprit?: number) {
    const w = this.workers.get(id);
    w?.identifier?.terminate();
    if (w) w.identifier = undefined;
    for (const [n, a] of this.analyzing) {
      if (a.radio !== id) continue;
      if (n === culprit) for (const k of a.keys) this.tried.set(k, Date.now() + FAILED_RETRY_MS - RETRY_MS);
      this.analyzing.delete(n);
    }
    this.setRecognition();
  }

  /** A capture came back (or failed): the next one. */
  private captureDone(id: RadioId, jobId: number) {
    const job = this.inFlight.get(id);
    if (job?.id !== jobId) return;
    this.inFlight.delete(id);
    this.round.done = Math.min(this.round.total, this.round.done + job.signals);
    this.setRecognition();
    this.runNextJob(id);
  }

  /** The sweep stops for captures and goes on once they are done. */
  private hold(id: RadioId, on: boolean) {
    if (this.held.has(id) === on) return;
    if (on) this.held.add(id);
    else this.held.delete(id);
    this.toRadio(id, { type: "hold", on });
  }

  /** Forgets the captures waiting (one radio's, or all); one already under way still gets analysed. */
  private dropJobs(id?: RadioId) {
    for (const k of new Set(id ? [id] : [...this.jobs.keys(), ...this.inFlight.keys(), ...this.held])) {
      const left = [...(this.jobs.get(k) ?? []), this.inFlight.get(k)].reduce((n, j) => n + (j?.signals ?? 0), 0);
      this.round.total = Math.max(this.round.done, this.round.total - left);
      clearTimeout(this.jobTimers.get(k));
      this.jobs.delete(k);
      this.inFlight.delete(k);
      this.rounds.delete(k);
      this.hold(k, false);
    }
    // nobody is left to go through the list
    if (!this.rounds.size) {
      this.round.total = Math.max(this.round.done, this.round.total - this.pool.size);
      this.pool.clear();
    }
    this.setRecognition();
  }

  /** A capture of a transmitter whose frequency is known exactly: what it says about the radio's clock. `ppm`: the
   *  correction the capture was tuned with, null when that is not known (its record went with a restart of the
   *  analysis). */
  private clockFrom(r: Identified, radio: RadioId, ppm: number | null) {
    const reading = ppm === null ? null : clockReading(r, Date.now(), ppm);
    const state = this.snap.radios[radio];
    if (!reading || !state) return;
    const clock = withReading(state.clock, reading);
    this.setRadio(radio, { clock });
    const owner = this.workers.get(radio)?.owner;
    if (owner && typeof localStorage !== "undefined") localStorage.setItem(CLOCK_KEY, JSON.stringify({ ...savedClocks(), [owner]: clock }));
    if (clockPpm(clock) !== clockPpm(state.clock)) this.sendClock(radio, clock);
  }

  /** The radio tunes with its clock error made up for, once it is known: the readings are of the radio's own error, so
   *  the correction never counts itself. */
  private sendClock(radio: RadioId, readings: readonly ClockReading[]) {
    const ppm = clockPpm(readings);
    if (ppm !== null) this.toRadio(radio, { type: "clock", ppm });
  }

  private async applyIdentified(results: Identified[], radio: RadioId, ppm: number | null) {
    for (const r of results) {
      this.clockFrom(r, radio, ppm);
      // a merged target ("e12+e15") speaks for every piece it was made of
      for (const key of r.key.split("+")) {
        let id: number | undefined;
        // a look for satellites speaks only for them: the first ones found get a transmitter of their own, the sweep
        // never seeing them
        const looked = GNSS_BANDS.find((b) => key === gnssKey(b) || (key.startsWith("e") && this.inventory.emitters.get(Number(key.slice(1)))?.identity?.class === b.class));
        if (looked && !r.gnss?.satellites.length) continue;
        const state = this.snap.radios[radio];
        const inWhole = key === WHOLE_KEY && state ? foundInWhole(r, wholeOf(state.minHz, state.maxHz), !state.signals.length) : null;
        if (key === WHOLE_KEY && !inWhole) continue;
        if (looked && !key.startsWith("e")) {
          // several captures of one look, each under the key from before there was a transmitter
          const had = [...this.inventory.emitters.values()].find((e) => e.identity?.class === looked.class);
          id = (had ?? (await this.inventory.found(radio, gnssSignal(looked), this.here))).id;
        }
        else if (inWhole) id = (this.inventory.match(inWhole) ?? (await this.inventory.found(radio, inWhole, this.here))).id;
        else if (key.startsWith("e")) id = Number(key.slice(1));
        else {
          const f = Number(key.slice(1)) * 1e3;
          id = this.inventory.match({ freq: f, freq_lo: f - 50e3, freq_hi: f + 50e3 } as DetectedSignal)?.id;
        }
        if (id === undefined) continue;
        const at = carriersAt(r, this.inventory.emitters.get(id)?.freq);
        const ism = cardAndBeside(r.ism, r.classification.class).card;
        // another radio, on another antenna, may not hear what this one's sweep does
        const stands = this.inventory.emitters.get(id)?.radios.includes(radio) ? r.stands_db : null;
        const notable = await this.inventory.setIdentity(id, at.c, r.rds, at.lte, r.ble, r.adsb, r.tetra, r.dect, { measured: r.freq_hz, channel: r.channel_hz, width: r.width_hz, stands, alone: key === r.key }, ism, r.wifi, r.dab, r.dvbt2, r.vor, r.gsm, r.dmr, r.sonde, at.nr, r.voice, r.nbiot, {
          umts: at.umts,
          pager: r.pager,
          eot: r.eot,
          argos: r.argos,
          uat: r.uat,
          meteor: r.meteor,
          geosat: r.geosat,
          orbcomm: r.orbcomm,
          nfm: r.nfm,
          dme: r.dme,
          iridium: r.iridium,
          gnss: r.gnss,
          radar: r.radar,
          v2x: r.v2x,
          dsc: r.dsc,
          mpt1327: r.mpt1327,
          r09: r.r09,
          tetrapol: r.tetrapol,
          packet: r.packet,
          drm: r.drm,
          cdr: r.cdr,
          hd: r.hd,
          video: r.video,
          dvbt: r.dvbt,
          isdbt: r.isdbt,
          atsc: r.atsc,
          atsc3: r.atsc3,
          dtmb: r.dtmb,
          dvbs: r.dvbs,
          constellation: constellationAt(r, at),
          eye: r.eye,
          broadcasts: r.broadcasts,
        });
        // the sweep never finds the satellites, nor what fills a recording: the look keeps them listed, as an analysis
        // keeps what it found
        const heard = r.gnss?.satellites.length ? GNSS_BANDS.find((b) => b.class === r.classification.class) : undefined;
        const listed = heard ? gnssSignal(heard) : inWhole;
        if (listed) this.keepListed(radio, id, listed);
        // one line per transmitter, not per piece of a merged target
        const known = this.inventory.emitters.get(id);
        if (key === r.key.split("+")[0]) this.tell(alertsIn({ ...r, rds: r.rds && mergeRds(known?.rds, r.rds) }, Date.now(), listenerAt(this.snap)), known);
        if (notable && key === r.key.split("+")[0]) {
          const e = this.inventory.emitters.get(id)!;
          // "Identified: Unrecognised transmitter" says nothing: a transmitter no decoder knows is a new device
          const unknown = e.identity?.ism?.devices.every((d) => d.model === PULSES) ? e.identity.ism.devices[0] : undefined;
          if (unknown) void this.log({ at: Date.now(), kind: "device", emitterId: id, freq: e.freq, name: deviceName(unknown.message), family: "data" });
          else void this.log({ at: Date.now(), kind: "identified", emitterId: id, freq: e.freq, name: nameOf(e), family: e.identity?.family });
        }
      }
    }
    for (const r of results) {
      const { beside } = cardAndBeside(r.ism, r.classification.class);
      if (beside.length) await this.addDevices(beside);
      if (r.sarsat) await this.addBeacons(addSarsat(undefined, r.sarsat, Date.now() - HEARD_AGO_MS));
      if (r.ais) await this.addShips(r.ais, Date.now() - HEARD_AGO_MS);
      if (r.acars?.messages.length) await this.keepAcars(r.acars.messages, Date.now() - HEARD_AGO_MS);
      if (r.hfdl) await this.keepHfdl(r.hfdl, Date.now() - HEARD_AGO_MS, r.hfdl.bursts);
    }
    this.setRecognition({ done: this.snap.recognition.done + results.length });
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    // a cell that names its country settles the region
    this.updateRegion();
    // a 5G cell whose SIB1 lay outside the capture, the same way
    for (const r of results)
      for (const c of r.nr) if (c.cut_off && !c.sib1 && nrNames(c)) this.captureCell(r, c.freq_hz, (t) => this.nrJob(t, c.freq_hz));
    // a 3G one says who it is over a longer time than a wide capture takes
    for (const r of results)
      for (const c of r.umts) if (c.cell_id === null || c.lac === null) this.captureCell(r, c.freq_hz, (t) => this.umtsJob(t, c.freq_hz));
    // a wide DVB-S carrier's programmes are not named in the moment that a wide capture takes
    for (const r of results) {
      const [d, hz] = [r.dvbs, r.freq_hz];
      if (!d || hz === null || d.generic || d.ts?.services.some((s) => s.name) || dvbsWidth(d) <= NARROW_MAX_HZ) continue;
      this.captureCell(r, hz, (t) => dvbsJob(t, hz, dvbsWidth(d), NARROW));
    }
    // an LTE carrier whose SIB1 did not come through (cut off at the capture's edge, most often): once more,
    // centred on it, by a radio that captures wide
    for (const r of results)
      for (const c of r.lte)
        if (c.cells.length && !c.cell?.sib1) this.captureCell(r, c.freq_hz, (t) => this.lteJob({ ...t, widthHz: c.occupied_hz || 9e6 }, c.freq_hz, c.cell));
    // Bluetooth LE that only said where it goes on
    for (const r of results) {
      const centerHz = r.ble && followHz(r.ble);
      if (centerHz) this.captureCell(r, centerHz, (t) => this.bleJob(t, centerHz, bleChannelHz(r.ble!.channels[0])));
    }
  }

  /** One more capture, for a cell of its own (or where an advertisement goes on), unless it had one lately. */
  private captureCell(r: Identified, hz: number, plan: (t: CaptureTarget) => CapturePlan) {
    const k = Math.round(hz / 1e3);
    if (Date.now() - (this.lteTried.get(k) ?? 0) < LTE_RETRY_MS) return;
    const id = this.radiosFor("capture", hz).find((x) => RADIOS[this.snap.radios[x].kind].capture.wide && this.canCapture(x));
    if (!id) return;
    this.lteTried.set(k, Date.now());
    this.queue(id).unshift({ ...plan({ key: r.key, freqHz: hz, widthHz: 9e6 }), signals: 1 });
    this.addToRound(1);
    this.setRecognition();
    this.runNextJob(id);
  }

  /** Recognise one signal now (from its card), on the first free radio that can. */
  recognizeNow(s: DetectedSignal) {
    const c = this.recognizable(s);
    const id = this.radiosFor("capture", s.freq).find((x) => this.canCapture(x) && this.takes(x, c));
    if (!id) return;
    const jobs = this.jobsFor(id, [c]);
    if (!jobs.length) return;
    this.addToRound(1);
    this.queue(id).unshift(...counted(jobs, 1));
    this.hold(id, true);
    this.setRecognition();
    this.runNextJob(id);
  }

  /** Why a detection `radio` found is not recognised yet (see Unchecked). */
  uncheckedWhy(s: DetectedSignal, radio: RadioId): Unchecked {
    const why = notWorth(s, this.snap.radios[radio]?.kind ?? DEFAULT_RADIO);
    if (why) return why;
    const c = { s, e: this.inventory.match(s) };
    return Object.keys(this.snap.radios).some((id) => this.workers.has(id) && this.takes(id, c) && !this.lacksDvbt(id, s, c.e)) ? "queued" : "wide";
  }

  /** A radio could recognise this signal now. */
  canRecognize(s: DetectedSignal): boolean {
    const c = this.recognizable(s);
    return this.radiosFor("capture", s.freq).some((x) => this.canCapture(x) && this.takes(x, c));
  }

  /** A signal to recognise from its card: satellites by a look at their band, as the rounds take it. */
  private recognizable(s: DetectedSignal): Candidate {
    const e = this.inventory.match(s);
    const band = GNSS_BANDS.find((b) => b.class === e?.identity?.class);
    return band ? { s: gnssSignal(band), e, probe: "gnss" } : { s, e };
  }

  setRecognitionEnabled(on: boolean) {
    localStorage.setItem(RECOGNITION_KEY, on ? "on" : "off");
    this.setRecognition({ enabled: on });
    if (!on) this.dropJobs();
    else for (const id of this.workers.keys()) this.beginRound(id);
  }

  setBandPlan(p: BandPlan) {
    localStorage.setItem(BAND_PLAN_KEY, p);
    this.set({ bandPlan: p });
  }

  /** The interface language; everything re-renders in it. */
  async setLang(l: Lang) {
    await applyLang(l);
    this.set({ lang: getLang() });
  }

  /** Another APRS channel than the region's (null: the region's). */
  setAprsChannel(hz: number | null) {
    setAprsHz(hz);
    this.bump();
  }

  /** The user's region, or "auto" to guess it again. */
  setRegion(choice: RegionId | "auto") {
    localStorage.setItem(REGION_KEY, choice);
    this.updateRegion();
  }

  /** Picks the region: the user's choice, else the country of the cells heard (MCC), else the time zone. */
  private updateRegion() {
    const choice = (localStorage.getItem(REGION_KEY) as RegionId | "auto" | null) ?? "auto";
    let next: RegionState;
    if (choice !== "auto") {
      next = { choice, id: choice, country: null, source: "user" };
    } else {
      const mccs: number[] = [];
      for (const e of this.inventory.emitters.values()) {
        const i = e.identity;
        if (!i) continue;
        if (i.gsm?.mcc) mccs.push(Number(i.gsm.mcc));
        for (const p of i.lte?.cell?.sib1?.plmns ?? []) mccs.push(Number(p.mcc));
        for (const p of i.nr?.sib1?.plmns ?? []) mccs.push(Number(p.mcc));
        for (const p of i.nbiot?.plmns ?? []) mccs.push(Number(p.mcc));
        if (i.umts?.plmn) mccs.push(Number(i.umts.plmn.mcc));
        if (i.tetra) mccs.push(i.tetra.mcc);
      }
      const g = guessFromNetworks(mccs) ?? guessFromTimeZone(Intl.DateTimeFormat().resolvedOptions().timeZone);
      next = { choice, ...g };
    }
    const cur = this.snap.region;
    if (cur.choice === next.choice && cur.id === next.id && cur.country === next.country && cur.source === next.source) return;
    setActiveRegion(next.id, next.country);
    this.set({ region: next });
  }

  // ---------- listening ----------

  /** Tunes a radio to a channel and plays it; that radio's sweep pauses meanwhile, the others go on. A free radio
   *  goes first, and of those the one the scan misses least (an RTL stick before a HackRF). */
  listen(freqHz: number, settings: ListenSettings, emitterId?: number) {
    const cur = this.snap.listening;
    const air = settings.mode === "air";
    const id = this.takeRadio(air ? "airband" : "listen", freqHz, cur?.radio, settings.mode === "dab" ? DAB_WIDTH_HZ : air ? AIRBAND.widthHz : 0);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopListen" });
    const e = emitterId !== undefined ? this.inventory.emitters.get(emitterId) : undefined;
    this.elementSound.stop();
    this.set({ listening: { radio: id, freqHz, emitterId, settings, station: e?.rds ?? null, hd: settings.mode === "wfm" ? e?.identity?.hd : undefined, powerDb: null, open: false, live: false } });
    // 50 µs de-emphasis everywhere except the Americas and South Korea (75 µs); no such region is offered yet
    this.toRadio(id, { type: "listen", freqHz, settings, deemphasisUs: deemphasisUs() });
  }

  /** Every channel of the airband at once: plays the one somebody speaks on. */
  listenAirband() {
    this.listen(AIRBAND.hz, airSettings(this.airHeard()));
  }

  /** Channels of the airband heard in this visit, by frequency. */
  airHeard(): AirChannel[] {
    return this.inventory.visit?.air ?? [];
  }

  /** Keeps the channel at `hz` out of the speaker while the whole airband plays, in this visit. */
  async skipAirChannel(hz: number) {
    await this.changeAir(skipAir(this.airHeard(), hz, Date.now()));
  }

  async playSkippedAir() {
    await this.changeAir(this.airHeard().map(({ skip: _, ...c }) => c));
  }

  private async changeAir(channels: AirChannel[]) {
    const l = this.snap.listening;
    if (l?.settings.mode === "air") this.tune({ settings: airSettings(channels) });
    await this.inventory.saveAir(channels);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** Some radio can play `freqHz`. */
  canListen(freqHz: number): boolean {
    return this.canDo("listen", freqHz);
  }

  /** Another frequency or other settings while listening (the radio retunes only when it has to). */
  tune(change: { freqHz?: number; settings?: ListenSettings }) {
    const l = this.snap.listening;
    if (!l) return;
    // within what the listening radio receives
    const r = this.snap.radios[l.radio];
    const wanted = change.freqHz ?? l.freqHz;
    const freqHz = Math.round(r ? nearest(r, wanted) : wanted);
    // a new frequency is no longer the signal the card was about (RDS and the programmes of HD Radio included)
    const moved = Math.abs(freqHz - l.freqHz) > 100e3;
    const { hdProgram, ...others } = change.settings ?? l.settings;
    const settings = hdProgram === undefined || moved ? others : { ...others, hdProgram };
    if (freqHz !== l.freqHz || settings.mode !== l.settings.mode || settings.drmId !== l.settings.drmId) this.elementSound.stop();
    this.set({
      listening: { ...l, freqHz, settings, emitterId: moved ? undefined : l.emitterId, station: moved ? null : l.station, hd: moved ? undefined : l.hd, hdSound: undefined, warning: freqHz === l.freqHz ? l.warning : undefined, signed: freqHz === l.freqHz ? l.signed : undefined, called: freqHz === l.freqHz ? l.called : undefined, bus: freqHz === l.freqHz ? l.bus : undefined, clock: freqHz === l.freqHz ? l.clock : undefined, typed: undefined },
    });
    // a turn of the wheel brings many steps: the radio gets the last one
    if (this.tuneTimer) clearTimeout(this.tuneTimer);
    this.tuneTimer = setTimeout(() => {
      this.tuneTimer = null;
      const now = this.snap.listening;
      if (now) this.toRadio(now.radio, { type: "listen", freqHz: now.freqHz, settings: now.settings, deemphasisUs: deemphasisUs() });
    }, 120);
  }

  /** Dev only: writes the last captures to skany/dumps through the dev server; returns their names. */
  async dumpCaptures(): Promise<string[]> {
    for (const d of this.dumps) await fetch(`/__dump?name=${d.name}`, { method: "POST", body: d.cs8 });
    return this.dumps.map((d) => d.name);
  }

  /** A radio that records this signal's IQ: one reaching it that samples as fast as its width needs. */
  private recorder(e: Entry): RadioId | undefined {
    const all = this.radiosFor("record", e.s.freq).filter((id) => {
      const r = this.snap.radios[id];
      return RADIOS[r.kind].maxRecordFs >= recordingPlan(e, r).sampleRate;
    });
    return all.find((id) => this.recordsNow(id)) ?? all[0];
  }

  /** How this signal's IQ would be recorded, by the radio that would do it. */
  recording(e: Entry): RecordingPlan {
    const id = this.recorder(e);
    return recordingPlan(e, id === undefined ? undefined : this.snap.radios[id]);
  }

  /** Free, or in a session that lets a capture in. */
  private recordsNow(id: RadioId): boolean {
    return this.busyWith(id) === null || RADIOS[this.snap.radios[id].kind].capture.inSession;
  }

  canRecord(e: Entry): boolean {
    return this.recorder(e) !== undefined;
  }

  /** Why recording this signal can't start now (null: it can). */
  whyNotRecord(e: Entry): string | null {
    const id = this.recorder(e);
    if (!id || this.recordsNow(id)) return null;
    return tr("The radio that would record it is busy with something else. Stop that first.");
  }

  /** Records `seconds` of IQ around a signal and keeps it as a SigMF archive to download; the sweep pauses meanwhile. The
   *  rate follows the signal's width; at most 100 MB. */
  recordIq(e: Entry, seconds: number) {
    const radio = this.recorder(e);
    if (!radio || !this.recordsNow(radio) || this.snap.recording?.state === "recording") return;
    const { sampleRate, centerHz, signalHz, maxSeconds } = recordingPlan(e, this.snap.radios[radio]);
    const secs = Math.min(seconds, maxSeconds);
    const id = this.nextRecordingId++;
    const id_ = e.identity;
    const evidence = id_?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];
    const geo = this.snap.geo.status === "ok" ? { lat: this.snap.geo.position.lat, lon: this.snap.geo.position.lon } : undefined;
    this.iqRecordings.set(id, {
      key: e.key,
      seconds: secs,
      radio,
      sampleRate,
      centerHz,
      signalHz,
      hw: this.snap.radios[radio].name,
      lowerHz: e.s.freq_lo,
      upperHz: e.s.freq_hi,
      label: e.emitter?.label || (id_ && id_.family !== "unknown" ? classLabel(id_, e.rds) : undefined),
      comment: evidence.length ? evidence.join("; ") : undefined,
      geo,
    });
    this.set({ recording: { key: e.key, state: "recording", seconds: secs, sampleRate } });
    this.toRadio(radio, { type: "capture", id, centerHz, sampleRate, seconds: secs });
  }

  // ---------- kept recordings ----------

  private async openKept() {
    try {
      const all = await this.keptFiles.open();
      for (const k of all) if (k.kind) this.keptKinds.add(k.kind);
      this.set({ kept: [...this.snap.kept, ...all.map((k) => ({ ...k, url: URL.createObjectURL(k.blob), stored: true }))] });
    } catch (err) {
      console.error("the kept recordings could not be opened", err);
    }
  }

  /** What a radio's session is tuned to; null when none is on, or nothing came yet. */
  private sessionHz(id: RadioId): number | null {
    const s = this.snap;
    const on = [s.listening, s.watching, s.picturing, s.tracking, s.sensing, s.aprs, s.dmr, s.sonde, s.meteor, s.geosat, s.acars, s.hfdl, s.aero, s.timecode, s.navtex, s.safetynet, s.hams, s.sstv, s.dsc, s.sarsat, s.trails, s.hydrogen, s.galileo, s.ais].find((x) => x?.radio === id);
    if (s.vdl2?.radio === id) return s.vdl2.live ? region().vdl2[0] : null;
    return on?.live ? on.freqHz : null;
  }

  /** A radio has the last seconds of a session to keep. Not where its own demodulator receives: no samples come then. */
  hasLast(id: RadioId): boolean {
    const own = this.snap.watching?.radio === id && !RADIOS[this.snap.radios[id].kind].features.has("tv");
    return this.sessionHz(id) !== null && !own;
  }

  /** Keeps the last seconds that a radio received in its session. */
  keepLast(id: RadioId) {
    if (!this.hasLast(id) || [...this.iqRecordings.values()].some((r) => r.radio === id && "last" in r)) return;
    const l = this.snap.listening;
    this.askLast(id, Infinity, { last: true }, l?.radio === id ? playingName(l) ?? undefined : undefined);
  }

  private askLast(radio: RadioId, bytes: number, what: { last: true } | { kind: string }, label?: string) {
    const l = this.snap.listening;
    const signalHz = (l?.radio === radio && l.air) || this.sessionHz(radio);
    if (signalHz === null) return;
    const half = l?.radio === radio ? l.settings.bandwidthHz / 2 : 0;
    const id = this.nextRecordingId++;
    // the rate and the centre come with the samples
    this.iqRecordings.set(id, { ...what, radio, sampleRate: 0, centerHz: 0, signalHz, hw: this.snap.radios[radio].name, lowerHz: signalHz - half, upperHz: signalHz + half, label });
    this.toRadio(radio, { type: "keepLast", id, bytes });
  }

  /** Kinds of signals get their recording from this radio: a real one, and not a recording that plays. */
  private keepsFirst(id: RadioId): boolean {
    return this.snap.keepFirst && !this.snap.keptFull && !this.snap.playback && !isDemo() && !RADIOS[this.snap.radios[id].kind].file;
  }

  /** The last seconds of a session that has just read a kind of signal for the first time. */
  private keepLastFor(id: RadioId, kind: string) {
    if (this.keptKinds.has(kind) || personal(kind) || !firstBytes(kind) || !this.hasLast(id)) return;
    this.keptKinds.add(kind);
    this.askLast(id, firstBytes(kind), { kind }, kindLabel(kind));
  }

  /** A capture in which recognition has read a kind of signal for the first time. */
  private keepRead(radio: RadioId, results: Identified[], c: Captured, cs8: ArrayBuffer) {
    for (const r of results) {
      const kind = kindIn(r);
      const target = c.targets.find((t) => t.key === r.key);
      if (!kind || personal(kind) || !target || this.keptKinds.has(kind) || !this.snap.radios[radio]) continue;
      this.keptKinds.add(kind);
      const signalHz = r.channel_hz ?? r.freq_hz ?? target.freqHz;
      const half = (r.width_hz ?? target.widthHz) / 2;
      const comment = r.classification.evidence.map(evidenceText).filter(Boolean).join("; ") || undefined;
      const info = { sampleRate: c.sampleRate, centerHz: c.centerHz, signalHz, hw: this.snap.radios[radio].name, lowerHz: signalHz - half, upperHz: signalHz + half, label: kindLabel(kind), comment };
      // the other kinds in it get theirs from another capture
      return void this.keep(info, cs8, c.end, kind);
    }
  }

  /** A recording that was asked for has come. */
  private recorded(rec: Awaited, m: { cs8: ArrayBuffer; sampleRate: number; centerHz: number }) {
    // where the radio really was: some tune only near what they are asked for
    const info = { ...rec, sampleRate: m.sampleRate, centerHz: m.centerHz };
    void this.keep(info, m.cs8, Date.now(), "kind" in rec ? rec.kind : undefined).then((k) => {
      if (!k) return;
      if ("last" in rec) this.set({ justKept: [...this.snap.justKept, k.id] });
      if ("key" in rec) this.set({ recording: { key: rec.key, state: "ready", seconds: rec.seconds, sampleRate: rec.sampleRate, file: k.file, url: k.url, bytes: k.blob.size } });
    });
  }

  /** Puts samples received until `end` among the kept recordings. Null: there was no room for one that nobody asked for. */
  private async keep(info: Omit<RecordingInfo, "start" | "name">, cs8: ArrayBuffer, end: number, kind?: string): Promise<KeptFile | null> {
    const seconds = cs8.byteLength / 2 / info.sampleRate;
    const start = new Date(end - seconds * 1000);
    const { file, blob } = sigmfArchive({ ...info, name: recordingName(info.signalHz, start), start }, cs8);
    const k: Kept = { id: Math.max(Date.now(), (this.snap.kept[0]?.id ?? 0) + 1), name: info.label ?? "", kind, hz: info.signalHz, at: +start, seconds, file, blob };
    const stored = await this.keptFiles.add(k);
    if (kind && !stored) {
      this.keptKinds.delete(kind);
      this.set({ keptFull: true });
      return null;
    }
    const f = { ...k, url: URL.createObjectURL(blob), stored };
    this.set({ kept: [f, ...this.snap.kept] });
    return f;
  }

  /** Takes a recording of the last seconds off the receiver; it stays in the settings. */
  closeKept(k: KeptFile) {
    this.set({ justKept: this.snap.justKept.filter((id) => id !== k.id) });
  }

  async removeKept(...files: KeptFile[]) {
    const gone = new Set(files);
    for (const k of files) {
      URL.revokeObjectURL(k.url);
      if (k.kind) this.keptKinds.delete(k.kind);
      if (this.snap.recording?.url === k.url) this.set({ recording: null });
    }
    this.set({ kept: this.snap.kept.filter((k) => !gone.has(k)), justKept: this.snap.justKept.filter((id) => !files.some((k) => k.id === id)), keptFull: false });
    for (const k of files) await this.keptFiles.remove(k.id);
  }

  setKeepFirst(on: boolean) {
    localStorage.setItem(KEEP_FIRST_KEY, on ? "on" : "off");
    this.set({ keepFirst: on, keptFull: false });
  }

  setAwake(on: boolean) {
    localStorage.setItem(AWAKE_KEY, on ? "on" : "off");
    this.set({ awake: on });
  }

  setVolume(v: number) {
    this.audio.setVolume(v);
    localStorage.setItem(VOLUME_KEY, String(v));
    this.set({ volume: v });
  }

  // ---------- television ----------

  /** Shows a programme of the multiplex on `freqHz` (its channel's or carrier's centre, `widthHz` wide) live; that radio's
   *  sweep pauses meanwhile. Another programme of the same channel goes on in the same stream. */
  watch(system: TvSystem, freqHz: number, widthHz: number, service: number | null, emitterId?: number) {
    const cur = this.snap.watching;
    // a radio that records the whole channel first: its spectrum stays live
    const own = system === "dvbt" && !this.canDo("tv", freqHz, widthHz);
    const id = this.takeRadio(own ? "dvbt" : isDvbs(system) ? dvbsFeature(widthHz) : "tv", freqHz, cur?.radio, widthHz);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopWatch" });
    const same = cur?.radio === id && cur.freqHz === freqHz && cur.system === system;
    this.set({
      watching: {
        radio: id,
        system,
        freqHz,
        widthHz,
        emitterId: emitterId ?? (same ? cur.emitterId : undefined),
        service,
        status: same ? cur.status : null,
        decodeMs: same ? cur.decodeMs : null,
        frameMs: same ? cur.frameMs : null,
        workers: same ? cur.workers : 0,
        live: same ? cur.live : false,
      },
    });
    this.toRadio(id, { type: "watch", system, freqHz, widthHz, service });
  }

  /** Where to tune for the TV channel holding `hz`: its centre, in a recording of one channel the recording's own. */
  tvCentre(hz: number): number {
    const file = this.snap.playback && Object.values(this.snap.radios).find((r) => RADIOS[r.kind].file);
    const recorded = file && tvChannelRecorded(file.minHz, file.maxHz);
    return recorded ? recorded.centreHz : (tvChannelCentre(hz) ?? hz);
  }

  /** Why no radio can show the multiplex on `freqHz` (null: one can). */
  whyNotWatch(system: TvSystem, freqHz: number, widthHz: number): string | null {
    return this.whyNot(isDvbs(system) ? dvbsFeature(widthHz) : "tv", freqHz, widthHz, system === "dvbt" ? "dvbt" : undefined);
  }

  endWatching() {
    const w = this.snap.watching;
    if (!w) return;
    this.toRadio(w.radio, { type: "stopWatch" });
    this.set({ watching: null });
    this.freed(w.radio);
  }

  private tvSinks = new Set<(c: TvChunk) => void>();

  /** The programme's video and sound as they come, for the player; returns what stops it. */
  onTv(f: (c: TvChunk) => void): () => void {
    this.tvSinks.add(f);
    return () => void this.tvSinks.delete(f);
  }

  // ---------- analogue video ----------

  /** Shows analogue video live: the TV channel whose vision carrier is on `freqHz`, or the FM of a camera about it. That
   *  radio's sweep pauses meanwhile. Nothing of the picture is kept. */
  showPicture(freqHz: number, fm: boolean, emitterId?: number) {
    const cur = this.snap.picturing;
    const id = this.takeRadio(fm ? "camera" : "picture", freqHz, cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopPicture" });
    this.set({ picturing: { radio: id, freqHz, fm, emitterId, status: null, dropped: 0, live: false } });
    this.toRadio(id, { type: "picture", freqHz, fm });
  }

  /** Why no radio can show it (null: one can). */
  whyNotPicture(freqHz: number, fm: boolean): string | null {
    return this.whyNot(fm ? "camera" : "picture", freqHz);
  }

  endPicture() {
    const p = this.snap.picturing;
    if (!p) return;
    this.toRadio(p.radio, { type: "stopPicture" });
    this.set({ picturing: null });
    this.freed(p.radio);
  }

  private pictureSinks = new Set<(c: PictureChunk) => void>();

  /** The pictures and the sound as they come, for the player; returns what stops it. */
  onPicture(f: (c: PictureChunk) => void): () => void {
    this.pictureSinks.add(f);
    return () => void this.pictureSinks.delete(f);
  }

  private tape: { tape: SoundTape; start: Date; freqHz: number; name: string | null } | null = null;

  /** Records what the receiver plays from now on, whatever it is tuned to, until endSound or the end of the listening. */
  recordSound() {
    if (this.snap.listening && this.snap.taping === null) this.set({ taping: 0 });
  }

  /** Ends the recording of sound; what there is becomes a file to download. */
  endSound() {
    if (this.snap.taping === null) return;
    this.keepSound();
    this.set({ taping: null });
  }

  /** Sound of what is listened to, on its way to the speakers and the recording. */
  private sounds(samples: Float32Array, rate: number, channels: number) {
    if (!this.snap.listening) return;
    // before the player, which takes the samples away
    this.tapeSound(this.snap.listening, samples, rate, channels);
    this.audio.push(samples, rate, channels);
  }

  /** Nothing plays any more. */
  private async silence() {
    this.elementSound.stop();
    await this.audio.stop();
  }

  private tapeSound(l: Listening, samples: Float32Array, rate: number, channels: number) {
    if (this.snap.taping === null) return;
    // another mode or station may sound at another rate, which one file can't hold
    if (this.tape && !this.tape.tape.takes(samples, rate, channels)) this.keepSound();
    this.tape ??= { tape: new SoundTape(rate, channels), start: new Date(), freqHz: l.freqHz, name: null };
    const t = this.tape;
    t.tape.push(samples);
    // the name may come after the sound
    if (l.freqHz === t.freqHz) t.name ??= playingName(l);
    const seconds = Math.floor(t.tape.seconds);
    if (seconds !== this.snap.taping) this.set({ taping: seconds });
  }

  private keepSound() {
    const t = this.tape;
    this.tape = null;
    if (!t) return;
    const blob = t.tape.wav();
    const sound = { name: t.name, freqHz: t.freqHz, seconds: t.tape.seconds, file: `${recordingName(t.freqHz, t.start)}.wav`, url: URL.createObjectURL(blob), bytes: blob.size };
    this.set({ sounds: [...this.snap.sounds, sound] });
  }

  removeSound(s: SoundFile) {
    URL.revokeObjectURL(s.url);
    this.set({ sounds: this.snap.sounds.filter((x) => x !== s) });
  }

  async endListening() {
    if (this.tuneTimer) clearTimeout(this.tuneTimer);
    this.tuneTimer = null;
    const l = this.snap.listening;
    if (l) this.toRadio(l.radio, { type: "stopListen" });
    this.endSound();
    this.set({ listening: null });
    this.freed(l?.radio);
    await this.silence();
  }

  // ---------- aircraft ----------

  /** Follows aircraft on Mode S at `freqHz` (1090 MHz); the sweep pauses meanwhile. */
  track(freqHz: number, emitterId?: number) {
    const cur = this.snap.tracking;
    const id = this.takeRadio("track", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepSky(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopTrack" });
    }
    this.skySavedAt = Date.now();
    this.emergencies.clear();
    this.set({ tracking: { radio: id, freqHz, emitterId, aircraft: [], frames: 0, seconds: 0, live: false } });
    const p = this.here;
    this.toRadio(id, { type: "track", freqHz, around: p ? { lat: p.lat, lon: p.lon } : null });
  }

  endTracking() {
    const t = this.snap.tracking;
    if (!t) return;
    this.toRadio(t.radio, { type: "stopTrack" });
    void this.keepSky(t);
    this.set({ tracking: null });
    this.freed(t.radio);
  }

  private skySavedAt = 0;
  /** Since when each aircraft followed has been in an emergency. */
  private readonly emergencies = new Map<string, number>();

  /** The last picture of the sky stays on the page and on the signal's card; `ended`: the session is over, worth a
   *  line in the journal (saved meanwhile too, which a reload would lose). */
  private async keepSky(t: Tracking, ended = true) {
    if (!t.aircraft.length) return;
    if (ended) this.set({ skyHeard: { aircraft: t.aircraft, at: Date.now() } });
    const card = this.cardFor(t.emitterId, t.freqHz);
    if (card === undefined) return;
    await this.inventory.setAdsb(card, { frames: t.frames, seconds: t.seconds, aircraft: t.aircraft });
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    if (!ended) return;
    void this.log({
      at: Date.now(),
      kind: "aircraft",
      emitterId: card,
      freq: t.freqHz,
      count: t.aircraft.length,
      detail: t.aircraft.map((a) => a.callsign || a.icao).join(", "),
      family: "aviation",
    });
  }

  // ---------- 433/868 MHz devices ----------

  /** Listens for devices (rtl_433) at `freqHz`; the sweep pauses meanwhile. */
  sense(freqHz: number, emitterId?: number) {
    const cur = this.snap.sensing;
    const id = this.takeRadio("sense", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      // switching to another frequency: what was heard so far stays
      void this.keepDevices(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopSense" });
    }
    // keepDevices updates the saved devices before its first await, so the base includes them
    this.devicesBase = new Map(this.inventory.devices);
    this.devicesSavedAt = Date.now();
    this.set({ sensing: { radio: id, freqHz, emitterId, devices: [], messages: 0, seconds: 0, live: false } });
    this.toRadio(id, { type: "sense", freqHz });
  }

  endSensing() {
    const sn = this.snap.sensing;
    if (!sn) return;
    this.toRadio(sn.radio, { type: "stopSense" });
    void this.keepDevices(sn);
    this.set({ sensing: null });
    this.freed(sn.radio);
  }

  /** Devices heard by monitoring, which has no signal's card to put them on: saved ones, and what is heard right now. */
  devicesBeside(): IsmDevice[] {
    return [...this.inventory.devices.values(), ...(this.snap.sensing?.devices ?? [])];
  }

  /** Devices as saved before this monitoring session, to add its counts to. */
  private devicesBase = new Map<string, SavedDevice>();
  private devicesSavedAt = 0;

  /** This session's devices on top of what earlier sessions heard of them. */
  private mergedDevices(sn: Sensing): SavedDevice[] {
    return sn.devices.map((d) => {
      const b = this.devicesBase.get(d.key);
      const freqHz = heardHz(d.message, sn);
      return b ? { ...d, count: b.count + d.count, first: Math.min(b.first, d.first), message: mergeMessage(b.message, d.message), freqHz } : { ...d, freqHz };
    });
  }

  /** Devices heard outside a monitoring session, for the pages that list them. */
  private async addDevices(events: IsmEvent[]) {
    const now = Date.now();
    const out = new Map<string, SavedDevice>();
    for (const ev of events) {
      const key = `${ev.model}|${ev.id ?? ""}|${ev.channel ?? ""}`;
      const o = out.get(key) ?? this.inventory.devices.get(key);
      const freqHz = Number(ev.freq) * 1e6;
      out.set(key, o ? { ...o, count: o.count + 1, last: now, message: mergeMessage(o.message, ev), freqHz } : { key, model: ev.model, count: 1, first: now, last: now, message: ev, freqHz });
      if (!o) void this.log({ at: now, kind: "device", freq: freqHz, name: deviceName(ev), family: deviceFamily(ev) });
    }
    await this.inventory.saveDevices([...out.values()]);
  }

  /** The Devices page's list, saved as it stands (saving again only overwrites). */
  private async saveDevices(sn: Sensing) {
    if (!sn.devices.length) return;
    await this.inventory.saveDevices(this.mergedDevices(sn));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** At the end of a session: devices stay on the Devices page, and on the signal's card when it was started from
   *  one. */
  private async keepDevices(sn: Sensing) {
    if (!sn.devices.length) return;
    const saved = this.saveDevices(sn);
    if (sn.emitterId !== undefined) await this.inventory.setIsm(sn.emitterId, sn.devices);
    await saved;
  }

  // ---------- VDL2 ----------

  /** Decodes VDL2 on Europe's four channels; the sweep pauses meanwhile. */
  listenVdl2() {
    const channels = region().vdl2;
    const cur = this.snap.vdl2;
    const id = this.takeRadio("vdl2", channels[0], cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopVdl2" });
    this.set({ vdl2: { radio: id, summary: null, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "vdl2", channels });
  }

  endVdl2() {
    const v = this.snap.vdl2;
    if (!v) return;
    this.toRadio(v.radio, { type: "stopVdl2" });
    this.set({ vdl2Heard: v, vdl2: null });
    this.freed(v.radio);
  }

  // ---------- ACARS ----------

  /** Decodes ACARS on the channels around 131.5 MHz; the sweep pauses meanwhile. */
  listenAcars() {
    const cur = this.snap.acars;
    const id = this.takeRadio("acars", ACARS_HZ, cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopAcars" });
    this.set({ acars: { radio: id, freqHz: ACARS_HZ, count: 0, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "acars", freqHz: ACARS_HZ });
  }

  endAcars() {
    const a = this.snap.acars;
    if (!a) return;
    this.toRadio(a.radio, { type: "stopAcars" });
    this.set({ acars: null });
    this.freed(a.radio);
  }

  /** Messages for the visit's list; an aircraft goes in the journal the first time, and once more with its flight. */
  private async keepAcars(messages: AcarsMessage[], startedAt: number) {
    const fresh = await this.inventory.addAcars(messages, startedAt);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    for (const a of fresh) {
      const name = [a.reg, a.flight].filter(Boolean).join(", ");
      void this.log({ at: Date.now(), kind: "aircraft", count: 1, detail: `ACARS: ${name}`, family: "aviation" });
    }
  }

  // ---------- HFDL ----------

  /** A frequency of HFDL's to ask about (canDo, whyNot): in a recording, one that it holds. */
  get hfdlHz(): number {
    const recorded = this.snap.playback && Object.values(this.snap.radios).find((r) => RADIOS[r.kind].file);
    return (recorded && hfdlStops(recorded)[0]) || HFDL_HZ;
  }

  /** Decodes HFDL on the aircraft's short waves, a part of them at a time; the sweep pauses meanwhile. */
  listenHfdl() {
    const cur = this.snap.hfdl;
    const id = this.takeRadio("hfdl", this.hfdlHz, cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopHfdl" });
    const r = this.snap.radios[id];
    const stops = hfdlStops(r, RADIOS[r.kind].maxWidthHz);
    this.set({ hfdl: { radio: id, stops, freqHz: stops[0], bursts: 0, heardS: 0, seconds: 0, before: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "hfdl", freqHz: stops[0] });
  }

  /** Nobody spoke for longer than the stations keep quiet: on to the next part. */
  private nextHfdlStop(h: HfdlSession) {
    const freqHz = h.stops[(h.stops.indexOf(h.freqHz) + 1) % h.stops.length];
    this.set({ hfdl: { ...h, freqHz, bursts: 0, heardS: 0, seconds: 0, before: h.before + h.seconds, live: false } });
    this.toRadio(h.radio, { type: "hfdl", freqHz });
  }

  endHfdl() {
    const h = this.snap.hfdl;
    if (!h) return;
    this.toRadio(h.radio, { type: "stopHfdl" });
    this.set({ hfdl: null });
    this.freed(h.radio);
  }

  /** What a stream gave so far, `bursts` of it new, for the visit's list; aircraft go in the journal as with ACARS. */
  private async keepHfdl(summary: HfdlSummary, startedAt: number, bursts: number) {
    const fresh = await this.inventory.addHfdl(summary, startedAt, bursts);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    for (const a of fresh) void this.log({ at: Date.now(), kind: "aircraft", count: 1, detail: `HFDL: ${planeName(a)}`, family: "aviation" });
  }

  // ---------- Inmarsat Aero ----------

  /** A frequency of the satellites' channels to aircraft to ask about (canDo, whyNot): in a recording, one that it holds. */
  get aeroHz(): number {
    const recorded = this.snap.playback && Object.values(this.snap.radios).find((r) => RADIOS[r.kind].file);
    return (recorded && aeroStops(recorded)[0]) || AERO_HZ;
  }

  /** Reads what the satellite in reach sends to aircraft; the sweep pauses meanwhile. */
  listenAero() {
    const cur = this.snap.aero;
    const id = this.takeRadio("aero", this.aeroHz, cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopAero" });
    const r = this.snap.radios[id];
    const stops = aeroStops(r, RADIOS[r.kind].maxWidthHz);
    this.tuneAero({ radio: id, stops, freqHz: stops[0], totalS: 0 });
  }

  private tuneAero(at: Pick<AeroSession, "radio" | "stops" | "freqHz" | "totalS">) {
    const summary: AeroSummary = { on_air: [], news: 0, satellite_deg: null, stations: [], aircraft: [], messages: [], others: 0 };
    this.set({ aero: { ...at, summary, seconds: 0, heardS: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "aero", freqHz: at.freqHz });
  }

  /** No channel here: on to the next part. */
  private nextAeroStop(a: AeroSession) {
    this.tuneAero({ radio: a.radio, stops: a.stops, freqHz: a.stops[(a.stops.indexOf(a.freqHz) + 1) % a.stops.length], totalS: a.totalS });
  }

  endAero() {
    const a = this.snap.aero;
    if (!a) return;
    this.toRadio(a.radio, { type: "stopAero" });
    this.set({ aero: null });
    this.freed(a.radio);
  }

  /** What a stream gave so far for the visit's list; aircraft go in the journal as with ACARS. */
  private async keepAero(summary: AeroSummary, startedAt: number) {
    const fresh = await this.inventory.addAero(summary, startedAt);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    for (const a of fresh) void this.log({ at: Date.now(), kind: "aircraft", count: 1, detail: `Aero: ${aeroName(a)}`, family: "aviation" });
  }

  // ---------- time signals ----------

  /** The frequency of a time signal to ask about (canDo, whyNot): the lowest one within reach. */
  get timecodeHz(): number {
    return TIMECODE_HZ.find((hz) => this.canDo("timecode", hz)) ?? TIMECODE_HZ[0];
  }

  /** Listens to every time signal of long waves at once; the sweep pauses meanwhile. */
  listenTimecode() {
    const cur = this.snap.timecode;
    const id = this.takeRadio("timecode", this.timecodeHz, cur?.radio);
    if (!id) return;
    if (cur && cur.radio !== id) this.toRadio(cur.radio, { type: "stopTimecode" });
    const freqHz = timecodeTuning(this.snap.radios[id]);
    this.set({ timecode: { radio: id, freqHz, summary: { stations: [], beats: [] }, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "timecode", freqHz });
  }

  endTimecode() {
    const t = this.snap.timecode;
    if (!t) return;
    this.toRadio(t.radio, { type: "stopTimecode" });
    this.set({ timecode: null });
    this.freed(t.radio);
  }

  private async keepTimecode(summary: TimecodeSummary, startedAt: number) {
    await this.inventory.addTimecode(summary, startedAt);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- NAVTEX ----------

  /** A frequency of NAVTEX to ask about (canDo, whyNot): the first one within reach. */
  get navtexHz(): number {
    return NAVTEX_HZ.find((hz) => this.canDo("navtex", hz)) ?? NAVTEX_HZ[0];
  }

  private navtexSavedAt = 0;

  /** Reads NAVTEX on medium waves, or on short ones for a radio that begins above them; the sweep pauses meanwhile. */
  listenNavtex() {
    const cur = this.snap.navtex;
    const id = this.takeRadio("navtex", this.navtexHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepNavtex(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopNavtex" });
    }
    const stops = navtexStops(this.snap.radios[id]);
    this.tuneNavtex({ radio: id, stops, freqHz: stops[0] });
  }

  private tuneNavtex(at: Pick<NavtexSession, "radio" | "stops" | "freqHz">) {
    this.navtexSavedAt = Date.now();
    this.set({ navtex: { ...at, summary: { on_air: [], messages: [] }, seconds: 0, heardS: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "navtex", freqHz: at.freqHz });
  }

  /** Nobody sends here: on to the next channel. */
  private nextNavtexStop(n: NavtexSession) {
    void this.keepNavtex(n);
    this.tuneNavtex({ radio: n.radio, stops: n.stops, freqHz: n.stops[(n.stops.indexOf(n.freqHz) + 1) % n.stops.length] });
  }

  endNavtex() {
    const n = this.snap.navtex;
    if (!n) return;
    this.toRadio(n.radio, { type: "stopNavtex" });
    void this.keepNavtex(n);
    this.set({ navtex: null });
    this.freed(n.radio);
  }

  /** The messages of the visit, with this session's among them. */
  navtexHeard(n = this.snap.navtex): NavtexMessage[] {
    const kept = this.inventory.visit?.navtex;
    return n?.summary.messages.length ? addNavtex(kept, n.summary, n.startedAt) : (kept ?? []);
  }

  private async keepNavtex(n: NavtexSession) {
    if (!n.summary.messages.length) return;
    this.navtexSavedAt = Date.now();
    await this.inventory.saveNavtex(this.navtexHeard(n));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- SafetyNET ----------

  /** A frequency of SafetyNET to ask about (canDo, whyNot): the first one within reach. */
  get safetynetHz(): number {
    return SAFETYNET_HZ.find((hz) => this.canDo("safetynet", hz)) ?? SAFETYNET_HZ[0];
  }

  private safetynetSavedAt = 0;

  /** Reads SafetyNET from the satellite in reach, looking at the channels in turn; the sweep pauses meanwhile. */
  listenSafetynet() {
    const cur = this.snap.safetynet;
    const id = this.takeRadio("safetynet", this.safetynetHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepSafetynet(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopSafetynet" });
    }
    const stops = safetynetStops(this.snap.radios[id]);
    this.tuneSafetynet({ radio: id, stops, freqHz: stops[0], totalS: 0 });
  }

  private tuneSafetynet(at: Pick<SafetynetSession, "radio" | "stops" | "freqHz" | "totalS">) {
    this.safetynetSavedAt = Date.now();
    this.set({ safetynet: { ...at, summary: { on_air: [], messages: [] }, seconds: 0, heardS: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "safetynet", freqHz: at.freqHz });
  }

  /** No satellite here: on to the next channels. */
  private nextSafetynetStop(n: SafetynetSession) {
    void this.keepSafetynet(n);
    this.tuneSafetynet({ radio: n.radio, stops: n.stops, freqHz: n.stops[(n.stops.indexOf(n.freqHz) + 1) % n.stops.length], totalS: n.totalS });
  }

  endSafetynet() {
    const n = this.snap.safetynet;
    if (!n) return;
    this.toRadio(n.radio, { type: "stopSafetynet" });
    void this.keepSafetynet(n);
    this.set({ safetynet: null });
    this.freed(n.radio);
  }

  /** The messages of the visit, with this session's among them. */
  safetynetHeard(n = this.snap.safetynet): SafetyMessage[] {
    const kept = this.inventory.visit?.safetynet;
    return n?.summary.messages.length ? addSafetynet(kept, n.summary, n.startedAt) : (kept ?? []);
  }

  private async keepSafetynet(n: SafetynetSession) {
    if (!n.summary.messages.length) return;
    this.safetynetSavedAt = Date.now();
    await this.inventory.saveSafetynet(this.safetynetHeard(n));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- weather charts ----------

  /** A frequency of weather charts to ask about (canDo, whyNot): the first one within reach. */
  get faxHz(): number {
    return FAX_HZ.find((hz) => this.canDo("fax", hz)) ?? FAX_HZ[0];
  }

  private faxSavedAt = 0;
  /** Charts are saved one after another: the last state of one has to be the last one written. */
  private pictureSaves: Promise<void> = Promise.resolve();
  private telegramSaves: Promise<void> = Promise.resolve();

  /** Receives weather charts, one part of the short waves after another; the sweep pauses meanwhile. */
  listenFax() {
    const cur = this.snap.fax;
    const id = this.takeRadio("fax", this.faxHz, cur?.radio);
    if (!id) return;
    if (cur) {
      this.keepFax(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopFax" });
    }
    const r = this.snap.radios[id];
    const stops = faxStops(r, RADIOS[r.kind].maxWidthHz);
    this.tuneFax({ radio: id, stops, freqHz: stops[0], before: 0 });
  }

  private tuneFax(at: Pick<FaxSession, "radio" | "stops" | "freqHz" | "before">) {
    this.faxSavedAt = Date.now();
    this.set({ fax: { ...at, summary: { on_air: [], pictures: [] }, images: new Map(), seconds: 0, heardS: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "fax", freqHz: at.freqHz });
  }

  /** Nobody sends here: on to the next part. */
  private nextFaxStop(f: FaxSession) {
    this.keepFax(f);
    this.tuneFax({ radio: f.radio, stops: f.stops, freqHz: f.stops[(f.stops.indexOf(f.freqHz) + 1) % f.stops.length], before: f.before + f.seconds });
  }

  endFax() {
    const f = this.snap.fax;
    if (!f) return;
    this.toRadio(f.radio, { type: "stopFax" });
    this.keepFax(f);
    this.set({ fax: null });
    this.freed(f.radio);
  }

  /** Saves charts of a session, all of them unless told which; the session forgets those that are over. */
  private keepFax(f: FaxSession, ids: number[] = [...f.images.keys()]) {
    this.faxSavedAt = Date.now();
    this.pictureSaves = this.pictureSaves
      .then(async () => {
        for (const id of ids) {
          const about = f.summary.pictures.find((p) => p.id === id);
          const chart = f.images.get(id);
          const image = about && chart && (await encoded(rgbaOf(chart), "image/webp", 0.6));
          if (!image) continue;
          await this.inventory.savePicture({ ...chartOf(about, f.startedAt), height: chart.height, image });
          const now = this.snap.fax;
          if (about.open || now?.startedAt !== f.startedAt) continue;
          const images = new Map(now.images);
          images.delete(id);
          this.set({ fax: { ...now, images } });
        }
        this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
      })
      .catch((e) => console.error("a chart was not saved", e));
  }

  /** The charts of the visit: `coming`, those of this session that aren't saved for good yet, the latest first. */
  charts(): { coming: { about: ReturnType<typeof chartOf>; open: boolean; image: FaxImage }[]; saved: HeardPicture[] } {
    const f = this.snap.fax;
    const coming = (f?.summary.pictures ?? []).flatMap((p) => {
      const image = f!.images.get(p.id);
      return image ? [{ about: chartOf(p, f!.startedAt), open: p.open, image }] : [];
    });
    const here = new Set(coming.map((c) => pictureKey(c.about)));
    return { coming: coming.reverse(), saved: this.inventory.pictures.filter((p) => p.kind === "fax" && !here.has(pictureKey(p))) };
  }

  // ---------- radio amateurs ----------

  /** A frequency of FT8, FT4, JS8 or WSPR to ask about (canDo, whyNot): the first one within reach. */
  get hamsHz(): number {
    return HAMS_HZ.find((hz) => this.canDo("hams", hz)) ?? HAMS_HZ[0];
  }

  /** The stops of the radio that reads them, or would, from the lowest band up. */
  hamsBands(): number[] {
    const id = this.snap.hams?.radio ?? this.radiosFor("hams", this.hamsHz)[0];
    return id ? hamsStops(this.snap.radios[id]).sort((a, b) => a - b) : [];
  }

  /** Reads FT8, FT4, JS8 and WSPR on `only` this stop of a radio's (hamsStops), or on all in turn; the sweep pauses meanwhile. */
  listenHams(only: number | null = null) {
    const cur = this.snap.hams;
    const id = this.takeRadio("hams", only ?? this.hamsHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepHams(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopHams" });
    }
    const stops = only === null ? hamsStops(this.snap.radios[id]) : [only];
    this.tuneHams({ radio: id, stops, freqHz: stops[0], before: 0 });
  }

  private tuneHams(at: Pick<HamsSession, "radio" | "stops" | "freqHz" | "before">) {
    this.set({ hams: { ...at, summary: { stations: [], read: 0 }, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "hams", freqHz: at.freqHz });
  }

  /** On to the next band. */
  private nextHamsStop(h: HamsSession) {
    this.tuneHams({ radio: h.radio, stops: h.stops, freqHz: h.stops[(h.stops.indexOf(h.freqHz) + 1) % h.stops.length], before: h.before + h.seconds });
  }

  endHams() {
    const h = this.snap.hams;
    if (!h) return;
    this.toRadio(h.radio, { type: "stopHams" });
    void this.keepHams(h);
    this.set({ hams: null });
    this.freed(h.radio);
  }

  /** The radio amateurs of the visit, with this session's among them. */
  hamsHeard(h = this.snap.hams): HamStation[] {
    const kept = this.inventory.visit?.hams;
    return h?.summary.stations.length ? addHams(kept, h.summary, h.startedAt) : (kept ?? []);
  }

  private async keepHams(h: HamsSession) {
    if (!h.summary.stations.length) return;
    await this.inventory.saveHams(this.hamsHeard(h));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- pictures sent as sound ----------

  private sstvSavedAt = 0;

  /** A frequency of SSTV to ask about (canDo, whyNot): the first one within reach. */
  get sstvHz(): number {
    return SSTV_HZ.find((hz) => this.canDo("sstv", hz)) ?? SSTV_HZ[0];
  }

  /** The stops of the radio that receives them, or would, from the lowest band up. */
  sstvBands(): number[] {
    const id = this.snap.sstv?.radio ?? this.radiosFor("sstv", this.sstvHz)[0];
    return id ? this.sstvStopsOf(id).sort((a, b) => a - b) : [];
  }

  private sstvStopsOf(id: RadioId): number[] {
    const r = this.snap.radios[id];
    return sstvStops(r, RADIOS[r.kind].maxWidthHz);
  }

  /** Receives pictures on `only` this stop of a radio's (sstvStops), or on all in turn; the sweep pauses meanwhile. */
  listenSstv(only: number | null = null) {
    this.beginSstv(only ?? this.sstvHz, (id) => (only === null ? this.sstvStopsOf(id) : [only]));
  }

  /** Receives pictures from the signal on `freqHz`, sent in FM. */
  receiveSstv(freqHz: number) {
    this.beginSstv(freqHz, (id) => [nearest(this.snap.radios[id], freqHz + BESIDE_HZ)], freqHz);
  }

  private beginSstv(hz: number, stopsOf: (id: RadioId) => number[], moreHz?: number) {
    const cur = this.snap.sstv;
    const id = this.takeRadio("sstv", hz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepSstv(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopSstv" });
    }
    const stops = stopsOf(id);
    this.tuneSstv({ radio: id, stops, freqHz: stops[0], moreHz });
  }

  private tuneSstv(at: Pick<SstvSession, "radio" | "stops" | "freqHz" | "moreHz">) {
    this.sstvSavedAt = Date.now();
    this.set({ sstv: { ...at, summary: { pictures: [] }, drawn: {}, seconds: 0, heardS: 0, live: false, startedAt: Date.now() } });
    this.toRadio(at.radio, { type: "sstv", freqHz: at.freqHz, moreHz: at.moreHz });
  }

  /** On to the next band. */
  private nextSstvStop(v: SstvSession) {
    this.tuneSstv({ radio: v.radio, stops: v.stops, freqHz: v.stops[(v.stops.indexOf(v.freqHz) + 1) % v.stops.length] });
  }

  endSstv() {
    const v = this.snap.sstv;
    if (!v) return;
    this.toRadio(v.radio, { type: "stopSstv" });
    void this.keepSstv(v);
    this.set({ sstv: null });
    this.freed(v.radio);
  }

  /** The pictures of the visit. */
  sstvHeard(): SstvPicture[] {
    return this.inventory.visit?.sstv ?? [];
  }

  /** Keeps the pictures `ids`, or the ones that are still coming as far as they have come. */
  private async keepSstv(v: SstvSession, ids?: number[]) {
    this.sstvSavedAt = Date.now();
    const pictures = v.summary.pictures.filter((p) => (ids ? ids.includes(p.id) : !p.over) && v.drawn[p.id]);
    await this.keepSent(pictures.map((p) => ({ picture: v.drawn[p.id], ...received(p, v.startedAt, v.seconds, v.drawn[p.id].height) })));
  }

  /** Keeps pictures that were sent as sound, by SSTV or in the middle of a text. */
  private async keepSent(sent: (Omit<SstvPicture, "image"> & { picture: Drawn })[]) {
    const visit = this.inventory.visit;
    const pictures = sent.filter((p) => p.rows >= MIN_ROWS);
    if (!visit || !pictures.length) return;
    const images = await Promise.all(pictures.map((p) => encoded(p.picture, "image/jpeg", 0.9)));
    const kept = pictures.flatMap(({ picture: _, ...p }, i) => (images[i] ? [{ ...p, image: images[i] }] : []));
    if (!kept.length) return;
    await this.inventory.saveSstv(visit, joinSstv(visit.sstv ?? [], kept));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- calls of ships (DSC) ----------

  private dscChosen = Number(localStorage.getItem(DSC_KEY)) || null;

  /** The bands with calls of ships that some radio receives. */
  dscBands(): number[] {
    return DSC_HZ.filter((hz) => this.canDo("dsc", hz));
  }

  /** The band to listen to: the chosen one, or the first within reach. */
  get dscHz(): number {
    const can = this.dscBands();
    return can.find((hz) => hz === this.dscChosen) ?? can[0] ?? DSC_HZ[0];
  }

  setDscBand(hz: number) {
    localStorage.setItem(DSC_KEY, String(hz));
    this.dscChosen = hz;
    this.bump();
  }

  /** Reads the calls of ships in the band of `dscHz`; the sweep pauses meanwhile. */
  listenDsc() {
    const cur = this.snap.dsc;
    const freqHz = this.dscHz;
    const id = this.takeRadio("dsc", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepDsc(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopDsc" });
    }
    this.set({ dsc: { radio: id, freqHz, summary: { calls: [], channels: [] }, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "dsc", freqHz });
  }

  endDsc() {
    const d = this.snap.dsc;
    if (!d) return;
    this.toRadio(d.radio, { type: "stopDsc" });
    void this.keepDsc(d);
    this.set({ dsc: null });
    this.freed(d.radio);
  }

  /** The calls of the visit, this session's among them. */
  dscHeard(d = this.snap.dsc): DscSaved[] {
    const kept = this.inventory.visit?.dsc;
    return d?.summary.calls.length ? addDsc(kept, d.summary, d.startedAt) : (kept ?? []);
  }

  private async keepDsc(d: DscSession) {
    if (!d.summary.calls.length) return;
    await this.inventory.saveDsc(this.dscHeard(d));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- distress beacons ----------

  /** Reads distress beacons on 406 MHz; the sweep pauses meanwhile. */
  listenSarsat() {
    const cur = this.snap.sarsat;
    const id = this.takeRadio("sarsat", SARSAT_HZ, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepSarsat(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopSarsat" });
    }
    this.set({ sarsat: { radio: id, freqHz: SARSAT_HZ, summary: { beacons: [], bursts: 0 }, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "sarsat", freqHz: SARSAT_HZ });
  }

  endSarsat() {
    const b = this.snap.sarsat;
    if (!b) return;
    this.toRadio(b.radio, { type: "stopSarsat" });
    void this.keepSarsat(b);
    this.set({ sarsat: null });
    this.freed(b.radio);
  }

  /** The beacons of the visit, this session's among them. */
  beaconsHeard(b = this.snap.sarsat): BeaconSaved[] {
    const kept = this.inventory.visit?.sarsat;
    return b?.summary.bursts ? addSarsat(kept, b.summary, b.startedAt) : (kept ?? []);
  }

  private async keepSarsat(b: SarsatSession) {
    if (b.summary.bursts) await this.addBeacons(addSarsat(undefined, b.summary, b.startedAt));
  }

  /** Beacons of a session or of a capture. Each goes in the journal once in a visit, one that calls for help as an alert. */
  private async addBeacons(now: BeaconSaved[]) {
    const kept = this.inventory.visit?.sarsat ?? [];
    for (const b of now.filter(isAlert)) this.tell([beaconAlert(b)], undefined, b.hz);
    for (const b of now.filter((b) => !isAlert(b) && !kept.some((k) => k.id === b.id && k.test === b.test))) {
      void this.log({ at: Date.now(), kind: "beacon", name: beaconName(b), detail: [beaconState(b), ...beaconFacts(b)].filter(Boolean).join(", "), freq: b.hz, family: "voice" });
    }
    await this.inventory.saveSarsat(joinSarsat(kept, now));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- meteors ----------

  /** Counts meteors by the echoes of the region's carrier; the sweep pauses meanwhile. */
  countMeteors() {
    const to = region().echoes;
    const cur = this.snap.trails;
    if (!to) return;
    const id = this.takeRadio("trails", to.hz, cur?.radio);
    const visit = this.inventory.visit;
    if (!id || !visit) return;
    if (cur) {
      void this.keepTrails(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopTrails" });
    }
    const heard = cur?.visit === visit.id ? cur.heard : visit.trails;
    this.set({ trails: { radio: id, freqHz: to.hz, seconds: 0, live: false, hearing: false, strip: new Uint8Array(0), visit: visit.id, heard, savedS: 0, times: new Map() } });
    this.toRadio(id, { type: "trails", freqHz: to.hz });
  }

  endTrails() {
    const t = this.snap.trails;
    if (!t) return;
    this.toRadio(t.radio, { type: "stopTrails" });
    void this.keepTrails(t);
    this.set({ trails: null });
    this.freed(t.radio);
  }

  /** The meteors of the visit, this session's among them. */
  meteorsHeard(): TrailsHeard | undefined {
    const [t, visit] = [this.snap.trails, this.inventory.visit];
    return t && t.visit === visit?.id ? t.heard : visit?.trails;
  }

  private async keepTrails(t: TrailsSession) {
    if (!t.heard) return;
    await this.inventory.saveTrails(t.visit, t.heard);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- hydrogen ----------

  /** Listens for the hydrogen of the Milky Way; the sweep pauses meanwhile. */
  listenForHydrogen() {
    const cur = this.snap.hydrogen;
    const id = this.takeRadio("hydrogen", HYDROGEN_HZ, cur?.radio);
    const visit = this.inventory.visit;
    if (!id || !visit) return;
    if (cur) {
      void this.keepHydrogen(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopHydrogen" });
    }
    this.set({ hydrogen: { radio: id, freqHz: HYDROGEN_HZ, live: false, visit: visit.id, heard: { at: Date.now(), profile: null }, savedS: 0 } });
    this.toRadio(id, { type: "hydrogen" });
  }

  endHydrogen() {
    const h = this.snap.hydrogen;
    if (!h) return;
    this.toRadio(h.radio, { type: "stopHydrogen" });
    void this.keepHydrogen(h);
    this.set({ hydrogen: null });
    this.freed(h.radio);
  }

  /** The profiles of the visit, the latest first, the one that is being made left out. */
  hydrogenHeard(): HydrogenSaved[] {
    return (this.inventory.visit?.hydrogen ?? []).filter((s) => s.at !== this.snap.hydrogen?.heard.at);
  }

  private async keepHydrogen({ visit, heard: { at, profile } }: HydrogenSession) {
    if (!profile) return;
    await this.inventory.saveHydrogen(visit, { at, profile });
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- Galileo ----------

  /** Checks whether Galileo's satellites are the real ones; the sweep pauses meanwhile. */
  checkGalileo() {
    const cur = this.snap.galileo;
    const id = this.takeRadio("galileo", GALILEO_HZ, cur?.radio);
    const visit = this.inventory.visit;
    if (!id || !visit) return;
    if (cur) {
      void this.keepGalileo(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopGalileo" });
    }
    this.set({ galileo: { radio: id, freqHz: GALILEO_HZ, live: false, visit: visit.id, at: Date.now(), report: null, savedS: 0 } });
    // a recording has the time it was made
    this.toRadio(id, { type: "galileo", clock: !this.snap.playback });
  }

  endGalileo() {
    const g = this.snap.galileo;
    if (!g) return;
    this.toRadio(g.radio, { type: "stopGalileo" });
    void this.keepGalileo(g);
    this.set({ galileo: null });
    this.freed(g.radio);
  }

  /** The checks of the visit, the latest first, the one that is on left out. */
  galileoHeard(): GalileoSaved[] {
    return (this.inventory.visit?.galileo ?? []).filter((s) => s.at !== this.snap.galileo?.at);
  }

  private async keepGalileo({ visit, at, report }: GalileoSession) {
    if (!report) return;
    await this.inventory.saveGalileo(visit, at, report);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- AIS ----------

  /** Ships as the visit had them before this session, to merge into and to tell new ones apart. */
  private aisBase: AisHeard | undefined;
  private aisLogged = new Set<number>();
  /** The same of the ships that signed what they said (ATIS). */
  private signedLogged = new Set<string>();
  private aisSavedAt = 0;

  /** Decodes AIS on both its channels; the sweep pauses meanwhile. */
  listenAis() {
    const cur = this.snap.ais;
    const id = this.takeRadio("ais", AIS_HZ, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepAis(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopAis" });
    }
    this.aisBase = this.inventory.visit?.ais;
    this.aisSavedAt = Date.now();
    this.set({ ais: { radio: id, freqHz: AIS_HZ, summary: { ships: [], messages: 0 }, seconds: 0, live: false, startedAt: Date.now() } });
    const p = this.here;
    this.toRadio(id, { type: "ais", freqHz: AIS_HZ, around: p ? { lat: p.lat, lon: p.lon } : null });
  }

  endAis() {
    const a = this.snap.ais;
    if (!a) return;
    this.toRadio(a.radio, { type: "stopAis" });
    void this.keepAis(a);
    this.set({ ais: null });
    this.freed(a.radio);
  }

  /** Ships heard in the visit, with this session's on top. */
  shipsHeard(a = this.snap.ais): AisHeard | undefined {
    return a?.summary.messages ? mergeAis(this.aisBase, a.summary, a.startedAt) : this.inventory.visit?.ais;
  }

  private async keepAis(a: AisSession) {
    if (!a.summary.messages) return;
    await this.inventory.saveAis(this.shipsHeard(a)!);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** Ships from a capture of recognition (it began at `startedAt`), also while another radio monitors AIS. */
  private async addShips(now: AisSummary, startedAt: number) {
    const a = this.snap.ais;
    const before = a ? this.aisBase : this.inventory.visit?.ais;
    this.logShips(now, before);
    const heard = mergeAis(before, now, startedAt);
    if (a) this.aisBase = heard;
    await this.inventory.saveAis(a ? this.shipsHeard(a)! : heard);
  }

  /** A ship goes in the journal once, when it says its name, and a rescue beacon when it is on. */
  private logShips(now: AisSummary, before: AisHeard | undefined) {
    this.tell(shipAlerts(now, listenerAt(this.snap)), undefined, AIS_HZ);
    for (const { last: s } of now.ships) {
      if (!s.name || this.aisLogged.has(s.mmsi) || before?.ships.some((x) => x.mmsi === s.mmsi && x.name)) continue;
      this.aisLogged.add(s.mmsi);
      void this.log({ at: Date.now(), kind: "ship", name: s.name, detail: [shipKind(s), flagName(s.mmsi)].filter(Boolean).join(", "), freq: AIS_HZ, family: "voice" });
    }
  }

  // ---------- Meteor-M pictures ----------

  /** Follows a Meteor-M pass on `freqHz` for its pictures; the sweep pauses meanwhile. */
  followMeteor(freqHz: number, emitterId?: number, from?: string) {
    const cur = this.snap.meteor;
    const id = this.takeRadio("meteor", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepMeteor(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopMeteor" });
    }
    this.meteorSavedAt = Date.now();
    this.set({ meteor: { radio: id, freqHz, emitterId, summary: null, picture: null, live: false, startedAt: Date.now(), from } });
    this.toRadio(id, { type: "meteor", freqHz });
  }

  endMeteor() {
    const me = this.snap.meteor;
    if (!me) return;
    this.toRadio(me.radio, { type: "stopMeteor" });
    void this.keepMeteor(me);
    this.set({ meteor: null });
    this.freed(me.radio);
  }

  private meteorSavedAt = 0;

  /** One at a time, or a pass without a card would get two. */
  private keepMeteor(s: MeteorSession): Promise<void> {
    return (this.pictureSaves = this.pictureSaves.then(() => this.saveMeteor(s)).catch((e) => console.error("the picture of a pass was not saved", e)));
  }

  private async saveMeteor(s: MeteorSession) {
    if (!s.picture || !s.summary?.lines) return;
    // a pass followed without a scan before: the satellite gets a card now
    const card = this.cardFor(s.emitterId, s.freqHz) ?? (await this.inventory.found(s.radio, unseen(s.freqHz, LRPT_WIDTH_HZ), this.here)).id;
    // a tenth of a PNG of its noise
    const image = await encoded(s.picture, "image/jpeg", 0.9);
    if (!image) return;
    const { width, height } = s.picture;
    const { lines, drawn, spacecraft, frames } = s.summary;
    if (card !== undefined) await this.inventory.setLrpt(card, { image, width, height, lines, drawn, spacecraft, frames, startedAt: s.startedAt });
    await this.inventory.savePicture({ kind: "lrpt", from: s.from, hz: s.freqHz, at: s.startedAt, last: Date.now(), width, height, whole: true, image });
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** Pictures of the passes received in the visit, the latest first, without the one that is coming. */
  meteorPictures(): HeardPicture[] {
    return this.inventory.pictures.filter((p) => p.kind === "lrpt" && p.at !== this.snap.meteor?.startedAt);
  }

  // ---------- weather satellites that stay over one place ----------

  /** Receives the pictures and texts of the satellite on `freqHz`; the sweep pauses meanwhile. */
  followGeosat(freqHz: number, emitterId?: number) {
    const cur = this.snap.geosat;
    const id = this.takeRadio("geosat", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      this.keepGeosat(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopGeosat" });
    }
    this.geosatSavedAt = Date.now();
    this.set({ geosat: { radio: id, freqHz, emitterId, summary: null, images: new Map(), live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "geosat", freqHz });
  }

  endGeosat() {
    const g = this.snap.geosat;
    if (!g) return;
    this.toRadio(g.radio, { type: "stopGeosat" });
    this.keepGeosat(g);
    this.set({ geosat: null });
    this.freed(g.radio);
  }

  private geosatSavedAt = 0;

  /** Saves pictures of a session, all of them unless told which, and what it read on the card; the session forgets the
   *  pictures that are over. */
  private keepGeosat(g: GeosatSession, ids: number[] = [...g.images.keys()]) {
    this.geosatSavedAt = Date.now();
    const { summary } = g;
    if (!summary?.frames) return;
    this.pictureSaves = this.pictureSaves
      .then(async () => {
        // received without a scan before: the satellite gets a card now
        const card = this.cardFor(g.emitterId, g.freqHz) ?? (await this.inventory.found(g.radio, unseen(g.freqHz, GEOSAT_WIDTH_HZ), this.here)).id;
        if (card !== undefined) await this.inventory.setGeosat(card, summary, g.startedAt);
        for (const id of ids) {
          const about = summary.pictures.find((p) => p.id === id);
          const grey = g.images.get(id);
          const image = about?.lines && grey?.height && (await encoded(rgbaOf(grey), "image/webp", 0.8));
          if (about && image) await this.inventory.savePicture({ ...pictureOfGeosat(about, g.freqHz, g.startedAt), image });
          const now = this.snap.geosat;
          if (about?.open || now?.startedAt !== g.startedAt) continue;
          const images = new Map(now.images);
          images.delete(id);
          this.set({ geosat: { ...now, images } });
        }
        this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
      })
      .catch((e) => console.error("a satellite's picture was not saved", e));
  }

  /** The satellite's pictures of the visit: `coming`, those of this session that aren't saved for good yet, the one that
   *  grew last first; `saved`, the others. */
  geosatPictures(): { coming: { about: ReturnType<typeof pictureOfGeosat>; open: boolean; lines: number; of: number; image: FaxImage }[]; saved: HeardPicture[] } {
    const g = this.snap.geosat;
    const coming = (g?.summary?.pictures ?? []).flatMap((p) => {
      const image = g!.images.get(p.id);
      return image ? [{ about: pictureOfGeosat(p, g!.freqHz, g!.startedAt), open: p.open, lines: p.lines, of: p.sent_height, image }] : [];
    });
    const here = new Set(coming.map((c) => pictureKey(c.about)));
    return { coming: coming.sort((a, b) => b.about.last - a.about.last), saved: this.inventory.pictures.filter((p) => p.kind === "geosat" && !here.has(pictureKey(p))) };
  }

  // ---------- passes of satellites ----------

  /** Where the listener is, for the passes: the browser's location, else what was typed. */
  passPlace(): { lat: number; lon: number } | null {
    return listenerAt(this.snap) ?? (this.snap.playback ? null : readPlace(this.snap.passes.place));
  }

  /** The passes of the next day, those that are on now among them. */
  passesAhead(now = Date.now()): SatellitePass[] {
    const { on, elements, at } = this.snap.passes;
    const place = this.passPlace();
    return on && place && now - at < STALE_MS ? nextPasses(elements, place, now) : [];
  }

  private planPasses(patch: Partial<Snapshot["passes"]>) {
    const passes = { ...this.snap.passes, ...patch };
    this.set({ passes });
    const { on, auto, place, elements, at } = passes;
    // the demo's orbits are made up
    if (isDemo()) return;
    localStorage.setItem(PASSES_KEY, JSON.stringify({ on, auto, place, elements, at } satisfies PassPlan));
  }

  /** The user wants to see the passes: from now on their orbits are fetched. */
  showPasses() {
    this.planPasses({ on: true });
    void this.freshOrbits(true);
  }

  setPassPlace(place: string) {
    this.planPasses({ place });
  }

  setPassAuto(auto: boolean) {
    this.planPasses({ auto });
    this.watchPasses();
  }

  /** Fetches the orbits when they are a day old. After a failure only when the user asks (`asked`), or a while later. */
  async freshOrbits(asked = false) {
    const { on, at, fetching, failed } = this.snap.passes;
    const now = Date.now();
    if (!on || fetching || now - at < FRESH_MS) return;
    if (isDemo()) {
      const place = this.passPlace() ?? { lat: 51.5, lon: 0 };
      this.planPasses({ place: this.snap.passes.place || `${place.lat} ${place.lon}`, elements: madeUpSky(place, now), at: now });
      return;
    }
    if (failed && now - failed.at < (asked ? (failed.refused ? REST_MS : 0) : FRESH_MS / 12)) return;
    this.planPasses({ fetching: true });
    let answered = false;
    try {
      const elements = await loadElements(async (url) => {
        const r = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
        answered = true;
        return r;
      });
      this.planPasses({ elements, at: Date.now(), fetching: false, failed: null });
    } catch (e) {
      console.warn("the orbits were not fetched", e);
      this.planPasses({ fetching: false, failed: { at: Date.now(), refused: answered } });
    }
  }

  private passTimer: ReturnType<typeof setInterval> | null = null;
  /** Passes the user has ended: not begun again by themselves. */
  private passesEnded: Pick<Passing, "id" | "set">[] = [];

  /** Looks after the passes while one is received or may have to be. */
  private watchPasses() {
    const needed = this.snap.passing !== null || this.snap.passes.auto;
    if (needed && this.passTimer === null) this.passTimer = setInterval(() => this.passTick(Date.now()), 5000);
    else if (!needed && this.passTimer !== null) {
      clearInterval(this.passTimer);
      this.passTimer = null;
    }
  }

  /** The satellite followed, if the session it opened is still on. */
  passingNow(): Passing | null {
    const { passing: p, meteor, aprs, listening, sstv } = this.snap;
    const on = p && ([meteor, aprs, listening].some((x) => x?.radio === p.radio && x.freqHz === p.hz) || (sstv?.radio === p.radio && sstv.moreHz === p.hz));
    return on ? p : null;
  }

  /** Receives the satellite of a pass until it sets; the sweep pauses meanwhile. */
  followPass(pass: Pick<SatellitePass, "satellite" | "set">, hz = pass.satellite.hz) {
    const s = pass.satellite;
    if (s.use === "pictures") this.followMeteor(hz, undefined, s.name);
    else if (s.use === "packets") this.listenAprs(hz);
    else if (s.use === "sstv") this.receiveSstv(hz);
    else this.listen(this.shifted(s, Date.now()), { ...settingsFor("nfm"), squelch: "off" });
    const { meteor, aprs, listening, sstv } = this.snap;
    const session = { pictures: meteor, packets: aprs, voice: listening, sstv: sstv && { radio: sstv.radio, freqHz: hz } }[s.use];
    if (!session) return;
    this.set({ passing: { id: s.id, radio: session.radio, hz: session.freqHz, set: pass.set, since: Date.now() } });
    this.watchPasses();
  }

  /** Ends the reception of a pass. `byUser`: it isn't to begin again by itself. */
  endPass(byUser = true) {
    const p = this.passingNow();
    this.set({ passing: null });
    if (p) {
      if (byUser) this.passesEnded.push({ id: p.id, set: p.set });
      if (this.snap.meteor?.radio === p.radio) this.endMeteor();
      else if (this.snap.aprs?.radio === p.radio) this.endAprs();
      else if (this.snap.sstv?.radio === p.radio) this.endSstv();
      else void this.endListening();
    }
    this.watchPasses();
  }

  /** Where a satellite's voice channel is now, moved by its speed, in steps of half a kilohertz. */
  private shifted(s: Satellite, now: number): number {
    const place = this.passPlace();
    const look = place && lookNow(this.snap.passes.elements, s.id, place, now);
    return s.hz + (look ? Math.round(doppler(s.hz, look.away) / 500) * 500 : 0);
  }

  private passTick(now: number) {
    const place = this.passPlace();
    const p = this.passingNow();
    const was = this.snap.passing;
    if (!p && was) {
      // the user has ended it elsewhere or put the radio to something else; or the radio is gone, and may come back
      if (this.snap.radios[was.radio]) this.passesEnded.push({ id: was.id, set: was.set });
      this.endPass();
    }
    if (p) {
      const s = satellite(p.id)!;
      if (now > p.set) this.endPass(false);
      else if (s.use === "voice") {
        const hz = this.shifted(s, now);
        if (hz !== p.hz) {
          this.tune({ freqHz: hz });
          this.set({ passing: { ...p, hz } });
        }
      } else if (s.otherHz && place) {
        // nothing at all from high in the sky: it may be on its other frequency
        const me = this.snap.meteor;
        const high = (lookNow(this.snap.passes.elements, s.id, place, now)?.el ?? 0) > 2 * HEARD_DEG;
        if (me && high && !me.summary?.frames && now - Math.max(p.since, me.startedAt) > 60_000) this.followPass({ satellite: s, set: p.set }, me.freqHz === s.hz ? s.otherHz : s.hz);
      }
      return;
    }
    if (!this.snap.passes.auto || !place) return;
    void this.freshOrbits();
    if (this.snap.recording?.state === "recording" || this.snap.taping !== null) return;
    this.passesEnded = this.passesEnded.filter((e) => e.set > now - 60_000);
    // the times of a pass move by a little with newer orbits
    const ended = (x: SatellitePass) => this.passesEnded.some((e) => e.id === x.satellite.id && Math.abs(e.set - x.set) < 600_000);
    const due = this.passesAhead(now).filter((x) => x.satellite.use === "pictures" && x.rise < now && !ended(x) && (lookNow(this.snap.passes.elements, x.satellite.id, place, now)?.el ?? 0) > HEARD_DEG);
    const best = due.sort((a, b) => b.el - a.el)[0];
    // what the user has a radio do goes on: only a free one, or one that sweeps
    const id = best && this.radiosFor("meteor", best.satellite.hz)[0];
    if (id && this.busyWith(id) === null) this.followPass(best);
  }

  // ---------- radiosondes ----------

  /** Follows radiosondes on `freqHz`; the sweep pauses meanwhile. */
  followSonde(freqHz: number, emitterId?: number) {
    const cur = this.snap.sonde;
    const id = this.takeRadio("sonde", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepSonde(cur);
      this.keepBalloonPictures(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopSonde" });
    }
    this.sondeSavedAt = Date.now();
    this.set({ sonde: { radio: id, freqHz, emitterId, sondes: [], unnamed: null, frames: 0, seconds: 0, pictures: [], drawn: new Map(), live: false, startedAt: Date.now() } });
    const p = this.here;
    this.toRadio(id, { type: "sonde", freqHz, around: p ? { lat: p.lat, lon: p.lon } : null });
  }

  endSonde() {
    const so = this.snap.sonde;
    if (!so) return;
    this.toRadio(so.radio, { type: "stopSonde" });
    void this.keepSonde(so);
    this.keepBalloonPictures(so);
    this.set({ sonde: null });
    this.freed(so.radio);
  }

  private balloonSavedAt = 0;

  /** Saves pictures of a session, all of them unless told which; the session forgets those that are over. */
  private keepBalloonPictures(s: SondeSession, ids: number[] = [...s.drawn.keys()]) {
    this.balloonSavedAt = Date.now();
    if (!ids.length) return;
    this.pictureSaves = this.pictureSaves
      .then(async () => {
        for (const id of ids) {
          const about = s.pictures.find((p) => p.id === id);
          const drawn = s.drawn.get(id);
          const image = about && drawn && (await encoded(drawn, "image/webp", 0.8));
          if (image) await this.inventory.savePicture({ ...pictureOfBalloon(about, s.freqHz, s.startedAt), image });
          const now = this.snap.sonde;
          if (!image || about.open || now?.startedAt !== s.startedAt) continue;
          const rest = new Map(now.drawn);
          rest.delete(id);
          this.set({ sonde: { ...now, drawn: rest } });
        }
        this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
      })
      .catch((e) => console.error("a balloon's picture was not saved", e));
  }

  /** Balloons' pictures of the visit: `coming`, those of this session that aren't saved for good yet; `saved`, the others. */
  balloonPictures(): { coming: { about: ReturnType<typeof pictureOfBalloon>; picture: Drawn }[]; saved: HeardPicture[] } {
    const s = this.snap.sonde;
    const coming = (s?.pictures ?? []).flatMap((p) => {
      const picture = s!.drawn.get(p.id);
      return picture ? [{ about: pictureOfBalloon(p, s!.freqHz, s!.startedAt), picture }] : [];
    });
    const here = new Set(coming.map((c) => pictureKey(c.about)));
    return { coming: coming.reverse(), saved: this.inventory.pictures.filter((p) => p.kind === "ssdv" && !here.has(pictureKey(p))) };
  }

  private sondeSavedAt = 0;

  private async keepSonde(s: SondeSession) {
    const last = s.sondes.at(-1);
    const card = this.cardFor(s.emitterId, s.freqHz);
    if (card === undefined || !last) return;
    await this.inventory.setSonde(card, last);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  /** The card a session's findings go on: the one it was started from, else the signal known by now at its
   *  frequency (a session can start on a signal before the sweep has made a card of it). */
  private cardFor(emitterId: number | undefined, freqHz: number): number | undefined {
    if (emitterId !== undefined) return emitterId;
    let best: Emitter | undefined;
    for (const e of this.inventory.emitters.values())
      if (freqHz >= e.freqLo && freqHz <= e.freqHi && (!best || Math.abs(e.freq - freqHz) < Math.abs(best.freq - freqHz))) best = e;
    return best?.id;
  }

  // ---------- digital voice: DMR, P25, NXDN, dPMR, D-STAR, YSF, M17 ----------

  /** Decodes digital voice on the channel at `freqHz`; the sweep pauses meanwhile. */
  listenDmr(freqHz: number, emitterId?: number) {
    const cur = this.snap.dmr;
    const id = this.takeRadio("dmr", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepDmr(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopDmr" });
    }
    this.dmrBefore = null;
    this.dmrSavedAt = Date.now();
    this.set({ dmr: { radio: id, freqHz, emitterId, summary: null, recent: [], voice: null, seconds: 0, live: false, startedAt: Date.now() } });
    this.toRadio(id, { type: "dmr", freqHz });
  }

  endDmr() {
    const d = this.snap.dmr;
    if (!d) return;
    this.toRadio(d.radio, { type: "stopDmr" });
    void this.keepDmr(d);
    this.set({ dmr: null });
    this.freed(d.radio);
  }

  /** The card's DMR and voice before this session: saving the session again replaces its part instead of adding it
   *  twice. */
  private dmrBefore: { card: number; dmr?: DmrHeard; voice?: VoiceHeard } | null = null;
  private dmrSavedAt = 0;

  /** What was heard stays on the signal's card (now and then while listening too, which a reload would lose). */
  private async keepDmr(d: DmrSession) {
    const card = this.cardFor(d.emitterId, d.freqHz);
    if (card === undefined || (!d.summary?.bursts && !d.voice?.frames)) return;
    if (this.dmrBefore?.card !== card) {
      const id = this.inventory.emitters.get(card)?.identity;
      this.dmrBefore = { card, dmr: id?.dmr, voice: id?.voice };
    }
    const onto = this.dmrBefore;
    if (d.summary?.bursts) await this.inventory.setDmr(card, d.summary, d.startedAt, onto);
    if (d.voice?.frames) await this.inventory.setVoice(card, d.voice, d.startedAt, onto);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- APRS ----------

  /** Stations as saved before this session, to merge into and to tell new ones apart. */
  private aprsBase = new Map<string, AprsSaved>();
  private aprsLogged = new Set<string>();
  private aprsSavedAt = 0;

  /** Decodes APRS packets on the region's channel (or another one); the sweep pauses meanwhile. */
  listenAprs(freqHz = aprsHz()) {
    const cur = this.snap.aprs;
    const id = this.takeRadio("aprs", freqHz, cur?.radio);
    if (!id) return;
    if (cur) {
      void this.keepAprs(cur);
      if (cur.radio !== id) this.toRadio(cur.radio, { type: "stopAprs" });
    }
    this.aprsBase = new Map(this.inventory.aprs);
    this.aprsSavedAt = Date.now();
    this.set({ aprs: { radio: id, freqHz, stations: [], log: [], packets: 0, seconds: 0, live: false, startedAt: Date.now() } });
    const p = this.here;
    this.toRadio(id, { type: "aprs", freqHz, around: p ? { lat: p.lat, lon: p.lon } : null });
  }

  endAprs() {
    const a = this.snap.aprs;
    if (!a) return;
    this.toRadio(a.radio, { type: "stopAprs" });
    void this.keepAprs(a);
    this.set({ aprs: null });
    this.freed(a.radio);
  }

  /** This session's stations on top of what earlier sessions heard of them (a field missing now keeps its old value). */
  mergedAprs(a: AprsSession): AprsSaved[] {
    return a.stations.map((st) => {
      const b = this.aprsBase.get(st.call);
      const { first_s, last_s, ...rest } = st;
      const moved = st.lat !== null;
      return {
        ...rest,
        lat: moved ? st.lat : (b?.lat ?? null),
        lon: moved ? st.lon : (b?.lon ?? null),
        ambiguity_m: moved ? st.ambiguity_m : (b?.ambiguity_m ?? null),
        course: moved ? st.course : (b?.course ?? null),
        speed_kmh: moved ? st.speed_kmh : (b?.speed_kmh ?? null),
        symbol: st.symbol ?? b?.symbol ?? null,
        symbol_label: st.symbol_label ?? b?.symbol_label ?? null,
        altitude_m: st.altitude_m ?? b?.altitude_m ?? null,
        comment: st.comment || b?.comment || "",
        status: st.status ?? b?.status ?? null,
        weather: st.weather ?? b?.weather ?? null,
        device: st.device ?? b?.device ?? null,
        kind: st.kind !== "other" ? st.kind : (b?.kind ?? "other"),
        direct: st.direct || !!b?.direct,
        packets: st.packets + (b?.packets ?? 0),
        trail: [...(b?.trail ?? []), ...st.trail].slice(-100),
        first: b?.first ?? a.startedAt + first_s * 1000,
        last: a.startedAt + last_s * 1000,
      };
    });
  }

  private async keepAprs(a: AprsSession) {
    if (!a.stations.length) return;
    await this.inventory.saveAprs(this.mergedAprs(a));
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
  }

  // ---------- journal and flags ----------

  private async log(ev: JournalEvent) {
    const saved = await this.inventory.addEvent(ev);
    this.journal = [saved, ...this.journal].slice(0, JOURNAL_KEEP);
    this.bump({ journalVersion: this.snap.journalVersion + 1 });
  }

  /** New signals, and watched ones coming back, from one analysis; watched ones gone silent. */
  private async journalRecorded(r: Recorded) {
    const now = Date.now();
    // the first look at a band confirms dozens at once, over several analyses: one line for the lot
    const firstLook = now - this.snap.sessionStart < 120_000;
    const last = this.journal[0];
    if (r.confirmed.length && last?.kind === "new_many" && now - last.at < 60_000 && last.id !== undefined) {
      const merged = { ...last, at: now, count: (last.count ?? 0) + r.confirmed.length };
      await this.inventory.updateEvent(merged);
      this.journal = [merged, ...this.journal.slice(1)];
      this.bump({ journalVersion: this.snap.journalVersion + 1 });
    } else if (r.confirmed.length > 5 || (firstLook && r.confirmed.length)) {
      await this.log({ at: now, kind: "new_many", count: r.confirmed.length });
    } else {
      for (const e of r.confirmed) await this.log({ at: now, kind: "new", emitterId: e.id, freq: e.freq, name: nameOf(e) });
    }
    for (const e of r.reappeared) {
      await this.log({ at: now, kind: "appeared", emitterId: e.id, freq: e.freq, name: nameOf(e), family: e.identity?.family });
      notify(tr("Back on air: {name}", { name: nameOf(e) }), freqText(e.freq), `sdretriever-${e.id}`);
    }
    // a watched signal counts as gone only if the scan covers it and has run long enough to have heard it
    const s = this.snap.settings;
    // the sweep pauses while listening, tracking or decoding: silence then says nothing
    if (!this.snap.scanning || this.snap.playback || this.snap.tracking || this.snap.listening || this.snap.watching || this.snap.picturing || this.snap.sensing || this.snap.aprs || this.snap.dmr || this.snap.sonde || this.snap.meteor || this.snap.geosat || this.snap.vdl2 || this.snap.acars || this.snap.hfdl || this.snap.aero || this.snap.timecode || this.snap.navtex || this.snap.safetynet || this.snap.fax || this.snap.hams || this.snap.sstv || this.snap.dsc || this.snap.sarsat || this.snap.trails || this.snap.hydrogen || this.snap.galileo || this.snap.ais || now - this.snap.sessionStart < ABSENT_MS) return;
    // nor does the silence of a long round of captures, until the sweep has had time to hear it again
    if (now - this.roundEnd < 30_000) return;
    const gone = await this.inventory.markAbsent(now, (f) => f >= s.loMhz * 1e6 && f <= s.hiMhz * 1e6);
    for (const e of gone) {
      await this.log({ at: now, kind: "gone", emitterId: e.id, freq: e.freq, name: nameOf(e), family: e.identity?.family });
      notify(tr("Gone quiet: {name}", { name: nameOf(e) }), tr("{freq}, silent for {minutes} min", { freq: freqText(e.freq), minutes: Math.round(ABSENT_MS / 60_000) }), `sdretriever-${e.id}`);
    }
  }

  /** Tells what came up, once for as long as it keeps coming. */
  private tell(alerts: Alert[], e: Emitter | undefined, hz = e?.freq) {
    const now = Date.now();
    for (const a of alerts) {
      const heard = this.told.get(a.key);
      this.told.set(a.key, now);
      if (heard !== undefined && now - heard < TOLD_FOR_MS) continue;
      if (inJournal(a)) void this.log({ at: now, kind: "alert", emitterId: e?.id, freq: hz, name: [a.title, a.text].filter(Boolean).join(": "), family: e?.identity?.family });
      // a recording says what was, not what is
      if (this.snap.tellMe.includes(a.kind) && !a.quiet && !this.snap.playback) notify(a.title, a.text || (hz ? freqText(hz) : ""), `sdretriever-${a.key}`);
    }
  }

  /** Whether the system notifies of a kind; the first one chosen asks for the permission. */
  async setTellMe(kind: AlertKind, on: boolean) {
    const tellMe = ALERT_KINDS.map((a) => a.kind).filter((k) => (k === kind ? on : this.snap.tellMe.includes(k)));
    localStorage.setItem(TELL_ME_KEY, tellMe.join(","));
    this.set({ tellMe });
    if (on && whyNoNotice() === null && Notification.permission === "default") {
      await Notification.requestPermission();
      // the settings say it when the answer was no
      this.set({ tellMe: [...tellMe] });
    }
  }

  // ---------- notifications by kind ----------

  setAnnounced(kind: string, on: boolean) {
    const { [kind]: _gone, ...rest } = this.picked;
    this.picked = on ? { ...rest, [kind]: 0 } : rest;
    localStorage.setItem(ANNOUNCED_KEY, JSON.stringify(this.picked));
    this.set({ announced: Object.keys(this.picked) });
    // the settings say when the answer is no
    if (on && whyNoNotice() === null && Notification.permission === "default") void Notification.requestPermission().then(() => this.set({ announced: Object.keys(this.picked) }));
  }

  /** Kinds of signals that a decoder has just read at `hz`: the picked ones that were silent for long are news. */
  private announce(kinds: string[], hz: number | null) {
    // a recording is not on the air
    if (!kinds.length || this.snap.playback) return;
    const now = Date.now();
    const { news, picked } = readNow(this.picked, kinds, now);
    if (picked === this.picked) return;
    this.picked = picked;
    for (const kind of news) notify(tr("Heard: {name}", { name: kindLabel(kind) }), hz === null ? "" : freqText(hz), `sdretriever-${kind}`);
    // nor does the demo silence what is
    if (isDemo() || (!news.length && now - this.pickedSavedAt < 60_000)) return;
    this.pickedSavedAt = now;
    localStorage.setItem(ANNOUNCED_KEY, JSON.stringify(picked));
  }

  /** Sets one of the user's flags on a signal; asking to watch one also asks for notifications. */
  async setFlag(id: number, flag: Flag, on: boolean) {
    if (flag === "watch" && on && typeof Notification !== "undefined" && Notification.permission === "default") {
      void Notification.requestPermission();
    }
    await this.inventory.setFlag(id, flag, on);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1 });
    const e = this.inventory.emitters.get(id);
    if (e) void this.log({ at: Date.now(), kind: "flag", emitterId: id, freq: e.freq, name: nameOf(e), flag, on, family: e.identity?.family });
  }

  // ---------- antenna power ----------

  /** Puts DC on the antenna socket of radio `id`, for an active antenna, or takes it off. Each radio keeps its own
   *  through whatever it does, until it is unplugged; a radio plugged in has it off. */
  setAntennaPower(id: RadioId, on: boolean) {
    if (!this.snap.radios[id] || (on && this.whyNotAntennaPower(id))) return;
    this.setRadio(id, { antennaPower: on });
    this.toRadio(id, { type: "antennaPower", on });
  }

  /** Why radio `id` can't power its antenna, in words for a greyed-out switch; null when it can. Switching it off
   *  always works. */
  whyNotAntennaPower(id: RadioId): string | null {
    const r = this.snap.radios[id];
    if (!r) return tr("Connect a radio first.");
    if (!RADIOS[r.kind].antennaPower) return tr("{radio} can't power an antenna.", { radio: r.name });
    if (r.status === "connecting") return tr("The radio is still connecting.");
    return null;
  }

  // ---------- short waves ----------

  /** Says how radio `id` gets short waves; undefined: it doesn't. It opens again to receive that way. */
  async setShortWaves(id: RadioId, way: ShortWaves | undefined) {
    const owner = this.workers.get(id)?.owner;
    const device = [...this.devices].find(([, of]) => of === id)?.[0];
    if (!owner || !device || this.snap.radios[id]?.shortWaves === way) return;
    localStorage.setItem(SHORT_WAVES_KEY, JSON.stringify({ ...savedShortWaves(), [owner]: way }));
    this.devices.delete(device);
    await this.close([id]);
    if (!this.snap.playback) await this.reopen();
  }

  // ---------- fingerprint ----------

  /** Per radio (each stick has its own spurs), grid and gains. */
  private fingerprintKey(id: RadioId): string | null {
    const r = this.snap.radios[id];
    const g = r?.grid;
    if (!g) return null;
    const gain = RADIOS[r.kind].sweep.gainKey(this.snap.settings);
    return `${id}|${Math.round(g.startHz)}|${g.binHz.toFixed(2)}|${g.bins}|${gain}`;
  }

  private async loadFingerprint(id: RadioId) {
    const key = this.fingerprintKey(id);
    if (!key) return;
    const f = await this.inventory.getFingerprint(key);
    this.toAnalysis(id, { type: "baseline", mean: f ? f.mean.slice() : null });
    this.setRadio(id, { fingerprint: f ? { created: f.created } : undefined });
  }

  /** Starts collecting sweeps for the radio's fingerprint; the antenna must be off. Needs a running scan. */
  recordFingerprint(id: RadioId) {
    const r = this.snap.radios[id];
    const g = r?.grid;
    if (!g || !this.snap.scanning) return;
    this.dropJobs(id);
    const target = RADIOS[r.kind].sweep.fingerprintSweeps;
    this.recordings[id] = { sum: new Float64Array(g.bins), count: new Uint16Array(g.bins), done: 0, target };
    this.setRadio(id, { recording: { done: 0, target } });
  }

  cancelFingerprint(id: RadioId) {
    delete this.recordings[id];
    this.setRadio(id, { recording: undefined });
  }

  private addToFingerprint(id: RadioId, row: Float32Array) {
    const rec = this.recordings[id]!;
    for (let i = 0; i < rec.sum.length; i++) {
      const v = row[i];
      if (v === v) {
        rec.sum[i] += 10 ** (v / 10);
        rec.count[i]++;
      }
    }
    rec.done++;
    this.setRadio(id, { recording: { done: rec.done, target: rec.target } });
    if (rec.done >= rec.target) void this.saveFingerprint(id);
  }

  private async saveFingerprint(id: RadioId) {
    const rec = this.recordings[id];
    const key = this.fingerprintKey(id);
    delete this.recordings[id];
    if (!rec || !key) return;
    const mean = new Float32Array(rec.sum.length);
    for (let i = 0; i < mean.length; i++) mean[i] = rec.count[i] ? 10 * Math.log10(rec.sum[i] / rec.count[i]) : NaN;
    const created = Date.now();
    await this.inventory.putFingerprint({ key, radio: id, created, mean });
    this.toAnalysis(id, { type: "baseline", mean: mean.slice() });
    this.setRadio(id, { recording: undefined, fingerprint: { created } });
  }

  async deleteFingerprint(id: RadioId) {
    const key = this.fingerprintKey(id);
    if (!key) return;
    await this.inventory.deleteFingerprint(key);
    this.toAnalysis(id, { type: "baseline", mean: null });
    this.setRadio(id, { fingerprint: undefined });
  }

  // ---------- scanning ----------

  choosePreset(id: string) {
    const p = PRESETS.find((x) => x.id === id);
    if (!p) return;
    if (this.snap.focus) {
      // a preset takes the place of a screen's "only these bands"
      this.beforeFocus = null;
      this.set({ focus: null, settings: p.settings, presetId: id });
      if (this.snap.scanning) this.restart();
      return;
    }
    this.applySettings(p.settings, id);
  }

  applySettings(settings: ScanSettings, presetId = "custom") {
    const cur = this.snap.settings;
    const sameGrid = cur.loMhz === settings.loMhz && cur.hiMhz === settings.hiMhz && cur.binHz === settings.binHz;
    if (sameGrid) {
      // only the gains: on the fly, the sweep and the detector go on
      this.set({ presetId });
      this.setGains(settings.hackrf, settings.rtlGain);
      return;
    }
    this.set({ settings, presetId });
    if (this.snap.scanning) this.restart();
  }

  /** New gains while scanning: the radios take them on the fly, the fingerprint for them is loaded. */
  setGains(hackrf: ScanSettings["hackrf"], rtlGain: number | null) {
    this.set({ settings: { ...this.snap.settings, hackrf, rtlGain } });
    for (const id of this.workers.keys()) {
      this.toRadio(id, { type: "gains", hackrf, rtlGain });
      void this.loadFingerprint(id);
    }
  }

  private readyRadios(): RadioId[] {
    return [...this.workers.keys()].filter((id) => {
      const s = this.snap.radios[id]?.status;
      return s === "ready" || s === "scanning" || s === "error";
    });
  }

  async start() {
    const radios = this.readyRadios();
    if (!radios.length) return;
    // a new place waits for what the captures of the last one find
    if (!this.snap.playback && this.analysing() && this.visitNow().v !== this.inventory.visit) {
      await this.analysed();
      if (this.snap.scanning) return;
    }
    this.settleVisit(true);
    this.set({ scanning: true, sessionStart: Date.now() });
    this.freshLook();
    this.roundEnd = -Infinity;
    // a recording has the one band
    const st = this.snap.playback ? { loMhz: 0, hiMhz: Number.POSITIVE_INFINITY } : this.snap.settings;
    // what the radios reach of the range: an RTL-SDR alone scans 24–1766 MHz of "the whole band"
    const rs = radios.map((k) => this.snap.radios[k]);
    const lo = Math.max(st.loMhz, sweepsFrom(rs) / 1e6);
    const hi = Math.min(st.hiMhz, Math.max(...rs.map((r) => (r.maxHz || st.hiMhz * 1e6) / 1e6)));
    void this.log({
      at: Date.now(),
      kind: "session_start",
      detail: `${rs.map((r) => r.name).join(", ")}, ${lo < 1 ? lo : Math.round(lo)}–${Math.round(hi)} MHz`,
    });
    for (const k of radios) {
      this.setRadio(k, { error: undefined });
      this.toRadio(k, { type: "scan", settings: this.sweepSettings() });
    }
    this.sessionId = await this.inventory.startSession({
      start: Date.now(),
      radios,
      settings: this.snap.settings,
      place: this.here ?? undefined,
    });
  }

  private restart() {
    this.dropJobs();
    for (const k of this.readyRadios()) this.toRadio(k, { type: "scan", settings: this.sweepSettings() });
  }

  /** The settings with the bands to skip, when the user chose to leave known steady transmitters out. */
  private sweepSettings(): ScanSettings {
    return { ...this.snap.settings, skipMhz: this.snap.skipKnown ? this.knownSteadyBands() : [] };
  }

  /** Bands (MHz) taken by confidently recognised wide, steady transmitters: cellular carriers, Wi-Fi, TV. */
  knownSteadyBands(): [number, number][] {
    const steady = new Set(["cellular", "wifi", "tv"]);
    const spans = [...this.inventory.emitters.values()]
      .filter((e) => e.identity && steady.has(e.identity.family) && e.identity.confidence >= 0.8 && e.freqHi - e.freqLo >= 1e6)
      .map((e) => [e.freqLo / 1e6, e.freqHi / 1e6] as [number, number])
      .sort((a, b) => a[0] - b[0]);
    const out: [number, number][] = [];
    for (const [a, b] of spans) {
      const last = out.at(-1);
      // neighbouring carriers with a guard band between them make one block
      if (last && a - last[1] <= 3) last[1] = Math.max(last[1], b);
      else out.push([a, b]);
    }
    return out;
  }

  /** Sweep only a screen's bands (null: back to what was swept before). */
  focusOn(id: ScreenId | null) {
    const screen = SCREENS.find((x) => x.id === id);
    if (!id || !screen?.bands) {
      const back = this.beforeFocus;
      this.beforeFocus = null;
      this.set({ focus: null, settings: back ?? { ...this.snap.settings, focusMhz: undefined } });
    } else {
      this.beforeFocus ??= this.snap.settings;
      const lo = Math.min(...screen.bands.map((b) => b[0]));
      const hi = Math.max(...screen.bands.map((b) => b[1]));
      this.set({ focus: id, settings: { ...this.snap.settings, loMhz: Math.max(1, lo), hiMhz: Math.min(6000, hi), focusMhz: screen.bands } });
    }
    if (this.snap.scanning) this.restart();
  }

  setSkipKnown(on: boolean) {
    localStorage.setItem(SKIP_KNOWN_KEY, on ? "on" : "off");
    this.set({ skipKnown: on });
    if (this.snap.scanning) this.restart();
  }

  stop() {
    if (this.snap.scanning) {
      void this.log({ at: Date.now(), kind: "session_end", count: Math.round((Date.now() - this.snap.sessionStart) / 60_000) });
    }
    this.set({ scanning: false });
    this.dropJobs();
    if (this.snap.listening) void this.endListening();
    if (this.snap.watching) this.endWatching();
    if (this.snap.picturing) this.endPicture();
    if (this.snap.tracking) this.endTracking();
    if (this.snap.sensing) this.endSensing();
    if (this.snap.vdl2) this.endVdl2();
    if (this.snap.acars) this.endAcars();
    if (this.snap.hfdl) this.endHfdl();
    if (this.snap.aero) this.endAero();
    if (this.snap.timecode) this.endTimecode();
    if (this.snap.navtex) this.endNavtex();
    if (this.snap.safetynet) this.endSafetynet();
    if (this.snap.fax) this.endFax();
    if (this.snap.hams) this.endHams();
    if (this.snap.sstv) this.endSstv();
    if (this.snap.dsc) this.endDsc();
    if (this.snap.sarsat) this.endSarsat();
    if (this.snap.trails) this.endTrails();
    if (this.snap.hydrogen) this.endHydrogen();
    if (this.snap.galileo) this.endGalileo();
    if (this.snap.ais) this.endAis();
    if (this.snap.sonde) this.endSonde();
    if (this.snap.meteor) this.endMeteor();
    if (this.snap.geosat) this.endGeosat();
    if (this.snap.aprs) this.endAprs();
    if (this.snap.dmr) this.endDmr();
    for (const id of this.workers.keys()) this.toRadio(id, { type: "stop" });
    if (this.sessionId !== null) void this.inventory.endSession(this.sessionId);
    this.sessionId = null;
  }

  async forgetInventory() {
    await this.inventory.forgetAll();
    this.journal = [];
    this.heard.clear();
    for (const id of Object.keys(this.snap.radios)) this.setRadio(id, { held: [] });
    this.devicesBase.clear();
    this.aprsBase.clear();
    this.aisBase = undefined;
    this.aisLogged.clear();
    this.signedLogged.clear();
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1, journalVersion: this.snap.journalVersion + 1, skyHeard: null, vdl2Heard: null });
  }

  async exportInventory() {
    const blob = new Blob([await this.inventory.exportJson()], { type: "application/json" });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = `sdretriever-${new Date().toISOString().slice(0, 16).replace(":", "")}.json`;
    a.click();
    URL.revokeObjectURL(a.href);
  }

  /** Adds a copy that exportInventory made, in this browser or another. `added`: new signals; `unread`: rows that made no
   *  sense. Throws NotACopy when the file is none. */
  async importInventory(file: File): Promise<{ added: number; unread: number }> {
    const { rows, unread } = readCopy(await file.text());
    const added = await this.inventory.add(rows);
    // a monitor under way puts its ships on top of these
    if (this.snap.ais) this.aisBase = joinAis(this.aisBase, rows.visits.find((v) => v.id === this.inventory.visit?.id)?.ais);
    this.journal = await this.inventory.recentEvents(JOURNAL_KEEP);
    this.bump({ inventoryVersion: this.snap.inventoryVersion + 1, journalVersion: this.snap.journalVersion + 1 });
    this.updateRegion();
    return { added, unread };
  }
}

/** Captures that together deal with `signals` signals: they count once the last is done. */
function counted(plans: CapturePlan[], signals: number): CaptureJob[] {
  return plans.map((p, i) => ({ ...p, signals: i === plans.length - 1 ? signals : 0 }));
}

/** A detection as a capture target: narrow ones by their peak and a channel wide enough for broadcast FM,
 *  wide ones by the middle of their band. */
function targetOf(s: DetectedSignal, e?: Emitter): CaptureTarget {
  const narrow = s.freq_hi - s.freq_lo <= NARROW_MAX_HZ;
  return {
    key: e?.id !== undefined ? `e${e.id}` : `f${Math.round(s.freq / 1e3)}`,
    freqHz: narrow ? s.freq : (s.freq_lo + s.freq_hi) / 2,
    widthHz: narrow ? Math.max(s.freq_hi - s.freq_lo, NARROW_MIN_HZ) : s.freq_hi - s.freq_lo,
  };
}

/** Wide detections that touch (gaps up to 0.6 MHz) are pieces of one carrier more often than not: the detector
 *  splits a block where its spectrum dips. Each candidate grows over its wide neighbours (candidates or not) and
 *  becomes one target over the whole span; overlapping results collapse into one. */
function mergeWide(cands: { s: DetectedSignal; e?: Emitter }[], all: DetectedSignal[]): CaptureTarget[] {
  const wide = all.filter((s) => s.freq_hi - s.freq_lo > NARROW_MAX_HZ).sort((a, b) => a.freq_lo - b.freq_lo);
  const out: CaptureTarget[] = [];
  for (const c of cands) {
    let lo = c.s.freq_lo;
    let hi = c.s.freq_hi;
    const members = [c.s];
    for (let grew = true; grew; ) {
      grew = false;
      for (const w of wide) {
        if (members.includes(w)) continue;
        if (w.freq_lo <= hi + 0.6e6 && w.freq_hi >= lo - 0.6e6 && Math.max(hi, w.freq_hi) - Math.min(lo, w.freq_lo) <= 25e6) {
          lo = Math.min(lo, w.freq_lo);
          hi = Math.max(hi, w.freq_hi);
          members.push(w);
          grew = true;
        }
      }
    }
    if (out.some((t) => Math.abs(t.freqHz - (lo + hi) / 2) < 1e3)) continue;
    const key = members
      .map((m) => (m === c.s ? c.e : store.inventory.match(m)))
      .map((e, i) => (e?.id !== undefined ? `e${e.id}` : `f${Math.round(members[i].freq / 1e3)}`))
      .join("+");
    out.push({ key, freqHz: (lo + hi) / 2, widthHz: hi - lo });
  }
  return out;
}

const JOURNAL_KEEP = 500;
/** An alert not heard for this long is news when it comes again. */
const TOLD_FOR_MS = 6 * 3_600_000;

/** What to call a signal in the journal: the user's name, what it was recognised as, or the band-plan hint. */
export function nameOf(e: Emitter): string {
  if (e.label) return e.label;
  if (e.identity && e.identity.family !== "unknown" && e.identity.confidence >= 0.6) return classLabel(e.identity, e.rds);
  // the band's name in today's language (the one saved with the signal is in the language of that day)
  if (e.band) {
    const b = bandAt(e.freq);
    return b.category !== "other" ? b.label : e.band;
  }
  return tr("signal");
}

/** "Fineoffset-WH65B 191" for the journal; "Unrecognised transmitter, code 5a0c3d8". */
/** The aircraft to show: live while tracking, otherwise the newer of the sky when tracking last ended and the one
 *  saved on the ADS-B signal's card. */
/** The bands the radios hear live outside the sweep right now. */
export function liveBands(snap: Snapshot, now = Date.now()): { lo: number; hi: number }[] {
  return Object.values(snap.radios).flatMap((r) => (r.live && now - r.live.at < 3000 ? [r.live] : []));
}

export function skyOf(snap: Snapshot, saved: AdsbHeard | undefined): Aircraft[] {
  if (snap.tracking) return snap.tracking.aircraft;
  const heard = snap.skyHeard;
  if (heard && (!saved || heard.at >= saved.at)) return heard.aircraft;
  // the card keeps every aircraft heard there; what flies now is what the latest session heard
  return saved ? recent(saved) : [];
}

/** Where a device was heard: the monitor in 2.4 GHz goes over the whole band, so its messages say. */
const heardHz = (ev: IsmEvent, sn: Sensing) => (isWpan(ev) || isBtc(ev) || isAuracast(ev) || isDrone(ev) ? Number(ev.freq) * 1e6 : sn.freqHz);

/** The group a device belongs to, which gives its line in the journal the ink. */
const deviceFamily = (ev: IsmEvent) => (isGlider(ev) || isDrone(ev) ? "aviation" : isBtc(ev) || isAuracast(ev) ? "wifi" : "data");

export function deviceName(ev: IsmEvent): string {
  if (isLora(ev) || isMeter(ev) || isWpan(ev) || isZwave(ev) || isSigfox(ev) || isElrs(ev) || isBtc(ev) || isAuracast(ev) || isDrone(ev) || isGlider(ev)) return [ismModel(ev), ismIdentity(ev)].filter(Boolean).join(" ");
  if (ev.model === PULSES) return [ismModel(ev), ismIdentity(ev)].filter(Boolean).join(", ");
  return [ev.model, ev.id, ev.channel !== undefined ? tr("channel {n}", { n: String(ev.channel) }) : null].filter((v) => v !== undefined && v !== null).join(" ");
}

function freqText(hz: number): string {
  return hz >= 1e9 ? `${num(hz / 1e9, 4)} GHz` : `${num(hz / 1e6, 3)} MHz`;
}

/** Why there can be no notifications, in words; null: there can. */
export function whyNoNotice(): string | null {
  if (typeof Notification === "undefined") return tr("This browser doesn't show notifications.");
  return Notification.permission === "denied" ? tr("Notifications are blocked in the browser.") : null;
}

/** A system notification, when the user allowed them (asked for when they first watch a signal or pick a kind). */
function notify(title: string, body: string, tag: string) {
  if (typeof Notification === "undefined" || Notification.permission !== "granted") return;
  const options = { body, tag, icon: "/icon.svg" };
  try {
    new Notification(title, options);
  } catch {
    // on Android only a service worker may show one
    void navigator.serviceWorker?.getRegistration().then((r) => r?.showNotification(title, options));
  }
}

/** A narrow carrier where base stations transmit (850, 900, 1800, 1900 MHz): possibly a GSM broadcast carrier
 *  (LTE and UMTS there are megahertz wide). */
const isGsm = (s: DetectedSignal) =>
  s.freq_hi - s.freq_lo <= 600e3 &&
  ([[869e6, 894e6], [925e6, 960e6], [1805e6, 1880e6], [1930e6, 1990e6]].some(([lo, hi]) => s.freq >= lo && s.freq <= hi) ||
    // GSM-R, the railways' own; in other regions sensors and LoRa share these megahertz, but those come and go
    (s.kind === "continuous" && s.freq >= 918e6 && s.freq < 925e6));

const MODE_S_HZ = 1090e6;

/** The target of the look at a band of satellites while none have been found there. */
const gnssKey = (b: GnssBand) => `f${Math.round(b.hz / 1e3)}`;

/** The satellites of a band as a detection: the sweep never makes one, they being under the noise. */
const gnssSignal = (b: GnssBand): DetectedSignal => unseen(b.hz, b.widthHz);

/** The target of the look at all of a recording. */
const WHOLE_KEY = "whole";

/** Mode S and the replies to modes A and C: pulses on 1090 MHz, a couple of megahertz wide at most. */
const isModeS = (s: DetectedSignal) => Math.abs(s.freq - MODE_S_HZ) < 1.5e6 && s.freq_hi - s.freq_lo <= 3e6;

/** A carrier where navigation beacons are, narrow enough to be one (the sweep's ~100 kHz bins may merge two). */
const isNavaid = (s: DetectedSignal) => inNavaidBand(s.freq) && s.freq_hi - s.freq_lo <= 400e3;

/** A DAB ensemble or a piece of one: at most 2.5 MHz wide, in Band III, near a block centre. */
const isDab = (s: DetectedSignal) =>
  s.freq_hi - s.freq_lo <= 2.5e6 && s.freq >= 174e6 && s.freq <= 240e6 && dabBlockCentre(s.freq) !== null;

/** The kind of radio can do `f` on a signal `widthHz` wide. */
const does = (kind: RadioKind, f: Feature, widthHz: number): boolean => {
  const spec: RadioSpec = RADIOS[kind];
  return spec.features.has(f) && widthHz <= (spec.maxWidthHz ?? Infinity);
};

const shiftOf = (spec: RadioSpec): number => spec.capture.shiftHz ?? 250e3;

/** The station that plays, where it says its name (RDS, DAB, DRM). */
function playingName(l: Listening): string | null {
  if (l.settings.mode === "air") return modeInfo("air").label;
  if (l.settings.mode === "drm") {
    const s = l.drm?.services.find((s) => s.id === l.settings.drmId);
    return s?.label ? serviceName(s) : null;
  }
  const sid = l.settings.dabSid ?? l.dab?.sid;
  const name = l.settings.mode === "dab" ? l.dab?.services.find((s) => s.sid === sid)?.label : l.settings.mode === "wfm" ? stationName(l.station) : null;
  const { hdProgram } = l.settings;
  return [name?.trim(), hdProgram !== undefined && hdProgramName({ number: hdProgram })].filter(Boolean).join(" ") || null;
}

type RecordingPlan = { sampleRate: number; centerHz: number; signalHz: number; maxSeconds: number };

/** How to record a signal: a rate about 2.5× its width (2.28, 8 or 20 MS/s; on a radio slower than that a narrow one
 *  at the rate of its captures), narrow ones a little off centre to keep the DC spike off them, and how long fits in
 *  100 MB. */
function recordingPlan(e: Entry, r?: RadioState): RecordingPlan {
  const width = e.s.freq_hi - e.s.freq_lo;
  const spec: RadioSpec | undefined = r && RADIOS[r.kind];
  const slow = spec?.maxWidthHz !== undefined && width <= spec.maxWidthHz;
  const sampleRate = slow ? spec.capture.narrow.sampleRate : width <= 0.8e6 ? 2_280_000 : width <= 3e6 ? 8_000_000 : 20_000_000;
  const at = e.identity?.channelHz ?? e.identity?.freqHz ?? e.s.freq; // as shownFreq (signals.ts imports this module)
  const by = spec ? shiftOf(spec) : 250e3;
  const centerHz = width > 0.8e6 ? (e.s.freq_lo + e.s.freq_hi) / 2 : r ? aside(r, at, by) : at - by;
  return { sampleRate, centerHz, signalHz: at, maxSeconds: Math.floor(100e6 / (2 * sampleRate)) };
}

/** A TV multiplex or a piece of one: anything in UHF TV up to where the region gave the band to mobile networks
 *  (694 MHz in Europe, 608 in the USA), or a signal already recognised as digital TV, on a TV channel. */
const isTv = (s: DetectedSignal, e?: Emitter) =>
  tvChannelCentre(s.freq) !== null && ((s.freq >= 470e6 && s.freq <= region().tvTopHz) || TV_CLASSES.has(e?.identity?.class ?? ""));

/** What may be DVB-T, for a radio that only its own demodulator tells: a TV channel whose system nobody named otherwise, in
 *  UHF or, a whole channel wide, in VHF, where DAB shares the band. */
function mayBeDvbt(s: DetectedSignal, e?: Emitter): boolean {
  const cls = e?.identity?.class ?? "";
  if (TV_CLASSES.has(cls)) return (cls === "dvbt" || cls === "ofdm_dvbt") && tvChannelCentre(s.freq) !== null;
  if (e?.identity && e.identity.confidence >= DECODED) return false;
  const vhf = s.freq >= 174e6 && s.freq <= 230e6 && s.freq_hi - s.freq_lo >= 4e6;
  return isTv(s, e) || (vhf && tvChannelCentre(s.freq) !== null);
}

/** An LTE carrier confirmed earlier, looked at again for its SIB1 or for warnings in it: it gets a capture centred on it. */
const lteOwn = (e?: Emitter) => !!e?.identity?.lte?.cells.length;

/** A 5G cell found earlier but still without SIB1, if it broadcasts one: a capture centred on it. */
const nrOwn = (e?: Emitter) => !!e?.identity?.nr && !e.identity.nr.sib1 && nrNames(e.identity.nr);

/** A 3G carrier found earlier whose cell is still without its number: a capture of its own. */
const umtsOwn = (e?: Emitter) => e?.identity?.class === "umts" && e.identity.umts?.cell_id === null;

/** A DVB-S or DVB-S2 carrier found earlier: a capture of its own. */
const dvbsOwn = (e?: Emitter) => !!e?.identity?.dvbs && (e.identity.class === "dvbs" || e.identity.class === "dvbs2");

/** How wide a DVB-S carrier is: as its symbol rate says, or the sweep. */
const dvbsHz = ({ s, e }: Pick<Candidate, "s" | "e">) => (e?.identity?.dvbs ? dvbsWidth(e.identity.dvbs) : s.freq_hi - s.freq_lo);

/** One capture of it alone, in the middle. */
const dvbsJob = (t: CaptureTarget, hz: number, widthHz: number, narrow: CaptureSpec["narrow"]): CapturePlan => ({
  centerHz: hz,
  ...dvbsCapture(widthHz, narrow),
  targets: [{ ...t, freqHz: hz, widthHz }],
});

/** Whether a radio captures this signal for recognition: a wideband one anything; a stick at 2.4 MS/s narrow
 *  signals (GSM and navaids among them) and DAB ensembles (1.5 MHz, at their own 2.048 MS/s); a slower one what fits
 *  its band. */
function capturable(s: DetectedSignal, e: Emitter | undefined, { capture, maxWidthHz }: RadioSpec): boolean {
  if (capture.wide) return true;
  if (dvbsOwn(e)) return dvbsHz({ s, e }) <= Math.min(SLOW_MAX_HZ, maxWidthHz ?? Infinity);
  if (isTv(s, e) || lteOwn(e) || nrOwn(e)) return false;
  if (maxWidthHz !== undefined) return s.freq_hi - s.freq_lo <= maxWidthHz && !isDab(s);
  return s.freq_hi - s.freq_lo <= NARROW_MAX_HZ || isDab(s) || isRadar(s, e) || mayBeDvbs(s);
}

/** What a pulse radar may be (dsp/src/radar.rs `in_bands`, ITU's allocations anywhere): secondary radar's
 *  interrogations on 1030 MHz, and in L and S band whatever comes and goes at least 300 kHz wide (in 2.7–3.1 GHz,
 *  where nothing else is allowed, steady ones too: their sidelobes); C band's weather radars at 5.6 GHz where they
 *  are no wider than 5 MHz and not Wi-Fi. Not what a decoder named otherwise. */
function isRadar(s: DetectedSignal, e?: Emitter): boolean {
  const cls = e?.identity?.class;
  if (cls && e?.identity?.confidence !== undefined && e.identity.confidence >= DECODED && !RADARS.has(cls)) return false;
  const mhz = s.freq / 1e6;
  const w = s.freq_hi - s.freq_lo;
  if (mhz >= 1029 && mhz <= 1031) return s.kind !== "continuous";
  if (w < 300e3) return false;
  if (mhz >= 2700 && mhz <= 3100) return true;
  if (s.kind === "continuous") return false;
  return (mhz >= 1215 && mhz <= 1400) || (mhz >= 2690 && mhz <= 2700) || (mhz >= 5600 && mhz <= 5650 && w <= 5e6 && !cls?.includes("wifi"));
}

const RADARS = new Set(["radar_surveillance", "radar_marine", "radar_weather", "ssr", "radar"]);

/** What reaches into the ITS channels above Wi-Fi's (5895–5925 MHz): vehicles and roadside units, by 802.11p or C-V2X. */
const isV2x = (s: DetectedSignal) => s.freq >= 5850e6 && s.freq <= 5925e6 && s.freq_hi > 5897e6 && s.freq_hi - s.freq_lo >= 1e6;

/** Wide targets in 2.4 GHz get a Wi-Fi capture (beacons decoded); 5 GHz Wi-Fi is OFDM and goes the usual way. */
const isWifi = (t: CaptureTarget) => (t.freqHz >= 2400e6 && t.freqHz <= 2500e6) || isWifi5(t.freqHz);

/** 5 GHz (U-NII 1–3) and the bit of 6 GHz below HackRF's 6 GHz top. */
const isWifi5 = (hz: number) => (hz >= 5150e6 && hz <= 5895e6) || (hz >= 5925e6 && hz <= 6000e6);

/** 20 MHz channel centres in 5 and 6 GHz: 36–64, 100–144, 149–177; 6 GHz channels 1, 5, 9. */
const WIFI5_CENTRES = [
  ...Array.from({ length: 8 }, (_, i) => 5180e6 + 20e6 * i),
  ...Array.from({ length: 12 }, (_, i) => 5500e6 + 20e6 * i),
  ...Array.from({ length: 8 }, (_, i) => 5745e6 + 20e6 * i),
  5955e6,
  5975e6,
  5995e6,
];

/** The channels to capture for a Wi-Fi target: the nearest 2.4 GHz one; in 5/6 GHz every 20 MHz channel the
 *  target covers (a 40/80/160 MHz channel carries its beacons only in its primary 20 MHz), at most eight. */
function wifiCentres(t: CaptureTarget): number[] {
  if (!isWifi5(t.freqHz)) return [wifiCentre(t.freqHz)];
  const lo = t.freqHz - t.widthHz / 2 - 5e6;
  const hi = t.freqHz + t.widthHz / 2 + 5e6;
  const inside = WIFI5_CENTRES.filter((c) => c >= lo && c <= hi);
  const near = [...WIFI5_CENTRES].sort((a, b) => Math.abs(a - t.freqHz) - Math.abs(b - t.freqHz))[0];
  return (inside.length ? inside : [near]).slice(0, 8);
}

/** A narrow piece of a 2.4 GHz Wi-Fi channel: not within 2.5 MHz of a BLE advertising channel (2402, 2426, 2480). */
const wifiPiece = (t: CaptureTarget) =>
  isWifi5(t.freqHz) || (isWifi(t) && [2402e6, 2426e6, 2480e6].every((f) => Math.abs(t.freqHz - f) > 2.5e6));

/** Centre of the 2.4 GHz channel nearest `hz` (1–13 on the 5 MHz raster, 14 at 2484 MHz). */
function wifiCentre(hz: number): number {
  if (hz >= 2482e6) return 2484e6;
  return 2407e6 + 5e6 * Math.min(13, Math.max(1, Math.round((hz - 2407e6) / 5e6)));
}

/** Groups targets (sorted by frequency) so each group fits in one capture of the given span. */
function cluster(targets: CaptureTarget[], span: number): CaptureTarget[][] {
  const sorted = [...targets].sort((a, b) => a.freqHz - b.freqHz);
  const out: CaptureTarget[][] = [];
  for (const t of sorted) {
    const last = out.at(-1);
    if (last && t.freqHz - last[0].freqHz + t.widthHz / 2 <= span) last.push(t);
    else out.push([t]);
  }
  return out;
}

export const store = new Store();

// handy for poking at live data from the console during development
if (import.meta.env.DEV) (globalThis as { sdretriever?: Store }).sdretriever = store;

export function useStore(): Snapshot {
  const now = () => store.snap;
  return useSyncExternalStore(store.subscribe, now, now);
}
