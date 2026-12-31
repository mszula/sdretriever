// node --experimental-strip-types --test src/coded-sound.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { CodedSound } from "./radio/coded-sound.ts";
import type { FromRadio, SoundCodec } from "./radio/protocol.ts";

const FRAME = 2048;
const CODEC: SoundCodec = { kind: "aac", codec: "mp4a.40.2", name: "AAC-LC", sample_rate: 48_000, channels: 1, description: [], frame_samples: FRAME } as SoundCodec;

/** A decoder as Chrome's: ones for each frame, a time counted by its own samples, and it breaks on a frame that begins with 9. */
class Decoder {
  state = "unconfigured";
  private at = 0;
  private readonly init: { output: (a: unknown) => void; error: (e: Error) => void };
  constructor(init: { output: (a: unknown) => void; error: (e: Error) => void }) {
    this.init = init;
  }
  configure() {
    this.state = "configured";
  }
  decode(chunk: { data: Uint8Array }) {
    if (chunk.data[0] === 9) throw new Error("broken");
    const timestamp = this.at;
    this.at += (FRAME / 48_000) * 1e6;
    this.init.output({ timestamp, sampleRate: 48_000, numberOfFrames: FRAME, numberOfChannels: 1, copyTo: (to: Float32Array) => to.fill(1), close: () => {} });
  }
  close() {
    this.state = "closed";
  }
}
const globals = globalThis as unknown as { AudioDecoder: unknown; EncodedAudioChunk: unknown };
globals.AudioDecoder = Decoder;
globals.EncodedAudioChunk = class {
  constructor(init: object) {
    Object.assign(this, init);
  }
};

/** What comes out of these frames, a letter for each: `s`ound or silence (`-`); in: `x` sound, `.` lost, `9` broken. */
function heard(...parts: string[]): string {
  const out: number[] = [];
  const sound = new CodedSound((m: FromRadio) => {
    if (m.type === "audio") out.push(...m.samples);
  });
  for (const p of parts) {
    const frames = [...p].filter((c) => c !== ".");
    sound.decode(Uint8Array.from(frames, (c) => (c === "9" ? 9 : 1)), Uint32Array.from(p, (c) => (c === "." ? 0 : 1)), CODEC);
  }
  sound.reset();
  assert.equal(out.length % FRAME, 0);
  return Array.from({ length: out.length / FRAME }, (_, i) => (out[i * FRAME] ? "s" : "-")).join("");
}

test("lost frames play as silence where they were", () => {
  assert.equal(heard("xxx..xx.x"), "sss--ss-s");
  // also when the loss goes over from one piece of the stream to the next
  assert.equal(heard("xx.", ".x"), "ss--s");
});

test("a second or more without sound is a restart, not a gap", () => {
  assert.equal(heard("xx" + ".".repeat(30) + "xx"), "ssss");
});

test("a frame that breaks the decoder costs that piece only", () => {
  assert.equal(heard("xx", "9xx", "xx"), "ss--ss");
});
