// node --experimental-strip-types --test src/rtl2832-dvbt.test.ts
// DVB-T by the demodulator of an RTL-SDR stick (radio/rtl2832-dvbt.ts), on a made-up stick: what its registers hold once
// it is set up, and what recognition makes of what it gives. How the worker uses it is in rtlsdr-worker.test.ts.
import assert from "node:assert/strict";
import { test } from "node:test";

import { RTLSDR_RADIO } from "./radio/rtlsdr-tuner.ts";
import { FakeRtlSdr } from "./testing/fake-rtlsdr.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

test("the stick's demodulator is set up for the width of the channel, and says how well it receives", { skip: noWasm }, async () => {
  const host = new WorkerHost();
  const dsp = await import("./dsp/pkg/sdretriever_dsp.js");
  await dsp.default();
  const { multiplex } = await import("./testing/rtlsdr-on-air.ts");
  host.clock.install();
  /** What `p` comes to, on the made-up clock. */
  const done = async <T>(p: Promise<T>): Promise<T> => {
    let over = false;
    const end = () => (over = true);
    p.then(end, end);
    assert.ok(await host.clock.run(60_000, () => over), "it hangs");
    return p;
  };
  const stick = new FakeRtlSdr(host.clock);
  await done(stick.open());
  const { dvbt } = await done(RTLSDR_RADIO.open(stick as unknown as USBDevice));
  assert.ok(dvbt);
  const reg = (at: number, n: number) => Array.from({ length: n }, (_, i) => (stick.demod.get(at + i) ?? 0).toString(16).padStart(2, "0")).join("");
  const m = multiplex(dsp);

  assert.equal(await done(dvbt.tune(m.centerHz, m.widthHz)), false, "nothing on the air");
  assert.equal(await done(dvbt.signal()), null);
  stick.multiplex = m;
  assert.equal(await done(dvbt.tune(m.centerHz, m.widthHz)), true);
  const s = await done(dvbt.signal());
  assert.deepEqual(s?.tps, m.tps);
  assert.ok(Math.abs(s!.cnrDb! - 22.2) < 0.05, `${s!.cnrDb}`);
  // 4.57 MHz below 28.8, the filter's ends, 64 MHz against seven crystals; samples no longer passed on
  assert.deepEqual([reg(0x119, 3), reg(0x11c, 2), reg(0x13a, 2), reg(0x019, 1), reg(0x061, 1), reg(0x112, 1)], ["3" + (2 ** 22 - Math.floor((4.57e6 * 2 ** 22) / 28.8e6)).toString(16).slice(1), "09f6", "19e0", "20", "e0", "39"]);

  for (const mhz of [6, 7]) {
    stick.multiplex = { ...m, centerHz: 191.5e6, widthHz: mhz * 1e6 };
    assert.equal(await done(dvbt.tune(191.5e6, mhz * 1e6)), true, `${mhz} MHz`);
  }
  await assert.rejects(dvbt.tune(m.centerHz, 5e6), /5 MHz/);
});

test("a stretch of transport stream is recognised as the multiplex it came from", { skip: noWasm }, async () => {
  const dsp = await import("./dsp/pkg/sdretriever_dsp.js");
  await dsp.default();
  const { multiplex } = await import("./testing/rtlsdr-on-air.ts");
  const { stream, tps, centerHz, widthHz } = multiplex(dsp);
  const id = new dsp.Identifier();
  type Found = { key: string; channel_hz: number; classification: { class: string; confidence: number; evidence: { key: string }[] }; dvbt: { data: { ts: { services: { name: string }[] } } } };
  const [a, b] = id.identify_packets(stream.subarray(1000), Uint8Array.from(tps), 1.5, centerHz, widthHz, Float64Array.of(3e6, 2e6), ["e1", "e2"]) as Found[];
  assert.deepEqual([a.key, b.key, a.channel_hz, a.classification.class], ["e1", "e2", centerHz, "dvbt"]);
  assert.deepEqual(a.classification.evidence.map((e) => e.key), ["dvbt_demodulator", "dvbt_packets"]);
  assert.equal(b.dvbt.data.ts.services.length, 3);
  assert.ok(b.dvbt.data.ts.services.every((s) => s.name));
});
