// node --experimental-strip-types --test src/element-sound.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { nextStep } from "./element-sound.ts";
import { mp4Head, mp4Piece } from "./mp4.ts";
import type { SoundCodec } from "./radio/protocol.ts";

const CODEC: SoundCodec = { kind: "usac", codec: "mp4a.40.42", name: "xHE-AAC", sample_rate: 38_400, channels: 1, description: [0xf9, 0x5e, 1, 2, 3], frame_samples: 4096 };

type Box = { name: string; at: number; body: DataView };

/** The boxes in a stretch of a file; those of a box with others inside begin after `skip` bytes. */
function boxes(v: DataView, skip = 0): Box[] {
  const out: Box[] = [];
  for (let at = skip; at < v.byteLength; ) {
    const size = v.getUint32(at);
    const name = String.fromCharCode(...[4, 5, 6, 7].map((i) => v.getUint8(at + i)));
    out.push({ name, at, body: new DataView(v.buffer, v.byteOffset + at + 8, size - 8) });
    at += size;
  }
  return out;
}

const view = (b: Uint8Array) => new DataView(b.buffer, b.byteOffset, b.byteLength);
const find = (v: DataView, ...path: string[]): DataView => path.reduce((v, name) => boxes(v).find((b) => b.name === name)!.body, v);

test("the head says what the sound is", () => {
  const head = view(mp4Head(CODEC));
  assert.deepEqual(boxes(head).map((b) => b.name), ["ftyp", "moov"]);
  assert.deepEqual(boxes(find(head, "moov")).map((b) => b.name), ["mvhd", "trak", "mvex"]);
  assert.equal(find(head, "moov", "trak", "mdia", "mdhd").getUint32(12), 38_400);
  const described = find(head, "moov", "trak", "mdia", "minf", "stbl", "stsd");
  const [mp4a] = boxes(described, 8);
  assert.equal(mp4a.name, "mp4a");
  assert.equal(mp4a.body.getUint16(16), 1);
  assert.equal(mp4a.body.getUint16(24), 38_400);
  const [esds] = boxes(mp4a.body, 28);
  const bytes = [...new Uint8Array(esds.body.buffer, esds.body.byteOffset, esds.body.byteLength)];
  // the configuration of the decoder, after its tag and length
  assert.deepEqual(bytes.slice(-10, -3), [5, 5, ...CODEC.description]);
});

test("a piece holds its frames, their place in time and where decoding may begin", () => {
  const frames = [[0x80, 1, 2], [0x10, 3], [0x90, 4, 5, 6]].map((f) => Uint8Array.from(f));
  const piece = mp4Piece(7, 2 ** 32 + 5, frames, 4096, (f) => f[0] >= 0x80);
  const v = view(piece);
  const [moof, mdat] = boxes(v);
  assert.deepEqual([moof.name, mdat.name], ["moof", "mdat"]);
  assert.equal(find(v, "moof", "mfhd").getUint32(4), 7);
  const time = find(v, "moof", "traf", "tfdt");
  assert.deepEqual([time.getUint32(4), time.getUint32(8)], [1, 5]);
  const run = find(v, "moof", "traf", "trun");
  assert.equal(run.getUint32(4), 3);
  // the frames begin where the piece says
  assert.deepEqual([...piece.slice(run.getUint32(8))], frames.flatMap((f) => [...f]));
  const told = [0, 1, 2].map((i) => [0, 4, 8].map((o) => run.getUint32(12 + 12 * i + o)));
  assert.deepEqual(told, [[4096, 3, 0x02000000], [4096, 2, 0x01010000], [4096, 4, 0x02000000]]);
});

test("the element plays when enough sound waits, and stands still at a hole for as long as it lasts", () => {
  assert.deepEqual(nextStep(0, false, [], 0), { play: false });
  assert.deepEqual(nextStep(0, false, [{ from: 0, to: 0.5 }], 0), { play: false });
  assert.deepEqual(nextStep(0, false, [{ from: 0, to: 1 }], 0), { play: true });
  // the first frame came after some that were lost
  assert.deepEqual(nextStep(0, false, [{ from: 0.3, to: 1.4 }], 0), { play: true, seek: 0.3 });
  const hole = [{ from: 0, to: 2 }, { from: 2.4, to: 3.2 }];
  assert.deepEqual(nextStep(1, true, hole, 0.05), { play: true });
  // it stops a little before the hole
  assert.deepEqual(nextStep(1.9, true, hole, 0.4), { play: true });
  assert.deepEqual(nextStep(1.9, true, hole, 0.55), { play: true, seek: 2.4 });
  // little has come behind the hole yet
  assert.deepEqual(nextStep(1.9, true, [hole[0], { from: 2.4, to: 2.6 }], 0.55), { play: true });
  // all is played: it waits until there is enough again
  assert.deepEqual(nextStep(3, true, hole, 0), { play: true });
  assert.deepEqual(nextStep(3.1, true, hole, 0.2), { play: false });
  assert.deepEqual(nextStep(3.1, false, hole, 0.2), { play: false });
  assert.deepEqual(nextStep(3.1, false, [hole[0], { from: 2.4, to: 4 }], 0.2), { play: true });
  assert.deepEqual(nextStep(3.1, false, [...hole, { from: 5, to: 6 }], 0.2), { play: true });
  // too much waits: it catches up
  assert.deepEqual(nextStep(1, true, [{ from: 0, to: 9 }], 0), { play: true, seek: 8.2 });
});
