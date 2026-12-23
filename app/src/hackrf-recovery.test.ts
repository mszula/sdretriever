// node --experimental-strip-types --test src/hackrf-recovery.test.ts
// A HackRF's sweep that breaks off, or does not start, comes back by itself (radio/hardware-radio.ts), against a made-up
// radio and on made-up time. What goes to the radio when nothing fails is in hackrf-worker.test.ts. Skipped until the WASM
// module is built.
import assert from "node:assert/strict";
import { afterEach, before, test } from "node:test";

import type { FromRadio, HackrfGains, ScanSettings, ToRadio } from "./radio/protocol.ts";
import { FakeHackRf } from "./testing/fake-hackrf.ts";
import { noWasm, WorkerHost } from "./testing/worker-host.ts";

const skip = noWasm;
const MINUTE = 60_000;
/** The pauses before the radio is tried again, s. */
const PAUSES = [2, 5, 15, 30, 60];
/** Nothing coming for 3 s is noticed, and it is looked at every second. */
const NOTICED_MS = [2900, 4100] as const;

let host: WorkerHost;
let on: Awaited<ReturnType<typeof load>>;
const load = async () => ({
  serve: (await import("./radio/hardware-radio.ts")).serve,
  HackrfRadio: (await import("./radio/hackrf-radio.ts")).HackrfRadio,
});

before(async () => {
  if (skip) return;
  host = new WorkerHost();
  await host.start(async () => {
    on = await load();
    on.serve(new on.HackrfRadio()); // starts the WASM module
  });
});

/** What went to the radio since it was plugged in, and when. */
let usb: { at: number; line: string }[] = [];
/** Does something to the radio the next time it is sent a request like that. */
let next: { request: RegExp; act: () => void } | null = null;
let radio: FakeHackRf;
let inUse = false;

/** A radio in a worker of its own, opened. */
async function plug(prepare: (r: FakeHackRf) => void = () => {}) {
  on.serve(new on.HackrfRadio());
  radio = new FakeHackRf(host.clock);
  radio.loudness = () => 3;
  prepare(radio);
  usb = [];
  next = null;
  host.log = (line) => {
    if (!/^(open|close|claim|release|out|in|bulk)\b/.test(line)) return;
    usb.push({ at: host.clock.now, line });
    if (!next?.request.test(line)) return;
    const { act } = next;
    next = null;
    act();
  };
  host.plug(radio);
  host.posts.length = 0;
  inUse = true;
  host.send({ type: "open", vendorId: radio.vendorId, productId: radio.productId, serial: "fake" });
  await host.post("opened");
}

afterEach(async () => {
  if (!inUse) return;
  inUse = false;
  host.send({ type: "close" });
  await host.post("closed");
  // whatever happened: the app was told once that it opened, nothing was asked of it while it was closed, and it was
  // never opened over what hung in it
  assert.equal(of("opened").length, 1);
  let open = false;
  for (const { line } of usb) {
    if (line === "open") {
      assert.ok(!open, "opened twice");
      open = true;
    } else if (line === "close") open = false;
    // the driver releases the interface as it ends, also of a device that was closed on it
    else if (!/^(release|claim)/.test(line)) assert.ok(open, `"${line}" to a closed radio`);
  }
  // and nothing is left
  await leftAlone();
  assert.equal(host.clock.pending, 0);
});

/** For ten minutes nothing goes to the radio and the app hears nothing. */
async function leftAlone() {
  await host.clock.run(300); // the driver's own wait for its transfers
  const [sent, posted] = [usb.length, host.posts.length];
  await host.clock.run(10 * MINUTE);
  assert.deepEqual(usb.slice(sent), []);
  assert.deepEqual(host.posts.slice(posted), []);
}

const of = <T extends FromRadio["type"]>(type: T) => host.posts.filter((m) => m.type === type) as Extract<FromRadio, { type: T }>[];
const errors = () => of("error").map((m) => m.message);
const wholeRows = () => of("row").filter((m) => !m.partial);
/** When it was sent requests like that, ms. */
const sent = (request: RegExp) => usb.filter((u) => request.test(u.line)).map((u) => u.at);
const starts = () => sent(/^out 26 /).length;
const reopened = () => sent(/^open$/).length - 1;

const AUTO: HackrfGains = { lna: 32, vga: 20, amp: false, auto: true };
const byHand = (lna: number, vga: number): HackrfGains => ({ lna, vga, amp: false, auto: false });
const scan = (s: Partial<ScanSettings> = {}) =>
  host.send({ type: "scan", settings: { loMhz: 80, hiMhz: 480, binHz: 100_000, hackrf: byHand(32, 20), rtlGain: null, ...s } });
let id = 0;
const capture = (more: object = {}) => host.send({ type: "capture", id: ++id, centerHz: 433.92e6, sampleRate: 2_280_000, seconds: 0.1, ...more } as ToRadio);
const listen = () => host.send({ type: "listen", freqHz: 145.5e6, settings: { mode: "nfm", bandwidthHz: 12_500, squelch: "off", squelchDb: -60 }, deemphasisUs: 50 });
/** `n` whole rows from now on. */
const rows = async (n = 1, ms = MINUTE) => {
  for (let i = 0; i < n; i++) await host.post("row", ms, (m) => !m.partial);
};
/** A sweep under way, and nothing wrong. */
async function sweeping(s: Partial<ScanSettings> = {}, prepare?: (r: FakeHackRf) => void) {
  await plug(prepare);
  scan(s);
  await rows(3);
  assert.deepEqual(errors(), []);
}
/** Nothing comes from the radio the next `n` times that it receives, the time under way among them. */
const hang = (n: number) => (radio.faults = Array.from({ length: n }, () => "hang"));
/** The same, once what was on its way has come. */
async function silent(n: number) {
  hang(n);
  await host.clock.run(60);
}
/** How long until `done`, ms. */
async function took(done: Promise<unknown>): Promise<number> {
  const from = host.clock.now;
  await done;
  return host.clock.now - from;
}
const within = (ms: number, [from, to]: readonly [number, number]) => assert.ok(ms >= from && ms <= to, `${ms.toFixed(0)} ms, not ${from} to ${to}`);
/** Sweeps, fails as many times, and waits for its next try. */
async function waiting(failed: number, s?: Partial<ScanSettings>, prepare?: (r: FakeHackRf) => void) {
  await sweeping(s, prepare);
  radio.turnsDown = failed;
  host.send({ type: "gains", hackrf: s?.hackrf ?? byHand(32, 20), rtlGain: null }); // starts it again
  await host.clock.run(PAUSES.slice(0, failed - 2).reduce((sum, p) => sum + p * 1000, 0) + 500);
  assert.equal(radio.turnsDown, 0);
  assert.equal(errors().length, failed - 1);
}

test("silent in the middle of the sweep: it starts again in place, on the same grid, and nobody is told", { skip }, async () => {
  await sweeping();
  const { sweep } = wholeRows().at(-1)!;
  await silent(1);
  within(await took(rows()), NOTICED_MS);
  await rows(5);
  assert.equal(starts(), 2);
  assert.equal(reopened(), 0);
  assert.deepEqual(errors(), []);
  assert.equal(of("grid").length, 1);
  assert.equal(wholeRows().at(-1)!.sweep, sweep + 6, "the rows are counted on");
  assert.ok(wholeRows().every((m) => m.row.length === wholeRows()[0].row.length));
});

test("silent after it started again at a lower gain, or did not start there", { skip }, async () => {
  for (const fail of [() => hang(1), () => (radio.turnsDown = 1)]) {
    await sweeping({ hackrf: AUTO }, (r) => (r.loudness = (hz) => (hz >= 200e6 && hz < 220e6 ? 60 : 3)));
    const lower = sent(/^in 19 0 18 /).length;
    assert.ok(lower > 0, "24 dB, for the loud step");
    let failed = false;
    // at its next visit to the loud step
    next = {
      request: /^in 19 0 18 /,
      act: () => {
        failed = true;
        fail();
      },
    };
    await host.post("row", MINUTE, () => failed);
    await rows(3);
    await host.clock.run(6000);
    assert.ok(sent(/^in 19 0 18 /).length >= lower + 3, "it goes on with both gains");
    assert.deepEqual(errors(), []);
    assert.equal(reopened(), 0);
    assert.equal(of("grid").length, 1);
    host.send({ type: "close" });
    await host.post("closed");
  }
});

test("all its transfers fail, or only some", { skip }, async () => {
  await sweeping();
  for (const fault of ["fail", "babble"] as const) {
    const was = starts();
    radio.faults = Array.from({ length: 5 }, () => fault);
    await rows(20);
    assert.equal(starts(), was, "the sixth goes on");
    radio.faults = [fault];
    within(await took(rows()), NOTICED_MS);
    assert.equal(starts(), was + 1);
    await rows(5);
  }
  assert.deepEqual(errors(), []);
  assert.equal(reopened(), 0);
});

/** What the sweep starts again after, or starts with. */
const AFTER: Record<string, () => Promise<unknown>> = {
  "a new scan": async () => scan({ hiMhz: 280 }),
  "other gains": async () => host.send({ type: "gains", hackrf: byHand(24, 20), rtlGain: null }),
  "antenna power": async () => host.send({ type: "antennaPower", on: true }),
  "a capture": async () => {
    capture();
    await host.post("capture");
  },
  "a session": async () => {
    listen();
    await host.post("listening");
    await host.clock.run(500);
    host.send({ type: "stopListen" });
  },
  "the hold": async () => {
    host.send({ type: "hold", on: true });
    capture();
    await host.post("capture");
    host.send({ type: "hold", on: false });
  },
};

for (const [what, ask] of Object.entries(AFTER)) {
  test(`the sweep does not start after ${what}: once, and twice`, { skip }, async () => {
    for (const times of [1, 2]) {
      await sweeping();
      if (/capture|session|hold/.test(what)) {
        // only once they are done with the radio
        await ask();
        radio.turnsDown = times;
      } else {
        radio.turnsDown = times;
        await ask();
      }
      const ms = await took(rows());
      assert.equal(radio.turnsDown, 0, "it was turned down");
      within(ms, times === 1 ? [0, 1000] : [2000, 3000]);
      await rows(3);
      assert.deepEqual(errors(), times === 1 ? [] : ["HackRF: HackRF rejected LNA gain"]);
      assert.equal(reopened(), times - 1);
      assert.equal(of("grid").length, what === "a new scan" ? 2 : 1);
      assert.deepEqual(of("captureFailed"), [], "what came out is not taken back");
      assert.equal(of("capture").length, /capture|hold/.test(what) ? 1 : 0);
      host.send({ type: "close" });
      await host.post("closed");
    }
  });
}

test("a capture that fails, and the sweep after it", { skip }, async () => {
  await sweeping();
  capture();
  await host.clock.run(30); // the search for its gain
  await silent(2);
  await host.post("captureFailed", 10_000);
  await rows();
  assert.deepEqual(errors(), []);
  assert.deepEqual(of("captureFailed").map((m) => m.id), [id]);
  assert.deepEqual(of("capture"), []);
});

test("the radio cannot even be stopped, for a capture or after a session", { skip }, async () => {
  await sweeping();
  radio.held = 1;
  capture();
  await host.post("captureFailed", 1000);
  within(await took(rows()), [0, 500]);
  listen();
  await host.post("listening");
  await host.clock.run(500);
  radio.held = 1;
  host.send({ type: "stopListen" });
  within(await took(rows()), [0, 500]);
  assert.equal(radio.held, 0);
  assert.equal(errors().length, 1, "the session's own");
  assert.equal(reopened(), 0);
});

test("it stays silent: reopened after longer and longer pauses, and given up", { skip }, async () => {
  await sweeping();
  const from = host.clock.now;
  await silent(1000);
  await host.clock.run(4 * MINUTE);
  assert.deepEqual(errors(), Array.from({ length: PAUSES.length + 1 }, () => "HackRF: no data for 3 s"));
  assert.equal(reopened(), PAUSES.length);
  assert.equal(starts(), 2 + PAUSES.length); // the first, in place, and one after each pause
  const opened = sent(/^open$/).slice(1);
  const closed = sent(/^close$/);
  assert.equal(closed.length, PAUSES.length + 1);
  PAUSES.forEach((s, i) => within(opened[i] - closed[i], [s * 1000 - 300, s * 1000 + 10]));
  within(closed[0] - from, [2 * NOTICED_MS[0], 2 * NOTICED_MS[1]]);
  await leftAlone();
  assert.equal(host.clock.pending, 0, "nothing goes on in the background");
  assert.equal(of("grid").length, 1);

  // there is a radio for a capture all the same, which brings no sweep back
  radio.faults = [];
  capture();
  await host.post("capture");
  await leftAlone();
  assert.equal(starts(), 2 + PAUSES.length);

  // and a new sweep starts at once, with all its tries
  radio.turnsDown = 2;
  scan();
  within(await took(rows()), [2000, 3000]);
  assert.equal(errors().length, PAUSES.length + 2);
  assert.equal(of("grid").length, 2);
});

test("a whole row brings the count back to the start", { skip }, async () => {
  await sweeping();
  for (let i = 1; i <= 4; i++) {
    await silent(2);
    // in place, then a pause of 2 s, every time
    within(await took(rows()), [2 * NOTICED_MS[0] + 2000, 2 * NOTICED_MS[1] + 2300]);
    assert.equal(errors().length, i);
    assert.equal(reopened(), i);
  }
  for (let i = 0; i < 12; i++) {
    await silent(1);
    within(await took(rows()), NOTICED_MS);
  }
  assert.equal(errors().length, 4);
  assert.equal(reopened(), 4);
});

test("rows that are not whole do not", { skip }, async () => {
  await waiting(2, { hackrf: AUTO }, (r) => (r.loudness = (hz) => (hz >= 200e6 && hz < 220e6 ? 60 : 3)));
  // a new sweep, which starts at its third try
  radio.refuses = 2;
  scan({ hackrf: AUTO });
  // until it has been to the loud step at a lower gain, what it sends is for show
  await host.post("row", 3000, (m) => m.partial);
  const whole = wholeRows().length;
  radio.turnsDown = 1; // on its way there
  within(await took(rows()), [5000, 5500]);
  assert.equal(wholeRows().length, whole + 1);
  assert.deepEqual(errors().slice(1), ["HackRF: Unable to claim interface.", "HackRF: HackRF rejected LNA gain"]);
});

test("asked for during a pause: a stop, and the end", { skip }, async () => {
  for (const [ask, answer] of [["stop", "stopped"], ["close", "closed"]] as const) {
    await waiting(4); // 15 s
    host.send({ type: ask });
    within(await took(host.post(answer)), [0, 10]);
    assert.equal(host.clock.pending, 0, "no try to come");
    await leftAlone();
    if (ask === "close") continue;
    // from the start again, on the radio that was closed
    scan();
    within(await took(rows()), [0, 500]);
    host.send({ type: "close" });
    await host.post("closed");
  }
});

test("asked for during a try that gets no answer: a stop", { skip }, async () => {
  await waiting(3); // 5 s
  next = { request: /^out 26 /, act: () => (radio.ignores = 1) };
  await host.clock.run(6000);
  assert.equal(radio.ignores, 0);
  assert.equal(next, null, "it is at it");
  host.send({ type: "stop" });
  within(await took(host.post("stopped")), [0, 3000]);
});

test("asked for during a pause: captures", { skip }, async () => {
  await waiting(4); // 15 s
  const tried = starts();
  for (const more of [{}, { sampleRate: 125_000, narrow: true }]) {
    capture(more);
    within(await took(host.post("capture")), [50, 1000]);
  }
  assert.equal(starts(), tried, "the sweep waits for its turn");
  assert.equal(reopened(), 3, "opened for the first of them, and not again");
  within(await took(rows()), [12_000, 15_000]);
  await rows(3);
  assert.equal(errors().length, 3);
  assert.deepEqual(of("captureFailed"), []);
  assert.equal(of("grid").length, 1);
});

test("a capture still going on when the pause ends", { skip }, async () => {
  await waiting(2); // 2 s
  capture({ sampleRate: 125_000, narrow: true, seconds: 6 });
  within(await took(host.post("capture")), [6000, 6500]);
  assert.equal(starts(), 1);
  within(await took(rows()), [0, 500]);
  assert.equal(errors().length, 1);
});

test("asked for during a pause: a session, which the end of the pause leaves alone", { skip }, async () => {
  await waiting(4); // 15 s
  const tried = starts();
  listen();
  within(await took(host.post("listening")), [50, 1000]);
  await host.clock.run(100);
  const heard = of("audio").length;
  const before = usb.length;
  await host.clock.run(MINUTE);
  assert.ok(of("audio").length - heard > 400, "it plays");
  assert.deepEqual(usb.slice(before).filter((u) => !u.line.startsWith("bulk")), []);
  assert.equal(starts(), tried);
  host.send({ type: "stopListen" });
  within(await took(rows()), [0, 500]);
  assert.equal(errors().length, 3);
  assert.equal(reopened(), 3);
  assert.equal(of("grid").length, 1);
});

test("a session that ends before the pause does", { skip }, async () => {
  await waiting(4); // 15 s
  listen();
  await host.post("listening");
  await host.clock.run(2000);
  host.send({ type: "stopListen" });
  within(await took(rows()), [10_000, 13_000]);
  assert.equal(errors().length, 3);
});

test("asked for during a pause: a new sweep, which has all its tries again", { skip }, async () => {
  await waiting(5); // 30 s
  scan({ hiMhz: 680 });
  within(await took(host.post("grid")), [0, 100]);
  within(await took(rows()), [0, 500]);
  assert.equal(errors().length, 4);
  await silent(2);
  within(await took(rows()), [8000, 11_000]);
  assert.equal(errors().length, 5);
  assert.equal(of("grid").length, 2);
});

test("a new sweep that finds no radio at first gets its grid once it starts", { skip }, async () => {
  await waiting(3); // 5 s
  radio.refuses = 2;
  scan({ hiMhz: 280 });
  const { grid } = await host.post("grid", 4000);
  await rows();
  assert.equal(grid.bins, wholeRows().at(-1)!.row.length);
  assert.equal(of("grid").length, 2);
  assert.deepEqual(errors().slice(2), ["HackRF: Unable to claim interface."]);
});

test("asked for during a pause: gains and the hold", { skip }, async () => {
  await waiting(4); // 15 s
  const tried = starts();
  host.send({ type: "gains", hackrf: byHand(16, 30), rtlGain: null });
  await host.clock.run(5000);
  assert.equal(starts(), tried);
  assert.equal(errors().length, 3, "a slider uses up no tries");
  host.send({ type: "hold", on: true });
  await host.clock.run(5 * MINUTE);
  assert.equal(starts(), tried, "held");
  host.send({ type: "hold", on: false });
  within(await took(rows()), [0, 500]);
  assert.equal(usb.findLast((u) => u.line.startsWith("in 19 "))!.line, "in 19 0 10 1");
  assert.equal(usb.findLast((u) => u.line.startsWith("in 20 "))!.line, "in 20 0 1e 1");
  assert.equal(errors().length, 3);
});

test("a radio that does not open: captures and sessions say so at once, and the sweep comes back once it does", { skip }, async () => {
  await waiting(4); // 15 s
  radio.refuses = 2;
  capture();
  within(await took(host.post("captureFailed")), [0, 50]);
  listen();
  within(await took(host.post("listening", 1000, (m) => m.freqHz === null)), [0, 50]);
  assert.equal(of("captureFailed")[0].message, "Unable to claim interface.");
  assert.deepEqual(errors().slice(3), ["Unable to claim interface."]);
  capture();
  await host.post("capture");
  within(await took(rows()), [12_000, 15_000]);
  assert.equal(errors().length, 4);
});

test("antenna power, on and off, across a reopening", { skip }, async () => {
  const asked = () => sent(/^out 23 1 /).length;
  // never asked for
  await waiting(4);
  await rows();
  assert.equal(reopened(), 3);
  assert.equal(asked(), 0);
  assert.equal(radio.antenna, false);

  // on: again once it is open, and through what comes after
  host.send({ type: "antennaPower", on: true });
  assert.equal((await host.post("antennaPower")).on, true);
  await rows();
  await silent(2);
  await rows();
  assert.equal(reopened(), 4);
  assert.equal(radio.antenna, true);
  capture();
  await host.post("capture");
  await rows();
  assert.equal(radio.antenna, true);

  // off while the radio is closed, and cannot even be opened
  await silent(2);
  await host.post("error");
  radio.refuses = 1;
  const before = asked();
  host.send({ type: "antennaPower", on: false });
  let answered = host.post("antennaPower");
  within(await took(answered), [0, 50]);
  assert.equal((await answered).on, false);
  await rows();
  assert.equal(asked(), before);
  assert.equal(radio.antenna, false);

  // on while it is closed
  await silent(2);
  await host.post("error", MINUTE);
  host.send({ type: "antennaPower", on: true });
  answered = host.post("antennaPower");
  within(await took(answered), [0, 50]);
  assert.equal((await answered).on, true);
  assert.equal(radio.antenna, true);
  await rows();
  assert.equal(radio.antenna, true);
  host.send({ type: "stop" });
  await host.post("stopped");
  assert.equal(radio.antenna, false, "the radio is idle");
});

test("pulled out: it says so, and gives up", { skip }, async () => {
  await sweeping();
  radio.pull();
  await host.post("error", 5000);
  capture();
  within(await took(host.post("captureFailed")), [0, 50]);
  await host.clock.run(4 * MINUTE);
  assert.deepEqual(errors(), Array.from({ length: PAUSES.length + 1 }, () => "HackRF: The device was disconnected."));
  await leftAlone();
  assert.equal(host.clock.pending, 0);
});

test("pulled out, and closed before anyone noticed", { skip }, async () => {
  await sweeping();
  radio.pull();
  await host.clock.run(1000);
  host.send({ type: "close" });
  await host.post("closed");
  await leftAlone();
  assert.equal(host.clock.pending, 0);
  assert.deepEqual(errors(), []);
});

test("closed while its own restart takes long", { skip }, async () => {
  await sweeping({ hackrf: AUTO }, (r) => (r.loudness = (hz) => (hz >= 200e6 && hz < 220e6 ? 60 : 3)));
  const answer = radio.controlTransferOut.bind(radio);
  let asked = 0;
  radio.controlTransferOut = async (...request) => {
    radio.controlTransferOut = answer;
    asked = host.clock.now;
    host.send({ type: "close" });
    await new Promise<void>((done) => host.clock.add(5000, done));
    return answer(...request);
  };
  await host.post("closed", 10_000);
  within(host.clock.now - asked, [5000, 5500]);
  await leftAlone();
  assert.deepEqual(errors(), []);
});

test("closed in the middle of a session", { skip }, async () => {
  await sweeping();
  listen();
  await host.post("listening");
  await host.clock.run(500);
  host.send({ type: "close" });
  await host.post("closed");
  await host.clock.run(300);
  assert.equal(host.clock.pending, 0);
});

test("a firmware too old to sweep: said once, and the rest works", { skip }, async () => {
  await plug((r) => (r.deviceVersionSubminor = 0));
  scan();
  await host.post("error", 100);
  await leftAlone();
  capture();
  await host.post("capture");
  listen();
  await host.post("listening");
  await host.clock.run(500);
  host.send({ type: "stopListen" });
  await leftAlone();
  assert.deepEqual(errors(), ["HackRF: firmware too old for sweep mode (API 100)"]);
  assert.deepEqual(of("captureFailed"), []);
  assert.equal(starts(), 0);
  scan();
  await host.post("error", 100);
  await leftAlone();
  assert.equal(errors().length, 2, "asked again, it answers again");
  assert.equal(reopened(), 0);
});

test("a request that is never answered: the radio is closed, which ends it", { skip }, async () => {
  await sweeping();
  await silent(1);
  next = { request: /^release/, act: () => (radio.ignores = 1) }; // in place: the rate
  within(await took(host.post("error")), [6000, 7300]);
  assert.deepEqual(errors(), ["HackRF: stopped responding"]);
  within(await took(rows()), [2000, 2500]);
  assert.equal(reopened(), 1);

  // as it is stopped to be closed: the pause is over before that is
  const was = starts();
  await silent(2);
  await host.clock.run(5000, () => starts() > was);
  await host.clock.run(100);
  radio.ignores = 1;
  radio.loses = 1; // the driver waits for them, and closes the radio only then
  await host.post("error");
  within(await took(rows()), [3200, 3700]);
  assert.equal(radio.ignores, 0);
  assert.equal(reopened(), 2);

  // while it is closed, and opened for a capture
  await silent(2);
  await host.post("error");
  await host.clock.run(500);
  radio.ignores = 1;
  capture();
  within(await took(host.post("captureFailed")), [2900, 3100]);
  await rows();
  assert.equal(errors().length, 3);
});

test("the last try starts the moment it is given up on", { skip }, async () => {
  await waiting(6); // 60 s
  // with antenna power, which is switched off first, the radio takes a moment to close
  host.send({ type: "antennaPower", on: true });
  await host.post("antennaPower");
  let began = 0;
  next = { request: /^out/, act: () => (began = host.clock.now) };
  const answer = radio.controlTransferOut.bind(radio);
  radio.controlTransferOut = async (setup, data) => {
    // to sweep, and after that for the antenna power again, 0.25 ms each: it is on its way as the time is up
    if (setup.request === 1 && setup.value === 5) await new Promise<void>((done) => host.clock.add(began + 3000 - host.clock.now - 0.35, done));
    return answer(setup, data);
  };
  await host.post("error", 2 * MINUTE);
  assert.ok(began > 0);
  await host.clock.run(300);
  assert.ok(sent(/^bulk/).at(-1)! > began + 3000, "it did start");
  assert.equal(host.clock.pending, 0, "and is not watched");
  assert.equal(errors().at(-1), "HackRF: stopped responding");
  await leftAlone();
  // here the driver has a stream to end after all, which the closed device turns down
  host.send({ type: "close" });
  await host.post("closed");
  inUse = false;
});

test("a worker that was held up says nothing about the radio", { skip }, async () => {
  await plug();
  // when it is looked at whether the sweep goes on
  let looked = 0;
  const every = globalThis.setInterval;
  globalThis.setInterval = ((check: () => void, ms: number) => {
    looked = host.clock.now;
    return every(() => {
      looked = host.clock.now;
      check();
    }, ms);
  }) as typeof setInterval;
  try {
    scan();
    await rows(3);
    assert.ok(looked > 0);
    for (const held of [1400, 2600, 4000, 30_000]) {
      // just before that, so that it comes before anything from the radio does
      await host.clock.run(looked + 1000 - host.clock.now - 0.01);
      host.clock.now += held;
      const [from, before] = [usb.length, looked];
      await host.clock.run(3500);
      assert.ok(looked >= before + held + 3000, "it was looked at");
      const after = usb.slice(from);
      assert.ok(after.length > 100, "it sweeps");
      assert.deepEqual(after.filter((u) => !u.line.startsWith("bulk")), []);
    }
  } finally {
    globalThis.setInterval = every;
  }
  assert.deepEqual(errors(), []);
  // and one that did break off meanwhile is noticed all the same
  await silent(1);
  within(await took(rows()), NOTICED_MS);
});

test("no alarm while a capture, a session or the hold has the sweep off", { skip }, async () => {
  await sweeping();
  capture({ sampleRate: 125_000, narrow: true, seconds: 8 });
  await host.post("capture");
  await rows();
  listen();
  await host.post("listening");
  await host.clock.run(20_000);
  host.send({ type: "stopListen" });
  await rows();
  host.send({ type: "hold", on: true });
  capture();
  await host.post("capture");
  await leftAlone();
  host.send({ type: "hold", on: false });
  await rows(3);
  assert.equal(starts(), 4);
  assert.equal(reopened(), 0);
  assert.deepEqual(errors(), []);
  assert.deepEqual(of("captureFailed"), []);
});
