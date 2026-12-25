// node --experimental-strip-types --test src/recordings.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { CannotOpen, floats, openRecording, tuning } from "./recordings.ts";
import { sigmfArchive, tar } from "./sigmf.ts";

/** 0.1 s at 250 kS/s of bytes that differ. */
const BYTES = Uint8Array.from({ length: 50_000 }, (_, i) => (i * 7) & 0xff);
const enc = new TextEncoder();
const file = (name: string, ...parts: BlobPart[]) => new File(parts, name);
const bytes = async (b: Blob) => new Uint8Array(await b.arrayBuffer());
const refuses = (files: File[], says: RegExp) => assert.rejects(openRecording(files), (e) => e instanceof CannotOpen && says.test(e.message));

const meta = (more: Record<string, unknown> = {}, capture: Record<string, unknown> = { "core:frequency": 433.92e6 }) =>
  JSON.stringify({ global: { "core:datatype": "cu8", "core:sample_rate": 250_000, "core:version": "1.0.0", ...more }, captures: [capture], annotations: [] });

/** A WAV of 0.1 s at 250 kS/s. */
function wav({ channels = 2, kind = 1, bits = 16, tuned = 0, dataSize = 100_000 }: { channels?: number; kind?: number; bits?: number; tuned?: number; dataSize?: number } = {}): BlobPart[] {
  const chunk = (id: string, body: Uint8Array<ArrayBuffer>, size = body.length) => [enc.encode(id), new Uint8Array(new Uint32Array([size]).buffer), body];
  const fmt = new DataView(new ArrayBuffer(16));
  fmt.setUint16(0, kind, true);
  fmt.setUint16(2, channels, true);
  fmt.setUint32(4, 250_000, true);
  fmt.setUint16(14, bits, true);
  const auxi = new DataView(new ArrayBuffer(64));
  auxi.setUint32(32, tuned, true);
  return [enc.encode("RIFF"), new Uint8Array(4), enc.encode("WAVE"), ...chunk("fmt ", new Uint8Array(fmt.buffer)), ...(tuned ? chunk("auxi", new Uint8Array(auxi.buffer)) : []), ...chunk("data", new Uint8Array(100_000), dataSize)];
}

test("what the app records opens again", async () => {
  const { file: name, blob } = sigmfArchive(
    { name: "sdretriever_100.000MHz_20260102T030405Z", sampleRate: 250_000, centerHz: 99.75e6, signalHz: 100e6, start: new Date("2026-01-02T03:04:05Z"), hw: "HackRF One", lowerHz: 99.9e6, upperHz: 100.1e6 },
    BYTES.slice().buffer,
  );
  const r = await openRecording([file(name, blob)]);
  assert.deepEqual({ ...r, samples: 0 }, { name: "sdretriever_100.000MHz_20260102T030405Z", samples: 0, format: "ci8", sampleRate: 250_000, centerHz: 99.75e6 });
  assert.deepEqual(await bytes(r.samples), BYTES);
});

test("the two files of a SigMF recording, in any order, but not one of them alone", async () => {
  const [m, d] = [file("a.sigmf-meta", meta()), file("a.sigmf-data", BYTES)];
  for (const pair of [[m, d], [d, m]]) {
    const r = await openRecording(pair);
    assert.deepEqual([r.name, r.format, r.sampleRate, r.centerHz, r.samples.size], ["a", "cu8", 250_000, 433.92e6, 50_000]);
  }
  await refuses([m], /both files/);
  await refuses([d], /both files/);
});

test("other programs' archives: without a folder, with long names, with more in them", async () => {
  const long = `${"x".repeat(120)}/b`;
  const entry = (name: string, data: Uint8Array<ArrayBuffer>) => ({ name, data });
  const archive = tar([
    entry("README", enc.encode("hello")),
    entry("././@LongLink", enc.encode(`${long}.sigmf-meta\0`)),
    entry("cut", enc.encode(meta())),
    entry("././@LongLink", enc.encode(`${long}.sigmf-data\0`)),
    entry("cut", BYTES),
  ]);
  // GNU tar marks the long names with an entry of kind L
  const raw = await bytes(archive);
  for (let at = 0; at < raw.length; at += 512) if (new TextDecoder().decode(raw.subarray(at, at + 13)) === "././@LongLink") raw[at + 156] = "L".charCodeAt(0);
  assert.equal((await openRecording([file("b.sigmf", raw)])).samples.size, 50_000);
  assert.equal((await openRecording([file("c.sigmf", tar([entry("c.sigmf-meta", enc.encode(meta())), entry("c.sigmf-data", BYTES)]))])).centerHz, 433.92e6);
  await refuses([file("d.sigmf", tar([entry("c.sigmf-meta", enc.encode(meta()))]))], /opens IQ recordings/);
  await refuses([file("e.sigmf", BYTES)], /opens IQ recordings/);
});

test("SigMF that can't be played is refused", async () => {
  const open = (m: string) => [file("a.sigmf-meta", m), file("a.sigmf-data", BYTES)];
  for (const datatype of ["rf32_le", "cf64_le", "toString", 7]) await refuses(open(meta({ "core:datatype": datatype })), /opens IQ recordings/);
  await refuses(open(meta({ "core:num_channels": 2 })), /opens IQ recordings/);
  await refuses(open(meta({ "core:sample_rate": 0 })), /opens IQ recordings/);
  await refuses(open(meta({}, {})), /frequency/);
  await refuses(open("{"), /opens IQ recordings/);
  await refuses(open("null"), /opens IQ recordings/);
});

test("names of raw recordings, as programs write them", () => {
  const at = (name: string, centerHz: number, sampleRate: number) => assert.deepEqual(tuning(name), { centerHz, sampleRate }, name);
  at("433920kHz_2280000sps_7", 433.92e6, 2.28e6);
  at("433.92MHz_2.4MSps", 433.92e6, 2.4e6);
  at("2.4Msps 433.92 MHz", 433.92e6, 2.4e6);
  at("g001_433.92M_250k", 433.92e6, 250e3);
  at("gqrx_20260102_030405_433920000_2400000_fc", 433.92e6, 2.4e6);
  at("HackRF_20260102_030405Z_1090000kHz_8000000", 1090e6, 8e6);
  at("noise-2026-01-02-f137900000-fs1000000", 137.9e6, 1e6);
  for (const name of ["capture", "test_12", "20260102_030405", "433.92MHz", "2400000", "250k_433.92M"]) assert.equal(tuning(name), null, name);
});

test("raw recordings: the format is in the extension, or in the name where it says nothing", async () => {
  const format = async (name: string) => (await openRecording([file(name, BYTES)])).format;
  assert.equal(await format("433.92M_250k.cs8"), "ci8");
  assert.equal(await format("433.92M_250k.CU8"), "cu8");
  assert.equal(await format("433.92M_250k.cs16"), "ci16_le");
  assert.equal(await format("433.92M_250k.cf32"), "cf32_le");
  assert.equal(await format("433.92M_250k.bin"), "cu8");
  assert.equal(await format("433.92M_250k_cs8.bin"), "ci8");
  assert.equal(await format("gqrx_20260102_030405_433920000_250000_fc.raw"), "cf32_le");
  await refuses([file("recording.cu8", BYTES)], /file name/);
  await refuses([file("433.92M_250k.txt", BYTES)], /opens IQ recordings/);
  await refuses([file("433.92M_250k.cu8", BYTES.subarray(0, 1000))], /too short/);
  await refuses([], /opens IQ recordings/);
});

test("half a sample at the end is left out", async () => {
  assert.equal((await openRecording([file("433.92M_250k.cs16", BYTES, new Uint8Array(3))])).samples.size, 50_000);
});

test("WAV: the frequency is in its own chunk or in the name", async () => {
  const r = await openRecording([file("SDRuno_20260102_030405Z_7100kHz.wav", ...wav())]);
  assert.deepEqual([r.format, r.sampleRate, r.centerHz, r.samples.size], ["ci16_le", 250_000, 7.1e6, 100_000]);
  assert.equal((await openRecording([file("HDSDR_20260102_030405Z.wav", ...wav({ tuned: 145e6 }))])).centerHz, 145e6);
  assert.equal((await openRecording([file("7100kHz.wav", ...wav({ kind: 3, bits: 32 }))])).format, "cf32_le");
  for (const dataSize of [0, 0xffffffff]) assert.equal((await openRecording([file("7100kHz.wav", ...wav({ dataSize }))])).samples.size, 100_000, "a program that never came to write the size");
  await refuses([file("7100kHz.wav", ...wav({ channels: 1 }))], /one channel/);
  await refuses([file("7100kHz.wav", ...wav({ bits: 24 }))], /opens IQ recordings/);
  await refuses([file("music.wav", ...wav())], /file name/);
});

test("samples come out as floats around zero", () => {
  const near = (a: Float32Array, b: number[]) => assert.ok(a.length === b.length && a.every((v, i) => Math.abs(v - b[i]) < 1e-6), `${a} is not ${b}`);
  near(floats(new Uint8Array([0, 64, 128, 255]).buffer, "ci8"), [0, 0.5, -1, -1 / 128]);
  near(floats(new Uint8Array([0, 255]).buffer, "cu8"), [-1, 1]);
  near(floats(new Uint8Array([0, 0x40, 0, 0x80]).buffer, "ci16_le"), [0.5, -1]);
  near(floats(new Uint8Array([0x40, 0, 0x80, 0]).buffer, "ci16_be"), [0.5, -1]);
  near(floats(new Uint8Array([0, 0, 0, 0x3f, 0, 0, 0x80, 0xbf]).buffer, "cf32_le"), [0.5, -1]);
  near(floats(new Uint8Array([0x3f, 0, 0, 0, 0xbf, 0x80, 0, 0]).buffer, "cf32_be"), [0.5, -1]);
});
