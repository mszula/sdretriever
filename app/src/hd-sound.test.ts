// node --experimental-strip-types --test src/hd-sound.test.ts
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { HdQueue } from "./radio/hd-queue.ts";
import type { SoundCodec } from "./radio/protocol.ts";
import { noWasm } from "./testing/worker-host.ts";

const RATE = 1000;

test("a programme waits a moment for more of it, then plays without a gap", () => {
  const q = new HdQueue(RATE);
  assert.equal(q.take(100), null);
  q.push(Float32Array.from({ length: 1500 }, (_, i) => i));
  q.push(Float32Array.from({ length: 1500 }, (_, i) => 1500 + i));
  const wait = () => {
    for (let waited = 0; ; waited += 100) {
      const part = q.take(100);
      if (part) return [waited, part] as const;
    }
  };
  // half a second of stereo
  const [waited, first] = wait();
  assert.equal(waited, 1000);
  const all = [...first];
  for (let part = q.take(100); part; part = q.take(100)) all.push(...part);
  assert.deepEqual(all, Array.from({ length: 3000 }, (_, i) => i));
  // it ran out: the next waits longer, up to two seconds
  for (const longer of [2000, 4000, 4000]) {
    q.push(new Float32Array(200));
    assert.equal(wait()[0], longer);
    assert.ok(q.take(100) && !q.take(100));
  }
});

test("what nobody takes doesn't pile up", () => {
  const q = new HdQueue(RATE);
  for (let i = 0; i < 20; i++) q.push(new Float32Array(3000).fill(i));
  let last: Float32Array | null = null;
  let taken = 0;
  for (let i = 0; i < 1000; i++) {
    const part = q.take(100);
    if (part) [last, taken] = [part, taken + 100];
  }
  assert.ok(taken <= 16_000 && taken >= 12_000, `${taken}`);
  assert.equal(last![99], 19);
});

/** A decoder that gives 2048 samples of a tone for every frame, and breaks on one that begins with 0. */
class Decoder {
  static made: object[] = [];
  state = "unconfigured";
  private at = 0;
  private channels = 1;
  private readonly init: { output: (a: object) => void; error: (e: Error) => void };
  constructor(init: Decoder["init"]) {
    this.init = init;
  }
  configure(c: { numberOfChannels: number }) {
    Decoder.made.push(c);
    this.channels = c.numberOfChannels;
    this.state = "configured";
  }
  close() {
    this.state = "closed";
  }
  decode({ data }: { data: Uint8Array }) {
    if (!data[0]) {
      this.state = "closed";
      return this.init.error(new Error("broken"));
    }
    const from = this.at;
    this.at += 2048;
    this.init.output({
      numberOfFrames: 2048, sampleRate: 44_100, numberOfChannels: this.channels, close() {},
      copyTo: (p: Float32Array, { planeIndex }: { planeIndex: number }) =>
        p.forEach((_, i) => (p[i] = (planeIndex ? 0.25 : 0.5) * Math.sin((2 * Math.PI * 1000 * (from + i)) / 44_100))),
    });
  }
}

test("its sound comes out in stereo at the rate that was asked for", { skip: noWasm }, async () => {
  const dsp = await import("./dsp/pkg/sdretriever_dsp.js");
  dsp.initSync({ module: readFileSync(new URL("./dsp/pkg/sdretriever_dsp_bg.wasm", import.meta.url)) });
  const { HdSound } = await import("./radio/hd-sound.ts");
  Object.assign(globalThis, {
    AudioDecoder: Decoder,
    EncodedAudioChunk: class {
      constructor(init: object) {
        Object.assign(this, init);
      }
    },
  });
  const codec = (channels: number) =>
    ({ kind: "aac", codec: "mp4a.40.5", name: "HDC", sample_rate: 44_100, channels, description: [19, 144], frame_samples: 2048 }) as SoundCodec;
  const frames = (n: number) => [new Uint8Array(3 * n).fill(1), new Uint32Array(n).fill(3)] as const;
  const out: number[] = [];
  const s = new HdSound(47_500, (part) => out.push(...part));
  s.push(...frames(64), codec(2));
  const samples = out.length / 2;
  assert.ok(Math.abs(samples - (64 * 2048 * 47_500) / 44_100) < 100, `${samples}`);
  const loudest = (side: number) => out.reduce((top, v, i) => (i % 2 === side && i > 4000 && i < out.length - 4000 ? Math.max(top, v) : top), 0);
  assert.ok(Math.abs(loudest(0) - 0.5) < 0.01 && Math.abs(loudest(1) - 0.25) < 0.01, `${loudest(0)} ${loudest(1)}`);
  // a programme in mono is on both sides
  out.length = 0;
  s.push(...frames(32), codec(1));
  assert.ok(Math.abs(loudest(0) - loudest(1)) < 1e-6 && loudest(0) > 0.45);
  assert.equal(Decoder.made.length, 2);
  // a broken frame costs itself, and says why until there is sound again
  s.push(new Uint8Array(3), Uint32Array.of(3), codec(1));
  assert.equal(s.error, "broken");
  s.push(...frames(1), codec(1));
  assert.equal(s.error, null);
  assert.equal(Decoder.made.length, 3);
  s.close();
});
