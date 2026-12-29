// node --experimental-strip-types --test src/tv-audio.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { TvCodedChunk } from "./store.ts";
import { TvAudio } from "./tv-audio.ts";
import { TvClock } from "./tv-video.ts";

let now = 0;
performance.now = () => now;

/** What was played: when on the context's clock (s), how long, and the first sample of the left and right channel. */
const played: [number, number, number, number][] = [];
class Context {
  state = "running";
  outputLatency = 0;
  baseLatency = 0;
  destination = {};
  get currentTime() {
    return now / 1000;
  }
  createGain = () => ({ gain: { value: 1 }, connect() {} });
  createBuffer(_: number, length: number, rate: number) {
    const sides: Float32Array[] = [];
    return { length, rate, sides, copyToChannel: (p: Float32Array, i: number) => (sides[i] = p) };
  }
  createBufferSource() {
    const src = {
      buffer: null as ReturnType<Context["createBuffer"]> | null,
      connect() {},
      start: (at: number) => played.push([at, src.buffer!.length / src.buffer!.rate, src.buffer!.sides[0][0], src.buffer!.sides[1][0]]),
    };
    return src;
  }
  resume = async () => {};
  close = async () => {};
}

/** A decoder whose sound says which channel it is; it breaks on an empty frame. As the browser's, it takes the time of its
 *  first frame and counts samples from there. */
let channels = 2;
let works = true;
const configured: object[] = [];
class Decoder {
  state = "unconfigured";
  private at: number | null = null;
  private readonly init: { output: (a: object) => void; error: (e: Error) => void };
  constructor(init: Decoder["init"]) {
    this.init = init;
  }
  configure(c: object) {
    configured.push(c);
    this.state = "configured";
  }
  close() {
    this.state = "closed";
  }
  flush = async () => {};
  decode(c: { timestamp: number; data: Uint8Array }) {
    if (!works || !c.data.length) {
      this.state = "closed";
      return this.init.error(new Error("broken"));
    }
    const timestamp = (this.at ??= c.timestamp);
    this.at += 24_000;
    this.init.output({
      timestamp, sampleRate: 48_000, numberOfFrames: 1152, numberOfChannels: channels,
      copyTo: (p: Float32Array, { planeIndex }: { planeIndex: number }) => p.fill([1, 2, 4, 100, 8, 16][planeIndex]), close() {},
    });
  }
}
Object.assign(globalThis, {
  AudioContext: Context,
  AudioDecoder: Decoder,
  EncodedAudioChunk: class {
    constructor(init: object) {
      Object.assign(this, init);
    }
  },
});

/** `n` frames of Layer II, 24 ms each, from `pts` µs on; `empty` of them the first ones broken. */
const frames = (pts: number, n: number, empty = 0, description: number[] = []): TvCodedChunk => {
  const meta = Array.from({ length: n }, (_, i) => [i < empty ? 0 : 288, pts + 24_000 * i]).flat();
  return {
    type: "tvCoded", service: 1, data: new ArrayBuffer(288 * (n - empty)), meta: Float64Array.from(meta),
    codec: { codec: "mp3", sample_rate: 48_000, channels: 2, description },
  };
};

const begin = () => {
  now = 0;
  played.length = configured.length = 0;
  [channels, works] = [2, true];
};

test("encoded frames play at their times, one after another", () => {
  begin();
  const a = new TvAudio(new TvClock(), false);
  a.pushCoded(frames(5_000_000, 10));
  now = 240;
  a.pushCoded(frames(5_240_000, 10));
  assert.equal(played.length, 20);
  played.forEach(([at, long], i) => assert.ok(Math.abs(at - 0.7 - 0.024 * i) < 1e-6 && Math.abs(long - 0.024) < 1e-9, `${i}: ${at}`));
  assert.deepEqual(played[0].slice(2), [1, 2]);
  assert.deepEqual(configured, [{ codec: "mp3", sampleRate: 48_000, numberOfChannels: 2 }]);
});

test("a broken frame costs itself only, and another codec gets another decoder", () => {
  begin();
  let unable = 0;
  const a = new TvAudio(new TvClock(), false, () => unable++);
  a.pushCoded(frames(5_000_000, 5));
  a.pushCoded(frames(5_120_000, 5, 1));
  a.pushCoded(frames(5_240_000, 5, 0, [17, 144]));
  assert.deepEqual([played.length, unable, configured.length], [14, 0, 3]);
});

test("what comes after lost frames keeps its own time, and a stream that starts over its new one", () => {
  begin();
  const a = new TvAudio(new TvClock(), false);
  a.pushCoded(frames(5_000_000, 5));
  a.pushCoded(frames(5_168_000, 5));
  assert.deepEqual(played.map(([at]) => Math.round(at * 1000)), [700, 724, 748, 772, 796, 868, 892, 916, 940, 964]);
  now = 400;
  played.length = 0;
  a.pushCoded(frames(1_000_000, 3));
  assert.deepEqual(played.map(([at]) => Math.round(at * 1000)), [1100, 1124, 1148]);
});

test("six channels are mixed down to two without the low frequencies", () => {
  begin();
  channels = 6;
  new TvAudio(new TvClock(), false).pushCoded(frames(5_000_000, 1));
  const scale = 1 / (1 + Math.SQRT2);
  assert.ok(Math.abs(played[0][2] - scale * (1 + Math.SQRT1_2 * (4 + 8))) < 1e-5);
  assert.ok(Math.abs(played[0][3] - scale * (2 + Math.SQRT1_2 * (4 + 16))) < 1e-5);
});

test("a browser that decodes nothing of it says so once, and the clock still goes", () => {
  begin();
  works = false;
  let unable = 0;
  const clock = new TvClock();
  const a = new TvAudio(clock, false, () => unable++);
  for (let i = 0; i < 8; i++) a.pushCoded(frames(5_000_000 + 24_000 * i, 1));
  assert.deepEqual([unable, played.length], [1, 0]);
  assert.equal(clock.until(5000, 0), 700);
});
