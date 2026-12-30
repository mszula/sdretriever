// Which of the LTE, 5G and 3G carriers found in a capture a detected piece of spectrum belongs to, and what a 5G cell
// says about where it is. A capture often holds several operators' carriers, and the sweep breaks one carrier into pieces.
import { lteWidthMhz } from "./plmn.ts";
import type { Classification, Constellation, GsmReport, Identified, LteCarrier, LteCell, NbiotCell, NrCell, UmtsCell } from "./radio/protocol.ts";

const lteWidth = (c: LteCarrier) =>
  // the width the cell gave in its MIB, else the occupied block it was found in
  Math.max(c.occupied_hz, c.cell?.mib ? lteWidthMhz(c.cell.mib.n_rb) * 0.9e6 : 0, 1.08e6);
const covers = (c: LteCarrier, hz: number) => Math.abs(c.freq_hz - hz) <= lteWidth(c) / 2 + 0.5e6;

/** The LTE carrier whose occupied block covers `freq`, else the nearest within 5 MHz. */
function lteFor(carriers: LteCarrier[], freq: number): LteCarrier | null {
  const dist = (c: LteCarrier) => Math.abs(c.freq_hz - freq);
  const inside = carriers.filter((c) => covers(c, freq));
  const pool = inside.length ? inside : carriers.filter((c) => dist(c) <= 5e6);
  return pool.sort((a, b) => dist(a) - dist(b))[0] ?? null;
}

/** The 5G cell whose carrier covers `freq`. One without SIB1 does not say how wide its carrier is, and its
 *  synchronisation block may sit anywhere in it: up to 20 MHz wide below 2.4 GHz, 100 MHz above. */
function nrFor(cells: NrCell[], freq: number): NrCell | null {
  const dist = (c: NrCell) => Math.abs((c.sib1?.carrier?.center_hz ?? c.freq_hz) - freq);
  const reach = (c: NrCell) => {
    const k = c.sib1?.carrier;
    return k ? (k.n_rb * 12 * k.scs_khz * 1e3) / 2 + 1e6 : c.freq_hz < 2.4e9 ? 10e6 : 50e6;
  };
  return cells.filter((c) => dist(c) <= reach(c)).sort((a, b) => dist(a) - dist(b))[0] ?? null;
}

type Carriers = { lte: LteCarrier | null; nr: NrCell | null; umts: UmtsCell | null };

/** How far from its middle a 3G carrier's power falls off: half of 3.84 MHz and its roll-off. */
const UMTS_HALF_HZ = 2.35e6;

/** What a capture says about the piece at `freq`: its carrier (both, when LTE and 5G share one) and the class that
 *  goes with it. */
export function carriersAt(r: Pick<Identified, "classification" | "lte" | "nr" | "umts">, freq: number | undefined): { c: Classification } & Carriers {
  const c = r.classification;
  if (freq === undefined) return { c, lte: null, nr: null, umts: null };
  const umts = r.umts.find((u) => Math.abs(u.freq_hz - freq) <= UMTS_HALF_HZ) ?? null;
  if (umts) return { c: { ...c, class: "umts" }, lte: null, nr: null, umts };
  // a 3G carrier in the capture, but not on this piece: what is here, nobody said
  const at = besideUmts(r, freq);
  return c.class === "umts" && !at.lte && !at.nr ? { c: { ...c, class: "unknown", family: "unknown", confidence: 0.2 }, lte: null, nr: null, umts } : { ...at, umts };
}

function besideUmts(r: Pick<Identified, "classification" | "lte" | "nr">, freq: number): { c: Classification } & Omit<Carriers, "umts"> {
  const c = r.classification;
  if (!r.lte.length && !r.nr.length) return { c, lte: null, nr: null };
  let lte = lteFor(r.lte, freq);
  let nr = nrFor(r.nr, freq);
  if (lte && nr) {
    if (!covers(lte, freq)) lte = null;
    // dynamic spectrum sharing: one carrier with both
    else if (!covers(lte, nr.freq_hz)) nr = null;
  }
  if (nr && !lte && (c.class === "lte" || c.class === "umts")) return { c: { ...c, class: "nr" }, lte, nr };
  if (lte && c.class === "umts") return { c: { ...c, class: "lte" }, lte, nr };
  // a cell found in the capture, but not on this piece
  if (!nr && c.class === "nr") return { c: { ...c, class: "ofdm_lte_nr", confidence: 0.7 }, lte, nr };
  return { c, lte, nr };
}

/** The piece's constellation: from its decoder, or that of the carrier `carriersAt` put it on, never a neighbouring
 *  one's. */
export function constellationAt(r: Pick<Identified, "constellation" | "carrier_constellations">, at: Carriers): Constellation | null | undefined {
  const of = (c: { freq_hz: number } | null) => (c ? r.carrier_constellations?.find((k) => k.freq_hz === c.freq_hz) : undefined);
  return r.constellation ?? of(at.umts) ?? of(at.lte) ?? of(at.nr);
}

/** This carrier broadcasts SIB1 (operator, cell identity): k_SSB below 24 (TS 38.213, 4.1). The others work only
 *  beside an LTE cell, which tells the phones all they need. */
export const nrNames = (c: NrCell) => !c.mib || c.mib.k_ssb < 24;

/** A newly heard LTE carrier, with the cell an earlier capture read where this one did not. The band goes with it: SIB1
 *  named it, and by its frequency alone a carrier may be in several. */
export function keepLteCell(old: LteCarrier | null | undefined, lte: LteCarrier): LteCarrier {
  if (lte.cell?.sib1 || !old?.cell?.sib1 || Math.abs(old.freq_hz - lte.freq_hz) >= 50e3) return lte;
  return { ...lte, cell: old.cell, ...(old.band && { band: old.band, earfcn: old.earfcn }) };
}

/** The LTE cell its reference signals said is the strongest on the carrier. */
export const strongestCell = (c: LteCarrier): LteCell | null => c.cells.find((x) => x.rsrp_db === 0) ?? null;

/** How clearly one capture heard a cell, in dB: the strongest LTE cell's SINR, 5G's in its synchronisation signals,
 *  NB-IoT's and GSM's SNR, the share of the 3G pilot in its carrier. */
export function cellQuality(r: { lte?: LteCarrier | null; nr?: NrCell | null; umts?: UmtsCell | null; nbiot?: NbiotCell | null; gsm?: GsmReport | null }): number | null {
  const lte = r.lte ? strongestCell(r.lte)?.sinr_db : null;
  return lte ?? r.nr?.snr_db ?? r.umts?.ec_io_db ?? r.nbiot?.snr_db ?? r.gsm?.snr_db ?? null;
}

/** A 3G carrier over several captures: what the cell says of itself takes up to a second to come round, so an earlier one
 *  may have read what this one missed, and which cell is the strongest changes. */
export function mergeUmts(old: UmtsCell | undefined, c: UmtsCell): UmtsCell {
  const codes = [c.code, ...c.others];
  if (!old || Math.abs(old.freq_hz - c.freq_hz) >= 50e3 || !codes.includes(old.code)) return c;
  if (old.code === c.code) return { ...c, plmn: c.plmn ?? old.plmn, lac: c.lac ?? old.lac, rac: c.rac ?? old.rac, cell_id: c.cell_id ?? old.cell_id, rnc: c.rnc ?? old.rnc };
  // another cell, not read yet, does not take the place of one that was
  return c.cell_id !== null || old.cell_id === null ? c : { ...old, ec_io_db: c.ec_io_db, others: codes.filter((k) => k !== old.code) };
}

/** The bands of base stations lie over each other between regions: the Americas have 2, 4 and 5 (and 10 and 26 around
 *  them), Japan 9, 11 and 19, the rest of the world 1, 3 and 8. The network's country tells, once it is read. */
export function umtsBand(c: UmtsCell): string {
  const mcc = c.plmn?.mcc ?? "";
  const here = mcc === "440" || mcc === "441" ? ["1", "9", "11", "19"] : /^[37]/.test(mcc) ? ["2", "4", "5", "7", "12", "13", "14"] : mcc ? ["1", "3", "5", "7", "8", "22"] : [];
  return c.bands.find((b) => here.includes(b)) ?? c.bands.join("/");
}

/** The controller and the cell under it, as networks number them. */
export const umtsCellName = (c: UmtsCell): string | null => (c.cell_id === null ? null : `${c.cell_id >> 16}-${c.cell_id & 0xffff}`);

/** An NB-IoT carrier over several captures: SIB1 takes a couple of seconds to come round, so an earlier one may have read
 *  what this one missed, and which of a site's sectors is the strongest changes. */
export function mergeNbiot(old: NbiotCell | undefined, c: NbiotCell): NbiotCell {
  const pcis = [c.pci, ...c.others];
  if (!old || ![old.pci, ...old.others].some((p) => pcis.includes(p))) return c;
  const main = c.cell_id === null && old.cell_id !== null ? { ...old, freq_hz: c.freq_hz, snr_db: c.snr_db } : { ...c, mode: c.mode ?? old.mode };
  return { ...main, others: [...new Set([...pcis, old.pci, ...old.others])].filter((p) => p !== main.pci) };
}

/** 5G carriers of 20–100 MHz live here (n41, n77/n78, n79), with the synchronisation block anywhere in them. */
const WIDE_NR: [number, number][] = [
  [2496e6, 2690e6],
  [3300e6, 4200e6],
  [4400e6, 5000e6],
];

/** Centres of 20 MS/s captures over a block wider than one of them, so that a synchronisation block (7.2 MHz) is whole
 *  in at least one; null when a single capture will do. */
export function nrCentres(freqHz: number, widthHz: number): number[] | null {
  if (widthHz <= 19e6 || !WIDE_NR.some(([lo, hi]) => freqHz >= lo && freqHz <= hi)) return null;
  const STEP = 11e6;
  const n = Math.min(10, Math.max(2, Math.ceil((widthHz - 7.2e6) / STEP)));
  return Array.from({ length: n }, (_, i) => freqHz + (i - (n - 1) / 2) * STEP);
}

/** "n78", or "n77/n78" while SIB1 has not said which. */
export function nrBand(c: NrCell): string | null {
  const b = c.sib1?.carrier?.band;
  return b ? `n${b}` : c.bands.length ? c.bands.join("/") : null;
}
