import assert from "node:assert/strict";
import { test } from "node:test";

import { lasting, SoundTape } from "./sound.ts";

/** What a program that opens the file finds in it. */
async function read(wav: Blob) {
  const v = new DataView(await wav.arrayBuffer());
  const tag = (at: number) => String.fromCharCode(...[0, 1, 2, 3].map((i) => v.getUint8(at + i)));
  assert.deepEqual([tag(0), tag(8), tag(12), tag(36)], ["RIFF", "WAVE", "fmt ", "data"]);
  assert.equal(v.getUint32(4, true), v.byteLength - 8);
  assert.equal(v.getUint32(40, true), v.byteLength - 44);
  assert.equal(v.getUint16(20, true), 1);
  assert.equal(v.getUint16(34, true), 16);
  const channels = v.getUint16(22, true);
  const rate = v.getUint32(24, true);
  assert.equal(v.getUint16(32, true), 2 * channels);
  assert.equal(v.getUint32(28, true), 2 * channels * rate);
  return { channels, rate, samples: Array.from({ length: (v.byteLength - 44) / 2 }, (_, i) => v.getInt16(44 + 2 * i, true)) };
}

test("the sound comes back out of the file, too loud cut to full scale", async () => {
  const t = new SoundTape(45_600, 1);
  t.push(new Float32Array([0, 0.5, -0.5]));
  t.push(new Float32Array([1, -1, 1.7, -3]));
  assert.deepEqual(await read(t.wav()), { channels: 1, rate: 45_600, samples: [0, 16384, -16383, 32767, -32767, 32767, -32767] });
});

test("stereo keeps its channels side by side and counts its time once", async () => {
  const t = new SoundTape(48_000, 2);
  t.push(new Float32Array(2 * 24_000).map((_, i) => (i % 2 ? -0.25 : 0.25)));
  assert.equal(t.seconds, 0.5);
  const { channels, samples } = await read(t.wav());
  assert.equal(channels, 2);
  assert.deepEqual(samples.slice(-2), [8192, -8192]);
});

test("a rate that is no whole number is rounded in the header only", async () => {
  const t = new SoundTape(44_117.647, 1);
  assert.ok(t.takes(new Float32Array(1), 44_117.647, 1));
  t.push(new Float32Array(10));
  assert.equal((await read(t.wav())).rate, 44_118);
});

test("nothing is lost or moved where one part of a long recording ends", async () => {
  const t = new SoundTape(48_000, 1);
  const n = 70_000;
  for (let c = 0; c < 40; c++) t.push(Float32Array.from({ length: n }, (_, i) => ((c * n + i) % 30_000) / 32_767));
  assert.equal(t.bytes, 44 + 2 * 40 * n);
  const wav = t.wav();
  assert.equal(wav.size, t.bytes);
  const { samples } = await read(wav);
  assert.equal(samples.findIndex((v, i) => v !== i % 30_000), -1);
});

test("another rate, other channels or a full file need the next one", () => {
  const t = new SoundTape(48_000, 1, 44 + 200);
  const s = new Float32Array(60);
  assert.ok(t.takes(s, 48_000, 1));
  assert.ok(!t.takes(s, 32_000, 1));
  assert.ok(!t.takes(s, 48_000, 2));
  t.push(s);
  assert.ok(!t.takes(s, 48_000, 1));
});

test("lengths read as on a clock", () => {
  assert.deepEqual([0, 7.9, 60, 750, 3723].map(lasting), ["0:00", "0:07", "1:00", "12:30", "1:02:03"]);
});
