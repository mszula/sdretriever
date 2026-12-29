// node --experimental-strip-types --test src/tv-video.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { TvClock, TvVideo, type TvPicture } from "./tv-video.ts";

let now = 0;
performance.now = () => now;
let drawing: (() => void) | null = null;
Object.assign(globalThis, {
  requestAnimationFrame: (f: () => void) => ((drawing = f), 1),
  cancelAnimationFrame: () => (drawing = null),
});

/** A decoder with a few pictures to give out: the next ones wait until some are closed, as in a browser. */
const POOL = 16;
let held = 0;
class Frame {
  timestamp: number;
  displayWidth = 1920;
  displayHeight = 1080;
  open = true;
  constructor(timestamp: number) {
    this.timestamp = timestamp;
    held++;
  }
  close() {
    if (this.open) held--;
    this.open = false;
  }
}
class Decoder {
  static isConfigSupported = async () => ({ supported: true });
  state = "unconfigured";
  queue: number[] = [];
  keyed = false;
  private readonly output: (f: Frame) => void;
  constructor({ output }: { output: (f: Frame) => void }) {
    this.output = output;
    decoders.push(this);
  }
  get decodeQueueSize() {
    return this.queue.length;
  }
  configure() {
    this.state = "configured";
  }
  reset() {
    this.state = "unconfigured";
    this.queue = [];
    this.keyed = false;
  }
  close() {
    this.state = "closed";
    this.queue = [];
  }
  decode(c: { type: string; timestamp: number }) {
    if (this.state !== "configured") throw new Error("not configured");
    if (c.type !== "key" && !this.keyed) throw new Error("a key frame is required");
    this.keyed = true;
    this.queue.push(c.timestamp);
  }
  work() {
    while (this.queue.length && held < POOL) this.output(new Frame(this.queue.shift()!));
  }
}
const decoders: Decoder[] = [];
Object.assign(globalThis, {
  VideoDecoder: Decoder,
  EncodedVideoChunk: class {
    constructor(init: object) {
      Object.assign(this, init);
    }
  },
});

/** A made-up programme on the air: 50 pictures a second, a key frame every `gop` of them, in T2-frames of 74 ms, its picture
 *  `ahead` ms before its sound. What a set shows of it, as [when, which picture (its presentation time)] in ms. */
async function watch({ ms, ahead = 700, sound = true, gop = 50, away = [0, 0], restart = Infinity }: {
  ms: number; ahead?: number; sound?: boolean; gop?: number; away?: [number, number]; restart?: number;
}) {
  now = 0;
  held = 0;
  decoders.length = 0;
  const shown: [number, number][] = [];
  const canvas = { width: 0, height: 0, getContext: () => ({ clearRect() {}, drawImage: (f: Frame) => shown.push([now, f.timestamp / 1000]) }) };
  const states: TvPicture[] = [];
  const clock = new TvClock();
  const video = new TvVideo(canvas as unknown as HTMLCanvasElement, clock, (s) => states.push(s));
  const heard: [number, number][] = [];
  const BASE = 9_000_000; // the programme's own time is anything
  let [sent, played, most] = [0, 0, 0];
  for (now = 0; now < ms; now += 1) {
    if (now % 74 === 73) {
      // the transmitter's time, which starts over once
      const on = (t: number) => (t >= restart ? t - restart : t);
      for (; sound && played * 32 <= now; played++) {
        const pts = BASE + on(played * 32) + 100;
        clock.sound(pts, now, 20);
        heard.push([now + clock.until(pts, now), pts]);
      }
      const meta: number[] = [];
      // the first key frame is the 20th picture
      for (; sent * 20 <= now; sent++) meta.push(1, sent % gop === 20 % gop ? 1 : 0, (BASE + on(sent * 20) + 100 + ahead) * 1000);
      video.push({ type: "tvVideo", service: 1, data: new ArrayBuffer(meta.length / 3), meta: Float64Array.from(meta), codec: now > 400 ? "hev1" : null, interlaced: false });
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    }
    decoders.at(-1)?.work();
    if (now % 16 === 0 && !(now >= away[0] && now < away[1])) {
      const f = drawing;
      drawing = null;
      f?.();
    }
    most = Math.max(most, held);
  }
  video.close();
  return { shown, heard, states, most, base: BASE };
}

/** Where on the clock each picture shown should have been, against when it was, ms. */
const lateness = (shown: [number, number][], heard: [number, number][]) => {
  const [at, pts] = heard.at(-1)!;
  return shown.map(([t, p]) => t - (at + p - pts));
};

test("a picture sent long before its sound is shown whole and with it", async () => {
  for (const ahead of [0, 400, 900]) {
    const { shown, heard, most } = await watch({ ms: 8000, ahead });
    const moving = shown.slice(1);
    // every picture, once, 50 a second on a screen of 60
    const gaps = moving.slice(1).map(([t], i) => t - moving[i][0]);
    assert.ok(Math.max(...gaps) <= 32, `${ahead} ms ahead: a gap of ${Math.max(...gaps)} ms`);
    assert.ok(moving.length > (8000 - moving[0][0]) / 20 - 3, `${moving.length} pictures`);
    assert.ok(lateness(moving, heard).every((l) => l >= 0 && l <= 17));
    assert.ok(most <= 16);
  }
});

test("the first key frame is not lost while the decoder is being made", async () => {
  const { shown, states, base } = await watch({ ms: 4000, gop: 200 });
  // the 20th picture brings the codec, and stands at once
  assert.equal(shown[0][1], base + 20 * 20 + 100 + 700);
  assert.ok(shown[0][0] < 520, `at ${shown[0][0]} ms`);
  assert.deepEqual(states, ["playing"]);
  assert.equal(shown[1][1], shown[0][1]);
});

test("a programme without sound goes by its picture", async () => {
  const { shown } = await watch({ ms: 5000, sound: false });
  const moving = shown.slice(1);
  assert.ok(moving[0][0] < 1200);
  assert.ok(moving.length > (5000 - moving[0][0]) / 20 - 3);
});

test("a page looked at again shows what is on now", async () => {
  const { shown, heard } = await watch({ ms: 12000, away: [3000, 9000] });
  const back = shown.filter(([t]) => t >= 9100);
  assert.ok(back.length > 140, `${back.length} pictures`);
  assert.ok(lateness(back, heard).every((l) => l >= 0 && l <= 17));
});

test("a stream that starts over goes on from its next key frame", async () => {
  const { shown, heard } = await watch({ ms: 12000, restart: 6000 });
  const after = shown.filter(([t]) => t >= 9000);
  assert.ok(after.length > 145, `${after.length} pictures`);
  assert.ok(lateness(after, heard).every((l) => l >= 0 && l <= 17));
});

test("the sound sets the clock, and again when it comes too late for it", () => {
  const c = new TvClock();
  assert.equal(c.until(5000, 0), Infinity);
  c.picture(5000, 0);
  assert.equal(c.until(5000, 0), 700);
  // the sound of the same moment comes 650 ms after the picture's: that would leave it no time
  c.sound(5000, 650, 20);
  assert.equal(c.until(5000, 650), 700);
  // later pictures don't move it, whatever they have left
  c.picture(5000, 1300);
  assert.equal(c.until(5000, 1300), 50);
  c.sound(5700, 1350, 20);
  assert.equal(c.until(5700, 1350), 700);
  // held up for most of a second
  c.sound(5732, 2050, 20);
  assert.equal(c.until(5732, 2050), 700);
  // another programme's time
  c.sound(90_000, 2080, 20);
  assert.equal(c.until(90_000, 2080), 700);
});
