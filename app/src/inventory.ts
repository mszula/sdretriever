// The inventory of emitters heard so far, kept in IndexedDB so it survives reloads and builds up over time.
import { openDB, type IDBPDatabase } from "idb";

import { bandAt, type Category } from "./bands.ts";
import { distanceM, type Position } from "./geo.ts";
import type { AdsbReport, BleReport, Classification, DectReport, DetectedSignal, LteCarrier, RadioKind, RdsStation, ScanSettings, SignalKind, TetraCell } from "./radio/protocol.ts";

export type Sighting = { lat: number; lon: number; accuracy: number; time: number; peakDb: number };

/** What the signal turned out to be after an IQ capture. */
/** Raised whenever the recognition (dsp/src/features.rs, classify.rs) changes what it would say: identities
 *  from an older version count as unchecked and get a fresh capture. */
export const RECOGNITION_VERSION = 9;

/** `v`: RECOGNITION_VERSION that produced it. `ble` is the latest capture that heard advertisements, with its own time: a later capture that caught none
 *  does not erase it. */
export type Identity = Classification & {
  at: number;
  v?: number;
  lte?: LteCarrier;
  ble?: BleReport & { at: number };
  adsb?: AdsbReport & { at: number };
  tetra?: TetraCell;
  dect?: DectReport;
};

export type Emitter = {
  id?: number;
  freq: number;
  freqLo: number;
  freqHi: number;
  band: string;
  category: Category;
  kind: SignalKind;
  clockSpur: boolean;
  /** Highest peak above the floor ever seen, dB. */
  peakDb: number;
  firstSeen: number;
  lastSeen: number;
  /** How many analyses saw it. */
  seen: number;
  radios: RadioKind[];
  places: Sighting[];
  label?: string;
  note?: string;
  identity?: Identity;
  rds?: RdsStation;
};

/** Mean level per bin recorded with the antenna off: what the radio produces on its own. */
export type Fingerprint = { key: string; radio: RadioKind; created: number; mean: Float32Array };

export type Session = {
  id?: number;
  start: number;
  end?: number;
  radios: RadioKind[];
  settings: ScanSettings;
  place?: Position;
};

const MAX_PLACES = 200;
const PLACE_EVERY_MS = 5 * 60_000;
const PLACE_EVERY_M = 50;
const SAVE_EVERY_MS = 10_000;

type Schema = {
  emitters: { key: number; value: Emitter; indexes: { freq: number } };
  sessions: { key: number; value: Session };
  fingerprints: { key: string; value: Fingerprint };
};

export class Inventory {
  private db!: IDBPDatabase<Schema>;
  /** All known emitters, kept in memory (a few thousand at most). */
  emitters = new Map<number, Emitter>();
  private lastSave = new Map<RadioKind, number>();

  async open() {
    this.db = await openDB<Schema>("eter", 2, {
      upgrade(db, from) {
        if (from < 1) {
          const e = db.createObjectStore("emitters", { keyPath: "id", autoIncrement: true });
          e.createIndex("freq", "freq");
          db.createObjectStore("sessions", { keyPath: "id", autoIncrement: true });
        }
        if (from < 2) db.createObjectStore("fingerprints", { keyPath: "key" });
      },
    });
    for (const e of await this.db.getAll("emitters")) this.emitters.set(e.id!, e);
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
    const tol = 100e3;
    let best: Emitter | undefined;
    for (const e of this.emitters.values()) {
      const hit =
        (s.freq >= e.freqLo - tol && s.freq <= e.freqHi + tol) ||
        (e.freq >= s.freq_lo - tol && e.freq <= s.freq_hi + tol);
      if (hit && (!best || Math.abs(e.freq - s.freq) < Math.abs(best.freq - s.freq))) best = e;
    }
    return best;
  }

  /** Records an analysis. Writes to the database at most every 10 s per radio. */
  async record(radio: RadioKind, signals: DetectedSignal[], where: Position | null): Promise<boolean> {
    const now = Date.now();
    if (now - (this.lastSave.get(radio) ?? 0) < SAVE_EVERY_MS) return false;
    this.lastSave.set(radio, now);
    const tx = this.db.transaction("emitters", "readwrite");
    for (const s of signals) {
      const known = this.match(s);
      const band = bandAt(s.freq);
      const e: Emitter = known ?? {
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
      e.freq = s.freq;
      e.freqLo = s.freq_lo;
      e.freqHi = s.freq_hi;
      e.kind = s.kind;
      e.clockSpur = s.clock_spur;
      e.peakDb = Math.max(e.peakDb, s.peak_db);
      e.lastSeen = now;
      e.seen += 1;
      if (!e.radios.includes(radio)) e.radios.push(radio);
      if (where) addPlace(e, where, s.peak_db);
      e.id = await tx.store.put(e);
      this.emitters.set(e.id, e);
    }
    await tx.done;
    return true;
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
  ) {
    const e = this.emitters.get(id);
    if (!e) return;
    const old = e.identity;
    const now = Date.now();
    const fresh =
      !old || old.v !== RECOGNITION_VERSION || c.confidence >= old.confidence - 0.15 || now - old.at > 3_600_000;
    const keepBle = old?.ble && old.v === RECOGNITION_VERSION;
    const keepAdsb = old?.adsb && old.v === RECOGNITION_VERSION;
    if (fresh)
      e.identity = { ...c, at: now, v: RECOGNITION_VERSION, ...(lte?.cells.length ? { lte } : {}), ...(keepBle ? { ble: old.ble } : {}), ...(keepAdsb ? { adsb: old.adsb } : {}) };
    else e.identity = { ...old, at: now };
    if (ble?.devices.length) e.identity.ble = { ...ble, at: now };
    if (adsb?.aircraft.length) e.identity.adsb = { ...adsb, at: now };
    if (tetra) e.identity.tetra = tetra;
    if (dect?.bases.length) e.identity.dect = dect;
    if (rds) e.rds = rds;
    await this.db.put("emitters", e);
  }

  /** The sky at the end of tracking, on the signal it was started from. */
  async setAdsb(id: number, adsb: AdsbReport) {
    const e = this.emitters.get(id);
    if (!e?.identity) return;
    e.identity = { ...e.identity, adsb: { ...adsb, at: Date.now() } };
    await this.db.put("emitters", e);
  }

  async update(e: Emitter) {
    await this.db.put("emitters", e);
    this.emitters.set(e.id!, e);
  }

  async forgetAll() {
    await this.db.clear("emitters");
    this.emitters.clear();
  }

  async exportJson(): Promise<string> {
    const [emitters, sessions] = await Promise.all([this.db.getAll("emitters"), this.db.getAll("sessions")]);
    return JSON.stringify({ format: "eter-inventory/1", exported: new Date().toISOString(), emitters, sessions });
  }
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
