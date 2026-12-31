import test from "node:test";
import assert from "node:assert/strict";
import { addGalileo, howLong, joinGalileo } from "./galileo.ts";
import type { GalileoReport } from "./radio/protocol.ts";

const report = (seconds: number, verdict: GalileoReport["verdict"] = "unknown"): GalileoReport => ({
  verdict,
  reception: "reading",
  satellites: [{ prn: 7, cn0_db: 43.21, pages: 30, confirmed: verdict === "authentic", refuted: false }],
  tags: 4,
  blocks: 8,
  blocks_all: 8,
  signed: true,
  ahead_s: 0,
  seconds,
});

test("a check replaces what it said before, and the latest is first", () => {
  let all = addGalileo(undefined, 1000, report(70.4));
  all = addGalileo(all, 2000, report(130, "authentic"));
  all = addGalileo(all, 1000, report(200.2, "forged"));
  assert.deepEqual(all.map((s) => [s.at, s.seconds, s.verdict]), [[2000, 130, "authentic"], [1000, 200, "forged"]]);
  assert.deepEqual(all[0].satellites, [{ prn: 7, cn0_db: 43.2, confirmed: true, refuted: false }]);
});

test("a check broken off at once is not kept", () => {
  assert.equal(addGalileo(undefined, 1000, report(20)).length, 0);
  assert.equal(addGalileo(undefined, 1000, report(20, "silent")).length, 1);
});

test("two copies of a visit keep the longer of each check", () => {
  const [a, b] = [addGalileo(undefined, 1000, report(100)), addGalileo(addGalileo(undefined, 1000, report(160, "authentic")), 3000, report(80))];
  assert.deepEqual(joinGalileo(a, b).map((s) => [s.at, s.verdict]), [[3000, "unknown"], [1000, "authentic"]]);
});

test("a difference of clocks is said in a unit that fits", () => {
  assert.deepEqual([-40, 150, 7000, 7300, -700_000].map(howLong), ["40 seconds", "3 minutes", "117 minutes", "2 hours", "8 days"]);
});
