// Current detections from all radios, joined with the inventory (what they turned out to be) and, as a hint only,
// with the band plan of the chosen region. Recognised transmitters the latest analysis missed stay in (`heardAt`).
import { bandAt, type Band } from "./bands.ts";
import { FAMILIES, type Family } from "./classes.ts";
import { combOf, toothOf, type Comb } from "./combs.ts";
import { tr } from "./i18n.ts";
import type { Emitter, Identity } from "./inventory.ts";
import type { DetectedSignal, RadioId, RdsStation } from "./radio/protocol.ts";
import { DEFAULT_RADIO } from "./radio/radios.ts";
import { ownLine } from "./recognition.ts";
import { tvChannelCentre } from "./screens.ts";
import { sameVideo } from "./video-pieces.ts";
import { store, type BandPlan, type RadioState } from "./store.ts";

export type Entry = {
  key: string;
  radio: RadioId;
  s: DetectedSignal;
  /** What the band plan of the chosen region says lives there; null when hints are off or nothing matches. */
  hint: Band | null;
  family: Family;
  emitter?: Emitter;
  identity?: Identity;
  rds?: RdsStation;
  /** Not in the inventory before this scan session. */
  isNew: boolean;
  /** Looks like the radio's own line (its clock's, or `ownLine`) or a power supply's harmonic (`comb`), and nothing
   *  recognised it as a transmitter: hidden by default. */
  spur: boolean;
  /** The comb this is a tooth of (combs.ts). */
  comb?: Comb;
  /** Recognised, not in the latest analysis: when the radio last found it (ms since the epoch). */
  heardAt?: number;
};

export type Selection = { radio: RadioId; freq: number } | null;

/** Where a signal is: the frequency measured in its recognition capture (on the channel raster when the service
 *  has one) or, before that, the peak bin of the sweep. */
export function shownFreq(e: Entry): number {
  return e.identity?.channelHz ?? e.identity?.freqHz ?? e.s.freq;
}

/** How wide a signal is: a narrow one's width measured around that frequency or, before that, the sweep's, whose bins
 *  can make it many times wider. */
export function shownWidth(e: Entry): number {
  return e.identity?.widthHz ?? e.s.freq_hi - e.s.freq_lo;
}

/** The band of one detection reaches the peak of the other (± 100 kHz), as Inventory.match has it. */
function near(a: DetectedSignal, b: DetectedSignal): boolean {
  const tol = 100e3;
  return (a.freq >= b.freq_lo - tol && a.freq <= b.freq_hi + tol) || (b.freq >= a.freq_lo - tol && b.freq <= a.freq_hi + tol);
}

function entryOf(r: RadioState, s: DetectedSignal, emitter: Emitter | undefined, sessionStart: number, plan: BandPlan, comb: Comb | null): Entry {
  const identity = emitter?.identity;
  const tooth = toothOf(comb, emitter) !== null;
  const family: Family = identity ? (identity.family as Family) in FAMILIES ? (identity.family as Family) : "unknown" : "pending";
  const band = plan === "on" ? bandAt(s.freq) : null;
  return {
    key: `${r.id}:${Math.round(s.freq / 1e3)}`,
    radio: r.id,
    s,
    hint: band && band.category !== "other" ? band : null,
    family,
    emitter,
    identity,
    rds: emitter?.rds,
    isNew: !emitter || emitter.firstSeen >= sessionStart,
    spur: tooth || ((s.clock_spur || ownLine(emitter)) && !(identity && identity.family !== "unknown" && identity.family !== "carrier")),
    comb: tooth ? comb! : undefined,
  };
}

export function currentEntries(radios: Record<RadioId, RadioState>, sessionStart: number, plan: BandPlan): Entry[] {
  const out: Entry[] = [];
  for (const r of Object.values(radios)) {
    const mine: Entry[] = [];
    const comb = combOf(r.id, store.inventory.emitters.values());
    // a wide station split by the detector into a few pieces is still one transmitter: one row for it
    const byEmitter = new Map<number, DetectedSignal>();
    const lone: DetectedSignal[] = [];
    for (const s of r.signals) {
      const id = store.inventory.match(s)?.id;
      if (id === undefined) {
        lone.push(s);
        continue;
      }
      const prev = byEmitter.get(id);
      byEmitter.set(id, prev ? joined(prev, s) : s);
    }
    for (const s of [...byEmitter.values(), ...lone]) mine.push(entryOf(r, s, store.inventory.match(s), sessionStart, plan, comb));
    // recognised transmitters the latest analysis missed stay listed; one found now under another name (a piece the
    // detector cut differently this time, saved on its own before anything recognised it) is this transmitter
    for (const h of r.held) {
      const emitter = store.inventory.emitters.get(h.emitterId);
      if (!emitter?.identity) continue;
      const i = mine.findIndex((e) => near(e.s, h.s));
      if (i < 0) mine.push({ ...entryOf(r, h.s, emitter, sessionStart, plan, comb), heardAt: h.at });
      else if (!mine[i].identity) mine[i] = entryOf(r, mine[i].s, emitter, sessionStart, plan, comb);
    }
    out.push(...mine);
  }
  // two inventory entries for one station (pieces recorded before it was recognised) land on the same channel:
  // keep the stronger
  const byChannel = new Map<string, Entry>();
  const rest: Entry[] = [];
  for (const e of out) {
    const ch = e.identity?.channelHz;
    if (ch === undefined) {
      const i = e.identity?.video ? rest.findIndex((x) => sameVideo(x, e)) : -1;
      if (i < 0) rest.push(e);
      else rest[i] = both(rest[i], e);
      continue;
    }
    const k = `${e.radio}|${ch}`;
    const prev = byChannel.get(k);
    if (!prev) {
      byChannel.set(k, e);
      continue;
    }
    byChannel.set(k, both(prev, e));
  }
  return [...byChannel.values(), ...rest];
}

/** What earlier scans recognised with some confidence, as entries (no live detection behind them): this visit's for
 *  the home page before the first sweeps, or another's (visits.ts). The most recently heard first. */
export function knownEntries(emitters = store.inventory.emitters, maxAgeMs = 30 * 86_400_000): Entry[] {
  const now = Date.now();
  const out: Entry[] = [];
  for (const em of emitters.values()) {
    const identity = em.identity;
    if (!identity || em.hidden || identity.confidence < 0.6 || now - em.lastSeen > maxAgeMs) continue;
    const family = (identity.family as Family) in FAMILIES ? (identity.family as Family) : "unknown";
    if (family === "unknown" || family === "carrier") continue;
    out.push({
      key: `known:${em.id}`,
      radio: em.radios[0] ?? DEFAULT_RADIO,
      s: {
        freq: em.freq,
        freq_lo: em.freqLo,
        freq_hi: em.freqHi,
        peak_db: em.peakDb,
        mean_db: em.peakDb,
        activity: 0,
        kind: em.kind,
        bursts: 0,
        sweeps: 0,
        level_db: 0,
        clock_spur: false,
        line: false,
      },
      hint: null,
      family,
      emitter: em,
      identity,
      rds: em.rds,
      isNew: false,
      spur: false,
    });
  }
  // one transmitter may sit in the inventory a few times (pieces saved before it was recognised): one each, the
  // most recently heard
  out.sort((a, b) => b.emitter!.lastSeen - a.emitter!.lastSeen);
  const seen = new Set<string>();
  const videos: Entry[] = [];
  return out.filter((e) => {
    if (e.identity!.video && e.identity!.channelHz === undefined) {
      if (videos.some((x) => sameVideo(x, e))) return false;
      videos.push(e);
      return true;
    }
    const at = shownFreq(e);
    const tv = e.family === "tv" && !e.identity!.dvbs ? tvChannelCentre((e.s.freq_lo + e.s.freq_hi) / 2) : null;
    const k = `${e.identity!.class}|${tv ?? Math.round((e.identity!.lte?.freq_hz ?? at) / 2e5)}`;
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

/** Two entries for one transmitter as one: the stronger, over both ranges, detected now if either is. */
function both(a: Entry, b: Entry): Entry {
  const heardAt = a.heardAt !== undefined && b.heardAt !== undefined ? Math.max(a.heardAt, b.heardAt) : undefined;
  return { ...(b.s.peak_db > a.s.peak_db ? b : a), s: joined(a.s, b.s), heardAt };
}

/** Two detections of one transmitter as one: the stronger one's peak over both ranges. */
function joined(a: DetectedSignal, b: DetectedSignal): DetectedSignal {
  const [top, other] = a.peak_db >= b.peak_db ? [a, b] : [b, a];
  return {
    ...top,
    freq_lo: Math.min(a.freq_lo, b.freq_lo),
    freq_hi: Math.max(a.freq_hi, b.freq_hi),
    activity: Math.max(top.activity, other.activity),
    clock_spur: top.clock_spur && other.clock_spur,
  };
}

/** The detection a selection points at: same radio, frequency inside its range (± 50 kHz), nearest peak. */
export function findEntry(entries: Entry[], sel: Selection): Entry | undefined {
  if (!sel) return undefined;
  let best: Entry | undefined;
  for (const e of entries) {
    if (e.radio !== sel.radio) continue;
    if (sel.freq < e.s.freq_lo - 50e3 || sel.freq > e.s.freq_hi + 50e3) continue;
    if (!best || Math.abs(e.s.freq - sel.freq) < Math.abs(best.s.freq - sel.freq)) best = e;
  }
  return best;
}

export function kindText(s: DetectedSignal): string {
  const pct = Math.round(s.activity * 100);
  if (s.kind === "continuous") return tr("continuously");
  if (s.kind === "intermittent") return tr("on and off, {pct}% of the time", { pct });
  return tr("in short bursts, {bursts} of {sweeps} sweeps", { bursts: s.bursts, sweeps: s.sweeps });
}

export function kindShort(s: DetectedSignal): string {
  if (s.kind === "continuous") return tr("continuous");
  if (s.kind === "intermittent") return tr("intermittent");
  return tr("bursts {bursts}/{sweeps}", { bursts: s.bursts, sweeps: s.sweeps });
}

/** "just now", "3 minutes ago": kept here for the components that import it from this module. */
export { ago } from "./i18n.ts";
