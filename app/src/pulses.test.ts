// node --experimental-strip-types --test src/pulses.test.ts
// rtl_433's analyser output (25.12, run in WebAssembly with "-s 1000k -A -F json -F log", stdout and stderr in
// order) turned into packets and unrecognised transmitters.
import assert from "node:assert/strict";
import { test } from "node:test";

import { PULSES, parseAnalyser, unknownTransmitters } from "./pulses.ts";

/** One press of a fixed-code remote as rtl_433 analyses it (the 25th bit is the sync pulse). */
function remotePacket(t: number, code = "5a0c3d8"): string[] {
  return [
    `Detected OOK package\t@${t}s`,
    "Analyzing pulses...",
    "Total count:   25,  width: 33.95 ms\t\t(33954 S)",
    "Pulse width distribution:",
    " [ 0] count:   13,  width: 1050 us [1050;1054]\t(1050 S)",
    " [ 1] count:   12,  width:  350 us [350;351]\t( 350 S)",
    "RSSI: -6.7 dB SNR: 22.2 dB Noise: -28.9 dB",
    "Guessing modulation: Pulse Width Modulation with fixed period",
    "view at https://triq.org/pdv/#AAB103041A015D292D8190819090819081818181819090818181819090909081909255",
    "Attempting demodulation... short_width: 350, long_width: 1050, reset_limit: 1051, sync_width: 0",
    "Use a flex decoder with -X 'n=name,m=OOK_PWM,s=350,l=1050,r=1051,g=0,t=280,y=0'",
    `pulse_slicer_pwm: Analyzer Device codes [{25}${code}]`,
    "",
  ];
}

const station = [
  "Detected FSK package\t@0.100001s",
  '{"time" : "@0.100001s", "model" : "Fineoffset-WH65B", "id" : 191, "temperature_C" : 11.800}',
  "Analyzing pulses...",
  "Total count:   61,  width: 11.27 ms\t\t(11270 S)",
  "Guessing modulation: Non Return to Zero coding (Pulse Code)",
  "Attempting demodulation... short_width: 58, long_width: 58, reset_limit: 59392, sync_width: 0",
  "Use a flex decoder with -X 'n=name,m=FSK_PCM,s=58,l=58,r=59392'",
  "pulse_slicer_pcm: Analyzer Device codes [{184}aaaaaaaaaaaa2dd424bf0ae2064e0802004a000100008f07]",
  "",
];

const lines = [
  "rtl_433 version 25.12 branch  at 202512121350 inputs file rtl_tcp",
  "Input: Test mode active. Reading samples from file: cu8:/in.cu8",
  ...remotePacket(0.010001),
  ...remotePacket(0.054801),
  ...station,
  ...remotePacket(0.099601),
  "Detected OOK package\t@0.5s",
  "Analyzing pulses...",
  "Total count:    1,  width: 0.20 ms\t\t(  200 S)",
  "Guessing modulation: Single pulse detected. Probably Frequency Shift Keying or just noise...",
  "",
];

test("packets: modulation, timings, bits, and whether a decoder knew them", () => {
  const p = parseAnalyser(lines);
  assert.equal(p.length, 5);
  assert.deepEqual(p[0], {
    t: 0.010001,
    kind: "OOK",
    known: false,
    pulses: 25,
    m: "OOK_PWM",
    shortUs: 350,
    longUs: 1050,
    syncUs: null,
    flex: "n=name,m=OOK_PWM,s=350,l=1050,r=1051,g=0,t=280,y=0",
    rows: [{ bits: 25, hex: "5a0c3d8" }],
  });
  assert.equal(p[2].kind, "FSK");
  assert.equal(p[2].known, true);
  assert.equal(p[4].m, null);
  assert.deepEqual(p[4].rows, []);
});

test("one transmitter per fixed code, repeats counted, known packets left to their decoder", () => {
  const ev = unknownTransmitters(parseAnalyser(lines));
  assert.equal(ev.length, 1);
  assert.deepEqual(ev[0], {
    model: PULSES,
    id: "OOK_PWM/25/5a0c3d8",
    time: "@0.010001s",
    modulation: "OOK_PWM",
    bits: 25,
    code: "5a0c3d8",
    repeats: 3,
    short_us: 350,
    long_us: 1050,
    flex: "n=name,m=OOK_PWM,s=350,l=1050,r=1051,g=0,t=280,y=0",
  });
});

test("two buttons are two transmitters; a single short packet is not enough", () => {
  const ev = unknownTransmitters(parseAnalyser([...remotePacket(1), ...remotePacket(1.05), ...remotePacket(2, "5a0c3e8"), ...remotePacket(2.05, "5a0c3e8"), ...remotePacket(3, "123456")]));
  assert.deepEqual(ev.map((e) => e.code), ["5a0c3d8", "5a0c3e8"]);
});

test("long messages that change (a sensor's readings) stay one transmitter", () => {
  const sensor = (t: number, hex: string) => [
    `Detected OOK package\t@${t}s`,
    "Analyzing pulses...",
    "Total count:   41,  width: 40.00 ms\t\t(40000 S)",
    "Attempting demodulation... short_width: 500, long_width: 1000, reset_limit: 4001, sync_width: 0",
    "Use a flex decoder with -X 'n=name,m=OOK_PPM,s=500,l=1000,g=1001,r=4001'",
    `pulse_slicer_ppm: Analyzer Device codes [{40}${hex}]`,
  ];
  const ev = unknownTransmitters(parseAnalyser([...sensor(1, "a1b2c3d4e5"), ...sensor(31, "a1b2c3d4f0")]));
  assert.equal(ev.length, 1);
  assert.equal(ev[0].id, "OOK_PPM/40");
  assert.equal(ev[0].code, "a1b2c3d4f0");
  assert.equal(ev[0].variants, 2);
  assert.equal(ev[0].repeats, 2);
});

test("a packet of the kind a decoder read in the same capture is taken for that device", () => {
  const badStation = station.map((l) => (l.startsWith("{") ? "" : l.replace("@0.100001s", "@16.1s")));
  const ev = unknownTransmitters(parseAnalyser([...station, ...badStation, ...badStation, ...remotePacket(20), ...remotePacket(20.05)]));
  assert.deepEqual(ev.map((e) => e.modulation), ["OOK_PWM"]);
});
