// node --experimental-strip-types --test src/atis.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { AisHeard } from "./ais.ts";
import { readSignature, signedName } from "./atis.ts";

const ais = (...ships: { mmsi: number; name: string | null; callsign: string | null }[]) => ({ messages: 1, ships }) as unknown as AisHeard;

test("the call sign comes from the country and the second letter", () => {
  // the example of EN 300 698-1, annex C
  assert.deepEqual(readSignature("9244038075"), { call: "PC8075", mmsi: null, country: "Netherlands" });
  assert.equal(readSignature("9211019999").call, "DA9999");
  assert.deepEqual([readSignature("9261189999").call, readSignature("9261069999").call], ["SR9999", "HF9999"]);
  // no Dutch call sign has a Z second, and the first letter of a British one could be any of three
  assert.deepEqual([readSignature("9244269999").call, readSignature("9232019999").call], [null, null]);
});

test("a signature with an MMSI in it", () => {
  assert.deepEqual(readSignature("9244999901"), { call: null, mmsi: 244999901, country: "Netherlands" });
});

test("a ship that AIS knows is called by its name", () => {
  const heard = ais({ mmsi: 244999901, name: "MADE UP", callsign: "PC 8075" }, { mmsi: 244999902, name: null, callsign: "PA9999" });
  assert.deepEqual(["9244038075", "9244999901", "9244019999", "9232019999"].map((id) => signedName(id, heard)), ["MADE UP", "MADE UP", "PA9999", "ATIS 9232019999"]);
  assert.equal(signedName("9244999903", undefined), "244999903");
});
