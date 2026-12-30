// What the RTL-SDR worker is put through in rtlsdr-worker.test.ts: everything the app asks of it, and the ways a stick
// fails. `part` starts a new part of the record.
import assert from "node:assert/strict";

import type { ListenSettings, ScanSettings, ToRadio } from "../radio/protocol.ts";
import { FakeRtlSdr, type Multiplex, type OnAir } from "./fake-rtlsdr.ts";
import type { WorkerHost } from "./worker-host.ts";

const settings = (s: Partial<ScanSettings>): ScanSettings => ({ loMhz: 88, hiMhz: 112, binHz: 100_000, hackrf: { lna: 24, vga: 16, amp: false, auto: true }, rtlGain: null, ...s }) as ScanSettings;
const listening = (s: Partial<ListenSettings>): ListenSettings => ({ mode: "wfm", bandwidthHz: 200e3, squelch: "off", squelchDb: -60, ...s });

/** A band with a loud stretch that clips at 30 dB, a loud channel beside quiet ones, and a floor under everything. */
function loudness(hz: number): number {
  const mhz = hz / 1e6;
  if (mhz > 95 && mhz < 99) return 110;
  if (mhz > 105 && mhz < 107) return 30;
  if (mhz > 170 && mhz < 180) return 400;
  return 3;
}

export async function rtlSdrScript(h: WorkerHost, onAir: OnAir[], multiplex: Multiplex, part: (name: string) => void) {
  const { clock } = h;
  const stick = new FakeRtlSdr(clock);
  stick.loudness = loudness;
  stick.onAir = onAir;
  h.plug(stick);
  const open = { type: "open", vendorId: stick.vendorId, productId: stick.productId, serial: stick.serialNumber } as ToRadio;
  const row = () => h.post("row", 60_000, (m) => !m.partial);
  const capture = (id: number, centerHz: number, sampleRate: number, seconds: number, more = {}) => h.send({ type: "capture", id, centerHz, sampleRate, seconds, ...more } as ToRadio);

  part("open, while another tab still holds the stick");
  stick.refuses = 2;
  h.send(open);
  await h.post("opened");

  part("sweep, automatic gain");
  h.send({ type: "scan", settings: settings({}) });
  for (let i = 0; i < 5; i++) await row();

  part("sweep, set gain");
  h.send({ type: "gains", hackrf: { lna: 24, vga: 16, amp: false, auto: true }, rtlGain: 19.7 } as ToRadio);
  await row();
  await row();

  part("sweep, focus and skipped bands");
  h.send({ type: "scan", settings: settings({ focusMhz: [[90, 93], [100, 108]] }) });
  await row();
  await row();
  h.send({ type: "scan", settings: settings({ skipMhz: [[94, 101]] }) });
  await row();
  h.send({ type: "scan", settings: settings({ loMhz: 86, hiMhz: 94, binHz: 20_000, skipMhz: [[80, 120]] }) });
  await row();

  part("out of its range, then hold");
  h.send({ type: "scan", settings: settings({ loMhz: 2400, hiMhz: 2500 }) });
  await clock.run(500);
  h.send({ type: "scan", settings: settings({}) });
  await clock.run(200);
  h.send({ type: "hold", on: true });
  await clock.run(500);

  part("captures: plain, in a loud place, too fast");
  capture(1, 91.05e6, 2_280_000, 0.3);
  await h.post("capture");
  capture(2, 175e6, 13e6 / 6, 0.2);
  await h.post("capture");
  capture(3, 91.05e6, 3_000_000, 0.3);
  capture(4, 100e6, 2_048_000, 0.2);
  await h.post("capture");
  h.send({ type: "hold", on: false });
  await clock.run(300);

  part("captures: narrow, pulses, an IQ recording");
  capture(5, 113.2e6, 125_000, 1.5, { narrow: true });
  await h.post("capture");
  capture(6, 1030e6, 2_400_000, 1, { pulses: true });
  await h.post("capture");
  capture(7, 106e6, 2_280_000, 2);
  await h.post("capture");
  await row();

  part("listening: FM, retuned within the band and out of it, narrow FM, squelch");
  h.send({ type: "listen", freqHz: 100.3e6, settings: listening({}), deemphasisUs: 50 });
  await clock.run(900);
  h.send({ type: "listen", freqHz: 100.5e6, settings: listening({}), deemphasisUs: 50 });
  await clock.run(400);
  h.send({ type: "listen", freqHz: 105.9e6, settings: listening({}), deemphasisUs: 50 });
  await clock.run(700);
  h.send({ type: "listen", freqHz: 145.5e6, settings: listening({ mode: "nfm", bandwidthHz: 12_500, squelch: "auto" }), deemphasisUs: 50 });
  await clock.run(600);
  h.send({ type: "listen", freqHz: 145.5e6, settings: listening({ mode: "nfm", bandwidthHz: 12_500, squelch: "level", squelchDb: -40 }), deemphasisUs: 50 });
  await clock.run(300);
  capture(8, 91.05e6, 2_280_000, 0.2);
  await clock.run(1200);

  part("listening: DAB, another station of it, and the end");
  h.send({ type: "listen", freqHz: 227.36e6, settings: listening({ mode: "dab" }), deemphasisUs: 50 });
  await clock.run(1500);
  h.send({ type: "listen", freqHz: 227.36e6, settings: listening({ mode: "dab", dabSid: "3202" }), deemphasisUs: 50 });
  await clock.run(700);
  h.send({ type: "stopListen" });
  await clock.run(400);

  part("sessions, each in the place of the one before");
  h.send({ type: "track", freqHz: 1090e6, around: null });
  await clock.run(1800);
  h.send({ type: "sense", freqHz: 433.92e6 } as ToRadio);
  await clock.run(1300);
  h.send({ type: "sense", freqHz: 868.3e6 } as ToRadio);
  await clock.run(700);
  h.send({ type: "aprs", freqHz: 144.8e6, around: null } as ToRadio);
  await clock.run(3200);
  capture(9, 91.05e6, 2_280_000, 0.2);
  await clock.run(1500);
  h.send({ type: "stopAis" }); // another kind's stop
  await clock.run(300);
  h.send({ type: "dmr", freqHz: 439.5e6 });
  await clock.run(1400);
  h.send({ type: "sonde", freqHz: 403e6 } as ToRadio);
  await clock.run(1400);
  h.send({ type: "vdl2", channels: [136.725e6, 136.775e6, 136.825e6, 136.875e6, 136.975e6] });
  await clock.run(1400);
  h.send({ type: "acars", freqHz: 131.125e6 });
  await clock.run(1400);
  h.send({ type: "ais", freqHz: 162e6, around: null });
  await clock.run(2600);
  h.send({ type: "stopAis" });
  await row();

  part("a sweep that stalls, a short read, a buffer not ready");
  stick.faults = ["hang"];
  await row();
  stick.faults = ["short", "zeros", "zeros", "zeros"];
  await row();
  stick.faults = ["stall", "stall"];
  await row();

  part("a capture that stalls twice, one whose transfers fail");
  capture(10, 91.05e6, 2_280_000, 0.5);
  await clock.run(300);
  stick.faults = ["hang"];
  await clock.run(3400);
  stick.faults = ["hang"];
  await h.post("captureFailed");
  await row(); // which stalls first: the stick was left as it was
  capture(11, 91.05e6, 2_280_000, 0.5);
  await clock.run(250);
  stick.faults = ["stall", "fail"];
  await h.post("capture");

  part("a session that stalls and goes on, then ends with an error");
  h.send({ type: "ais", freqHz: 162e6, around: null });
  await clock.run(1500);
  stick.faults = ["hang"];
  await clock.run(6500);
  stick.faults = ["babble"];
  await clock.run(120);
  stick.faults = ["babble", "babble"];
  await clock.run(3000);

  part("listening that fails for good");
  h.send({ type: "listen", freqHz: 100.3e6, settings: listening({}), deemphasisUs: 50 });
  await clock.run(700);
  // what is queued, then the first read after the stick is opened again
  stick.faults = ["fail", "fail", "fail", "fail", "fail"];
  await clock.run(2000);
  await row();

  part("a sweep that keeps failing: longer and longer pauses");
  stick.faults = Array.from({ length: 5 }, () => "fail");
  await clock.run(9000);
  await row();

  part("a stick gone for good, then back");
  stick.faults = ["hang"];
  stick.refuses = 99;
  await clock.run(130_000);
  stick.refuses = 0;
  h.send({ type: "scan", settings: settings({}) });
  await row();

  part("a stop in the middle of listening, a decoder and the sweep");
  h.send({ type: "listen", freqHz: 100.3e6, settings: listening({}), deemphasisUs: 50 });
  await clock.run(400);
  h.send({ type: "stop" });
  await clock.run(400);
  h.send({ type: "aprs", freqHz: 144.8e6, around: null });
  await clock.run(400);
  h.send({ type: "stop" });
  await clock.run(400);
  h.send({ type: "scan", settings: settings({}) });
  await clock.run(130);
  h.send({ type: "stop" });
  await clock.run(100);
  h.send({ type: "scan", settings: settings({}) });
  await row();

  part("a stop with captures waiting");
  capture(12, 91.05e6, 2_280_000, 0.5);
  capture(13, 91.05e6, 2_280_000, 0.5);
  capture(14, 91.05e6, 2_280_000, 0.5);
  await clock.run(200);
  h.send({ type: "stop" });
  await clock.run(1500);
  h.send({ type: "scan", settings: settings({ rtlGain: 28 }) });
  await row();
  await clock.run(80);
  h.send({ type: "close" });
  await h.post("closed");

  part("a Blog V4, listening before any sweep");
  const v4 = new FakeRtlSdr(clock, true);
  v4.loudness = loudness;
  h.plug(v4);
  h.send({ ...open, nth: 0 } as ToRadio);
  await h.post("opened");
  h.send({ type: "listen", freqHz: 120.5e6, settings: listening({ mode: "am", bandwidthHz: 8000 }), deemphasisUs: 50 });
  await clock.run(900);
  h.send({ type: "close" });
  await h.post("closed");

  part("a Blog V4: antenna power on while it sweeps across its upconverter's edge, through a stall, then off");
  const BIAS = 1;
  h.send({ ...open, nth: 0 } as ToRadio);
  await h.post("opened");
  assert.equal(v4.gpio & BIAS, 0, "off when it opens");
  h.send({ type: "scan", settings: settings({ loMhz: 20, hiMhz: 40 }) });
  await row();
  h.send({ type: "antennaPower", on: true });
  assert.equal((await h.post("antennaPower")).on, true);
  await row();
  assert.equal(v4.gpio & BIAS, BIAS, "kept while tuning crosses 28.8 MHz");
  v4.faults = ["hang"];
  await row();
  assert.equal(v4.gpio & BIAS, BIAS, "kept through reopening");
  h.send({ type: "antennaPower", on: false });
  assert.equal((await h.post("antennaPower")).on, false);
  assert.equal(v4.gpio & BIAS, 0);
  h.send({ type: "close" });
  await h.post("closed");

  part("DVB-T by the stick's own demodulator: a channel, one with nothing on it, and the sweep again");
  const tv = new FakeRtlSdr(clock);
  tv.loudness = loudness;
  tv.multiplex = multiplex;
  h.plug(tv);
  h.send({ ...open, nth: 0 } as ToRadio);
  await h.post("opened");
  h.send({ type: "scan", settings: settings({}) });
  await row();
  const dvbt = (id: number, centerHz: number, widthHz: number) => h.send({ type: "capture", id, centerHz, sampleRate: (widthHz * 8) / 7, seconds: 1, dvbtHz: widthHz } as ToRadio);
  dvbt(15, multiplex.centerHz, multiplex.widthHz);
  assert.deepEqual((await h.post("capture")).dvbt?.tps, multiplex.tps);
  dvbt(16, multiplex.centerHz + 8e6, multiplex.widthHz);
  assert.equal((await h.post("capture")).dvbt?.tps, null);
  // of another width
  dvbt(17, multiplex.centerHz, 7e6);
  assert.equal((await h.post("capture")).dvbt?.tps, null);
  await row();

  part("watching it, another programme, and the end");
  const watch = (service: number | null, freqHz = multiplex.centerHz) => h.send({ type: "watch", system: "dvbt", freqHz, widthHz: multiplex.widthHz, service });
  watch(null);
  const { status } = await h.post("tvStatus", 5000, (m) => m.status.services.length > 0);
  assert.ok(status.good > 500 && status.blocks === status.good, `${status.good} of ${status.blocks}`);
  watch(status.services[0].id);
  await clock.run(1500);
  h.send({ type: "stopWatch" });
  await row();

  part("watching where there is nothing, and what goes off the air");
  watch(null, 500e6);
  assert.equal((await h.post("watching")).freqHz, null);
  await row();
  watch(null);
  await clock.run(3000);
  tv.multiplex = null;
  assert.equal((await h.post("watching", 60_000, (m) => m.freqHz === null)).freqHz, null);
  await row();
  h.send({ type: "close" });
  await h.post("closed");

  part("the last seconds of a session, and none without one");
  const kept = new FakeRtlSdr(clock);
  kept.loudness = loudness;
  h.plug(kept);
  h.send({ ...open, nth: 0 } as ToRadio);
  await h.post("opened");
  h.send({ type: "scan", settings: settings({}) });
  await row();
  // answered at once: the samples are there or they aren't
  const last = (id: number) => {
    h.send({ type: "keepLast", id, bytes: 1e6 });
    return h.posts.at(-1)!;
  };
  assert.equal(last(90).type, "captureFailed");
  h.send({ type: "listen", freqHz: 98.3e6, settings: listening({}), deemphasisUs: 50 });
  await h.post("listening");
  await clock.run(1500);
  const got = last(91);
  assert.ok(got.type === "capture" && got.id === 91 && got.cs8.byteLength === 1e6);
  h.send({ type: "stopListen" });
  await row();
  assert.equal(last(92).type, "captureFailed");
  h.send({ type: "close" });
  await h.post("closed");
}
