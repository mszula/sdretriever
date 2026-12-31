import test from "node:test";
import assert from "node:assert/strict";
import { addHydrogen, joinHydrogen, type HydrogenSaved } from "./hydrogen.ts";

const session = (at: number, seconds: number, found = false): HydrogenSaved => ({
  at,
  profile: { seconds, from_kms: -2, step_kms: 2, share: [0, 0.0500004, 0.001], peak: found ? { kms: 0, share: 0.05, sigma: 12 } : null },
});

test("a session replaces what it said before, and the latest is first", () => {
  let all = addHydrogen(undefined, session(1000, 70));
  all = addHydrogen(all, session(2000, 80, true));
  all = addHydrogen(all, session(1000, 200, true));
  assert.deepEqual(all.map((s) => [s.at, s.profile.seconds]), [[2000, 80], [1000, 200]]);
  assert.deepEqual(all[0].profile.share, [0, 0.05, 0.001]);
});

test("a moment of listening is kept only if it found something", () => {
  assert.equal(addHydrogen(undefined, session(1000, 8)).length, 0);
  assert.equal(addHydrogen(undefined, session(1000, 8, true)).length, 1);
});

test("two copies of a visit keep the longer of each session", () => {
  const all = joinHydrogen([session(1000, 100), session(3000, 60)], [session(1000, 300), session(2000, 90)]);
  assert.deepEqual(all.map((s) => [s.at, s.profile.seconds]), [[3000, 60], [2000, 90], [1000, 300]]);
});
