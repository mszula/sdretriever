// What the HackRF worker is put through in hackrf-worker.test.ts: everything the app asks of it, and the ways a radio
// fails. `part` starts a new part of the record.
import assert from "node:assert/strict";

import type { HackrfGains, ListenSettings, ScanSettings, ToRadio } from "../radio/protocol.ts";
import { WPAN_HZ } from "../zigbee.ts";
import { FakeHackRf, type OnAir } from "./fake-hackrf.ts";
import type { WorkerHost } from "./worker-host.ts";

const AUTO: HackrfGains = { lna: 24, vga: 16, amp: false, auto: true };
const settings = (s: Partial<ScanSettings>): ScanSettings => ({ loMhz: 80, hiMhz: 1080, binHz: 100_000, hackrf: AUTO, rtlGain: null, ...s });
const byHand = (lna: number, vga: number, amp = false): HackrfGains => ({ lna, vga, amp, auto: false });
const listening = (s: Partial<ListenSettings>): ListenSettings => ({ mode: "wfm", bandwidthHz: 200e3, squelch: "off", squelchDb: -60, ...s });

/** How loud it is where, at 52 dB: MHz from, to, RMS. */
const LOUD: [number, number, number][] = [
  [90, 110, 60], // clips in the sweep, a little
  [240, 260, 6],
  [470, 490, 200],
  [780, 820, 700], // two steps side by side that need the third lower gain
  [2400, 2500, 0.8],
  [5400, 5600, 0.2], // the quietest: no gain is enough
];
const loudness = (hz: number) => LOUD.find(([lo, hi]) => hz >= lo * 1e6 && hz < hi * 1e6)?.[2] ?? 1.6;

export async function hackRfScript(h: WorkerHost, onAir: OnAir[], part: (name: string) => void) {
  const { clock } = h;
  const radio = new FakeHackRf(clock);
  radio.loudness = loudness;
  radio.onAir = onAir;
  radio.bursts = [
    { hz: 2437e6, afterMs: 60, rms: 600 }, // the probes for the gain miss them
    { hz: 5180e6, afterMs: 60, rms: 100_000 }, // clips whatever the gain
    { hz: 1300e6, afterMs: 280, rms: 600 },
    { hz: 1500e6, afterMs: 303, rms: 600 },
  ];
  const open = { type: "open", vendorId: radio.vendorId, productId: radio.productId, serial: radio.serialNumber } as ToRadio;
  const rows = async (n: number, ms = 60_000) => {
    for (let i = 0; i < n; i++) await h.post("row", ms, (m) => !m.partial);
  };
  const scan = (s: Partial<ScanSettings> = {}) => h.send({ type: "scan", settings: settings(s) });
  const gains = (hackrf: HackrfGains) => h.send({ type: "gains", hackrf, rtlGain: null });
  const hold = (on: boolean) => h.send({ type: "hold", on });
  let id = 0;
  const capture = (centerHz: number, sampleRate: number, seconds: number, more = {}) => h.send({ type: "capture", id: ++id, centerHz, sampleRate, seconds, ...more } as ToRadio);
  const captured = async (centerHz: number, sampleRate: number, seconds: number, more = {}) => {
    capture(centerHz, sampleRate, seconds, more);
    await h.post("capture");
  };
  const listen = (freqHz: number, s: Partial<ListenSettings> = {}) => h.send({ type: "listen", freqHz, settings: listening(s), deemphasisUs: 50 });
  /** Starts what `m` asks for and lets it run. */
  const session = async (m: ToRadio, ms: number) => {
    h.send(m);
    await clock.run(ms);
  };
  const around = null;

  part("asked before it is open");
  capture(433.92e6, 2_280_000, 0.1);
  capture(433.92e6, 125_000, 0.1, { narrow: true });
  capture(433.92e6, 2_400_000, 0.1, { pulses: true });
  listen(100.3e6);
  h.send({ type: "track", freqHz: 1090e6, around });
  h.send({ type: "sense", freqHz: 868.3e6 });
  h.send({ type: "aprs", freqHz: 144.8e6, around });
  h.send({ type: "dmr", freqHz: 439.5e6 });
  h.send({ type: "sonde", freqHz: 403e6, around });
  h.send({ type: "vdl2", channels: [136.975e6] });
  h.send({ type: "acars", freqHz: 131.625e6 });
  h.send({ type: "ais", freqHz: 162e6, around });
  scan();
  h.send({ type: "stop" });
  h.send({ type: "stopTrack" });
  hold(true);
  hold(false);
  await clock.run(200);

  part("open: not found, held by another tab for good, then for a while");
  h.send(open);
  await clock.run(100);
  h.plug(radio);
  radio.held = 6;
  h.send(open);
  await h.post("error");
  radio.held = 2;
  h.send(open);
  await h.post("opened");

  part("a capture before any sweep");
  await captured(433.92e6, 2_280_000, 0.3);
  await clock.run(100);

  part("sweep of the whole range, gain set by hand");
  scan({ loMhz: 1, hiMhz: 6000, hackrf: byHand(24, 16) });
  await rows(2);
  for (const vga of [18, 20, 24, 30]) gains(byHand(24, vga)); // a slider
  await rows(2);
  gains(byHand(32, 20, true));
  await clock.run(100);
  gains(byHand(16, 20, true));
  gains(byHand(16, 22, true));
  await rows(1);

  part("sweep, other ranges and bins, the same grid again");
  scan({ loMhz: 88.4, hiMhz: 107.6, binHz: 1_000_000, hackrf: byHand(16, 10) });
  await rows(3);
  scan({ loMhz: 430, hiMhz: 440, binHz: 5_000, hackrf: byHand(32, 20) });
  await rows(3);
  scan({ loMhz: 430, hiMhz: 440, binHz: 5_000, hackrf: byHand(32, 20) });
  await rows(2);
  scan({ loMhz: 7000, hiMhz: 8000, hackrf: byHand(32, 20) });
  await clock.run(100);

  part("automatic gain: a quiet band, one too loud, with the amplifier");
  scan({ loMhz: 2400, hiMhz: 2500 });
  await rows(5);
  scan({ loMhz: 780, hiMhz: 820 });
  await rows(4);
  scan({ loMhz: 2400, hiMhz: 2500, hackrf: { ...AUTO, amp: true } });
  await rows(4);

  part("automatic gain: loud steps at lower gains");
  scan();
  await rows(12);

  part("automatic gain: something loud begins, and ends");
  radio.loudness = (hz) => (hz >= 600e6 && hz < 620e6 ? 90 : loudness(hz));
  await rows(6);
  radio.loudness = (hz) => (hz > 700e6 ? loudness(hz) : 1.6);
  radio.slower = 12;
  await clock.run(75_000);
  radio.slower = 1;
  radio.loudness = loudness;
  await rows(4);

  part("automatic gain: a loud step that never comes");
  radio.missing.add(780);
  scan();
  await rows(2);
  await clock.run(3500);
  radio.missing.clear();
  scan();
  await rows(3);

  part("focus and skipped bands");
  scan({ focusMhz: [[433, 434.8], [868, 870], [95, 101]] });
  await rows(4);
  scan({ skipMhz: [[80, 200], [470, 700], [779, 851]] });
  await rows(4);
  scan({ skipMhz: [[80, 200], [470, 700]], hackrf: byHand(24, 20) });
  await rows(2);
  // 14 pieces, more than it takes, with gaps of all widths between them
  const pieces = [101, 161, 222, 262, 341, 382, 423, 521, 562, 603, 701, 742, 860, 941].map((mhz): [number, number] => [mhz, mhz + 1]);
  scan({ focusMhz: pieces, hackrf: byHand(24, 20) });
  await rows(2);
  scan({ focusMhz: pieces });
  await rows(5);
  scan({ focusMhz: [[2000, 2100]] });
  await rows(2);
  scan({ skipMhz: [[0, 6000]] });
  await rows(2);

  part("gains while it sweeps, by itself and by hand");
  scan();
  await rows(3);
  gains(byHand(24, 20));
  gains(AUTO);
  await rows(3);
  gains(byHand(24, 20));
  await rows(2);
  gains(AUTO);
  await clock.run(30); // over the loud steps
  gains({ ...AUTO, amp: true });
  await clock.run(30);
  gains(AUTO);
  await rows(3);

  part("a sweep whose transfers fail: one of them, then all");
  radio.faults = ["fail"];
  await rows(2);
  radio.faults = ["babble"];
  await rows(1);
  radio.faults = Array.from({ length: 6 }, () => "fail");
  await clock.run(1000);
  gains(AUTO);
  await rows(2);

  part("a sweep whose stream does not end when told to, and one that hangs");
  radio.loses = 1;
  scan({ skipMhz: [[200, 300]] });
  await rows(2);
  radio.faults = ["hang"];
  await clock.run(5000);
  scan();
  await rows(3);

  part("captures, each between two stretches of the sweep");
  await captured(433.92e6, 4_560_000, 0.3);
  await rows(1);
  await captured(98e6, 2_280_000, 0.2); // loud
  await captured(800e6, 20_000_000, 0.08); // very loud
  await captured(5500e6, 10_000_000, 0.1, { filterHz: 9e6 }); // very quiet
  await captured(3500e6, 20_000_000, 0.17, { filterHz: 20e6 });
  await captured(935.2e6, 13e6 / 6, 0.2);
  await rows(2);

  gains(byHand(24, 20, true));
  await captured(433.92e6, 2_280_000, 0.2);
  gains(AUTO);

  part("captures that clip: once more with less gain, and what is remembered of it");
  await captured(2437e6, 8_000_000, 0.3);
  await captured(2438e6, 8_000_000, 0.3);
  await captured(5180e6, 8_000_000, 0.2);
  await captured(5180e6, 8_000_000, 0.2);
  await captured(1300e6, 8_000_000, 0.3);
  await captured(1500e6, 8_000_000, 0.3);

  part("captures while recognition holds the sweep");
  hold(true);
  await clock.run(300);
  await captured(433.92e6, 4_560_000, 0.2);
  await clock.run(200);
  capture(868.3e6, 4_560_000, 0.2);
  capture(113.2e6, 125_000, 1.5, { narrow: true });
  capture(1030e6, 2_400_000, 1, { pulses: true });
  gains(byHand(24, 20));
  gains(AUTO);
  await h.post("capture", 60_000, (m) => m.id === id);
  await clock.run(100);
  hold(false);
  hold(true);
  await clock.run(200);
  hold(false);
  await rows(2);
  hold(true);
  await captured(433.92e6, 4_560_000, 0.1);
  hold(false);
  scan({ skipMhz: [[200, 300]] });
  await rows(2);

  part("captures: narrow, pulses, in a loud place and without the hold");
  await captured(98.3e6, 125_000, 0.5, { narrow: true });
  await captured(810e6, 2_400_000, 0.5, { pulses: true });
  await rows(1);

  part("captures that stall, whose transfers fail, whose stream does not end when told to");
  capture(433.92e6, 4_560_000, 0.5);
  await clock.run(80);
  radio.faults = ["hang"];
  await h.post("captureFailed");
  await rows(1);
  capture(433.92e6, 4_560_000, 0.5);
  await clock.run(250);
  radio.faults = ["fail"];
  await h.post("captureFailed");
  capture(433.92e6, 125_000, 0.5, { narrow: true });
  await clock.run(300);
  radio.faults = ["hang"];
  await h.post("captureFailed");
  for (const fault of ["stall", "hang"] as const) {
    capture(1030e6, 2_400_000, 0.5, { pulses: true });
    await clock.run(300);
    radio.faults = [fault];
    await h.post("captureFailed");
  }
  radio.loses = 3;
  await captured(433.92e6, 4_560_000, 0.1);
  radio.turnsDown = 1; // the sweep that starts again after it, which tries once more: the capture came out
  await captured(433.92e6, 4_560_000, 0.1);
  await rows(2);

  part("listening: FM, retuned within the band and out of it");
  listen(100.3e6);
  await clock.run(700);
  h.answer("rds.worker", { station: { pi: 0x1234, ps: "MADE UP" } });
  await clock.run(400);
  listen(100.5e6);
  await clock.run(400);
  listen(105.9e6);
  await clock.run(500);

  part("listening: narrow FM, squelch, AM, a capture meanwhile");
  listen(145.5e6, { mode: "nfm", bandwidthHz: 12_500, squelch: "auto" });
  await clock.run(500);
  listen(145.5e6, { mode: "nfm", bandwidthHz: 12_500, squelch: "level", squelchDb: -40 });
  await clock.run(300);
  capture(433.92e6, 2_280_000, 0.1);
  capture(433.92e6, 125_000, 0.1, { narrow: true });
  capture(433.92e6, 2_400_000, 0.1, { pulses: true });
  gains(byHand(24, 20));
  listen(120.5e6, { mode: "am", bandwidthHz: 8000 });
  listen(121.5e6, { mode: "am", bandwidthHz: 8000 }); // at once: both start
  await clock.run(700);
  gains(AUTO);

  part("listening: DAB, another station of it, and the end");
  listen(227.36e6, { mode: "dab" });
  await clock.run(1500);
  listen(227.36e6, { mode: "dab", dabSid: "3202" });
  await clock.run(700);
  h.send({ type: "stopTrack" }); // another kind's stop
  h.send({ type: "stopListen" });
  await rows(2);

  part("sessions, each in the place of the one before");
  await session({ type: "track", freqHz: 1090e6, around }, 1500);
  await session({ type: "aprs", freqHz: 144.8e6, around }, 3300);
  await session({ type: "dmr", freqHz: 439.5e6 }, 1700);
  await session({ type: "sonde", freqHz: 403e6, around }, 2300);
  await session({ type: "vdl2", channels: [136.725e6, 136.775e6, 136.825e6, 136.875e6, 136.975e6] }, 2300);
  await session({ type: "acars", freqHz: 131.625e6 }, 2500);
  await session({ type: "ais", freqHz: 162e6, around }, 2300);
  await session({ type: "sense", freqHz: 868.3e6 }, 700);
  h.answer("ism.worker", { events: [{ model: "Made up", at_s: 0.2, id: "7" }], seconds: 0.5 });
  await clock.run(100);

  part("sessions, each in the place of one of its kind");
  await session({ type: "sense", freqHz: 433.92e6 }, 400);
  await session({ type: "ais", freqHz: 162e6, around }, 500);
  await session({ type: "ais", freqHz: 162e6, around }, 500);
  await session({ type: "acars", freqHz: 131.625e6 }, 300);
  await session({ type: "acars", freqHz: 130.025e6 }, 300);
  await session({ type: "vdl2", channels: [136.65e6, 136.975e6] }, 300);
  await session({ type: "vdl2", channels: [136.975e6] }, 300);
  await session({ type: "sonde", freqHz: 403e6, around }, 300);
  await session({ type: "sonde", freqHz: 404e6, around }, 300);
  await session({ type: "dmr", freqHz: 439.5e6 }, 300);
  await session({ type: "dmr", freqHz: 439.6e6 }, 300);
  await session({ type: "aprs", freqHz: 144.8e6, around }, 300);
  await session({ type: "aprs", freqHz: 144.39e6, around }, 300);
  await session({ type: "track", freqHz: 1090e6, around }, 300);
  await session({ type: "track", freqHz: 1090e6, around }, 300);
  await session({ type: "sense", freqHz: 433.92e6 }, 300);
  listen(100.3e6);
  await clock.run(300);

  part("sessions stopped, and what the sweep comes back to");
  h.send({ type: "stopListen" });
  await rows(1);
  for (const [m, stop] of [
    [{ type: "track", freqHz: 1090e6, around }, "stopTrack"],
    [{ type: "sense", freqHz: 868.3e6 }, "stopSense"],
    [{ type: "aprs", freqHz: 144.8e6, around }, "stopAprs"],
    [{ type: "dmr", freqHz: 439.5e6 }, "stopDmr"],
    [{ type: "sonde", freqHz: 403e6, around }, "stopSonde"],
    [{ type: "vdl2", channels: [136.65e6, 136.975e6] }, "stopVdl2"],
    [{ type: "acars", freqHz: 131.625e6 }, "stopAcars"],
    [{ type: "ais", freqHz: 162e6, around }, "stopAis"],
  ] as [ToRadio, "stopTrack"][]) {
    await session(m, 250);
    h.send({ type: stop });
    await rows(1);
  }

  part("asked for during a session: a sweep, other gains, the hold");
  await session({ type: "aprs", freqHz: 144.8e6, around }, 300);
  scan({ loMhz: 400, hiMhz: 900 });
  await clock.run(200);
  h.send({ type: "stopAprs" });
  await rows(2);
  await session({ type: "aprs", freqHz: 144.8e6, around }, 300);
  scan({ loMhz: 400, hiMhz: 900 }); // the same: afresh, on the grid it has
  gains({ ...AUTO, amp: true });
  await session({ type: "ais", freqHz: 162e6, around }, 300);
  hold(true);
  h.send({ type: "stopAis" });
  await rows(2);
  await session({ type: "ais", freqHz: 162e6, around }, 200);
  hold(false);
  await clock.run(300);
  h.send({ type: "stopAis" });
  await rows(2);
  hold(true);
  await captured(433.92e6, 4_560_000, 0.1);
  hold(false);
  await session({ type: "ais", freqHz: 162e6, around }, 400);
  scan();
  h.send({ type: "stopAis" });
  await rows(2);

  part("Zigbee and Thread: the whole band, stretch after stretch");
  const search = (name: string, m: unknown) => {
    const { type, ask, atS } = m as { type: string; ask: number; atS: number };
    if (name !== "ism.worker" || type !== "wpan") return;
    clock.add(150, () => h.answer(name, { events: ask % 2 ? [{ model: "IEEE 802.15.4", at_s: atS, id: "BEEF", channel: 15 }] : [], seconds: atS + 0.5, ask }));
  };
  h.helper = search;
  await session({ type: "sense", freqHz: WPAN_HZ }, 3600);
  capture(433.92e6, 2_280_000, 0.1);
  await clock.run(100);

  part("Zigbee: one channel in its place, and the end in the middle of a stretch");
  await session({ type: "sense", freqHz: 2425e6 }, 900);
  h.send({ type: "stopSense" });
  await rows(1);
  await session({ type: "sense", freqHz: 2425e6 }, 80); // during the search for the gain
  await session({ type: "track", freqHz: 1090e6, around }, 1200);
  await session({ type: "sense", freqHz: 2405e6 }, 700); // during a search
  await session({ type: "sense", freqHz: 433.92e6 }, 800);

  part("Zigbee: a stretch that stalls once, then three in a row");
  await session({ type: "sense", freqHz: 2425e6 }, 300);
  radio.faults = ["hang"];
  await clock.run(5000);
  radio.turnsDown = 2;
  await rows(2);
  h.helper = () => {};

  part("a session that stalls goes on, stalls again within a minute and ends");
  await session({ type: "ais", freqHz: 162e6, around }, 1500);
  radio.faults = ["hang"];
  await clock.run(6000);
  radio.faults = ["hang"];
  await rows(2);

  part("one that moves on keeps its count, another kind does not");
  await session({ type: "sonde", freqHz: 403e6, around }, 500);
  radio.faults = ["hang"];
  await clock.run(4500);
  await session({ type: "sonde", freqHz: 404e6, around }, 500);
  radio.faults = ["hang"];
  await h.post("sondeListening");
  await session({ type: "aprs", freqHz: 144.8e6, around }, 500);
  radio.faults = ["hang"];
  await clock.run(4500);
  await session({ type: "ais", freqHz: 162e6, around }, 500);
  radio.faults = ["hang"];
  await clock.run(4500);

  part("stalls more than a minute apart");
  radio.slower = 25;
  await clock.run(62_000);
  radio.faults = ["hang"];
  await clock.run(8000);
  radio.slower = 1;
  await clock.run(500);

  part("listening that stalls, on a page that was busy meanwhile");
  listen(100.3e6);
  await clock.run(700);
  radio.faults = ["hang"];
  await clock.run(1500);
  clock.now += 4000;
  await clock.run(6000);

  part("a session whose transfers fail: one, all, and a start that fails after it");
  await session({ type: "dmr", freqHz: 439.5e6 }, 500);
  radio.faults = ["fail"];
  await clock.run(1500);
  radio.faults = Array.from({ length: 5 }, () => "babble");
  await clock.run(5000);
  h.send({ type: "stopDmr" });
  await rows(1);
  await session({ type: "dmr", freqHz: 439.5e6 }, 500); // so soon that it goes on with the count of the one before
  radio.faults = ["hang"];
  await rows(1);
  await session({ type: "acars", freqHz: 131.625e6 }, 500);
  radio.faults = ["hang"];
  radio.turnsDown = 1;
  await rows(1);

  part("sessions that fail to start: alone, with another asked for after them, at the stream");
  scan({ hackrf: byHand(24, 20) }); // which leaves the gain alone
  await rows(1);
  radio.turnsDown = 1;
  h.send({ type: "track", freqHz: 1090e6, around });
  await rows(1);
  radio.turnsDown = 1;
  h.send({ type: "track", freqHz: 1090e6, around });
  h.send({ type: "aprs", freqHz: 144.8e6, around });
  await clock.run(1000);
  radio.turnsDown = 1;
  h.send({ type: "aprs", freqHz: 144.39e6, around }); // the one before is over all the same
  await rows(1);
  listen(100.3e6);
  await h.post("listening");
  radio.turnsDown = 1;
  await rows(1);
  h.send({ type: "sense", freqHz: 868.3e6 });
  await h.post("sensing");
  radio.turnsDown = 1;
  scan({ loMhz: 400, hiMhz: 900 });
  await rows(2);
  radio.turnsDown = 1;
  await clock.run(3000); // the sweep's own change of gain fails: it is over
  scan({ hackrf: byHand(24, 20) });
  await rows(1);
  radio.balks = 2;
  h.send({ type: "dmr", freqHz: 439.5e6 });
  await clock.run(500);
  scan();
  await rows(1);

  part("a stop in the middle of the sweep, a capture, listening, a decoder, Zigbee");
  h.send({ type: "stop" });
  await clock.run(300);
  h.send({ type: "stop" });
  hold(false);
  gains(byHand(24, 20));
  await clock.run(200);
  await captured(433.92e6, 2_280_000, 0.1);
  await clock.run(200);
  scan();
  await rows(1);
  capture(433.92e6, 2_280_000, 0.3);
  capture(868.3e6, 2_280_000, 0.3);
  await clock.run(100);
  h.send({ type: "stop" });
  await h.post("stopped");
  listen(100.3e6);
  await clock.run(400);
  h.send({ type: "stop" });
  await clock.run(300);
  await session({ type: "vdl2", channels: [136.65e6, 136.975e6] }, 400);
  h.send({ type: "stopVdl2" });
  await clock.run(300);
  h.helper = search;
  await session({ type: "sense", freqHz: 2425e6 }, 400);
  scan();
  h.send({ type: "stop" });
  await clock.run(1000);
  h.helper = () => {};
  scan();
  await clock.run(3);
  h.send({ type: "stop" }); // before its first row
  await clock.run(100);

  part("closed while it sweeps, asked for more, and opened again");
  scan();
  await rows(1);
  h.send({ type: "close" });
  await h.post("closed");
  await clock.run(200);
  capture(433.92e6, 2_280_000, 0.1);
  h.send({ type: "ais", freqHz: 162e6, around });
  scan();
  await clock.run(200);
  h.send({ ...open, nth: 0 } as ToRadio);
  await h.post("opened");
  scan();
  await rows(2);
  await session({ type: "ais", freqHz: 162e6, around }, 1300);
  h.send({ type: "stopAis" });
  await session({ type: "sense", freqHz: 2425e6 }, 300);
  h.send({ type: "close" });
  await clock.run(3000);

  part("pulled out in the middle of the sweep, a session, what recognition holds");
  const again = async () => {
    const r = new FakeHackRf(clock);
    r.loudness = loudness;
    h.plug(r);
    h.send(open);
    await h.post("opened");
    h.send({ type: "stop" });
    scan({ hackrf: byHand(24, 20) });
    await rows(1);
    return r;
  };
  let r = await again();
  r.pull();
  await clock.run(1000);
  capture(433.92e6, 2_280_000, 0.1);
  await clock.run(1000);
  r = await again();
  await session({ type: "dmr", freqHz: 439.5e6 }, 700);
  r.pull();
  await clock.run(5000);
  r = await again();
  hold(true);
  await captured(433.92e6, 2_280_000, 0.1);
  r.pull();
  hold(false);
  await clock.run(1000);
  h.send({ type: "stop" });
  h.send({ type: "close" });
  await h.post("closed");

  part("a firmware too old to sweep");
  const old = new FakeHackRf(clock);
  old.deviceVersionSubminor = 0;
  old.loudness = loudness;
  h.plug(old);
  h.send(open);
  await h.post("opened");
  h.send({ type: "stop" });
  scan();
  await clock.run(100);
  capture(433.92e6, 2_280_000, 0.1);
  await clock.run(1000);
  h.send({ type: "aprs", freqHz: 144.8e6, around });
  await clock.run(700);
  h.send({ type: "stopAprs" });
  await clock.run(200);
  h.send({ type: "close" });
  await h.post("closed");

  part("antenna power: off when it opens, on while it sweeps, through a capture and listening, then off");
  const powered = new FakeHackRf(clock);
  powered.loudness = loudness;
  powered.antenna = true; // as another program left it
  h.plug(powered);
  h.send(open);
  await h.post("opened");
  assert.equal(powered.antenna, false, "off when it opens");
  scan();
  await rows(1);
  h.send({ type: "antennaPower", on: true });
  assert.equal((await h.post("antennaPower")).on, true);
  await rows(1);
  assert.equal(powered.antenna, true, "on with the sweep started again");
  await captured(433.92e6, 2_280_000, 0.1);
  await rows(1);
  assert.equal(powered.antenna, true, "on after a capture, back in the sweep");
  listen(100.3e6);
  await clock.run(300);
  assert.equal(powered.antenna, true, "on while listening");
  h.send({ type: "antennaPower", on: false });
  assert.equal((await h.post("antennaPower")).on, false);
  assert.equal(powered.antenna, false);
  h.send({ type: "stop" });
  h.send({ type: "close" });
  await h.post("closed");

  part("listening: the whole airband, a channel of it skipped, then one alone");
  const last = new FakeHackRf(clock);
  last.loudness = loudness;
  h.plug(last);
  h.send(open);
  await h.post("opened");
  listen(127.5e6, { mode: "air", skip: [] });
  assert.equal((await h.post("listening")).freqHz, 127.5e6);
  await h.post("airStatus");
  listen(127.5e6, { mode: "air", skip: [121.5e6] });
  await clock.run(300);
  listen(121.7e6, { mode: "am", bandwidthHz: 8000 });
  await clock.run(700);
  h.send({ type: "stopListen" });
  await clock.run(200);
  h.send({ type: "close" });
  await h.post("closed");

  part("the last seconds of a session, and none without one");
  const kept = new FakeHackRf(clock);
  kept.loudness = loudness;
  h.plug(kept);
  h.send(open);
  await h.post("opened");
  h.send({ type: "keepLast", id: 90, bytes: 1e6 });
  assert.equal((await h.post("captureFailed")).id, 90);
  listen(98.3e6, { mode: "wfm" });
  await h.post("listening");
  await clock.run(1500);
  h.send({ type: "keepLast", id: 91, bytes: 1e6 });
  const got = await h.post("capture");
  assert.deepEqual([got.id, got.cs8.byteLength], [91, 1e6]);
  h.send({ type: "keepLast", id: 92, bytes: Infinity });
  const all = await h.post("capture");
  assert.ok(all.cs8.byteLength > 2 * all.sampleRate && all.cs8.byteLength < 4 * all.sampleRate, `${all.cs8.byteLength}`);
  h.send({ type: "stopListen" });
  await clock.run(200);
  h.send({ type: "keepLast", id: 93, bytes: 1e6 });
  assert.equal((await h.post("captureFailed")).id, 93);
  h.send({ type: "close" });
  await h.post("closed");
}
