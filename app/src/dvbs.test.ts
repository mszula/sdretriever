// node --experimental-strip-types --test src/dvbs.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { channelAt, channelsOf } from "./channels.ts";
import { dvbsCapture, dvbsFeature, dvbsRate, isDvbs, mayBeDvbs, SLOW_MAX_HZ } from "./dvbs.ts";
import type { DvbsReport, TsService, TsSummary } from "./radio/protocol.ts";
import { RADIOS } from "./radio/radios.ts";
import type { Entry } from "./signals.ts";
import { dvbsWidth, mergeDvbs, multiplexOf } from "./tv.ts";

const service = (id: number, name: string | null): TsService => ({ id, name, provider: null, kind: 0x19, streams: ["H.264", "MPEG audio"], now: null, scrambled: false });
const ts = (services: TsService[], network_name: string | null = null): TsSummary => ({ ts_id: 1, original_network_id: null, network_id: null, network_name, services, utc: null, packets: 200, errors: 0 });
const carrier = (more: Partial<DvbsReport> = {}): DvbsReport =>
  ({ system: "DVB-S2", symbol_rate: 333_000, roll_off: 0.25, modulation: "QPSK", code_rate: "3/4", mer_db: 11, good: 20, bad: 0, ts: ts([service(1, "Demo ATV")]), ...more });
const entry = (key: string, hz: number, dvbs: DvbsReport): Entry =>
  ({ key, radio: "hackrf", s: { freq: hz + 40e3, freq_lo: hz - 180e3, freq_hi: hz + 210e3, peak_db: 20 }, hint: null, family: "tv", identity: { freqHz: hz, class: "dvbs2", dvbs }, isNew: false, spur: false }) as unknown as Entry;

test("a carrier is watched at its symbol rate, on its own frequency and not a TV channel's", () => {
  const mux = multiplexOf({ dvbs: carrier() });
  assert.equal(mux?.system, "dvbs:333000");
  assert.ok(isDvbs(mux!.system) && !isDvbs("dvbt2"));
  assert.equal(mux?.widthHz, 416_250);
  assert.equal(dvbsWidth(carrier({ roll_off: undefined })), 333_000 * 1.35);
  // two amateurs next to each other, inside what one TV channel would take
  const list = channelsOf([entry("a", 746.2e6, carrier()), entry("b", 746.7e6, carrier({ ts: { ...ts([service(1, "Demo Two")]), ts_id: 2 } }))], () => 746e6);
  assert.deepEqual(list.map((c) => [c.service.name, c.hz]), [["Demo ATV", 746.2e6], ["Demo Two", 746.7e6]]);
  assert.equal(channelAt(list, 746.7e6, 1)?.service.name, "Demo Two");
});

test("a radio that streams 2.4 MS/s shows the narrow ones, the rest need one for television", () => {
  assert.equal(dvbsFeature(1.875e6), "dvbs");
  assert.equal(dvbsFeature(2.7e6), "tv");
  assert.deepEqual([416e3, 1.875e6, 2.7e6, 6.75e6, 14e6].map(dvbsRate), [2.4e6, 2.4e6, 4e6, 10e6, 20e6]);
  for (const kind of ["hackrf", "rtlsdr", "airspy", "recording"] as const) assert.ok(RADIOS[kind].features.has("dvbs"), kind);
});

test("a capture holds the whole carrier, and lasts for as long as it takes to be named", () => {
  const stick = { sampleRate: 2.28e6, seconds: 1.5 };
  assert.deepEqual(dvbsCapture(1.25e6, stick), stick);
  assert.deepEqual(dvbsCapture(2.7e6, stick), { sampleRate: 8e6, seconds: 1 });
  assert.deepEqual(dvbsCapture(13.5e6, stick), { sampleRate: 20e6, seconds: 0.5 });
});

test("a stick spends a capture on a steady carrier only where such television is likely", () => {
  const at = (mhz: number, widthHz = 1.35e6, kind = "continuous") => mayBeDvbs({ freq: mhz * 1e6, freq_lo: mhz * 1e6 - widthHz / 2, freq_hi: mhz * 1e6 + widthHz / 2, kind } as Parameters<typeof mayBeDvbs>[0]);
  assert.ok([437, 745, 1255, 1700, 2395].every((mhz) => at(mhz)));
  assert.ok(!at(98) && !at(600) && !at(1255, SLOW_MAX_HZ + 1e5) && !at(1255, 1.35e6, "bursts"));
});

test("names heard once stay, unless another transmitter took the frequency", () => {
  const named = carrier({ ts: ts([service(1, "Demo ATV")], "Demo net") });
  const again = mergeDvbs(named, carrier({ roll_off: undefined, ts: ts([service(1, null)]) }));
  assert.deepEqual([again.ts?.services[0].name, again.ts?.network_name, again.roll_off], ["Demo ATV", "Demo net", 0.25]);
  assert.equal(mergeDvbs(named, carrier({ ts: undefined })).ts?.services[0].name, "Demo ATV");
  assert.equal(mergeDvbs(named, carrier({ symbol_rate: 250_000, ts: undefined })).ts, undefined);
  assert.equal(mergeDvbs(named, carrier({ system: "DVB-S", ts: undefined })).ts, undefined);
});
