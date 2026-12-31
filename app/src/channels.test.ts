// node --experimental-strip-types --test src/channels.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { channelAt, channelsOf, stepChannel } from "./channels.ts";
import type { Identity } from "./inventory.ts";
import type { Dvbt2Report, TsService, TsSummary } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";

const service = (id: number, name: string | null, streams: string[], more: Partial<TsService> = {}): TsService => ({
  id, name, provider: "Demo", kind: 0x1f, streams, now: null, scrambled: false, ...more,
});

const ts = (ts_id: number | null, services: TsService[]): TsSummary => ({
  ts_id, original_network_id: 0x3e80, network_id: 0x3e80, network_name: "Demo T2", services, utc: null, packets: 680, errors: 0,
});

const t2 = (summary: TsSummary): Dvbt2Report => ({
  p1: [], preamble: "T2-SISO", fft: "32K", guards: null, mixed: false, frame_ms: 74.1, bandwidth_mhz: 8, seconds: 0.5, l1: null,
  data: { plps: [], ts: summary, frames: 1 },
});

/** A multiplex the sweep found on `hz`, `db` over the noise, and what recognition read of it. */
const mux = (key: string, hz: number, db: number, identity: Partial<Identity>): Entry =>
  ({ key, radio: "hackrf", s: { freq: hz, freq_lo: hz - 3.9e6, freq_hi: hz + 3.9e6, peak_db: db }, hint: null, family: "tv", identity: { freqHz: hz, ...identity }, isNew: false, spur: false }) as unknown as Entry;

const demo = () => [
  // the same transport stream from a weaker transmitter, and a second one with a programme of its own
  mux("b", 626e6, 22, { dvbt2: t2(ts(0x0f01, [service(0x101, "Demo 1 HD", ["HEVC"])])) }),
  mux("c", 626e6 + 1, 22, { dvbt2: t2(ts(0x0f02, [service(0x201, "Demo Mobile", ["HEVC"])])) }),
  mux("a", 554e6, 30, {
    dvbt2: t2(
      ts(0x0f01, [
        service(0x102, "Demo 2 HD", ["HEVC", "E-AC-3"]),
        service(0x101, "Demo 1 HD", ["HEVC", "E-AC-3"]),
        service(0x103, "Demo Pay", ["HEVC"], { scrambled: true }),
        service(0x104, "Demo Radio", ["AAC"], { kind: 0x02 }),
        service(0x105, null, ["HEVC"]),
      ]),
    ),
  }),
  mux("d", 666e6, 20, { dvbt: { bandwidth_mhz: 7, data: { ts: ts(0x0e01, [service(0x301, "Demo One", ["H.264"], { kind: 0x19 })]) } } as unknown as Identity["dvbt"] }),
  // read before the data of DTMB was: nothing in it to list
  mux("e", 690e6, 20, { dtmb: { bandwidth_mhz: 8 } as unknown as Identity["dtmb"] }),
];

test("the channels of every multiplex, a programme heard twice once, from the stronger transmitter", () => {
  const list = channelsOf(demo()).filter((c) => !c.radio);
  assert.deepEqual(
    list.map((c) => [c.service.name, c.entry.key, c.live]),
    [
      ["Demo 1 HD", "a", true],
      ["Demo 2 HD", "a", true],
      ["Demo Pay", "a", false],
      ["Demo Mobile", "c", true],
      ["Demo One", "d", true],
    ],
  );
  assert.deepEqual(list.map((c) => [c.system, c.widthHz / 1e6]), [...Array(4).fill(["dvbt2", 8]), ["dvbt", 7]]);
});

test("radio stations have their own place among them, and the keys step through them alone", () => {
  const radio = (id: number, name: string, streams: string[], more: Partial<TsService> = {}) => service(id, name, streams, { kind: 0x02, ...more });
  const list = channelsOf([
    mux("a", 554e6, 30, { dvbt2: t2(ts(1, [service(1, "Demo 1 HD", ["HEVC"]), radio(2, "Demo Radio", ["AAC"]), radio(3, "Demo Coded", ["AAC"], { scrambled: true }), radio(4, "Demo Unread", [])])) }),
    mux("b", 626e6, 22, { dvbt2: t2(ts(2, [radio(5, "Demo Jazz", ["MPEG audio"])])) }),
  ]);
  assert.deepEqual(list.map((c) => [c.service.name, c.radio, c.live]), [
    ["Demo 1 HD", false, true],
    ["Demo Radio", true, true],
    ["Demo Coded", true, false],
    ["Demo Unread", true, false],
    ["Demo Jazz", true, true],
  ]);
  assert.equal(stepChannel(list, 554e6, 2, 1)?.service.name, "Demo Jazz");
  assert.equal(stepChannel(list, 626e6, 5, 1)?.service.name, "Demo Radio");
  assert.equal(stepChannel(list, 554e6, 1, 1)?.service.name, "Demo 1 HD");
});

test("the numbers from the air put the channels in order, across multiplexes", () => {
  const numbered = (id: number, name: string, lcn: number | null, minor?: number) => service(id, name, ["H.264"], { lcn, minor });
  const list = channelsOf([
    mux("a", 554e6, 30, { dvbt2: t2(ts(1, [numbered(1, "Nine", 9), numbered(2, "None", null), numbered(3, "Two", 2), numbered(4, "Hidden", 0)])) }),
    mux("b", 626e6, 22, { dvbt2: t2(ts(2, [numbered(1, "One", 1), numbered(2, "Two, elsewhere", 2), numbered(3, "Ten", 10, 2), numbered(4, "Ten, first", 10, 1)])) }),
  ]);
  assert.deepEqual(list.map((c) => c.service.name), ["One", "Two", "Two, elsewhere", "Nine", "Ten, first", "Ten", "None", "Hidden"]);
  assert.equal(stepChannel(list, 626e6, 1, 1)?.service.name, "Two");
});

test("a multiplex that sends no names lists what can be watched, tuned where the store says", () => {
  const list = channelsOf([mux("a", 653e6, 30, { dvbt2: t2(ts(null, [service(1, null, ["MPEG-2"]), service(2, null, ["AAC"]), service(3, null, ["AVS"], { scrambled: true })])) })], () => 654e6);
  assert.deepEqual(list.map((c) => [c.service.id, c.live, c.hz]), [[1, true, 654e6]]);
});

test("the channel keys step through those that can be watched, round the ends, from one multiplex to the next", () => {
  const list = channelsOf(demo());
  const name = (c: ReturnType<typeof stepChannel>) => c?.service.name;
  assert.equal(name(stepChannel(list, 554e6, 0x102, 1)), "Demo Mobile");
  assert.equal(name(stepChannel(list, 626e6, 0x201, 1)), "Demo One");
  assert.equal(name(stepChannel(list, 666e6, 0x301, 1)), "Demo 1 HD");
  assert.equal(name(stepChannel(list, 554e6, 0x101, -1)), "Demo One");
  // from a programme that is not in the list, the first or the last
  assert.equal(name(stepChannel(list, 554e6, 0x103, 1)), "Demo 1 HD");
  assert.equal(name(stepChannel(list, 554e6, null, -1)), "Demo One");
  assert.equal(channelAt(list, 626e6 + 1, 0x201)?.entry.key, "c");
  assert.equal(stepChannel([], 554e6, 0x101, 1), null);
});

test("without the transport stream's id a programme is told apart by its multiplex", () => {
  const list = channelsOf([
    mux("a", 554e6, 30, { dvbt2: t2(ts(null, [service(0x101, "Demo 1 HD", ["HEVC"])])) }),
    mux("b", 626e6, 22, { dvbt2: t2(ts(null, [service(0x101, "Demo 1 HD", ["HEVC"])])) }),
  ]);
  assert.deepEqual(list.map((c) => c.entry.key), ["a", "b"]);
});
