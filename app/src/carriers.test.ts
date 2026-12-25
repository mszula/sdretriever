// node --experimental-strip-types --test src/carriers.test.ts
// Which carrier of a capture a detected piece belongs to, and where to capture for a 5G block.
import assert from "node:assert/strict";
import { test } from "node:test";

import { carriersAt, cellQuality, constellationAt, keepLteCell, mergeNbiot, nrBand, nrCentres, nrNames, strongestCell } from "./carriers.ts";
import type { Classification, Constellation, LteCarrier, NbiotCell, NrCell } from "./radio/protocol.ts";

const cls = (c: string): Classification => ({ class: c, family: "cellular", confidence: 0.95, evidence: [] }) as Classification;

const nr = (freq_hz: number, o: Partial<NrCell> = {}): NrCell => ({
  freq_hz,
  gscn: 7811,
  arfcn: 643296,
  scs_khz: 30,
  bands: ["n77", "n78"],
  pci: 512,
  snr_db: 14,
  cfo_hz: 120,
  blocks: 2,
  beam: 0,
  mib: null,
  sib1: null,
  cut_off: false,
  others: [],
  ...o,
});
const mib = (k_ssb: number) => ({ sfn: 1, scs_khz: 30, k_ssb, dmrs_pos: 2, coreset0: 1, search0: 0, barred: false, half_frame: 0 });
const sib1 = (center_hz: number, n_rb: number, scs_khz: number, band = 78) => ({
  plmns: [{ mcc: "001", mnc: "01" }],
  tac: 7,
  cell_id: 123,
  q_rx_lev_min_dbm: -120,
  sibs: [],
  carrier: { band, scs_khz, n_rb, width_mhz: 20, center_hz },
});
const lte = (freq_hz: number, occupied_hz = 9e6) => ({ freq_hz, occupied_hz, band: "B28", earfcn: 9300, cells: [{ pci: 5, above_db: 10 }], cell: null }) as unknown as LteCarrier;

test("a capture without SIB1 keeps the cell read before, and the band it named", () => {
  const cell = (band: number | null) => ({ pci: 5, sib1: { band } }) as unknown as NonNullable<LteCarrier["cell"]>;
  const read = { ...lte(423.7e6), band: "B88", earfcn: 70613, cell: cell(88) };
  const weak = { ...lte(423.7e6), band: "B87", earfcn: 70583 };
  assert.deepEqual(keepLteCell(read, weak), { ...weak, band: "B88", earfcn: 70613, cell: read.cell });
  // kept from when its band could not be told
  assert.equal(keepLteCell({ ...read, band: null, earfcn: null }, weak).band, "B87");
  // another carrier, a cell read now, nothing read before
  assert.equal(keepLteCell(read, { ...weak, freq_hz: 424e6 }).cell, null);
  const now = { ...weak, cell: cell(87) };
  assert.equal(keepLteCell(read, now), now);
  assert.equal(keepLteCell(undefined, weak), weak);
});

test("LTE and 5G side by side in one capture: each piece gets its own", () => {
  const r = { classification: cls("lte"), lte: [lte(763e6)], nr: [nr(777.75e6, { scs_khz: 15 })] };
  const left = carriersAt(r, 763.4e6);
  assert.equal(left.lte?.freq_hz, 763e6);
  assert.equal(left.nr, null);
  assert.equal(left.c.class, "lte");
  const right = carriersAt(r, 778e6);
  assert.equal(right.lte, null);
  assert.equal(right.nr?.pci, 512);
  assert.equal(right.c.class, "nr");
});

test("each piece shows the constellation of its own carrier", () => {
  const k = (freq_hz: number | undefined, mer_db: number): Constellation => ({ modulation: "qpsk", dims: 2, points: [], ideal: [], mer_db, symbols: 480, freq_hz });
  const r = { classification: cls("lte"), lte: [lte(1815e6, 18e6), lte(1835e6, 18e6), lte(1855e6, 18e6)], nr: [nr(1843e6, { scs_khz: 15, bands: ["n3"] })] };
  const one = { ...r, constellation: null, carrier_constellations: [k(1815e6, 21), k(1835e6, 14), k(1843e6, 9)] };
  const mer = (hz: number) => constellationAt(one, carriersAt(r, hz))?.mer_db;
  assert.deepEqual([mer(1816e6), mer(1834e6)], [21, 14]);
  // a carrier whose broadcast channel was not read shows none, not its neighbour's
  assert.equal(mer(1856e6), undefined);
  // 5G sharing a carrier with LTE: the LTE cell's first
  assert.equal(mer(1840e6), 14);
  // what a decoder read of the target itself comes first
  assert.equal(constellationAt({ ...one, constellation: k(undefined, 30) }, carriersAt(r, 1816e6))?.mer_db, 30);
});

test("one carrier shared by LTE and 5G keeps both", () => {
  const both = carriersAt({ classification: cls("lte"), lte: [lte(1840e6, 18e6)], nr: [nr(1843e6, { scs_khz: 15, bands: ["n3"] })] }, 1839e6);
  assert.ok(both.lte && both.nr);
  assert.equal(both.c.class, "lte");
});

test("a 5G cell found elsewhere in the capture names nothing here", () => {
  // SIB1 says the carrier is 20 MHz wide around 3500 MHz
  const cell = nr(3498e6, { sib1: sib1(3500e6, 51, 30) });
  const off = carriersAt({ classification: cls("nr"), lte: [], nr: [cell] }, 3515e6);
  assert.equal(off.nr, null);
  assert.equal(off.c.class, "ofdm_lte_nr");
  assert.equal(carriersAt({ classification: cls("nr"), lte: [], nr: [cell] }, 3507e6).nr, cell);
});

test("a capture with neither leaves the answer as it is", () => {
  const c = cls("ofdm");
  assert.deepEqual(carriersAt({ classification: c, lte: [], nr: [] }, 500e6), { c, lte: null, nr: null });
});

test("cells that work only beside LTE never name themselves", () => {
  assert.equal(nrNames(nr(3.5e9, { mib: mib(6) })), true);
  assert.equal(nrNames(nr(3.5e9, { mib: mib(24) })), false);
  // nothing read yet: worth another capture
  assert.equal(nrNames(nr(3.5e9)), true);
});

test("the band is what SIB1 says, or all that have a block there", () => {
  assert.equal(nrBand(nr(3.5e9)), "n77/n78");
  assert.equal(nrBand(nr(3.5e9, { sib1: sib1(3.5e9, 51, 30, 78) })), "n78");
});

test("a block of 100 MHz is captured in overlapping pieces that miss no synchronisation block", () => {
  const centres = nrCentres(3.65e9, 98e6)!;
  assert.ok(centres.length <= 10, String(centres.length));
  // a 7.2 MHz block anywhere in it is whole in one of the captures (19 MHz of each usable)
  for (let hz = 3.65e9 - 49e6 + 3.6e6; hz <= 3.65e9 + 49e6 - 3.6e6; hz += 0.5e6) {
    assert.ok(centres.some((c) => Math.abs(hz - c) + 3.6e6 <= 9.5e6), `${hz / 1e6} MHz`);
  }
  // one capture is enough for 20 MHz carriers, and wide blocks elsewhere are not 5G
  assert.equal(nrCentres(3.65e9, 18e6), null);
  assert.equal(nrCentres(5.5e9, 80e6), null);
});

test("an NB-IoT carrier keeps what earlier captures read, whichever of its sectors is the strongest now", () => {
  const cell = (o: Partial<NbiotCell>): NbiotCell => ({ pci: 217, freq_hz: 791.6e6, snr_db: 11, mode: null, mib: false, plmns: [], tac: null, cell_id: null, enb_id: null, barred: null, others: [], ...o });
  const read = cell({ mode: "guard", mib: true, plmns: [{ mcc: "001", mnc: "01" }], tac: 7, cell_id: 0xabc21, enb_id: 0xabc, others: [218] });
  // only the other sector, and nothing but its number
  const later = mergeNbiot(read, cell({ pci: 218, snr_db: 9, freq_hz: 791.60002e6 }));
  assert.deepEqual([later.pci, later.others, later.cell_id, later.snr_db], [217, [218], 0xabc21, 9]);
  // the other sector names itself: the latest answer leads
  const other = mergeNbiot(later, cell({ pci: 218, mib: true, cell_id: 0xabc22, enb_id: 0xabc }));
  assert.deepEqual([other.pci, other.others, other.cell_id, other.mode], [218, [217], 0xabc22, "guard"]);
  // another cell altogether (another place): nothing carries over
  const elsewhere = cell({ pci: 5 });
  assert.equal(mergeNbiot(read, elsewhere), elsewhere);
});

test("a cell's quality is the strongest LTE cell's SINR, else what 5G, NB-IoT or GSM measured", () => {
  const measured = {
    ...lte(806e6),
    cells: [
      { pci: 5, above_db: 18, rsrp_db: -7, rsrq_db: -16, sinr_db: 2 },
      { pci: 9, above_db: 12, rsrp_db: 0, rsrq_db: -10, sinr_db: 11 },
      { pci: 14, above_db: 10, rsrp_db: null, rsrq_db: null, sinr_db: null },
    ],
  } as unknown as LteCarrier;
  assert.equal(strongestCell(measured)?.pci, 9);
  assert.equal(cellQuality({ lte: measured, nr: nr(806e6) }), 11);
  // stored before cells were measured, or none measurable: the 5G cell's
  assert.equal(cellQuality({ lte: lte(806e6), nr: nr(806e6) }), 14);
  assert.equal(cellQuality({ nbiot: { snr_db: 6 } as NbiotCell }), 6);
  assert.equal(cellQuality({}), null);
});
