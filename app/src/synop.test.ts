// node --experimental-strip-types --test src/synop.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { addWeather, joinWeather, reportsIn, reportText, stationCountry } from "./synop.ts";

/** 13:10 UTC on the 24th. The stations and the ships are made up. */
const NOW = Date.UTC(2026, 10, 24, 13, 10);
const AT_12 = Date.UTC(2026, 10, 24, 12);

const LAND = `ZCZC 123
SMXX01 XXXX 241200
AAXX 24121
10999 11458 83210 10024 20011 30102 40158 52008 60012 76062
87500 333 55300=
12001 46/// /2305 11052 21075 40276 53012=
NNNN
`;
const SHIPS = `BBXX
Q0AA 24123 99542 10071 41298 63120 10087 20054 40092 57011 70211 87600 22232 04091=
Q1BBB 24124 99331 70455 41/99 /0000 10214 40221=
`;

test("a report from a land station", () => {
  const [a, b, ...rest] = reportsIn(LAND, NOW);
  assert.deepEqual(rest, []);
  assert.deepEqual(a, {
    station: "10999", ship: false, time: AT_12, last: NOW, visibility_km: 8, cloud: 8, wind_deg: 320, wind_ms: 10, temp_c: 2.4, dew_c: 1.1, pressure_hpa: 1015.8, weather: "rain",
  });
  // nobody there to see the sky
  assert.deepEqual(b, { station: "12001", ship: false, time: AT_12, last: NOW, wind_deg: 230, wind_ms: 5, temp_c: -5.2, dew_c: -7.5, pressure_hpa: 1027.6 });
  assert.equal(reportText(a), "2.4 °C, rain, clouds 8/8, wind 10 m/s from northwest, 1015.8 hPa, dew point 1.1 °C, visibility 8 km");
  assert.equal(reportText(b), "−5.2 °C, wind 5 m/s from southwest, 1027.6 hPa, dew point −7.5 °C");
});

test("ships say where they are, and their wind in knots", () => {
  const [a, b] = reportsIn(SHIPS, NOW);
  assert.deepEqual([a.station, a.ship, a.lat, a.lon, a.wind_ms, a.wind_deg, a.visibility_km, a.weather], ["Q0AA", true, 54.2, 7.1, 10.3, 310, 20, undefined]);
  assert.deepEqual([b.lat, b.lon, b.wind_ms, b.visibility_km, b.visibility_more, b.temp_c], [33.1, -45.5, 0, 50, true, 21.4]);
  assert.equal(reportText(b), "21.4 °C, wind 0 m/s, 1022.1 hPa, visibility over 50 km");
  // the quarters of the globe
  const at = (lon: string) => reportsIn(`BBXX Q0AA 24121 99100 ${lon} 41298 63120 10087=`, NOW).map((r) => [r.lat, r.lon]);
  assert.deepEqual(["10200", "30200", "50200", "70200", "20200", "11900"].flatMap(at), [[10, 20], [-10, 20], [-10, -20], [10, -20]]);
});

test("what is garbled is left out", () => {
  const one = (body: string) => reportsIn(`AAXX 24121 10999 ${body}=`, NOW);
  assert.equal(one("11458 83210 10024 20011 40158").length, 1);
  // one letter that wasn't clear costs its group
  assert.deepEqual(one("11458 83210 10*24 20011 40158").map((r) => [r.temp_c, r.dew_c]), [[undefined, 1.1]]);
  for (const body of [
    "11458 83210 10*24 2TQ11 40158", // two of them cost it all
    "11458 83210 20011 10024 40158", // out of order
    "11458 83210 10024 20081 40158", // more water than the air can hold
    "11458 84710 10024 20011 40158", // wind from 470 degrees
    "11458 83210 10924 20011 40158", // 92 degrees
    "11453 83210 13024 20011 40158", // no such sign
    "11452 83210 10024 20011 40158", // no such distance
    "11458 8321 10024 20011 40158", // a digit went missing
  ]) assert.deepEqual(one(body), [], body);
  assert.deepEqual(reportsIn("BBXX Q0AA 24121 99942 10071 41298 63120 10087=", NOW), []);
  assert.deepEqual(reportsIn("AAXX 24251 10999 11458 83210 10024=", NOW), []);
  // it isn't whole until its end came, and without a heading nobody knows the hour
  assert.deepEqual(reportsIn("AAXX 24121 10999 11458 83210 10024 2001", NOW), []);
  assert.deepEqual(reportsIn("10999 11458 83210 10024 20011=", NOW), []);
  assert.deepEqual(reportsIn("SAMPLE WEATHER SERVICE\nCENTRAL BALTIC: WEST 5 TO 6, GUSTS 8 = 12345 12345 =", NOW), []);
});

test("the last such hour", () => {
  const time = (said: string, at: number) => reportsIn(`AAXX ${said}1 10999 11458 83210 10024=`, at)[0]?.time;
  // November has no 31st
  assert.equal(time("3118", Date.UTC(2026, 11, 1, 1)), Date.UTC(2026, 9, 31, 18));
  assert.equal(time("3018", Date.UTC(2026, 11, 1, 1)), Date.UTC(2026, 10, 30, 18));
  assert.equal(time("3118", Date.UTC(2027, 0, 1, 0, 20)), Date.UTC(2026, 11, 31, 18));
  assert.equal(time("2413", Date.UTC(2026, 10, 24, 12, 50)), Date.UTC(2026, 10, 24, 13));
});

test("the latest of each station is kept", () => {
  const some = addWeather(undefined, LAND, NOW)!;
  assert.deepEqual(some.map((r) => r.station), ["10999", "12001"]);
  assert.equal(addWeather(some, "NO REPORTS HERE", NOW), some);
  const later = addWeather(some, "AAXX 24131 10999 11458 83210 10031=", NOW + 1000);
  assert.deepEqual(later.map((r) => [r.station, r.temp_c]), [["10999", 3.1], ["12001", -5.2]]);
  // the same one again fills in what wasn't clear
  const twice = addWeather(addWeather([], "AAXX 24121 10999 11458 83210 10*24 40158=", NOW), "AAXX 24121 10999 11458 83210 10024 4*158=", NOW + 1000);
  assert.deepEqual(twice.map((r) => [r.temp_c, r.pressure_hpa, r.last]), [[2.4, 1015.8, NOW + 1000]]);
  // an older one doesn't take its place, and ships without a name are told apart by where they are
  assert.deepEqual(joinWeather(later, some), later);
  const ships = reportsIn("BBXX SHIP 24121 99542 10071 41298 63120 10087= SHIP 24121 99552 10071 41298 63120 10087=", NOW);
  assert.equal(joinWeather([], ships).length, 2);
});

test("countries by number", () => {
  assert.deepEqual(["10999", "12001", "03999", "71001"].map(stationCountry), ["Germany", "Poland", "Ireland", "Canada"]);
  assert.equal(stationCountry("26001"), null);
});
