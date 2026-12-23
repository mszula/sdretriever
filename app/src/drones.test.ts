// node --experimental-strip-types --test src/drones.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { droneFacts, droneName, dronesOf } from "./drones.ts";
import type { Drone } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";
import { mainNetwork, ssidLabel } from "./wifi.ts";

const drone: Drone = {
  id: "0000DEMO0001", id_kind: "serial", kind: 2, status: "airborne", lat: 10.01, lon: 20, altitude_m: null, height_m: 62, height_over: "takeoff", speed_ms: 10, climb_ms: 0, heading_deg: 215,
};

test("a drone in words, and where it is when we know where we are", () => {
  assert.equal(droneName(drone), "Drone 0000DEMO0001");
  assert.deepEqual(droneFacts(drone, null), ["multirotor or helicopter", "in flight", "62 m above take-off", "heading southwest at 36 km/h"]);
  assert.equal(droneFacts(drone, { lat: 10, lon: 20 }).at(-1), "1.1 km north of you");
  // a session number means nothing to anybody
  assert.equal(droneName({ ...drone, id: "a1b2", id_kind: "session" }), "Drone");
});

test("its operator: where, as whom, and what for", () => {
  const d: Drone = { ...drone, operator_lat: 10.005, operator_lon: 20, operator_place: "live", operator_id: "XXX00demo0000000", note: "Roof inspection" };
  assert.deepEqual(droneFacts(d, null).slice(-3), ["operator: 550 m south of the drone", "operator's registration XXX00demo0000000", "“Roof inspection”"]);
  assert.equal(droneFacts(d, { lat: 10, lon: 20 }).at(-3), "operator: 550 m north of you");
  assert.equal(droneFacts({ ...d, operator_place: "takeoff" }, null).at(-3), "take-off point: 550 m south of the drone");
  // neither the drone's place nor ours to tell it from
  assert.ok(!droneFacts({ ...d, lat: null, lon: null }, null).some((f) => f.startsWith("operator:")));
});

test("heard over Wi-Fi and Bluetooth it is one drone, as last heard", () => {
  const entry = (identity: object) => ({ identity }) as unknown as Entry;
  const wifi = entry({ wifi: { at: 5, networks: [{ bssid: "02:00:00:00:00:01", ssid: "RID", last: 5, level_db: -20, drone }, { bssid: "02:00:00:00:00:02", ssid: "Home", last: 5, level_db: -60 }] } });
  const ble = entry({ ble: { at: 9, devices: [{ address: "02:00:00:00:00:03", drone: { ...drone, height_m: 30 } }, { address: "02:00:00:00:00:04" }] } });
  const got = dronesOf([wifi, ble]);
  assert.deepEqual(got.map((d) => [d.key, d.at, d.drone.height_m]), [["0000DEMO0001", 9, 30]]);
  // the network names the signal, however strong the drone
  const networks = wifi.identity!.wifi!.networks;
  assert.equal(ssidLabel(mainNetwork(networks)!), "Home");
  assert.equal(ssidLabel(mainNetwork(networks.slice(0, 1))!), "Drone 0000DEMO0001");
});
