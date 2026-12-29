// node --experimental-strip-types --test src/tv.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { FrameOrder } from "./radio/frame-order.ts";
import type { AtscReport, DtmbReport, Dvbt2Report, DvbtReport, TsService } from "./radio/protocol.ts";
import { channelNumber, isRadio, mergeAtsc, mergeDtmb, mergeDvbt, mergeDvbt2, multiplexOf, videoCodec, watchable } from "./tv.ts";

const service = (id: number, name: string | null, streams: string[], now: string | null = null, kind: number | null = null): TsService => ({
  id, name, provider: null, kind, streams, now, scrambled: false,
});

const look = (services: TsService[], network_name: string | null = null): Dvbt2Report => ({
  p1: [], preamble: "T2-SISO", fft: "32K", guards: null, mixed: false, frame_ms: 74.1, bandwidth_mhz: 8, seconds: 0.5, l1: null,
  data: {
    plps: [{ id: 0, blocks: 32, good: 32, packets: 680, bad_packets: 0 }],
    ts: { ts_id: 0x0f01, original_network_id: null, network_id: null, network_name, services, utc: null, packets: 680, errors: 0 },
    frames: 1,
  },
});

test("names heard once stay when a later look misses the SDT", () => {
  const first = look([service(0x101, "Demo 1 HD", ["HEVC", "E-AC-3"], "Evening news"), service(0x102, null, ["HEVC"])], "Demo T2");
  const second = look([service(0x101, null, ["HEVC", "E-AC-3"], "Weather"), service(0x102, "Demo 2 HD", []), service(0x104, null, ["AAC"])]);
  const merged = mergeDvbt2(first, second).data!.ts;
  assert.deepEqual(merged.services.map((s) => [s.id, s.name, s.now, s.streams.join("+")]), [
    [0x101, "Demo 1 HD", "Weather", "HEVC+E-AC-3"],
    [0x102, "Demo 2 HD", null, "HEVC"],
    [0x104, null, null, "AAC"],
  ]);
  assert.equal(merged.network_name, "Demo T2");
});

test("a look without data keeps the services read before", () => {
  const first = look([service(0x101, "Demo 1 HD", ["HEVC"])]);
  const merged = mergeDvbt2(first, { ...look([]), data: null });
  assert.equal(merged.data?.ts.services[0].name, "Demo 1 HD");
});

test("radio stations by their type or by having no picture", () => {
  assert.equal(isRadio(service(1, "R", ["AAC"])), true);
  assert.equal(isRadio(service(2, "R", [], null, 0x02)), true);
  assert.equal(isRadio(service(3, "T", ["H.264", "AAC"])), false);
  assert.equal(videoCodec(service(3, "T", ["AAC", "H.264"])), "H.264");
});

test("a DVB-T look without data keeps the services and the cell ID read before", () => {
  const dvbt = (services: TsService[] | null, cell_id: number | null): DvbtReport => ({
    mode: "8K", guard: "1/4", constellation: "64-QAM", alpha: null, code_rate: "2/3", code_rate_lp: null, cell_id, bitrate_mbps: 19.9,
    frames: 4, bandwidth_mhz: 8, seconds: 0.5,
    data: services && { symbols: 20, packets: 280, bad_packets: 0, ts: { ...look([]).data!.ts, services } },
  });
  const first = mergeDvbt(undefined, dvbt([service(0x301, "Demo One", ["H.264", "MPEG audio"])], 0x0e21));
  const merged = mergeDvbt(mergeDvbt(first, dvbt(null, null)), dvbt([service(0x301, null, ["H.264"]), service(0x302, "Demo Kids", ["H.264"])], null));
  assert.equal(merged.cell_id, 0x0e21);
  assert.deepEqual(merged.data?.ts.services.map((s) => s.name), ["Demo One", "Demo Kids"]);
});

test("an ATSC look keeps the names read before, and gives the channels their numbers when the table comes", () => {
  const atsc = (services: TsService[] | null): AtscReport => ({
    fields: 20, sync_quality: 0.99, pilot_db: 27, pilot_offset_hz: 0, seconds: 0.5,
    data: services && { fields: 20, packets: 6000, bad_packets: 0, mer_db: 28, ts: { ...look([]).data!.ts, services } },
  });
  // the first look caught the streams, not the names; a result from before the data was read has none at all
  const { data: _, ...older } = atsc(null);
  const first = mergeAtsc(older, atsc([service(3, null, ["MPEG-2", "AC-3"])]));
  const named = mergeAtsc(first, atsc([{ ...service(3, "DEMO-HD", []), lcn: 97, minor: 1 }]));
  const merged = mergeAtsc(named, atsc(null));
  assert.deepEqual(merged.data?.ts.services.map((s) => [channelNumber(s), s.name, s.streams[0]]), [["97.1", "DEMO-HD", "MPEG-2"]]);
  assert.deepEqual([7, 0, null].map((lcn) => channelNumber({ ...service(0x101, "Demo 1 HD", ["HEVC"]), lcn })), ["7", null, null]);
});

test("a DTMB look keeps the names read before, and tells how to watch it", () => {
  const dtmb = (services: TsService[] | null): DtmbReport => ({
    header: 945, frames: 800, sync_quality: 0.98, bandwidth_mhz: 8, seconds: 0.5,
    data: services && {
      carriers: 1, constellation: "16-QAM", code_rate: "0.8", interleaver: 510, mer_db: 24, bitrate_mbps: 20.8, packets: 2400, bad_packets: 0,
      ts: { ...look([]).data!.ts, services },
    },
  });
  const { data: _, ...older } = dtmb(null);
  assert.deepEqual(multiplexOf({ dtmb: older }), { system: "dtmb", widthHz: 8e6, ts: undefined });
  const first = mergeDtmb(older, dtmb([service(7, "Demo 7", [])]));
  const merged = mergeDtmb(mergeDtmb(first, dtmb([service(7, null, ["AVS", "MPEG audio"])])), dtmb(null));
  const [s] = multiplexOf({ dtmb: merged })!.ts!.services;
  assert.deepEqual([s.name, videoCodec(s), watchable(s)], ["Demo 7", "AVS", true]);
  assert.equal(multiplexOf({}), null);
});

test("a programme can be watched when it has a picture and is not scrambled", () => {
  assert.equal(watchable(service(0x101, "Demo 1 HD", ["HEVC", "E-AC-3"])), true);
  assert.equal(watchable({ ...service(0x102, "Demo Pay", ["HEVC"]), scrambled: true }), false);
  assert.equal(watchable(service(0x104, "Demo Radio", ["AAC"], null, 0x02)), false);
  // before its PMT came there is nothing to show
  assert.equal(watchable(service(0x105, "Demo 3", [])), false);
});

test("frames decoded out of turn are handed on in order, a lost one keeping its place", () => {
  const o = new FrameOrder<string>();
  assert.deepEqual(o.done(1, "b"), []);
  assert.deepEqual(o.done(2, null), []);
  assert.equal(o.held, 2);
  assert.deepEqual(o.done(0, "a"), ["a", "b", null]);
  assert.deepEqual(o.done(4, "e"), []);
  assert.deepEqual(o.done(3, "d"), ["d", "e"]);
  // one that comes back after its turn went by is not handed on twice
  assert.deepEqual(o.done(3, "d"), []);
  assert.equal(o.held, 0);
});
