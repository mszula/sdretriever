// What recognition spends its captures on, and in which order. It goes in rounds: a radio sweeps until it has had a
// good look, the signals found by then that are worth a capture make a list, and the sweep stops while the list is
// gone through to its end. What turns up meanwhile waits for the next round, so the list only gets shorter.
import { isArgos } from "./argos.ts";
import { nrNames } from "./carriers.ts";
import type { Emitter, Identity } from "./inventory.ts";
import type { CaptureTarget, DetectedSignal, Identified } from "./radio/protocol.ts";
import { RADIOS, type RadioKind } from "./radio/radios.ts";
import { isSarsat } from "./sarsat.ts";
import { multiplexOf } from "./tv.ts";

/** A detection to capture, and the known emitter it belongs to. `probe`: no detection, a look where the sweep cannot
 *  see: GPS under the noise, or all of a recording at once. */
export type Candidate = { s: DetectedSignal; e?: Emitter; probe?: "gnss" | "whole" };

/** A detection made up for a transmitter the sweep does not find. */
export function unseen(freq: number, widthHz: number, peakDb = 0): DetectedSignal {
  return { freq, freq_lo: freq - widthHz / 2, freq_hi: freq + widthHz / 2, peak_db: peakDb, mean_db: peakDb, activity: 1, kind: "continuous", bursts: 0, sweeps: 0, level_db: 0, clock_spur: false, line: false };
}

/** All of a recording as one signal. A carrier that fills it (a DAB ensemble, a TV channel) has no floor beside it to
 *  stand out of, so the detector says nothing. */
export const wholeOf = (loHz: number, hiHz: number): DetectedSignal => unseen((loHz + hiHz) / 2, 0.75 * (hiHz - loHz));

/** The transmitter that a look at all of a recording (`whole`) found; null when it found none. A decoder has to say where
 *  it is, or nothing else be there (`alone`): the features of the whole are those of everything in it. */
export function foundInWhole(r: Identified, whole: DetectedSignal, alone: boolean): DetectedSignal | null {
  const at = r.channel_hz ?? r.freq_hz;
  if (r.classification.family === "unknown" || (at === null && !alone)) return null;
  const freq = at ?? whole.freq;
  const width = r.width_hz ?? r.lte.find((c) => Math.abs(c.freq_hz - freq) < 100e3)?.occupied_hz;
  return unseen(freq, width || whole.freq_hi - whole.freq_lo, Math.max(0, r.classification.evidence.find((e) => e.key === "snr_db")?.value ?? 0));
}

/** A radio's sweeping since its last round: since when, and how many whole sweeps. */
export type Look = { since: number; sweeps: number };

/** How much of the look before a round is done, 0–1. */
export function lookProgress(kind: RadioKind, look: Look | undefined, now: number): number {
  if (!look) return 0;
  const { lookMs, minSweeps } = RADIOS[kind].sweep;
  const time = lookMs ? (now - look.since) / lookMs : 1;
  return Math.max(0, Math.min(1, time, look.sweeps / minSweeps));
}

const callsSatellites = (s: DetectedSignal) => isSarsat(s) || isArgos(s);

/** Why a detection is not worth a capture (null: it is): too weak for the kind of radio that found it, or it flashed in
 *  a single sweep out of dozens, so a capture of a second or so would find nothing there. Beacons that call satellites do
 *  just that, and get a capture as long as they need. */
export function notWorth(s: DetectedSignal, kind: RadioKind): "weak" | "brief" | null {
  if (s.peak_db < RADIOS[kind].sweep.checkDb) return "weak";
  if (s.kind === "bursts" && s.bursts < 2 && !callsSatellites(s)) return "brief";
  return null;
}

/** A known transmitter that changed (Emitter.recheck) is not captured again sooner than this: one on the edge
 *  between "continuous" and "on and off" changes with every sweep. */
const RECHECK_MS = 10 * 60_000;

/** A TV multiplex whose data was read, but not the names of its programmes, which come round every second or two. */
const unnamed = (id: Identity) => multiplexOf(id)?.ts?.services.every((s) => !s.name) ?? false;

/** An LTE cell with warnings to everybody on the air. */
const warns = (id: Identity) => id.class === "lte" && !!id.lte?.cell?.sib1?.warnings_ms;

/** Whether a known signal waits for more than its captures so far gave: a station's name, a cell's SIB1, a decoder
 *  that confirms what it looks like. Each capture that leaves it waiting doubles the time to the next one
 *  (`Emitter.tries`, up to 16 times): many never give it, and retrying them every ten minutes would hold up the rest. */
export function waitsForMore(e: Emitter): boolean {
  const id = e.identity;
  if (!id) return false;
  if (e.rds && !e.rds.ps_complete) return true;
  if (id.confidence < 0.6) return true;
  if (id.class === "lte" && id.lte?.cells.length && !id.lte.cell?.sib1) return true;
  // warnings announced, and none of them whole in the last capture
  if (warns(id) && !id.lte!.broadcasts?.some((p) => p.at === id.at)) return true;
  if (id.nr && !id.nr.sib1 && nrNames(id.nr)) return true;
  if (id.class === "nbiot" && id.nbiot?.cell_id === null) return true;
  if (id.class === "umts" && id.umts?.cell_id === null) return true;
  if (id.tetrapol && !id.tetrapol.system && !id.tetrapol.speech) return true;
  if (id.class === "wifi_beacons" && e.freq >= 2400e6 && e.freq <= 2500e6) return true;
  if (unnamed(id)) return true;
  return id.class === "ofdm_dab" || id.class === "ofdm_dvbt";
}

/** Something steady stands at least this far over what surrounds it, dB; noise alone gets to about 1.5. The sweep
 *  takes a signal for a line from 8 dB on, and a capture's finer bins only make a line stand higher. */
const STANDS_DB = 3;
/** Captures without the line that settle it: a transmitter may stop in one. */
const GONE_CAPTURES = 2;

/** What `Emitter.gone` is after a capture. The radio's own lines come from its synthesiser as well as its clock, and
 *  those move with the tuning: the sweep, which always tunes the same way, sees one all the time, and a capture tuned
 *  otherwise finds nothing there. `stands`: Identified.stands_db; `alone`: the target was this emitter's only. */
export function goneAfter(e: Pick<Emitter, "gone" | "line">, stands: number | null, alone: boolean): number | undefined {
  if (stands === null) return e.gone;
  if (stands >= STANDS_DB) return alone ? undefined : e.gone;
  return e.line ? (e.gone ?? 0) + 1 : e.gone;
}

/** Whether a signal is the radio's own rather than a transmitter's: there only when the radio is tuned as in its sweep. */
export const ownLine = (e: Pick<Emitter, "gone"> | undefined): boolean => (e?.gone ?? 0) >= GONE_CAPTURES;

/** A detection whose emitter has not been recognised, or only weakly, or long ago. `version`: RECOGNITION_VERSION. */
export function needsCapture(e: Emitter | undefined, now: number, version: number): boolean {
  const id = e?.identity;
  if (!e || !id || id.v !== version) return true;
  const age = now - id.at;
  if (e.recheck && age > RECHECK_MS) return true;
  // one that a capture could not make out gets another later, and later still after each that brings nothing: up to
  // 16 times as long. There are hundreds of them, so retrying them every round would leave no end to the list
  const wait = (ms: number) => ms * 2 ** Math.min(4, Math.max(0, (e.tries ?? 1) - 1));
  // a station whose name has not come through yet is worth another short capture soon
  if (e.rds && !e.rds.ps_complete) return age > wait(60_000);
  // the same for a TV multiplex
  if (unnamed(id)) return age > wait(60_000);
  // a line one capture did not find: another soon tells whether it is the radio's own
  if (e.gone && !ownLine(e)) return age > wait(60_000);
  if (id.confidence < 0.6) return age > wait(1_800_000);
  // an LTE carrier known by its PCI only: its SIB1 (operator, cell identity) may still come through
  if (id.class === "lte" && id.lte?.cells.length && !id.lte.cell?.sib1) return age > wait(600_000);
  // warnings go on for a while, and change; a cell without any says so when it has some
  if (warns(id)) return age > wait(120_000);
  if (id.class === "lte" && id.lte?.cell?.sib1) return age > 900_000;
  // the same for a 5G cell, if it broadcasts one
  if (id.nr && !id.nr.sib1 && nrNames(id.nr)) return age > wait(600_000);
  // and a narrowband one, whose SIB1 comes round slowly
  if (id.class === "nbiot" && id.nbiot?.cell_id === null) return age > wait(600_000);
  // a 3G one says who it is over about a second
  if (id.class === "umts" && id.umts?.cell_id === null) return age > wait(600_000);
  // a TETRAPOL one only every two seconds, longer than a capture
  if (id.tetrapol && !id.tetrapol.system && !id.tetrapol.speech) return age > wait(120_000);
  // what is around changes (phones, watches): their channels are worth a look now and then
  if (id.class === "ble" || id.class === "btc") return age > 900_000;
  if (id.class === "wifi" || id.class === "wifi_dsss") return age > 1_800_000;
  // known only by its beacon rhythm: in 2.4 GHz the beacons can still give the network's name
  if (id.class === "wifi_beacons" && e.freq >= 2400e6 && e.freq <= 2500e6) return age > wait(600_000);
  if (id.class === "dab") return age > 1_800_000;
  // OFDM that looks like DAB: the FIC can still name the ensemble
  if (id.class === "ofdm_dab") return age > wait(600_000);
  // OFDM that looks like DVB-T: the P1 symbol can confirm T2
  if (id.class === "ofdm_dvbt") return age > wait(600_000);
  // a confident answer about a steady transmitter stays until something changes (see Emitter.recheck):
  // capturing it again only holds up the sweep and the signals nobody has looked at yet
  return false;
}

/** Between rounds that nothing urges (only bursts, or signals checked before) the radio sweeps at least this long. */
export const CALM_MS = 120_000;

/** A steady signal nobody has looked at yet, or a flash in a band of distress beacons or Argos: reason enough for a round
 *  as soon as the look is over. */
export function urges(c: Candidate): boolean {
  return !c.e?.identity && (c.s.kind !== "bursts" || callsSatellites(c.s));
}

/** What a capture of this signal is worth: the ones never looked at first, steady before bursts, then strong. */
function worth({ s, e }: Candidate): number {
  const strength = Math.max(0, Math.min(1, s.peak_db / 40));
  const base = e?.identity ? 0.3 : s.kind === "bursts" ? 1 : 3;
  // suspected HackRF clock lines still get checked: a real station can sit on a multiple of 10 MHz (a station on
  // 90.0 MHz looks exactly like one in the sweep)
  return (base + strength) * (s.clock_spur ? 0.5 : 1);
}

/** Tuning, setting the gain and getting the samples across, on top of the capture itself. */
const OVERHEAD_S = 0.2;

/** Bands above 1 GHz where a narrow signal is worth listening to for longer: aircraft transponders, weather satellites (a
 *  frame takes GK-2A an eighth of a second), DECT, Bluetooth. */
const SLOW_BANDS: [number, number][] = [
  [1085e6, 1095e6],
  [1670e6, 1710e6],
  [1880e6, 1930e6],
  [2400e6, 2500e6],
];

/** A steady signal where none of the decoders needs to wait for anything (RDS, TETRA's system information, a sensor's
 *  next packet are all below 1 GHz): a short look says what it is. A sweep to 6 GHz finds a hundred of them, mostly
 *  one to a capture. */
export function quick(s: DetectedSignal): boolean {
  return s.freq >= 1e9 && s.kind === "continuous" && !SLOW_BANDS.some(([lo, hi]) => s.freq >= lo && s.freq <= hi);
}

/** The emitter (or frequency) keys a target stands for: a merged one ("e12+e15") for several. */
export const keysOf = (t: CaptureTarget): string[] => t.key.split("+");

/** The capture to make next: the one that gets through most of the list for its time (a dozen FM stations in one
 *  capture first, a 20 s one for a lone VOR last), with the others its targets need (a wide Wi-Fi channel or a 5G
 *  block takes several, each for its part of it). Empty when none of them is for anything on the list. */
export function nextCaptures<J extends { seconds: number; targets: CaptureTarget[] }>(jobs: J[], list: ReadonlyMap<string, Candidate>): J[] {
  let best: J | undefined;
  let top = 0;
  for (const j of jobs) {
    const keys = new Set(j.targets.flatMap(keysOf));
    let sum = 0;
    for (const k of keys) {
      const c = list.get(k);
      if (c) sum += worth(c);
    }
    const score = sum / (j.seconds + OVERHEAD_S);
    if (score > top) [best, top] = [j, score];
  }
  if (!best) return [];
  const out = [best];
  for (const j of out) for (const k of jobs) if (!out.includes(k) && k.targets.some((t) => j.targets.some((u) => u.key === t.key))) out.push(k);
  return out;
}
