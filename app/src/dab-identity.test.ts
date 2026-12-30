// node --experimental-strip-types --test src/dab-identity.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { DAB_KEEP_MS, keepNamedDab } from "./dab-identity.ts";
import { mergeDab } from "./inventory.ts";
import type { Classification, DabReport } from "./radio/protocol.ts";

const NOW = 1_796_550_000_000;

// an ensemble as one capture read it, and a later, overloaded capture
const named: DabReport & { at: number } = {
  frames: 10,
  fibs: 120,
  fibs_ok: 115,
  null_db: 18.4,
  freq_offset_hz: 3460,
  ensemble_id: "3201",
  ensemble: "Demo Multiplex",
  ensemble_short: "Mux",
  services: [],
  seconds: 1,
  at: NOW - 10 * 3_600_000,
};
const noNull: Classification = {
  class: "ofdm",
  family: "unknown",
  confidence: 0.4,
  evidence: [
    { key: "width_hz", value: 1_540_000 },
    { key: "ofdm_tu_us", value: 1000 },
    { key: "dab_no_null", value: 0 },
  ],
};

test("a capture without a null symbol does not undo an ensemble the FIC named", () => {
  const kept = keepNamedDab({ class: "dab", dab: named }, noNull, NOW);
  assert.equal(kept?.class, "dab");
  assert.equal(kept?.family, "broadcast");
  assert.deepEqual(
    kept?.evidence.map((e) => e.key),
    ["width_hz", "ofdm_tu_us", "dab_frames", "dab_fibs"],
  );
  assert.deepEqual(kept?.evidence.at(-1), { key: "dab_fibs", value: 115, detail: "120" });
});

test("an ensemble already turned into plain OFDM by such a capture comes back", () => {
  assert.equal(keepNamedDab({ class: "ofdm", dab: named }, noNull, NOW)?.class, "dab");
});

test("other answers stand", () => {
  // a recognition that says something else than "no null symbol"
  const dvbt: Classification = { class: "ofdm_dvbt", family: "tv", confidence: 0.8, evidence: [{ key: "ofdm_tu_us", value: 896 }] };
  assert.equal(keepNamedDab({ class: "dab", dab: named }, dvbt, NOW), null);
  // the FIC never came through: looks alone were refuted
  assert.equal(keepNamedDab({ class: "ofdm_dab", dab: { ...named, fibs_ok: 0 } }, noNull, NOW), null);
  // nothing read before
  assert.equal(keepNamedDab({ class: "ofdm" }, noNull, NOW), null);
  assert.equal(keepNamedDab(undefined, noNull, NOW), null);
  // named long ago: the transmitter may really be gone
  assert.equal(keepNamedDab({ class: "dab", dab: { ...named, at: NOW - DAB_KEEP_MS - 1 } }, noNull, NOW), null);
});

test("transmitters heard before stay, one heard again takes its latest level", () => {
  const first = { ...named, tii: [{ main: 12, sub: 3, db: 0 }, { main: 12, sub: 7, db: -6 }] };
  const later = { ...named, tii: [{ main: 12, sub: 7, db: 0 }, { main: 40, sub: 1, db: -3 }] };
  assert.deepEqual(mergeDab(first, later).tii, [{ main: 12, sub: 3, db: 0 }, { main: 12, sub: 7, db: 0 }, { main: 40, sub: 1, db: -3 }]);
  // a capture that caught none, or a result stored before TII, erases nothing
  assert.deepEqual(mergeDab(first, { ...named, tii: [] }).tii, first.tii);
  assert.deepEqual(mergeDab(named, later).tii, later.tii);
});
