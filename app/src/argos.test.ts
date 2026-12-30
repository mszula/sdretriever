// node --experimental-strip-types --test src/argos.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { argosFacts, isArgos, mergeArgos } from "./argos.ts";
import type { ArgosPlatform } from "./radio/protocol.ts";

const platform = (id: string, last_s: number, bursts = 1): ArgosPlatform => ({ id, bytes: 16, hz: 401.65e6, db: 20, bursts, first_s: 0, last_s });

test("platforms add up over captures, the latest first", () => {
  const first = mergeArgos(undefined, { platforms: [platform("3C0D7", 10), platform("5A1E0", 50, 3)], seconds: 60 }, 1_000_000);
  assert.deepEqual(first.platforms.map((p) => [p.id, p.bursts, p.seen]), [["5A1E0", 3, 990_000], ["3C0D7", 1, 950_000]]);
  const second = mergeArgos(first, { platforms: [platform("3C0D7", 60, 2)], seconds: 60 }, 2_000_000);
  assert.deepEqual(second.platforms.map((p) => [p.id, p.bursts, p.seen]), [["3C0D7", 3, 2_000_000], ["5A1E0", 3, 990_000]]);
  assert.deepEqual(argosFacts(second.platforms[0]), ["3 messages", "16 bytes"]);
});

test("a flash in their band, and nothing steady or beside it", () => {
  const flash = { freq: 401.62e6, freq_lo: 401.57e6, freq_hi: 401.67e6, kind: "bursts" };
  assert.deepEqual([flash, { ...flash, kind: "continuous" }, { ...flash, freq: 402.1e6 }, { ...flash, freq_hi: 402.2e6 }].map(isArgos), [true, false, false, false]);
});
