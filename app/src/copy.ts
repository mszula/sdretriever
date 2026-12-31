// A copy of the inventory in a JSON file (Inventory.exportJson): reading one, and joining what it holds with what is
// here. The copy may come from this browser, from another one or from somebody else, and be older or newer than what
// is here, so it only ever adds: of two states of one thing the one heard later stays, with what only the other knows.
import type { AcarsHeard } from "./acars.ts";
import { joinAir } from "./airband.ts";
import { joinAero } from "./aero.ts";
import { samePlane, type HfdlHeard } from "./hfdl.ts";
import type { AisHeard } from "./ais.ts";
import { carried } from "./confirmed.ts";
import { nearest } from "./emitter-index.ts";
import { msg } from "./i18n.ts";
import type { AprsSaved, Emitter, Identity, JournalEvent, SavedDevice, Session, Sighting } from "./inventory.ts";
import { COPY_FORMAT } from "./old-name.ts";
import { joinHams } from "./hams.ts";
import { joinSstv } from "./sstv.ts";
import { joinDsc } from "./dsc.ts";
import { joinSarsat } from "./sarsat.ts";
import { joinTrails } from "./trails.ts";
import { joinHydrogen } from "./hydrogen.ts";
import { joinGalileo } from "./galileo.ts";
import { joinGuides } from "./epg.ts";
import { joinNavtex } from "./navtex.ts";
import { joinSafetynet } from "./safetynet.ts";
import { joinWeather } from "./synop.ts";
import { joinTeletype } from "./teletype.ts";
import { joinHours, joinLooks } from "./hours.ts";
import { isPictureUrl, type HeardPicture } from "./pictures.ts";
import { stationKey } from "./timecode.ts";
import type { Visit } from "./visits.ts";

/** The rows of a copy, as the database holds them. */
export type Rows = {
  visits: Visit[];
  emitters: Emitter[];
  sessions: Session[];
  events: JournalEvent[];
  aprs: (AprsSaved & { visit: number })[];
  devices: (SavedDevice & { visit: number })[];
  pictures: (HeardPicture & { visit: number })[];
};

/** The version exportJson writes. Version 5 brought visits. */
export const COPY_VERSION = 5;

/** A file that is no copy; `message` is a key for `tr`. */
export class NotACopy extends Error {}

const NOT_ONE = msg("This file isn't a copy of signals from SDRetriever.");
const NEWER = msg("This copy was made by a newer version of SDRetriever.");

// ---------- reading ----------

type Row = Record<string, unknown>;

const isRow = (x: unknown): x is Row => typeof x === "object" && x !== null && !Array.isArray(x);
const isText = (x: unknown): x is string => typeof x === "string";
const isNumber = (x: unknown): x is number => typeof x === "number" && Number.isFinite(x);
/** A time that a Date can hold. */
const isTime = (x: unknown) => isNumber(x) && x >= 0 && x <= 8.64e15;
const maybe = (x: unknown, is: (x: unknown) => boolean) => x === undefined || is(x);
const listOf = (is: (x: unknown) => boolean) => (x: unknown) => Array.isArray(x) && x.every(is);

const isPlace = (x: unknown) => isRow(x) && isNumber(x.lat) && isNumber(x.lon) && isNumber(x.accuracy);
const isIdentity = (x: unknown) =>
  isRow(x) && isText(x.class) && isText(x.family) && isNumber(x.confidence) && isTime(x.at) && listOf((e) => isRow(e) && isText(e.key))(x.evidence);

// What every page reads of a row, so that one that lacks it could keep the app from opening ever again. What a decoder
// wrote is taken as it is.
const IS: { [K in keyof Rows]: (r: Row) => boolean } = {
  visits: (r) => isTime(r.id) && isTime(r.start) && isTime(r.last) && maybe(r.name, isText) && maybe(r.recording, isText) && maybe(r.place, isPlace) && maybe(r.acars, isAcars) && maybe(r.hfdl, isHfdl) && maybe(r.aero, isAero) && maybe(r.timecode, listOf(isTimecode)) && maybe(r.navtex, listOf(isNavtex)) && maybe(r.safetynet, listOf(isSafetynet)) && maybe(r.teletype, listOf(isTeletype)) && maybe(r.weather, listOf(isWeather)) && maybe(r.hams, listOf(isHam)) && maybe(r.sstv, listOf(isSstv)) && maybe(r.dsc, listOf(isDsc)) && maybe(r.sarsat, listOf(isBeacon)) && maybe(r.trails, isTrails) && maybe(r.hydrogen, listOf(isHydrogen)) && maybe(r.galileo, listOf(isGalileo)) && maybe(r.ais, isAis) && maybe(r.air, listOf(isAir)) && maybe(r.guide, isGuide) && maybe(r.looks, listOf(isLooks)),
  emitters: (r) =>
    [r.id, r.freq, r.freqLo, r.freqHi, r.peakDb, r.seen].every(isNumber) &&
    [r.firstSeen, r.lastSeen].every(isTime) &&
    [r.band, r.category, r.kind].every(isText) &&
    listOf(isText)(r.radios) &&
    listOf((p) => isPlace(p) && isTime((p as Row).time) && isNumber((p as Row).peakDb))(r.places) &&
    maybe(r.label, isText) &&
    maybe(r.note, isText) &&
    maybe(r.rds, isRow) &&
    maybe(r.hours, listOf((h) => Array.isArray(h) && isTime(h[0]) && isNumber(h[1]))) &&
    maybe(r.identity, isIdentity),
  sessions: (r) => isTime(r.start),
  events: (r) => isTime(r.at) && isText(r.kind) && maybe(r.name, isText) && maybe(r.detail, isText) && maybe(r.freq, isNumber),
  aprs: (r) => isText(r.call) && isTime(r.first) && isTime(r.last),
  devices: (r) => isText(r.key) && isText(r.model) && isNumber(r.count) && isNumber(r.freqHz) && isTime(r.first) && isTime(r.last) && isRow(r.message),
  // the picture goes on the page as an address: nothing but what the app draws itself
  pictures: (r) => ["fax", "lrpt", "geosat", "ssdv"].includes(r.kind as string) && maybe(r.from, isText) && maybe(r.taken, isTime) && maybe(r.product, isProduct) && (r.kind !== "geosat" || isRow(r.product)) && [r.hz, r.width, r.height].every(isNumber) && [r.at, r.last].every(isTime) && isPictureUrl(r.image),
};
const isProduct = (x: unknown) =>
  isRow(x) && [x.kind, x.code].every(isText) && [x.satellite, x.region].every((v) => v === null || isText(v)) && [x.sector, x.channel, x.um].every((v) => v === null || isNumber(v));
const isLooks = (x: unknown) => isRow(x) && isTime(x.at) && [x.lo, x.hi, x.n].every(isNumber);
const isSpot = (x: unknown) => isRow(x) && isNumber(x.lat) && isNumber(x.lon);
const isReport = (x: unknown) => isSpot(x) && isRow(x) && isNumber(x.alt_ft) && isNumber(x.past_hour_s) && ["ground_kt", "wind_deg", "wind_kt", "temp_c"].every((k) => x[k] === null || isNumber(x[k])) && listOf(isSpot)(x.next);
const isAtc = (x: unknown) => x === null || (isRow(x) && isText(x.kind) && listOf(isText)(x.says) && (x.report === null || isReport(x.report)));
const isSaid = (m: unknown) => isRow(m) && isTime(m.at) && isRow(m.acars) && maybe(m.acars.atc, isAtc);
const isAcars = (x: unknown) => isRow(x) && isNumber(x.count) && listOf((a) => isRow(a) && isText(a.reg) && isTime(a.last) && maybe(a.place, (p) => isSpot(p) && isRow(p) && isTime(p.there)))(x.aircraft) && listOf(isSaid)(x.messages);
const isHfdl = (x: unknown) =>
  isRow(x) &&
  isNumber(x.bursts) &&
  listOf((s) => isRow(s) && isNumber(s.id) && listOf(isNumber)(s.channels) && isTime(s.last))(x.stations) &&
  listOf((a) => isRow(a) && isTime(a.last) && ["icao", "flight", "reg"].every((k) => a[k] === null || isText(a[k])) && ["lat", "lon"].every((k) => a[k] === null || isNumber(a[k])))(x.aircraft) &&
  listOf(isSaid)(x.messages);
const isAero = (x: unknown) =>
  isRow(x) &&
  (x.satellite === null || isNumber(x.satellite)) &&
  listOf((s) => isRow(s) && isNumber(s.id) && listOf(isNumber)(s.channels) && isTime(s.last))(x.stations) &&
  listOf((a) => isRow(a) && isText(a.icao) && (a.reg === null || isText(a.reg)) && isNumber(a.station) && [a.first, a.last].every(isTime))(x.aircraft) &&
  listOf(isSaid)(x.messages);
const isTimecode = (x: unknown) => isRow(x) && isText(x.id) && [x.hz, x.unix_s, x.offset_min].every(isNumber) && isTime(x.last);
const isGuide = (x: unknown) =>
  isRow(x) && isTime(x.now) && listOf((c) => isRow(c) && (c.network === null || isNumber(c.network)) && [c.ts, c.service].every(isNumber) && listOf((e) => isRow(e) && isTime(e.at) && isNumber(e.for_s) && isText(e.title))(c.events))(x.channels);
const isNavtex = (x: unknown) => isRow(x) && (x.id === null || isText(x.id)) && isText(x.text) && [x.hz, x.chars, x.lost].every(isNumber) && [x.at, x.last].every(isTime);
const isArea = (x: unknown) =>
  isRow(x) &&
  ((x.shape === "navarea" && isNumber(x.number)) ||
    (x.shape === "coast" && isNumber(x.number) && isText(x.coast) && isText(x.subject)) ||
    (x.shape === "circle" && [x.lat, x.lon, x.nm].every(isNumber)) ||
    (x.shape === "rectangle" && [x.lat, x.lon, x.north, x.east].every(isNumber)));
const isSafetynet = (x: unknown) =>
  isRow(x) && [x.kind, x.text].every(isText) && [x.hz, x.id, x.priority].every(isNumber) && (x.region === null || isNumber(x.region)) && (x.area === null || isArea(x.area)) && [x.at, x.last].every(isTime);
const isTeletype = (x: unknown) => isRow(x) && isText(x.text) && maybe(x.kind, isText) && [x.hz, x.baud, x.shift, x.lost].every(isNumber) && [x.at, x.last].every(isTime);
const isWeather = (x: unknown) =>
  isRow(x) && isText(x.station) && typeof x.ship === "boolean" && [x.time, x.last].every(isTime) && maybe(x.wind_deg, (v) => v === null || isNumber(v)) && maybe(x.weather, isText) &&
  [x.lat, x.lon, x.temp_c, x.dew_c, x.humidity, x.wind_ms, x.pressure_hpa, x.cloud, x.visibility_km].every((v) => maybe(v, isNumber));
const isAir = (x: unknown) => isRow(x) && [x.hz, x.count, x.seconds, x.db].every(isNumber) && [x.first, x.last].every(isTime);
const isHam = (x: unknown) =>
  isRow(x) && isText(x.call) && [x.hz, x.db].every(isNumber) && [x.first, x.last].every(isTime) && [x.locator, x.text].every((v) => v === null || isText(v)) && (x.power === null || isNumber(x.power));
const isSstv = (x: unknown) => isRow(x) && [x.mode, x.image].every(isText) && [x.hz, x.width, x.rows].every(isNumber) && [x.at, x.last].every(isTime);
const isDsc = (x: unknown) =>
  isRow(x) && isText(x.from) && [x.hz, x.format, x.eos].every(isNumber) && [x.first, x.last].every(isTime) && maybe(x.working_hz, listOf(isNumber)) &&
  [x.to, x.distress_of].every((v) => v === null || isText(v)) && maybe(x.utc, (v) => v === null || isText(v)) &&
  [x.category, x.nature, x.telecommand, x.telecommand2, x.channel].every((v) => v === null || isNumber(v)) && [x.lat, x.lon].every((v) => v === undefined || v === null || isNumber(v));
const isBeacon = (x: unknown) =>
  isRow(x) && isText(x.id) && [x.hz, x.mid].every(isNumber) && [x.first, x.last].every(isTime) && listOf(isText)(x.nature) &&
  [x.lat, x.lon, x.within_m].every((v) => v === null || isNumber(v)) && [x.kind, x.mmsi, x.call, x.registration, x.icao, x.operator].every((v) => v === null || isText(v)) &&
  (x.altitude_m === null || (Array.isArray(x.altitude_m) && isNumber(x.altitude_m[0]) && (x.altitude_m[1] === null || isNumber(x.altitude_m[1]))));
const isTrails = (x: unknown) =>
  isRow(x) && isNumber(x.hz) && listOf((h) => isRow(h) && isTime(h.at) && [h.heard_s, h.echoes, h.long].every(isNumber))(x.hours) &&
  listOf((e) => isRow(e) && isTime(e.at) && [e.for_s, e.hz, e.db].every(isNumber))(x.latest);
const isHydrogen = (x: unknown) =>
  isRow(x) && isTime(x.at) && isRow(x.profile) && [x.profile.seconds, x.profile.from_kms, x.profile.step_kms].every(isNumber) && listOf(isNumber)(x.profile.share) &&
  (x.profile.peak === null || (isRow(x.profile.peak) && [x.profile.peak.kms, x.profile.peak.share, x.profile.peak.sigma].every(isNumber)));
const isGalileo = (x: unknown) =>
  isRow(x) && isTime(x.at) && [x.verdict, x.reception].every(isText) && isNumber(x.seconds) && (x.ahead_s === null || isNumber(x.ahead_s)) &&
  listOf((s) => isRow(s) && [s.prn, s.cn0_db].every(isNumber))(x.satellites);
const isAis = (x: unknown) => isRow(x) && isNumber(x.messages) && listOf((s) => isRow(s) && isNumber(s.mmsi) && isTime(s.last))(x.ships);

const isDrawing = (image: unknown) => isText(image) && image.startsWith("data:image/jpeg;base64,");

/** Reads a copy. `unread`: rows that make no sense, left out. */
export function readCopy(json: string): { rows: Rows; unread: number } {
  let file: unknown;
  try {
    file = JSON.parse(json);
  } catch {
    throw new NotACopy(NOT_ONE);
  }
  const version = isRow(file) && isText(file.format) ? Number(file.format.match(COPY_FORMAT)?.[1]) : NaN;
  if (!isRow(file) || !version) throw new NotACopy(NOT_ONE);
  if (version > COPY_VERSION) throw new NotACopy(NEWER);
  let unread = 0;
  const read = <K extends keyof Rows>(name: K): Rows[K] => {
    const all = Array.isArray(file[name]) ? (file[name] as unknown[]) : [];
    const good = all.filter((r) => isRow(r) && IS[name](r));
    unread += all.length - good.length;
    return good as Rows[K];
  };
  const rows: Rows = { visits: read("visits"), emitters: read("emitters"), sessions: read("sessions"), events: read("events"), aprs: read("aprs"), devices: read("devices"), pictures: read("pictures") };
  if (version < 5) asOneVisit(rows);
  // a picture goes on the page as an address: nothing but what the app draws itself (jpegOf)
  for (const e of rows.emitters) if (e.identity?.lrpt && !isDrawing(e.identity.lrpt.image)) delete e.identity.lrpt;
  for (const v of rows.visits) if (v.sstv) v.sstv = v.sstv.filter((p) => isDrawing(p.image));
  // what belongs to no visit would never show
  const visits = new Set(rows.visits.map((v) => v.id));
  const placed = <T extends { visit: number }>(all: T[]): T[] => {
    const good = all.filter((r) => visits.has(r.visit));
    unread += all.length - good.length;
    return good;
  };
  rows.emitters = placed(rows.emitters);
  rows.aprs = placed(rows.aprs);
  rows.devices = placed(rows.devices);
  rows.pictures = placed(rows.pictures);
  return { rows, unread };
}

/** What was heard before visits were told apart makes one. */
export function asOneVisit(rows: Omit<Rows, "sessions" | "pictures">) {
  const times = [...rows.emitters.flatMap((e) => [e.firstSeen, e.lastSeen]), ...[...rows.aprs, ...rows.devices].flatMap((x) => [x.first, x.last])];
  if (!times.length) return;
  const id = times.reduce((a, b) => Math.min(a, b));
  rows.visits = [{ id, start: id, last: times.reduce((a, b) => Math.max(a, b)) }];
  for (const r of [...rows.emitters, ...rows.events, ...rows.aprs, ...rows.devices]) r.visit = id;
}

// ---------- joining ----------

/** `now` on top of `old`, which keeps what `now` says nothing about. */
const over = <T extends object>(old: T, now: T): T => ({ ...old, ...Object.fromEntries(Object.entries(now).filter(([, v]) => v !== undefined)) });

/** The two in the order they were heard; `here` counts as the later one of equals. */
const inOrder = <T>(here: T, copy: T, at: (x: T) => number): [T, T] => (at(copy) > at(here) ? [here, copy] : [copy, here]);

/** One thing in two states. */
export const joined = <T extends { last: number }>(here: T | undefined, copy: T): T => (here ? over(...inOrder(here, copy, (x) => x.last)) : copy);

/** Two lists of things, the ones heard last first. */
function both<T extends { last: number }>(here: T[], copy: T[], key: (x: T) => unknown): T[] {
  const by = new Map(here.map((x) => [key(x), x]));
  for (const x of copy) by.set(key(x), joined(by.get(key(x)), x));
  return [...by.values()].sort((a, b) => b.last - a.last);
}

export function joinAis(here: AisHeard | undefined, copy: AisHeard | undefined): AisHeard | undefined {
  if (!here || !copy) return here ?? copy;
  return { messages: Math.max(here.messages, copy.messages), ships: both(here.ships, copy.ships, (s) => s.mmsi) };
}

function joinAcars(here: AcarsHeard | undefined, copy: AcarsHeard | undefined): AcarsHeard | undefined {
  if (!here || !copy) return here ?? copy;
  const messages = new Map([...here.messages, ...copy.messages].map((m) => [`${m.at}|${m.acars.reg}|${m.acars.block_id}`, m]));
  return { count: Math.max(here.count, copy.count), aircraft: both(here.aircraft, copy.aircraft, (a) => a.reg), messages: [...messages.values()].sort((a, b) => a.at - b.at) };
}

function joinHfdl(here: HfdlHeard | undefined, copy: HfdlHeard | undefined): HfdlHeard | undefined {
  if (!here || !copy) return here ?? copy;
  const messages = new Map([...here.messages, ...copy.messages].map((m) => [`${m.at}|${m.acars.reg}|${m.acars.block_id}`, m]));
  // the later word on an aircraft, whatever it was known by
  const aircraft = [...here.aircraft, ...copy.aircraft].sort((a, b) => b.last - a.last);
  return {
    bursts: Math.max(here.bursts, copy.bursts),
    stations: both(here.stations, copy.stations, (s) => s.id),
    aircraft: aircraft.filter((a, i) => !aircraft.slice(0, i).some((b) => samePlane(a, b))),
    messages: [...messages.values()].sort((a, b) => a.at - b.at),
  };
}

export function joinVisits(here: Visit, copy: Visit): Visit {
  const acars = joinAcars(here.acars, copy.acars);
  const hfdl = joinHfdl(here.hfdl, copy.hfdl);
  const aero = here.aero && copy.aero ? joinAero(here.aero, copy.aero) : (here.aero ?? copy.aero);
  const timecode = here.timecode && copy.timecode ? both(here.timecode, copy.timecode, stationKey) : (here.timecode ?? copy.timecode);
  const navtex = here.navtex && copy.navtex ? joinNavtex(here.navtex, copy.navtex) : (here.navtex ?? copy.navtex);
  const safetynet = here.safetynet && copy.safetynet ? joinSafetynet(here.safetynet, copy.safetynet) : (here.safetynet ?? copy.safetynet);
  const teletype = here.teletype && copy.teletype ? joinTeletype(here.teletype, copy.teletype) : (here.teletype ?? copy.teletype);
  const weather = here.weather && copy.weather ? joinWeather(here.weather, copy.weather) : (here.weather ?? copy.weather);
  const hams = here.hams && copy.hams ? joinHams(here.hams, copy.hams) : (here.hams ?? copy.hams);
  const sstv = here.sstv && copy.sstv ? joinSstv(here.sstv, copy.sstv) : (here.sstv ?? copy.sstv);
  const dsc = here.dsc && copy.dsc ? joinDsc(here.dsc, copy.dsc) : (here.dsc ?? copy.dsc);
  const sarsat = here.sarsat && copy.sarsat ? joinSarsat(here.sarsat, copy.sarsat) : (here.sarsat ?? copy.sarsat);
  const trails = here.trails && copy.trails ? joinTrails(here.trails, copy.trails) : (here.trails ?? copy.trails);
  const hydrogen = here.hydrogen && copy.hydrogen ? joinHydrogen(here.hydrogen, copy.hydrogen) : (here.hydrogen ?? copy.hydrogen);
  const galileo = here.galileo && copy.galileo ? joinGalileo(here.galileo, copy.galileo) : (here.galileo ?? copy.galileo);
  const ais = joinAis(here.ais, copy.ais);
  const air = here.air && copy.air ? joinAir(here.air, copy.air) : (here.air ?? copy.air);
  const guide = here.guide && copy.guide ? joinGuides(here.guide, copy.guide) : (here.guide ?? copy.guide);
  const looks = here.looks && copy.looks ? joinLooks(here.looks, copy.looks) : (here.looks ?? copy.looks);
  return {
    ...joined(here, copy),
    // the user's word was given here
    opened: here.opened,
    start: Math.min(here.start, copy.start),
    ...(acars && { acars }),
    ...(hfdl && { hfdl }),
    ...(aero && { aero }),
    ...(timecode && { timecode }),
    ...(navtex && { navtex }),
    ...(safetynet && { safetynet }),
    ...(teletype && { teletype }),
    ...(weather && { weather }),
    ...(hams && { hams }),
    ...(sstv && { sstv }),
    ...(dsc && { dsc }),
    ...(sarsat && { sarsat }),
    ...(trails && { trails }),
    ...(hydrogen && { hydrogen }),
    ...(galileo && { galileo }),
    ...(ais && { ais }),
    ...(air && { air }),
    ...(guide && { guide }),
    ...(looks && { looks }),
  };
}

const joinPlaces = (here: Sighting[], copy: Sighting[]): Sighting[] => [...new Map([...copy, ...here].map((p) => [p.time, p])).values()].sort((a, b) => a.time - b.time);

function joinIdentities(here: Identity | undefined, copy: Identity | undefined, version: number): Identity | undefined {
  if (!here || !copy) return here ?? copy;
  const [old, now] = inOrder(here, copy, (i) => i.at);
  return { ...carried(old, version), ...now };
}

/** One transmitter as it is here and in the copy. `version`: RECOGNITION_VERSION. */
export function joinEmitters(here: Emitter, copy: Emitter, version: number): Emitter {
  const [old, now] = inOrder(here, copy, (e) => e.lastSeen);
  return {
    ...over(old, now),
    id: here.id,
    // silence is about now
    absentSince: now.absentSince,
    peakDb: Math.max(here.peakDb, copy.peakDb),
    firstSeen: Math.min(here.firstSeen, copy.firstSeen),
    seen: Math.max(here.seen, copy.seen),
    ...(here.hours && copy.hours && { hours: joinHours(here.hours, copy.hours) }),
    radios: [...new Set([...here.radios, ...copy.radios])],
    places: joinPlaces(here.places, copy.places),
    identity: joinIdentities(here.identity, copy.identity, version),
  };
}

/** Which of a visit's emitters here each one in the copy is; the others are new. Ids don't say: every browser counts its
 *  own. The same one was first heard at the same moment; one that both found on their own is told by its frequency. */
export function pairs(here: Iterable<Emitter>, copy: Emitter[]): Map<Emitter, Emitter> {
  const out = new Map<Emitter, Emitter>();
  const free = new Set(here);
  const since = new Map<number, Set<Emitter>>();
  for (const e of free) since.set(e.firstSeen, (since.get(e.firstSeen) ?? new Set()).add(e));
  const pair = (c: Emitter, e: Emitter | undefined) => {
    if (!e) return;
    out.set(c, e);
    free.delete(e);
    since.get(e.firstSeen)?.delete(e);
  };
  const range = (e: Emitter) => ({ freq: e.freq, freq_lo: e.freqLo, freq_hi: e.freqHi });
  for (const c of copy) pair(c, nearest(range(c), since.get(c.firstSeen) ?? []));
  for (const c of copy) if (!out.has(c)) pair(c, nearest(range(c), free));
  return out;
}
