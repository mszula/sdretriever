// The inventory of emitters heard so far, kept in IndexedDB so it survives reloads and builds up over time. Each
// visit (visits.ts) has a shelf of its own: emitters, APRS stations, devices. The rest of the app sees the current
// one.
import { openDB, type IDBPDatabase, type IDBPTransaction, type StoreNames } from "idb";

import { bandAt, type Category } from "./bands.ts";
import { keepNamedDab } from "./dab-identity.ts";
import { EmitterIndex, nearest } from "./emitter-index.ts";
import { addAcars } from "./acars.ts";
import { addAero } from "./aero.ts";
import { addHfdl } from "./hfdl.ts";
import { addTimecode } from "./timecode.ts";
import { mergeAircraft, type AdsbHeard } from "./aircraft.ts";
import { mergeBle } from "./ble-channels.ts";
import { keepRds, mergePages, mergeRds, mergeWeather, type HeardBulletin, type HeardPage } from "./bulletins.ts";
import { mergeDsc, type DscHeard, type DscSaved } from "./dsc.ts";
import { mergeArgos, type ArgosHeard } from "./argos.ts";
import { mergeTrunk, type TrunkHeard } from "./mpt1327.ts";
import { mergeTelegrams, type TransportHeard } from "./r09.ts";
import { mergeTetrapol, type TetrapolHeard } from "./tetrapol.ts";
import { mergeCdr, type CdrHeard } from "./cdr.ts";
import { mergeDrm, type DrmHeard } from "./drm.ts";
import { mergeHd, type HdHeard } from "./hdradio.ts";
import { mergePackets, type PacketHeard } from "./packet.ts";
import { mergeEot, mergePager, type EotHeard, type PagerHeard } from "./paging.ts";
import { mergeAtsc, mergeAtsc3, mergeDtmb, mergeDvbs, mergeDvbt, mergeDvbt2 } from "./tv.ts";
import { mergeGnss, mergeIridium, mergeMeteor, mergeOrbcomm, type GnssHeard, type IridiumHeard, type LrptHeard, type MeteorHeard, type OrbcommHeard } from "./satellites.ts";
import { geosatOf, mergeGeosat, type GeosatHeard } from "./geosat.ts";
import { mergeRadar, mergeV2x, type RadarHeard, type V2xHeard } from "./radars.ts";
import { mergeFmVoice, type DmeHeard, type FmVoiceHeard } from "./analogue.ts";
import type { AirChannel } from "./airband.ts";
import type { AisHeard } from "./ais.ts";
import { cellQuality, keepLteCell, mergeNbiot, mergeUmts } from "./carriers.ts";
import { carried, confirmedAt, DECODED, replaces } from "./confirmed.ts";
import { asOneVisit, COPY_VERSION, joined, joinEmitters, joinVisits, pairs, type Rows } from "./copy.ts";
import { distanceM, type Position } from "./geo.ts";
import { locale } from "./i18n.ts";
import { mergeMessage } from "./lora.ts";
import { rowsUnderOldName } from "./old-name.ts";
import { addHeard, addLook, type HeardHours } from "./hours.ts";
import { goneAfter, waitsForMore } from "./recognition.ts";
import type { AcarsMessage, AeroSummary, GalileoReport, GeosatSummary, HfdlSummary, TimecodeSummary, TvGuideNews, AdsbReport, Atsc3Report, AprsStation, BleReport, Classification, DmrCall, DmrSummary, Sonde, Telegram, VoiceCall, VoiceReport, DabReport, DectReport, Dvbt2Report, DvbtReport, IsdbtReport, AtscReport, DtmbReport, DvbsReport, VideoReport, IsmDevice, IsmEvent, DetectedSignal, LteCarrier, NbiotCell, NrCell, RadioId, RdsStation, ScanSettings, SignalKind, TetraCell, VorReport, GsmReport, WifiNetwork, WifiReport, Identified } from "./radio/protocol.ts";
import type { Constellation, Eye, UmtsCell } from "./radio/protocol.ts";
import { addGuide } from "./epg.ts";
import type { NavtexMessage } from "./navtex.ts";
import type { SafetyMessage } from "./safetynet.ts";
import type { WeatherReport } from "./synop.ts";
import type { TeletypeText } from "./teletype.ts";
import type { HamStation } from "./hams.ts";
import { KEEP_PICTURES, pictureKey, type HeardPicture } from "./pictures.ts";
import type { SstvPicture } from "./sstv.ts";
import type { BeaconSaved } from "./sarsat.ts";
import type { TrailsHeard } from "./trails.ts";
import { addHydrogen, type HydrogenSaved } from "./hydrogen.ts";
import { addGalileo } from "./galileo.ts";
import type { Visit } from "./visits.ts";

export type Sighting = { lat: number; lon: number; accuracy: number; time: number; peakDb: number };

/** What the signal turned out to be after an IQ capture. */
/** Raised whenever the recognition (dsp/src/features.rs, classify.rs) changes what it would say: identities
 *  from an older version count as unchecked and get a fresh capture. */
export const RECOGNITION_VERSION = 70;

/** A measurement of how clearly a capture heard something, dB. */
export type Level = { at: number; db: number };
const QUALITY_KEPT = 40;

/** `v`: RECOGNITION_VERSION that produced it. `ble` is the latest capture that heard advertisements, with its own time: a later capture that caught none
 *  does not erase it. */
export type Identity = Classification & {
  at: number;
  v?: number;
  /** When a decoder last stood behind the class (`at` is the latest capture, whatever it brought). */
  confirmed?: number;
  /** With the warnings its cell sent. */
  lte?: LteCarrier & { broadcasts?: HeardPage[] };
  /** The 5G cell on this carrier. */
  nr?: NrCell;
  /** The narrowband IoT carrier. */
  nbiot?: NbiotCell;
  umts?: UmtsCell;
  /** How clearly each capture heard the cell on this carrier (`cellQuality`), oldest first. */
  quality?: Level[];
  ble?: BleReport & { at: number };
  /** Aircraft heard here over all captures and tracking, each with when it was last heard. */
  adsb?: AdsbHeard;
  tetra?: TetraCell;
  dect?: DectReport;
  /** Measured in the capture (the sweep knows only its 100 kHz bin) and, when the service has one, on its raster. */
  freqHz?: number;
  channelHz?: number;
  /** A narrow signal's width, measured in the capture around `freqHz` (the sweep's can be many times wider). */
  widthHz?: number;
  /** 433/868 MHz devices rtl_433 heard here, newest message per device. */
  ism?: { devices: IsmDevice[]; at: number };
  /** A DAB ensemble and its stations, over all captures (labels come round in the FIC once a second). */
  dab?: DabReport & { at: number };
  /** DVB-T2 parameters from the latest P1 symbols. */
  dvbt2?: Dvbt2Report;
  /** DVB-T's TPS, ISDB-T's TMCC, ATSC 1.0's field syncs, ATSC 3.0's bootstraps, DTMB's frame headers: from the latest capture of the channel. */
  dvbt?: DvbtReport;
  isdbt?: IsdbtReport;
  atsc?: AtscReport;
  atsc3?: Atsc3Report;
  dtmb?: DtmbReport;
  /** A DVB-S or DVB-S2 carrier, over all captures. */
  dvbs?: DvbsReport;
  /** A radiosonde's latest state and trail, from recognition or following it. */
  sonde?: Sonde & { at: number };
  /** DMR heard here: colour codes, sources, calls (newest last), over recognition and listening. */
  dmr?: DmrHeard;
  /** The other digital voice modes heard here: D-STAR, YSF, M17, P25, NXDN, dPMR. */
  voice?: VoiceHeard;
  /** A GSM cell's identity, the latest capture that named it on top of what earlier ones read. */
  gsm?: Omit<GsmReport, "broadcasts"> & { broadcasts?: HeardPage[]; at: number };
  /** A VOR's name and radial, or a localizer's, from the latest long capture. */
  vor?: VorReport & { at: number };
  /** Wi-Fi networks whose beacons came through here, over all captures. */
  wifi?: { networks: SeenNetwork[]; at: number };
  /** A pager network: how it works and how busy it is, never whom it pages or what. */
  pager?: PagerHeard;
  /** End-of-train devices heard on this channel. */
  eot?: EotHeard;
  /** Platforms of Argos heard here. */
  argos?: ArgosHeard;
  /** Aircraft on 978 MHz over all captures, and the ground stations' uplinks of the latest that heard any. */
  uat?: AdsbHeard & { uplinks: number; stations: number; weather?: HeardBulletin[] };
  meteor?: MeteorHeard;
  /** A geostationary weather satellite: the files it sent, over captures and sessions. */
  geosat?: GeosatHeard;
  /** The picture of the latest pass followed. */
  lrpt?: LrptHeard;
  orbcomm?: OrbcommHeard;
  /** Analogue FM voice: its squelch tone or code, and whether speech was heard. */
  fmVoice?: FmVoiceHeard;
  /** A DME or TACAN: its channel and the frequency it is paired with, from the latest capture. */
  dme?: DmeHeard;
  /** Iridium's satellites heard here, over all captures. */
  iridium?: IridiumHeard;
  /** GPS satellites: the latest look's and every one found here. */
  gnss?: GnssHeard;
  /** A pulse radar: what its pulses repeat and the turn of its antenna, from the latest pulse capture. */
  radar?: RadarHeard;
  /** Vehicles and roadside units on an ITS channel: kinds and messages, never where they are or who. */
  v2x?: V2xHeard;
  /** Ships' and coast stations' digital selective calls on channel 70, as captures heard them. */
  dsc?: DscHeard;
  mpt1327?: TrunkHeard;
  r09?: TransportHeard;
  /** A channel of a TETRAPOL network: which one, and the cell. */
  tetrapol?: TetrapolHeard;
  /** Packet radio at 9600 bit/s: stations and whom they sent to. */
  packet?: PacketHeard;
  /** A DRM multiplex: its services, their labels and how their audio is coded. */
  drm?: DrmHeard;
  /** CDR, China's digital radio: beside this FM station, or the signal this is a part of. */
  cdr?: CdrHeard;
  /** HD Radio in the sidebands of this FM station, or of the station that this is a sideband of. */
  hd?: HdHeard;
  /** Analogue video, broadcast TV or a camera in FM: its lines, colour and sound. The picture is shown live only (picture.worker.ts) and never kept. */
  video?: VideoReport & { at: number };
  /** Where the symbols lay in the latest capture a decoder read. */
  constellation?: Constellation & { at: number };
  /** Or for Gaussian FSK, its eye. */
  eye?: Eye & { at: number };
};

/** What the decoders of paging, trains, UAT, satellites, analogue radio and DME read in a capture. */
export type MoreReadings = Partial<Pick<Identified, "pager" | "eot" | "argos" | "uat" | "meteor" | "geosat" | "orbcomm" | "nfm" | "dme" | "iridium" | "gnss" | "radar" | "v2x" | "dvbt" | "isdbt" | "atsc" | "atsc3" | "dtmb" | "dvbs" | "constellation" | "eye" | "dsc" | "mpt1327" | "r09" | "tetrapol" | "packet" | "drm" | "cdr" | "hd" | "video" | "broadcasts">> & { umts?: UmtsCell | null };

/** A Wi-Fi network with when it was first and last heard (ms). */
export type SeenNetwork = WifiNetwork & { first: number; last: number };

export type Emitter = {
  id?: number;
  /** The visit it was heard in (Visit.id). */
  visit: number;
  freq: number;
  freqLo: number;
  freqHi: number;
  band: string;
  category: Category;
  kind: SignalKind;
  clockSpur: boolean;
  /** The sweep sees a lone line that never pauses (DetectedSignal.line). */
  line?: boolean;
  /** Captures in a row that found nothing where the sweep sees that line (goneAfter, ownLine). */
  gone?: number;
  /** Highest peak above the floor ever seen, dB. */
  peakDb: number;
  firstSeen: number;
  lastSeen: number;
  /** How many analyses saw it. */
  seen: number;
  /** The same by the hour, out of the visit's `looks`. */
  hours?: HeardHours;
  radios: RadioId[];
  places: Sighting[];
  label?: string;
  note?: string;
  identity?: Identity;
  rds?: RdsStation;
  /** The user's flags: interesting, watched (tell me when it comes and goes), hidden from the list. */
  starred?: boolean;
  watched?: boolean;
  hidden?: boolean;
  /** A watched emitter's absence was reported at this time (cleared when it is heard again). */
  absentSince?: number;
  /** Something changed since it was recognised (it came back after a long silence, or changed character):
   *  worth a fresh capture even though it is known. */
  recheck?: boolean;
  /** Captures in a row that did not make it out (or its name): the next one waits the longer (needsCapture). */
  tries?: number;
};

export type Flag = "star" | "watch" | "hide";

/** One line of the journal. `name` is what the signal was called at the time (label, class or band hint). */
export type JournalEvent = {
  id?: number;
  /** The visit it happened in (Visit.id). */
  visit?: number;
  at: number;
  kind: "session_start" | "session_end" | "new" | "new_many" | "identified" | "flag" | "appeared" | "gone" | "aircraft" | "device" | "station" | "call" | "sonde" | "ship" | "beacon" | "alert";
  emitterId?: number;
  freq?: number;
  name?: string;
  family?: string;
  count?: number;
  flag?: Flag;
  on?: boolean;
  detail?: string;
};

/** What one analysis changed in the inventory, for the journal. */
export type Recorded = {
  saved: boolean;
  /** Emitters that just passed CONFIRM_SEEN analyses: new for good. */
  confirmed: Emitter[];
  /** Watched emitters heard again after an absence. */
  reappeared: Emitter[];
};

/** Analyses a new detection has to survive before the journal calls it a new signal. */
const CONFIRM_SEEN = 3;
const RECHECK_AFTER_SILENCE_MS = 10 * 60_000;
/** A watched emitter not heard for this long counts as gone. */
export const ABSENT_MS = 5 * 60_000;
const MAX_EVENTS = 5000;

/** Mean level per bin recorded with the antenna off: what the radio produces on its own. */
export type Fingerprint = { key: string; radio: RadioId; created: number; mean: Float32Array };

export type Session = {
  id?: number;
  start: number;
  end?: number;
  radios: RadioId[];
  settings: ScanSettings;
  place?: Position;
};

const MAX_PLACES = 200;
const PLACE_EVERY_MS = 5 * 60_000;
const PLACE_EVERY_M = 50;
const SAVE_EVERY_MS = 10_000;
/** A capture of Bluetooth LE this soon after another was made to hear how its advertisements go on. */
const BLE_FOLLOWS_MS = 60_000;

type Schema = {
  emitters: { key: number; value: Emitter; indexes: { freq: number } };
  sessions: { key: number; value: Session };
  fingerprints: { key: string; value: Fingerprint };
  events: { key: number; value: JournalEvent; indexes: { at: number } };
  aprs: { key: [number, string]; value: AprsSaved & { visit: number } };
  devices: { key: [number, string]; value: SavedDevice & { visit: number } };
  pictures: { key: [number, string, number, number]; value: HeardPicture & { visit: number } };
  visits: { key: number; value: Visit };
};

/** What was heard in one visit. */
export type Shelf = {
  /** Emitters by id. */
  emitters: Map<number, Emitter>;
  /** APRS stations, by callsign (or object name). */
  aprs: Map<string, AprsSaved>;
  /** Devices heard while monitoring, by IsmDevice.key. */
  devices: Map<string, SavedDevice>;
  /** Weather charts and pictures from satellites, by pictureKey. */
  pictures: Map<string, HeardPicture>;
};

const newShelf = (): Shelf => ({ emitters: new Map(), aprs: new Map(), devices: new Map(), pictures: new Map() });

/** The visit the app was in when it closed. */
const VISIT_KEY = "sdretriever.visit";

/** An APRS station over all listening sessions: the newest of each field, times in ms since the epoch. */
/** DMR on a channel over time: calls with times in ms since the epoch. */
export type DmrHeard = {
  sources: string[];
  colour_codes: number[];
  bursts: number;
  calls: (Omit<DmrCall, "first_s" | "last_s"> & { first: number; last: number })[];
  at: number;
};

/** Adds a summary (times in stream seconds from `startedAt`) to what was heard before; the last 50 calls stay. */
export function mergeDmr(old: DmrHeard | undefined, s: DmrSummary, startedAt: number, now: number): DmrHeard {
  const calls = [
    ...(old?.calls ?? []),
    ...s.calls.map(({ first_s, last_s, ...c }) => ({ ...c, first: startedAt + first_s * 1000, last: startedAt + last_s * 1000 })),
  ].slice(-50);
  return {
    sources: [...new Set([...(old?.sources ?? []), ...s.sources])],
    colour_codes: [...new Set([...(old?.colour_codes ?? []), ...s.colour_codes])],
    bursts: (old?.bursts ?? 0) + s.bursts,
    calls,
    at: now,
  };
}

/** Digital voice other than DMR on a channel over time: calls with times in ms since the epoch. */
export type VoiceHeard = {
  modes: string[];
  nacs: number[];
  /** NXDN access numbers and dPMR colour codes; what was saved before those modes has none. */
  rans?: number[];
  colours?: number[];
  calls: (Omit<VoiceCall, "first_s" | "last_s"> & { first: number; last: number })[];
  at: number;
};

/** Adds a session (times in stream seconds from `startedAt`) to what was heard before; the last 50 calls stay. */
export function mergeVoice(old: VoiceHeard | undefined, s: VoiceReport, startedAt: number, now: number): VoiceHeard {
  const calls = s.calls.map(({ first_s, last_s, ...c }) => ({ ...c, first: startedAt + first_s * 1000, last: startedAt + last_s * 1000 }));
  return {
    modes: [...new Set([...(old?.modes ?? []), ...s.modes])],
    nacs: [...new Set([...(old?.nacs ?? []), ...s.nacs])],
    rans: [...new Set([...(old?.rans ?? []), ...s.rans])],
    colours: [...new Set([...(old?.colours ?? []), ...s.colours])],
    calls: [...(old?.calls ?? []), ...calls].slice(-50),
    at: now,
  };
}

/** The class of a signal that turned out to be one of them. */
export const VOICE_CLASS: Record<string, string> = { "D-STAR": "dstar", YSF: "ysf", M17: "m17", P25: "p25", NXDN: "nxdn", dPMR: "dpmr" };

export type AprsSaved = Omit<AprsStation, "first_s" | "last_s"> & { first: number; last: number };

/** A 433/868 MHz device or LoRa node over all monitoring sessions, with the frequency it was last heard on. Kept
 *  apart from the signals' cards: a monitor started from the Devices page has no signal to put it on. */
export type SavedDevice = IsmDevice & { freqHz: number };

const VERSION = 7;

async function upgrade(
  db: IDBPDatabase<Schema>,
  from: number,
  _to: number | null,
  tx: IDBPTransaction<Schema, StoreNames<Schema>[], "versionchange">,
) {
  if (from < 1) {
    const e = db.createObjectStore("emitters", { keyPath: "id", autoIncrement: true });
    e.createIndex("freq", "freq");
    db.createObjectStore("sessions", { keyPath: "id", autoIncrement: true });
  }
  if (from < 2) db.createObjectStore("fingerprints", { keyPath: "key" });
  if (from < 3) db.createObjectStore("events", { keyPath: "id", autoIncrement: true }).createIndex("at", "at");
  if (from < 4) db.createObjectStore("aprs", { keyPath: "call" });
  if (from < 5) db.createObjectStore("devices", { keyPath: "key" });
  if (from < 7) db.createObjectStore("pictures", { keyPath: ["visit", "kind", "hz", "at"] });
  if (from < 6) {
    db.createObjectStore("visits", { keyPath: "id" });
    const emitters = await tx.objectStore("emitters").getAll();
    const events = await tx.objectStore("events").getAll();
    const aprs = await tx.objectStore("aprs").getAll();
    const devices = await tx.objectStore("devices").getAll();
    // a station or device may come up in several visits
    db.deleteObjectStore("aprs");
    db.deleteObjectStore("devices");
    db.createObjectStore("aprs", { keyPath: ["visit", "call"] });
    db.createObjectStore("devices", { keyPath: ["visit", "key"] });
    const rows = { visits: [] as Visit[], emitters, events, aprs, devices };
    asOneVisit(rows);
    if (!rows.visits.length) return;
    for (const v of rows.visits) void tx.objectStore("visits").put(v);
    for (const e of emitters) void tx.objectStore("emitters").put(e);
    for (const ev of events) void tx.objectStore("events").put(ev);
    for (const a of aprs) void tx.objectStore("aprs").put(a);
    for (const d of devices) void tx.objectStore("devices").put(d);
  }
}

/** An identity after a listening session decoded the signal: what only looks had said gives way to that. */
function decodedAs(old: Identity | undefined, cls: string, family: Classification["family"], now: number): Identity {
  if (old && old.confidence >= 0.9) return old;
  return { ...old, class: cls, family, confidence: 0.99, evidence: old?.evidence ?? [], at: now, v: RECOGNITION_VERSION };
}

export class Inventory {
  private db!: IDBPDatabase<Schema>;
  /** Every visit, with results or only just begun. */
  visits = new Map<number, Visit>();
  /** The visit under way: what is heard now goes on its shelf. Null before open(). */
  visit: Visit | null = null;
  /** Everything known, kept in memory (a few thousand emitters at most), by visit. */
  private shelves = new Map<number, Shelf>();
  private shelf: Shelf = newShelf();
  private lastSave = new Map<RadioId, number>();
  /** Where each shelf's emitters are, by their map. */
  private indexes = new WeakMap<Map<number, Emitter>, EmitterIndex>();

  /** The current visit's emitters, by id. */
  get emitters() {
    return this.shelf.emitters;
  }

  /** APRS stations heard in this visit. */
  get aprs() {
    return this.shelf.aprs;
  }

  /** Devices heard while monitoring in this visit. */
  get devices() {
    return this.shelf.devices;
  }

  /** Pictures that came over the air in this visit, the latest first. */
  get pictures(): HeardPicture[] {
    return [...this.shelf.pictures.values()].sort((a, b) => b.last - a.last);
  }

  /** Signals saved over all visits. */
  get total(): number {
    let n = 0;
    for (const s of this.shelves.values()) n += s.emitters.size;
    return n;
  }

  async open() {
    const old = await rowsUnderOldName<Schema>(VERSION, upgrade);
    this.db = await openDB<Schema>("sdretriever", VERSION, {
      async upgrade(db, from, to, tx) {
        await upgrade(db, from, to, tx);
        // within the upgrade: the new database appears with everything in it, or not at all
        if (from < 1) for (const [name, rows] of old) for (const row of rows) void tx.objectStore(name).put(row);
      },
    });
    for (const v of await this.db.getAll("visits")) this.visits.set(v.id, v);
    for (const e of await this.db.getAll("emitters")) this.shelfOf(e.visit).emitters.set(e.id!, e);
    for (const a of await this.db.getAll("aprs")) this.shelfOf(a.visit).aprs.set(a.call, a);
    for (const d of await this.db.getAll("devices")) this.shelfOf(d.visit).devices.set(d.key, d);
    for (const { visit, ...p } of await this.db.getAll("pictures")) this.shelfOf(visit).pictures.set(pictureKey(p), p);
    const kept = this.visits.get(Number(localStorage.getItem(VISIT_KEY)));
    const last = kept ?? [...this.visits.values()].sort((a, b) => b.last - a.last)[0];
    // ones begun and left with nothing heard
    for (const v of this.visits.values()) {
      if (v === last || (v.name && v.recording === undefined) || this.heardIn(v.id)) continue;
      this.visits.delete(v.id);
      await this.db.delete("visits", v.id);
    }
    this.indexes = new WeakMap();
    if (last) this.enter(last);
  }

  /** What was heard in a visit. */
  shelfOf(visit: number): Shelf {
    let s = this.shelves.get(visit);
    if (!s) this.shelves.set(visit, (s = newShelf()));
    return s;
  }

  /** Anything was heard in a visit. */
  heardIn(visit: number): boolean {
    const s = this.shelves.get(visit);
    const v = this.visits.get(visit);
    return (!!s && s.emitters.size + s.aprs.size + s.devices.size + s.pictures.size > 0) || !!v?.acars || !!v?.hfdl || !!v?.aero || !!v?.timecode || !!v?.navtex || !!v?.safetynet || !!v?.teletype || !!v?.hams || !!v?.sstv || !!v?.dsc || !!v?.sarsat || !!v?.trails?.latest.length || !!v?.hydrogen || !!v?.galileo?.length || !!v?.ais || !!v?.air || !!v?.guide;
  }

  /** The visits other than the current one in which something was heard, the latest first. */
  earlierVisits(): Visit[] {
    return [...this.visits.values()].filter((v) => v !== this.visit && this.heardIn(v.id)).sort((a, b) => b.last - a.last);
  }

  /** Begins a visit; what is heard from now on is its own. `more`: what else there is to say about it. */
  beginVisit(place: Position | null, more: Partial<Visit> = {}): Visit {
    const now = Date.now();
    let id = now;
    while (this.visits.has(id)) id++;
    const v: Visit = { id, start: now, last: now, ...(place ? { place: { ...place } } : {}), ...more };
    this.enter(v);
    void this.db.put("visits", v);
    return v;
  }

  /** Goes (back) to a visit. */
  enter(v: Visit) {
    this.visits.set(v.id, v);
    this.visit = v;
    this.shelf = this.shelfOf(v.id);
    this.touchedAt = 0;
    this.lastSave.clear();
    localStorage.setItem(VISIT_KEY, String(v.id));
  }

  /** Changes a visit's name, place and so on. */
  async updateVisit(v: Visit, patch: Partial<Visit>) {
    Object.assign(v, patch);
    await this.db.put("visits", v);
  }

  private touchedAt = 0;

  /** Something was heard in the current visit just now. Written down now and then: pictures make a visit a megabyte large. */
  private touch() {
    if (!this.visit) return;
    this.visit.last = Date.now();
    if (Math.abs(Date.now() - this.touchedAt) < 10_000) return;
    this.touchedAt = Date.now();
    void this.updateVisit(this.visit, {});
  }

  /** Deletes a visit other than the current one, with everything heard in it. */
  async deleteVisit(id: number) {
    const s = this.shelfOf(id);
    this.shelves.delete(id);
    this.visits.delete(id);
    const tx = this.db.transaction(["visits", "emitters", "aprs", "devices", "pictures"], "readwrite");
    void tx.objectStore("visits").delete(id);
    for (const e of s.emitters.keys()) void tx.objectStore("emitters").delete(e);
    for (const call of s.aprs.keys()) void tx.objectStore("aprs").delete([id, call]);
    for (const key of s.devices.keys()) void tx.objectStore("devices").delete([id, key]);
    for (const p of s.pictures.values()) void tx.objectStore("pictures").delete([id, p.kind, p.hz, p.at]);
    await tx.done;
  }

  /** The newest `n` journal events, newest first. */
  async recentEvents(n: number): Promise<JournalEvent[]> {
    const out: JournalEvent[] = [];
    let cursor = await this.db.transaction("events").store.index("at").openCursor(null, "prev");
    while (cursor && out.length < n) {
      out.push(cursor.value);
      cursor = await cursor.continue();
    }
    return out;
  }

  async addEvent(ev: JournalEvent): Promise<JournalEvent> {
    ev = { visit: this.visit?.id, ...ev };
    const id = await this.db.add("events", ev);
    // keep the journal bounded: drop the oldest beyond MAX_EVENTS now and then
    if (id % 200 === 0) {
      const count = await this.db.count("events");
      if (count > MAX_EVENTS) {
        let cursor = await this.db.transaction("events", "readwrite").store.index("at").openCursor();
        for (let i = 0; cursor && i < count - MAX_EVENTS; i++) {
          await cursor.delete();
          cursor = await cursor.continue();
        }
      }
    }
    return { ...ev, id };
  }

  async updateEvent(ev: JournalEvent) {
    await this.db.put("events", ev);
  }

  async setFlag(id: number, flag: Flag, on: boolean) {
    const e = this.emitters.get(id);
    if (!e) return;
    if (flag === "star") e.starred = on;
    if (flag === "watch") {
      e.watched = on;
      e.absentSince = undefined;
    }
    if (flag === "hide") e.hidden = on;
    await this.db.put("emitters", e);
  }

  /** Watched emitters silent for ABSENT_MS and not yet reported, marked as reported. */
  async markAbsent(now: number, covers: (freq: number) => boolean): Promise<Emitter[]> {
    const gone = [...this.emitters.values()].filter(
      (e) => e.watched && !e.absentSince && now - e.lastSeen > ABSENT_MS && covers(e.freq),
    );
    for (const e of gone) {
      e.absentSince = now;
      await this.db.put("emitters", e);
    }
    return gone;
  }

  async startSession(s: Session): Promise<number> {
    return this.db.add("sessions", s);
  }

  async endSession(id: number) {
    const s = await this.db.get("sessions", id);
    if (s) await this.db.put("sessions", { ...s, end: Date.now() });
  }

  /** Finds the known emitter a detection belongs to: the peak falls inside its band (± 100 kHz) or vice versa. */
  match(s: DetectedSignal): Emitter | undefined {
    return this.index(this.emitters).match(s);
  }

  private index(emitters: Map<number, Emitter>): EmitterIndex {
    let i = this.indexes.get(emitters);
    if (!i) this.indexes.set(emitters, (i = new EmitterIndex(emitters)));
    return i;
  }

  /** Records an analysis of the band from `lo` to `hi`. Writes to the database at most every 10 s per radio, unless
   *  `always`. */
  async record(radio: RadioId, signals: DetectedSignal[], where: Position | null, always = false, [lo, hi]: [number, number] = [0, 0]): Promise<Recorded> {
    const now = Date.now();
    const last = this.lastSave.get(radio);
    if (!always && now - (last ?? 0) < SAVE_EVERY_MS) return { saved: false, confirmed: [], reappeared: [] };
    this.lastSave.set(radio, now);
    // the hours of a recording are those of playing it
    if (hi && this.visit?.recording === undefined) this.visit!.looks = addLook(this.visit!.looks, now, lo, hi);
    return (await this.keep(radio, signals, where, now, last)).out;
  }

  /** A transmitter the sweep cannot see, found by a capture of its own (satellites under the noise): a new one, not
   *  whatever the sweep found near it, kept as if the sweep had heard it but not counted as the radio's save. */
  async found(radio: RadioId, s: DetectedSignal, where: Position | null): Promise<Emitter> {
    return (await this.keep(radio, [s], where, Date.now(), this.lastSave.get(radio), true)).heard[0];
  }

  private async keep(radio: RadioId, signals: DetectedSignal[], where: Position | null, now: number, last: number | undefined, apart = false) {
    const out: Recorded = { saved: false, confirmed: [], reappeared: [] };
    // how long a transmitter had been silent when the radio last looked: while it was recognising or playing it
    // would not have heard it
    const silentMs = (e: Emitter) => (last ?? now) - e.lastSeen;
    out.saved = true;
    // the visit may change while the writes below wait
    const visit = this.visit!.id;
    const { emitters } = this.shelf;
    if (signals.length) this.touch();
    const index = this.index(emitters);
    const heard = new Set<Emitter>();
    const fresh: Emitter[] = [];
    for (const s of signals) {
      const known = apart ? undefined : nearest(s, [index.match(s), nearest(s, fresh)]);
      const band = bandAt(s.freq);
      const e: Emitter = known ?? {
        visit,
        freq: s.freq,
        freqLo: s.freq_lo,
        freqHi: s.freq_hi,
        band: band.label,
        category: band.category,
        kind: s.kind,
        clockSpur: s.clock_spur,
        peakDb: s.peak_db,
        firstSeen: now,
        lastSeen: now,
        seen: 0,
        radios: [],
        places: [],
      };
      // a known transmitter that went silent for a while or changed character gets looked at again
      if (e.identity && (silentMs(e) > RECHECK_AFTER_SILENCE_MS || (e.kind === "continuous") !== (s.kind === "continuous"))) {
        e.recheck = true;
      }
      e.freq = s.freq;
      e.freqLo = s.freq_lo;
      e.freqHi = s.freq_hi;
      e.kind = s.kind;
      e.clockSpur = s.clock_spur;
      e.line = s.line;
      e.peakDb = Math.max(e.peakDb, s.peak_db);
      if (e.watched && (e.absentSince || silentMs(e) > ABSENT_MS)) {
        e.absentSince = undefined;
        out.reappeared.push(e);
      }
      e.lastSeen = now;
      e.seen += 1;
      // two peaks of one signal are one look
      if (!apart && !heard.has(e) && this.visit?.recording === undefined) e.hours = addHeard(e.hours, now);
      if (e.seen === CONFIRM_SEEN && !e.clockSpur) out.confirmed.push(e);
      if (!e.radios.includes(radio)) e.radios.push(radio);
      if (where) addPlace(e, where, s.peak_db);
      heard.add(e);
      if (!known) fresh.push(e);
      index.add(e);
    }
    // all at once: waiting for each of hundreds in turn, on a busy page, takes longer than there is until the next
    const tx = this.db.transaction("emitters", "readwrite");
    await Promise.all(
      [...heard].map(async (e) => {
        e.id = await tx.store.put(e);
        emitters.set(e.id, e);
        index.add(e);
      }),
    );
    await tx.done;
    return { out, heard: [...heard] };
  }

  getFingerprint(key: string): Promise<Fingerprint | undefined> {
    return this.db.get("fingerprints", key);
  }

  async putFingerprint(f: Fingerprint) {
    await this.db.put("fingerprints", f);
  }

  async deleteFingerprint(key: string) {
    await this.db.delete("fingerprints", key);
  }

  /** Stores what a capture found out. A confident older answer is not replaced by a weaker new one. */
  async setIdentity(
    id: number,
    c: Classification,
    rds: RdsStation | null,
    lte: LteCarrier | null = null,
    ble: BleReport | null = null,
    adsb: AdsbReport | null = null,
    tetra: TetraCell | null = null,
    dect: DectReport | null = null,
    freq: { measured: number | null; channel: number | null; width?: number | null; stands?: number | null; alone?: boolean } = { measured: null, channel: null },
    ism: IsmEvent[] | null = null,
    wifi: WifiReport | null = null,
    dab: DabReport | null = null,
    dvbt2: Dvbt2Report | null = null,
    vor: VorReport | null = null,
    gsm: GsmReport | null = null,
    dmr: DmrSummary | null = null,
    sonde: Sonde | null = null,
    nr: NrCell | null = null,
    voice: VoiceReport | null = null,
    nbiot: NbiotCell | null = null,
    more: MoreReadings = {},
  ): Promise<boolean> {
    const e = this.emitters.get(id);
    if (!e) return false;
    const old = e.identity;
    const hadName = !!e.rds?.ps_complete;
    e.recheck = false;
    const now = Date.now();
    // one capture without a DAB null symbol (an overloaded tuner, a weak moment) does not undo an ensemble whose FIC
    // named it lately: it stays DAB, an ensemble already turned into plain OFDM that way comes back
    const kept = old?.v === RECOGNITION_VERSION ? keepNamedDab(old, c, now) : null;
    if (kept) c = kept;
    // a decoder's "no" (no DAB null symbol where the looks said DAB) outweighs any confidence from looks
    const refuted = c.evidence.some((e) => e.key === "dab_no_null");
    // and what a decoder read outweighs looks: a LoRa channel caught while a neighbour's sensor spoke, or a part of a
    // 5G block without the synchronisation block (one of up to 100 MHz takes several captures)
    const fresh = refuted || replaces(old, c, now, RECOGNITION_VERSION);
    const confirmed = c.confidence >= DECODED ? now : !fresh && old ? confirmedAt(old) : null;
    // a capture that cut the carrier off (or caught a weak moment) keeps what an earlier one read from the cell
    if (lte) lte = keepLteCell(old?.lte, lte);
    const oldNr = old?.nr;
    const sameNr = !!oldNr && !!nr && Math.abs(oldNr.freq_hz - nr.freq_hz) < 50e3;
    if (nr && sameNr && !nr.sib1 && oldNr.sib1) nr = { ...nr, mib: nr.mib ?? oldNr.mib, sib1: oldNr.sib1 };
    if (fresh)
      e.identity = { ...c, at: now, v: RECOGNITION_VERSION, ...(confirmed !== null ? { confirmed } : {}), ...carried(old, RECOGNITION_VERSION), ...(lte?.cells.length ? { lte } : {}) };
    // checked by this version too, and kept: not one to capture again every round
    else e.identity = { ...old!, at: now, v: RECOGNITION_VERSION, ...(confirmed !== null ? { confirmed } : {}) };
    const warnings = mergePages(old?.lte?.broadcasts, more.broadcasts, now);
    if (e.identity.lte && warnings.length) e.identity.lte = { ...e.identity.lte, broadcasts: warnings };
    if (ble?.devices.length) {
      const heard = { ...ble, at: now };
      const before = e.identity.ble;
      // a capture made right after another, to hear how its advertisements went on, adds to it
      e.identity.ble = before && now - before.at < BLE_FOLLOWS_MS && ble.channels.some((ch) => ch < 37) ? mergeBle(before, heard) : heard;
    }
    if (adsb?.aircraft.length || adsb?.mode_ac?.length) e.identity.adsb = mergeAircraft(e.identity.adsb, adsb, now);
    if (tetra) e.identity.tetra = tetra;
    if (dect?.bases.length) e.identity.dect = dect;
    if (nr) e.identity.nr = nr;
    if (nbiot) {
      e.identity.nbiot = mergeNbiot(old?.nbiot, nbiot);
    }
    if (more.umts) e.identity.umts = mergeUmts(old?.umts, more.umts);
    if (dab && (dab.fibs_ok > 0 || !e.identity.dab)) e.identity.dab = { ...mergeDab(e.identity.dab, dab), at: now };
    if (dvbt2) e.identity.dvbt2 = mergeDvbt2(old?.dvbt2, dvbt2);
    if (more.dvbt) e.identity.dvbt = mergeDvbt(old?.dvbt, more.dvbt);
    if (more.isdbt) e.identity.isdbt = more.isdbt;
    if (more.atsc) e.identity.atsc = mergeAtsc(old?.atsc, more.atsc);
    if (more.atsc3) e.identity.atsc3 = mergeAtsc3(old?.atsc3, more.atsc3);
    if (more.dtmb) e.identity.dtmb = mergeDtmb(old?.dtmb, more.dtmb);
    if (more.dvbs) e.identity.dvbs = mergeDvbs(old?.dvbs, more.dvbs);
    // a reading without the name keeps the name an earlier one heard
    if (vor) e.identity.vor = { ...vor, ident: vor.ident ?? old?.vor?.ident ?? null, at: now };
    if (dmr) e.identity.dmr = mergeDmr(old?.dmr, dmr, now, now);
    if (voice) e.identity.voice = mergeVoice(old?.voice, voice, now, now);
    if (sonde) e.identity.sonde = { ...sonde, at: now };
    if (gsm) {
      // SI2 and SI3 come round every couple of seconds: what one capture missed, an earlier one may have read
      const o = old?.gsm;
      e.identity.gsm = {
        ...gsm,
        mcc: gsm.mcc ?? o?.mcc ?? null,
        mnc: gsm.mnc ?? o?.mnc ?? null,
        lac: gsm.lac ?? o?.lac ?? null,
        cell_id: gsm.cell_id ?? o?.cell_id ?? null,
        neighbours: gsm.neighbours.length ? gsm.neighbours : (o?.neighbours ?? []),
        cell_channels: gsm.cell_channels.length ? gsm.cell_channels : (o?.cell_channels ?? []),
        reselect_offset_db: gsm.system_info.includes("3") ? gsm.reselect_offset_db : o?.reselect_offset_db,
        system_info: [...new Set([...(o?.system_info ?? []), ...gsm.system_info])].sort(),
        // SI4 says it, and not every capture has one
        broadcast_channel: gsm.broadcast_channel || !!o?.broadcast_channel,
        broadcasts: mergePages(o?.broadcasts, gsm.broadcasts, now),
        at: now,
      };
    }
    if (wifi?.networks.length) e.identity.wifi = { networks: mergeNetworks(e.identity.wifi?.networks ?? [], wifi.networks, now), at: now };
    if (more.pager) e.identity.pager = mergePager(old?.pager, more.pager, now);
    if (more.eot?.units.length) e.identity.eot = mergeEot(old?.eot, more.eot, now);
    if (more.argos?.platforms.length) e.identity.argos = mergeArgos(old?.argos, more.argos, now);
    if (more.uat) {
      const o = old?.uat;
      const air = more.uat.aircraft.length || !o ? mergeAircraft(o, more.uat, now) : o;
      const ground = more.uat.uplinks || !o ? more.uat : o;
      e.identity.uat = { ...air, uplinks: ground.uplinks, stations: ground.stations, weather: mergeWeather(o?.weather, more.uat.weather, now) };
    }
    if (more.meteor) e.identity.meteor = mergeMeteor(old?.meteor, more.meteor, now);
    if (more.geosat) e.identity.geosat = mergeGeosat(old?.geosat, more.geosat, now);
    if (more.orbcomm) e.identity.orbcomm = mergeOrbcomm(old?.orbcomm, more.orbcomm, now);
    if (more.nfm) e.identity.fmVoice = mergeFmVoice(old?.fmVoice, more.nfm, now);
    if (more.dme) e.identity.dme = { ...more.dme, at: now };
    if (more.iridium) e.identity.iridium = mergeIridium(old?.iridium, more.iridium, now);
    if (more.gnss?.satellites.length) e.identity.gnss = mergeGnss(old?.gnss, more.gnss, now);
    if (more.radar) e.identity.radar = mergeRadar(old?.radar, more.radar, now);
    if (more.v2x) e.identity.v2x = mergeV2x(old?.v2x, more.v2x, now);
    if (more.mpt1327) e.identity.mpt1327 = mergeTrunk(old?.mpt1327, more.mpt1327, now);
    if (more.r09) e.identity.r09 = mergeTelegrams(old?.r09, more.r09.telegrams, now);
    if (more.tetrapol) e.identity.tetrapol = mergeTetrapol(old?.tetrapol, more.tetrapol, now);
    if (more.dsc?.calls.length) e.identity.dsc = mergeDsc(old?.dsc, more.dsc, now);
    if (more.packet?.packets.length) e.identity.packet = mergePackets(old?.packet, more.packet, now);
    if (more.drm) e.identity.drm = mergeDrm(old?.drm, more.drm, now);
    if (more.cdr) e.identity.cdr = mergeCdr(old?.cdr, more.cdr, now);
    if (more.hd) e.identity.hd = mergeHd(old?.hd, more.hd, now);
    if (more.video) e.identity.video = { ...more.video, at: now };
    if (more.constellation) e.identity.constellation = { ...more.constellation, at: now };
    if (more.eye) e.identity.eye = { ...more.eye, at: now };
    const q = cellQuality({ lte, nr, umts: more.umts, nbiot, gsm });
    if (q !== null) e.identity.quality = [...(old?.quality ?? []), { at: now, db: q }].slice(-QUALITY_KEPT);
    // where the capture found the signal, and how wide: under an answer it did not replace, only if it saw the same
    if (fresh || c.class === e.identity.class) {
      if (freq.measured !== null) e.identity.freqHz = freq.measured;
      if (freq.channel !== null) e.identity.channelHz = freq.channel;
      if (freq.width != null) e.identity.widthHz = freq.width;
    }
    if (ism?.length) e.identity.ism = { devices: mergeDevices(old?.ism?.devices ?? [], ism, now), at: now };
    if (rds) e.rds = mergeRds(e.rds, rds);
    else if (old && old.v !== RECOGNITION_VERSION) e.rds = keepRds(e.rds, e.identity.class);
    e.gone = goneAfter(e, freq.stands ?? null, freq.alone ?? true);
    e.tries = waitsForMore(e) ? (e.tries ?? 0) + 1 : 0;
    await this.db.put("emitters", e);
    // worth a journal line: a confident answer that differs from the last one, or a station's name coming through
    const cur = e.identity;
    const changed = cur.family !== "unknown" && cur.confidence >= 0.6 && (!old || old.class !== cur.class);
    // a cell that named its operator for the first time
    const named = (!!cur.lte?.cell?.sib1 && !old?.lte?.cell?.sib1) || (!!cur.nr?.sib1 && !oldNr?.sib1) || (!!cur.nbiot?.plmns.length && !old?.nbiot?.plmns.length) || (!!cur.umts?.plmn && !old?.umts?.plmn);
    return changed || named || (!hadName && !!e.rds?.ps_complete);
  }

  /** The picture of a Meteor pass, on the signal it was followed on; a later pass takes its place. */
  async setLrpt(id: number, l: Omit<LrptHeard, "at">) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    e.identity = { ...decodedAs(e.identity, "meteor_lrpt", "aviation", now), lrpt: { ...l, at: now } };
    await this.db.put("emitters", e);
  }

  /** What a geostationary satellite sent since `startedAt`, on the signal it was received from. */
  async setGeosat(id: number, s: GeosatSummary, startedAt: number) {
    const e = this.emitters.get(id);
    const now = Date.now();
    const geosat = e && geosatOf(s, startedAt, e.identity?.geosat, now);
    if (!geosat) return;
    e.identity = { ...decodedAs(e.identity, "geosat", "aviation", now), geosat };
    await this.db.put("emitters", e);
  }

  /** Devices heard while listening, merged into the signal's card. */
  /** A followed sonde, on the signal it was started from. */
  async setSonde(id: number, s: Sonde) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    e.identity = { ...decodedAs(e.identity, "radiosonde", "aviation", now), sonde: { ...s, at: now } };
    await this.db.put("emitters", e);
  }

  /** What buses and trams said on a channel being listened to. */
  async setTelegrams(id: number, telegrams: Telegram[]) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    // FM voice was a good name for the channel until data came on it
    const old = e.identity?.class === "fm_voice" ? { ...e.identity, confidence: 0 } : e.identity;
    e.identity = { ...decodedAs(old, "r09", "voice", now), r09: mergeTelegrams(e.identity?.r09, telegrams, now) };
    await this.db.put("emitters", e);
  }

  /** What a DMR listening session heard, on the signal it was started from (`startedAt`: the stream's start).
   *  `onto`: what the card held before the session, which a session saved again as it goes adds to once. */
  async setDmr(id: number, s: DmrSummary, startedAt: number, onto?: { dmr?: DmrHeard }) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    e.identity = { ...decodedAs(e.identity, "dmr", "voice", now), dmr: mergeDmr(onto ? onto.dmr : e.identity?.dmr, s, startedAt, now) };
    await this.db.put("emitters", e);
  }

  /** The same for the other digital voice modes. */
  async setVoice(id: number, s: VoiceReport, startedAt: number, onto?: { voice?: VoiceHeard }) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    e.identity = { ...decodedAs(e.identity, VOICE_CLASS[s.modes[0]], "voice", now), voice: mergeVoice(onto ? onto.voice : e.identity?.voice, s, startedAt, now) };
    await this.db.put("emitters", e);
  }

  async setIsm(id: number, devices: IsmDevice[]) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    const merged = mergeDevices(e.identity?.ism?.devices ?? [], devices.map((d) => d.message), now, devices);
    e.identity = e.identity
      ? { ...e.identity, ism: { devices: merged, at: now } }
      : { class: "ism_device", family: "data", confidence: 0.99, evidence: [], at: now, v: RECOGNITION_VERSION, ism: { devices: merged, at: now } };
    await this.db.put("emitters", e);
  }

  /** The sky at the end of tracking, on the signal it was started from. */
  async setAdsb(id: number, adsb: AdsbReport) {
    const e = this.emitters.get(id);
    if (!e) return;
    const now = Date.now();
    // tracking that heard aircraft names a channel no capture has looked at yet
    e.identity = { ...decodedAs(e.identity, "adsb", "aviation", now), adsb: mergeAircraft(e.identity?.adsb, adsb, now) };
    await this.db.put("emitters", e);
  }

  async update(e: Emitter) {
    await this.db.put("emitters", e);
    const { emitters } = this.shelfOf(e.visit);
    emitters.set(e.id!, e);
    this.index(emitters).add(e);
  }

  /** Deletes everything and begins a visit afresh. */
  async forgetAll() {
    const place = this.visit?.place ?? null;
    this.shelves.clear();
    this.visits.clear();
    await this.db.clear("visits");
    this.beginVisit(place);
    await this.db.clear("emitters");
    await this.db.clear("events");
    await this.db.clear("aprs");
    await this.db.clear("devices");
    await this.db.clear("pictures");
  }

  async saveAprs(stations: AprsSaved[]) {
    const visit = this.visit!.id;
    this.touch();
    const tx = this.db.transaction("aprs", "readwrite");
    for (const a of stations) {
      this.aprs.set(a.call, a);
      void tx.store.put({ ...a, visit });
    }
    await tx.done;
  }

  /** Devices as they stand now (counts over all sessions); the map is up to date before this awaits. */
  async saveDevices(devices: SavedDevice[]) {
    const visit = this.visit!.id;
    this.touch();
    const tx = this.db.transaction("devices", "readwrite");
    for (const d of devices) {
      this.devices.set(d.key, d);
      void tx.store.put({ ...d, visit });
    }
    await tx.done;
  }

  /** A picture as it stands; the oldest of its kind in the visit gives way when there are too many. */
  async savePicture(p: HeardPicture) {
    const visit = this.visit!.id;
    const { pictures } = this.shelf;
    this.touch();
    pictures.set(pictureKey(p), p);
    const extra = [...pictures.values()].filter((x) => x.kind === p.kind).sort((a, b) => b.last - a.last).slice(KEEP_PICTURES);
    const tx = this.db.transaction("pictures", "readwrite");
    void tx.store.put({ ...p, visit });
    for (const old of extra) {
      pictures.delete(pictureKey(old));
      void tx.store.delete([visit, old.kind, old.hz, old.at]);
    }
    await tx.done;
  }

  /** ACARS from a capture or the monitor (`startedAt`: when that stream began), on the visit's list; returns the
   *  aircraft that are news. */
  async addAcars(messages: AcarsMessage[], startedAt: number) {
    const v = this.visit!;
    const { heard, fresh } = addAcars(v.acars, messages, startedAt);
    await this.updateVisit(v, { last: Date.now(), acars: heard });
    return fresh;
  }

  /** HFDL the same way, `bursts` of it new. */
  async addHfdl(summary: HfdlSummary, startedAt: number, bursts: number) {
    const v = this.visit!;
    const { heard, fresh } = addHfdl(v.hfdl, summary, startedAt, bursts);
    await this.updateVisit(v, { last: Date.now(), hfdl: heard });
    return fresh;
  }

  /** What a satellite sent to aircraft, all of a stream that began at `startedAt`. */
  async addAero(summary: AeroSummary, startedAt: number) {
    const v = this.visit!;
    const { heard, fresh } = addAero(v.aero, summary, startedAt);
    await this.updateVisit(v, { last: Date.now(), aero: heard });
    return fresh;
  }

  /** The time as the stations on long waves gave it last, from a stream that began at `startedAt`. */
  async addTimecode(summary: TimecodeSummary, startedAt: number) {
    const v = this.visit!;
    await this.updateVisit(v, { last: Date.now(), timecode: addTimecode(v.timecode, summary, startedAt) });
  }

  /** The programme guide, with what a multiplex said since the last time. */
  async addGuide(news: TvGuideNews) {
    const v = this.visit!;
    const now = Date.now();
    await this.updateVisit(v, { last: now, guide: addGuide(v.guide, news, v.recording === undefined ? now : null) });
  }

  /** NAVTEX messages of the visit, as they stand. */
  async saveNavtex(navtex: NavtexMessage[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), navtex });
  }

  /** SafetyNET messages of the visit, as they stand. */
  async saveSafetynet(safetynet: SafetyMessage[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), safetynet });
  }

  /** Texts of the visit that were read while listening, as they stand, and the weather reports in them. */
  async saveTeletype(teletype: TeletypeText[], weather?: WeatherReport[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), teletype, ...(weather && { weather }) });
  }

  /** Radio amateurs heard in the visit, as they stand. */
  async saveHams(hams: HamStation[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), hams });
  }

  /** The SSTV pictures of a visit: they take a moment to pack, and another one may have begun meanwhile. */
  async saveSstv(v: Visit, sstv: SstvPicture[]) {
    await this.updateVisit(v, { last: Math.max(v.last, sstv[0].last), sstv });
  }

  /** The calls of ships of the visit, as they stand. */
  async saveDsc(dsc: DscSaved[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), dsc });
  }

  /** Distress beacons heard in the visit, as they stand. */
  async saveSarsat(sarsat: BeaconSaved[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), sarsat });
  }

  /** Meteors counted in a visit, as they stand. */
  async saveTrails(id: number, trails: TrailsHeard) {
    const v = this.visits.get(id);
    if (v) await this.updateVisit(v, { last: Date.now(), trails });
  }

  /** What a session of listening for hydrogen gave so far. */
  async saveHydrogen(id: number, heard: HydrogenSaved) {
    const v = this.visits.get(id);
    if (v) await this.updateVisit(v, { last: Date.now(), hydrogen: addHydrogen(v.hydrogen, heard) });
  }

  /** What a check of Galileo's signatures, begun at `at`, came to so far. */
  async saveGalileo(id: number, at: number, report: GalileoReport) {
    const v = this.visits.get(id);
    if (v) await this.updateVisit(v, { last: Date.now(), galileo: addGalileo(v.galileo, at, report) });
  }

  /** Ships heard over AIS in the visit, as they stand. */
  async saveAis(ais: AisHeard) {
    await this.updateVisit(this.visit!, { last: Date.now(), ais });
  }

  /** Channels of the airband heard in the visit, as they stand. */
  async saveAir(air: AirChannel[]) {
    await this.updateVisit(this.visit!, { last: Date.now(), air });
  }

  async exportJson(): Promise<string> {
    const [visits, emitters, sessions, events, aprs, devices, pictures] = await Promise.all([
      this.db.getAll("visits"),
      this.db.getAll("emitters"),
      this.db.getAll("sessions"),
      this.db.getAll("events"),
      this.db.getAll("aprs"),
      this.db.getAll("devices"),
      this.db.getAll("pictures"),
    ]);
    return JSON.stringify({ format: `sdretriever-inventory/${COPY_VERSION}`, exported: new Date().toISOString(), visits, emitters, sessions, events, aprs, devices, pictures });
  }

  /** Adds what a copy holds to what is here, all of it or, on an error, nothing; returns how many signals are new. */
  async add(copy: Rows): Promise<number> {
    const [sessions, events] = await Promise.all([this.db.getAll("sessions"), this.db.getAll("events")]);
    const begun = new Set(sessions.map((s) => s.start));
    const line = (ev: JournalEvent) => `${ev.at}|${ev.kind}|${ev.freq}|${ev.name}`;
    const written = new Set(events.map(line));
    const known = new Map<Emitter, Emitter>();
    for (const v of copy.visits) for (const p of pairs(this.shelfOf(v.id).emitters.values(), copy.emitters.filter((e) => e.visit === v.id))) known.set(...p);
    const fresh = copy.emitters.filter((e) => !known.has(e));

    // joined once for the database and once more for the memory, where a radio may have changed them meanwhile
    const visit = (v: Visit) => (this.visits.has(v.id) ? joinVisits(this.visits.get(v.id)!, v) : v);
    const emitter = (e: Emitter) => joinEmitters(known.get(e)!, e, RECOGNITION_VERSION);
    const station = (a: Rows["aprs"][number]) => ({ ...joined(this.shelfOf(a.visit).aprs.get(a.call), a), visit: a.visit });
    const device = (d: Rows["devices"][number]) => ({ ...joined(this.shelfOf(d.visit).devices.get(d.key), d), visit: d.visit });
    const picture = (p: Rows["pictures"][number]) => ({ ...joined(this.shelfOf(p.visit).pictures.get(pictureKey(p)), p), visit: p.visit });

    const tx = this.db.transaction(["visits", "emitters", "sessions", "events", "aprs", "devices", "pictures"], "readwrite");
    // the copy's ids are those of the browser it was made in
    const ids = new Map([...known].map(([e, here]) => [e.id, here.id!]));
    const write = async () => {
      const rows: Promise<unknown>[] = [
        ...copy.visits.map((v) => tx.objectStore("visits").put(visit(v))),
        ...[...known.keys()].map((e) => tx.objectStore("emitters").put(emitter(e))),
        ...copy.aprs.map((a) => tx.objectStore("aprs").put(station(a))),
        ...copy.devices.map((d) => tx.objectStore("devices").put(device(d))),
        ...copy.pictures.map((p) => tx.objectStore("pictures").put(picture(p))),
        ...copy.sessions.filter((s) => !begun.has(s.start)).map(({ id: _, ...s }) => tx.objectStore("sessions").put(s)),
        ...fresh.map(async (e) => {
          const { id, ...row } = e;
          e.id = await tx.objectStore("emitters").put(row);
          ids.set(id, e.id);
        }),
      ];
      await Promise.all(rows);
      for (const { id: _, emitterId, ...ev } of copy.events) {
        const id = ids.get(emitterId);
        if (!written.has(line(ev))) await tx.objectStore("events").put(id === undefined ? ev : { ...ev, emitterId: id });
      }
    };
    await Promise.all([
      write().catch((err) => {
        tx.abort();
        throw err;
      }),
      tx.done,
    ]);

    for (const v of copy.visits) this.visits.set(v.id, Object.assign(this.visits.get(v.id) ?? v, visit(v)));
    for (const e of copy.emitters) {
      const { emitters } = this.shelfOf(e.visit);
      const here = known.get(e);
      const now = here ? Object.assign(here, emitter(e)) : e;
      emitters.set(now.id!, now);
      this.index(emitters).add(now);
    }
    for (const a of copy.aprs) this.shelfOf(a.visit).aprs.set(a.call, station(a));
    for (const d of copy.devices) this.shelfOf(d.visit).devices.set(d.key, device(d));
    for (const p of copy.pictures) this.shelfOf(p.visit).pictures.set(pictureKey(p), picture(p));
    return fresh.length;
  }
}

/** Devices by model, id and channel, keeping the newest message of each. `counted` brings counts and first
 *  sightings from a listening session; otherwise every message counts once at `now`. */
export /** Stations from an earlier capture stay; a field that came only now fills in. */
function mergeDab(old: DabReport | undefined, now: DabReport): DabReport {
  if (!old) return now;
  const by = new Map(old.services.map((s) => [s.sid, s]));
  for (const s of now.services) {
    const o = by.get(s.sid);
    by.set(s.sid, o ? { ...o, ...Object.fromEntries(Object.entries(s).filter(([, v]) => v !== null)) } : s);
  }
  const services = [...by.values()].sort((a, b) => (a.label ?? "￿").localeCompare(b.label ?? "￿", locale()));
  // transmitters heard before stay; one heard again takes its latest level
  const tii = new Map([...(old.tii ?? []), ...(now.tii ?? [])].map((t) => [`${t.main}-${t.sub}`, t]));
  return {
    ...now,
    ensemble: now.ensemble ?? old.ensemble,
    ensemble_short: now.ensemble_short ?? old.ensemble_short,
    ensemble_id: now.ensemble_id ?? old.ensemble_id,
    services,
    tii: [...tii.values()].sort((a, b) => b.db - a.db),
    // a capture too weak to read says nothing about it
    ews: now.ews || old.ews,
  };
}

/** Networks heard before stay; one heard again takes its latest beacon (a hidden network may have shown its name). */
function mergeNetworks(old: SeenNetwork[], heard: WifiNetwork[], now: number): SeenNetwork[] {
  const by = new Map(old.map((n) => [n.bssid, n]));
  for (const n of heard) {
    const o = by.get(n.bssid);
    by.set(n.bssid, { ...n, ssid: n.ssid ?? o?.ssid ?? null, beacons: (o?.beacons ?? 0) + n.beacons, first: o?.first ?? now, last: now });
  }
  return [...by.values()].sort((a, b) => b.last - a.last || b.level_db - a.level_db);
}

function mergeDevices(old: IsmDevice[], messages: IsmEvent[], now: number, counted?: IsmDevice[]): IsmDevice[] {
  const by = new Map(old.map((d) => [d.key, { ...d }]));
  messages.forEach((m, i) => {
    const key = `${m.model}|${m.id ?? ""}|${m.channel ?? ""}`;
    const c = counted?.[i];
    const d = by.get(key);
    if (d) {
      d.count += c?.count ?? 1;
      d.last = c?.last ?? now;
      d.message = mergeMessage(d.message, m);
    } else {
      by.set(key, { key, model: m.model, count: c?.count ?? 1, first: c?.first ?? now, last: c?.last ?? now, message: m });
    }
  });
  return [...by.values()].sort((a, b) => b.last - a.last);
}

function addPlace(e: Emitter, p: Position, peakDb: number) {
  const last = e.places.at(-1);
  const pos = { lat: p.lat, lon: p.lon, accuracy: p.accuracy, time: p.time };
  if (last && Date.now() - last.time < PLACE_EVERY_MS && distanceM(last as Position, pos) < PLACE_EVERY_M) {
    last.peakDb = Math.max(last.peakDb, peakDb);
    return;
  }
  e.places.push({ ...pos, time: Date.now(), peakDb });
  if (e.places.length > MAX_PLACES) e.places.splice(0, e.places.length - MAX_PLACES);
}
