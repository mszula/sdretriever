// node --experimental-strip-types --test src/picture.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import { DELAY_MS, PictureClock } from "./picture-player.ts";
import { Backlog } from "./radio/backlog.ts";
import { pictureBand, picturePlace } from "./radio/picture-chain.ts";
import { RADIO_KINDS, RADIOS } from "./radio/radios.ts";
import { sameVideo } from "./video-pieces.ts";

const FS = 10e6;
const BLOCK = 131_072;

test("a decoder that keeps up gets the whole stream", () => {
  const b = new Backlog(FS);
  for (let i = 0; i < 1000; i++) {
    assert.equal(b.take(BLOCK), 0);
    b.done(BLOCK);
  }
  assert.equal(b.dropped(), 0);
});

test("one that falls behind misses long pieces, and is told how long", () => {
  const b = new Backlog(FS);
  let [sent, told, left, waiting, gaps] = [0, 0, 0, 0, 0];
  // half as fast as the stream
  for (let i = 0; i < 4000; i++) {
    const before = b.take(BLOCK);
    if (before === null) left += BLOCK;
    else {
      sent += BLOCK;
      told += before;
      waiting += BLOCK;
      if (before) gaps++;
    }
    assert.ok(waiting <= 0.7 * FS + BLOCK, "no more waits than 0.7 s");
    if (i % 2 && waiting) {
      b.done(BLOCK);
      waiting -= BLOCK;
    }
  }
  assert.equal(sent + left, 4000 * BLOCK);
  // the last gap may not be over yet
  assert.ok(left - told >= 0 && left - told < 1.5 * FS, `${left} left out, told of ${told}`);
  assert.ok(gaps > 10 && left / gaps > 0.5 * FS, `${gaps} gaps`);
  const share = b.dropped();
  assert.ok(Math.abs(share - left / (sent + left)) < 1e-9 && Math.abs(share - 0.5) < 0.05, String(share));
  assert.equal(b.dropped(), 0);
});

test("a picture and the sound received with it are due together", () => {
  const c = new PictureClock();
  assert.equal(c.came(1000, 5000), DELAY_MS);
  // the next ones come in unevenly and are due evenly
  assert.equal(c.came(1020, 5045), DELAY_MS - 25);
  assert.equal(c.came(1040, 5046), DELAY_MS - 6);
  assert.equal(c.until(1040, 5046), DELAY_MS - 6);
});

test("the clock is set back for what comes late, and forward when the decoder has caught up", () => {
  const c = new PictureClock();
  c.came(0, 0);
  assert.equal(c.came(20, 400), DELAY_MS);
  assert.equal(c.came(40, 420), DELAY_MS);
  // a gap in the stream: what comes now is far ahead of the clock
  assert.equal(c.came(2000, 460), DELAY_MS);
  assert.equal(c.came(2020, 480), DELAY_MS);
});

test("a wide stream holds the whole TV channel", () => {
  const at = picturePlace(575.25e6, false, 20e6);
  assert.equal(at.fs, 10e6);
  const { offsetHz, widthHz } = pictureBand(575.25e6, false, at);
  const [lo, hi] = [at.centerHz + offsetHz - widthHz / 2, at.centerHz + offsetHz + widthHz / 2].map((hz) => hz - 575.25e6);
  // the sound of D/K is 6.5 MHz above the vision carrier
  assert.ok(lo <= -1.2e6 && hi >= 6.7e6, `${lo} to ${hi}`);
  // nothing that matters on the DC spike: neither the carrier, nor the colour, nor the sound of any system
  for (const hz of [0, 3.58e6, 4.43e6, 4.5e6, 5.5e6, 6e6, 6.5e6]) assert.ok(Math.abs(at.centerHz - 575.25e6 - hz) > 500e3, String(hz));
});

test("a narrow stream holds the vision carrier and as much above it as it can", () => {
  for (const max of [2.56e6, 2.5e6]) {
    const at = picturePlace(575.25e6, false, max);
    assert.equal(at.fs, max);
    const { offsetHz, widthHz } = pictureBand(575.25e6, false, at);
    const [lo, hi] = [offsetHz - widthHz / 2, offsetHz + widthHz / 2].map((hz) => at.centerHz + hz - 575.25e6);
    assert.ok(lo < -400e3 && hi > 1.6e6, `${lo} to ${hi}`);
    assert.ok(Math.max(Math.abs(offsetHz - widthHz / 2), Math.abs(offsetHz + widthHz / 2)) <= max / 2, "within the stream");
  }
});

test("a camera is received on its middle, as wide as the radio can", () => {
  const at = picturePlace(5740e6, true, 20e6);
  assert.deepEqual(at, { fs: 20e6, centerHz: 5740e6 });
  assert.deepEqual(pictureBand(5740e6, true, at), { offsetHz: 0, widthHz: 18e6 });
});

test("only what streams a camera's whole FM offers cameras", () => {
  const offers = (f: "picture" | "camera") => RADIO_KINDS.filter((k) => RADIOS[k].features.has(f));
  assert.deepEqual(offers("camera"), ["hackrf", "recording"]);
  assert.deepEqual(offers("picture"), ["hackrf", "rtlsdr", "airspy", "hydrasdr", "recording"]);
});

test("the pieces of a camera are one entry, another camera or a TV channel is another", () => {
  const piece = (cls: string, mhz: number, channelHz?: number, radio = "hackrf") =>
    ({ radio, s: { freq: mhz * 1e6 }, identity: { class: cls, freqHz: mhz * 1e6, channelHz, video: {} } }) as unknown as Parameters<typeof sameVideo>[0];
  assert.ok(sameVideo(piece("fm_video", 2414.0), piece("fm_video", 2415.1)));
  // the FPV channels are 20 MHz apart, or 19
  assert.ok(!sameVideo(piece("fm_video", 5740), piece("fm_video", 5760)));
  assert.ok(!sameVideo(piece("fm_video", 5740), piece("fm_video", 5740, undefined, "hackrf2")));
  assert.ok(sameVideo(piece("analog_tv", 591.25), piece("analog_tv", 591.26)));
  assert.ok(!sameVideo(piece("analog_tv", 591.25), piece("analog_tv", 584.74)));
  // those of a TV channel are told by the channel
  assert.ok(!sameVideo(piece("analog_tv", 575.25, 578e6), piece("analog_tv", 575.25, 578e6)));
});
