// node --experimental-strip-types --test src/ais.test.ts
// The ships of a visit: captures and monitors add to one list, and what a ship said once stays with it.
import assert from "node:assert/strict";
import { test } from "node:test";

import { flagOf, mergeAis, mmsiText, shipKind, shipMoves, shipName, shipStatus } from "./ais.ts";
import type { AisMessage, AisShip, AisSummary } from "./radio/protocol.ts";

const said = (mmsi: number, m: Partial<AisMessage> = {}): AisMessage => ({
  mmsi, msg_type: 1, kind: "A", name: null, callsign: null, imo: null, ship_type: null, length_m: null, beam_m: null, draught_m: null,
  destination: null, status: null, lat: null, lon: null, speed_kn: null, course: null, heading: null, ...m,
});
const ship = (last: AisMessage, messages = 1, first_s = 1, last_s = 2, trail: [number, number][] = []): AisShip => ({ last, messages, first_s, last_s, trail });
const heard = (...ships: AisShip[]): AisSummary => ({ ships, messages: ships.reduce((n, s) => n + s.messages, 0) });

test("a name heard once stays, a new position replaces the old one whole", () => {
  const a = mergeAis(undefined, heard(ship(said(261_999_901, { name: "DEMO FERRY", ship_type: 60, lat: 1, lon: 2, speed_kn: 18, course: 45 }), 3, 1, 5, [[1, 2]])), 1_000_000);
  const b = mergeAis(a, heard(ship(said(261_999_901, { lat: 1.1, lon: 2.1, speed_kn: 0 }), 2, 1, 4, [[1.1, 2.1]])), 2_000_000);
  assert.equal(b.messages, 5);
  const [s] = b.ships;
  assert.deepEqual([s.name, s.lat, s.speed_kn, s.course, s.messages], ["DEMO FERRY", 1.1, 0, null, 5]);
  assert.deepEqual([s.first, s.last, s.trail.length], [1_001_000, 2_004_000, 2]);
  // a name alone takes nothing from the position
  const c = mergeAis(b, heard(ship(said(261_999_901, { callsign: "SDR01" }))), 3_000_000);
  assert.deepEqual([c.ships[0].lat, c.ships[0].callsign], [1.1, "SDR01"]);
  // the lists before are left alone: a session is merged into the same one every second
  assert.equal(a.ships[0].messages, 3);
});

test("the ships heard last stay when there are too many", () => {
  const many = heard(...Array.from({ length: 600 }, (_, i) => ship(said(200_000_000 + i), 1, i, i)));
  const { ships } = mergeAis(undefined, many, 0);
  assert.equal(ships.length, 500);
  assert.equal(ships[0].mmsi, 200_000_599);
});

test("the flag is in the MMSI, wherever the kind of station puts it", () => {
  assert.equal(flagOf(261_999_901), "PL");
  assert.equal(flagOf(538_999_903), "MH");
  assert.equal(flagOf(2_619_999), "PL"); // 002619999, a shore station
  assert.equal(flagOf(992_619_999), "PL"); // a buoy
  assert.equal(flagOf(111_232_999), "GB"); // a rescue aircraft
  assert.equal(flagOf(970_999_999), null); // a life raft's transponder
  assert.equal(mmsiText(2_619_999), "002619999");
});

test("what a station is and does, in words", () => {
  assert.equal(shipKind(said(261_999_901, { ship_type: 71 })), "cargo ship");
  assert.equal(shipKind(said(261_999_901, { kind: "B" })), "small craft");
  assert.equal(shipKind(said(992_619_999, { kind: "aton", ship_type: 30 })), "navigation mark");
  assert.deepEqual([970_999_999, 972_999_999, 974_999_999].map((m) => shipKind(said(m))), ["rescue transponder (AIS-SART)", "man overboard beacon (MOB)", "ship's beacon (EPIRB)"]);
  assert.equal(shipName(said(2_619_999)), "002619999");
  assert.equal(shipStatus(said(1, { status: 5 })), "moored");
  assert.equal(shipStatus(said(1, { status: 0 })), null);
  assert.deepEqual([shipStatus(said(970_999_999, { status: 14 })), shipStatus(said(970_999_999, { status: 15 })), shipStatus(said(261_999_901, { status: 15 }))], ["alert", "self-test", null]);
  assert.equal(shipMoves(said(1, { speed_kn: 0.1, course: 10 })), false);
  assert.equal(shipMoves(said(1, { speed_kn: 9, course: 10 })), true);
});
