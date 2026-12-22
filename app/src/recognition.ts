// What recognition spends its captures on, and in which order. It goes in rounds: a radio sweeps until it has had a
// good look, the signals found by then that are worth a capture make a list, and the sweep stops while the list is
// gone through to its end. What turns up meanwhile waits for the next round, so the list only gets shorter.
import { nrNames } from "./carriers.ts";
import type { Emitter } from "./inventory.ts";
import type { CaptureTarget, DetectedSignal, RadioKind } from "./radio/protocol.ts";

/** A detection to capture, and the known emitter it belongs to. */
export type Candidate = { s: DetectedSignal; e?: Emitter };

// HackRF rows hold one FFT per bin, so a bin's mean over n sweeps is Gamma-distributed: over 61k bins the
// "6 dB above the floor" test lets through ~127 noise bins at n = 8, ~0.02 at 16, ~0.0002 at 20.
// RTL rows already average ~128 FFTs per step (Airspy 64, HF+ 128): one sweep is enough to start recognising,
// later ones tell steady transmitters from bursts.
export const MIN_SWEEPS: Record<RadioKind, number> = { hackrf: 20, rtlsdr: 1, airspy: 1, airspyhf: 1 };

/** How long a radio looks around before each round, besides MIN_SWEEPS. HackRF sweeps the whole band in about a
 *  second: half a minute finds most of what there is, also what is not on all the time, so one round gets to it
 *  all. A software sweep's single pass takes as long as it is. */
const LOOK_MS: Record<RadioKind, number> = { hackrf: 30_000, rtlsdr: 0, airspy: 0, airspyhf: 0 };

/** A radio's sweeping since its last round: since when, and how many whole sweeps. */
export type Look = { since: number; sweeps: number };

/** How much of the look before a round is done, 0–1. */
export function lookProgress(kind: RadioKind, look: Look | undefined, now: number): number {
  if (!look) return 0;
  const time = LOOK_MS[kind] ? (now - look.since) / LOOK_MS[kind] : 1;
  return Math.max(0, Math.min(1, time, look.sweeps / MIN_SWEEPS[kind]));
}

/** Peak above the floor a detection needs before recognition spends a capture on it, by the kind of radio that
 *  found it. HackRF's rows hold one FFT per bin: below 10 dB much of what its detector finds is noise. A software
 *  sweep averages ~128 FFTs per step, so whatever its detector finds (6 dB over the floor and up) is there. */
const CHECK_DB: Record<RadioKind, number> = { hackrf: 10, rtlsdr: 6, airspy: 6, airspyhf: 6 };

/** Why a detection is not worth a capture (null: it is): too weak, or it flashed in a single sweep out of dozens,
 *  so a capture of a second or so would find nothing there. */
export function notWorth(s: DetectedSignal, kind: RadioKind): "weak" | "brief" | null {
  if (s.peak_db < CHECK_DB[kind]) return "weak";
  if (s.kind === "bursts" && s.bursts < 2) return "brief";
  return null;
}

/** A known transmitter that changed (Emitter.recheck) is not captured again sooner than this: one on the edge
 *  between "continuous" and "on and off" changes with every sweep. */
const RECHECK_MS = 10 * 60_000;

/** Whether a known signal waits for more than its captures so far gave: a station's name, a cell's SIB1, a decoder
 *  that confirms what it looks like. Each capture that leaves it waiting doubles the time to the next one
 *  (`Emitter.tries`, up to 16 times): many never give it, and retrying them every ten minutes would hold up the rest. */
export function waitsForMore(e: Emitter): boolean {
  const id = e.identity;
  if (!id) return false;
  if (e.rds && !e.rds.ps_complete) return true;
  if (id.confidence < 0.6) return true;
  if (id.class === "lte" && id.lte?.cells.length && !id.lte.cell?.sib1) return true;
  if (id.nr && !id.nr.sib1 && nrNames(id.nr)) return true;
  if (id.class === "nbiot" && id.nbiot?.cell_id === null) return true;
  if (id.class === "wifi_beacons" && e.freq >= 2400e6 && e.freq <= 2500e6) return true;
  return id.class === "ofdm_dab" || id.class === "ofdm_dvbt";
}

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
  if (id.confidence < 0.6) return age > wait(1_800_000);
  // an LTE carrier known by its PCI only: its SIB1 (operator, cell identity) may still come through
  if (id.class === "lte" && id.lte?.cells.length && !id.lte.cell?.sib1) return age > wait(600_000);
  // the same for a 5G cell, if it broadcasts one
  if (id.nr && !id.nr.sib1 && nrNames(id.nr)) return age > wait(600_000);
  // and a narrowband one, whose SIB1 comes round slowly
  if (id.class === "nbiot" && id.nbiot?.cell_id === null) return age > wait(600_000);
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

/** A steady signal nobody has looked at yet: reason enough for a round as soon as the look is over. */
export function urges(c: Candidate): boolean {
  return !c.e?.identity && c.s.kind !== "bursts";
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

/** Bands above 1 GHz where a narrow signal is worth listening to for longer: aircraft transponders, DECT, Bluetooth. */
const SLOW_BANDS: [number, number][] = [
  [1085e6, 1095e6],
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
