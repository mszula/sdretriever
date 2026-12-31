// node --experimental-strip-types --test src/balloon.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";
import { pictureKey, pictureOfBalloon } from "./pictures.ts";
import type { BalloonPicture } from "./radio/protocol.ts";
import { sondesHeard } from "./radio/sessions.ts";
import { titleOf } from "./sonde.ts";

const picture = (over: Partial<BalloonPicture>): BalloonPicture => ({ id: 1, callsign: "DEMO-2", width: 16, height: 16, packets: 5, whole: false, open: true, at_s: 2, last_s: 3, ...over });

test("a balloon's picture is sent as it grows, and once more when it has ended", () => {
  let pictures: BalloonPicture[] = [];
  let seconds = 0;
  const heard = sondesHeard(443.5e6);
  const listener = { seconds: () => seconds, frames: () => 1, unnamed: () => undefined, sondes: () => [], pictures: () => pictures, picture: () => new Uint8Array(16 * 16 * 4) };
  const at = (s: number, ...now: BalloonPicture[]) => {
    [seconds, pictures] = [s, now];
    const m = heard(listener);
    return m.type === "sondes" ? m.drawn.map((d) => d.id) : null;
  };
  const steps = [
    at(1, picture({})),
    at(2, picture({ packets: 40 })),
    at(4, picture({ packets: 120 })),
    at(8, picture({ packets: 120 })),
    at(9, picture({ packets: 130, open: false, whole: true }), picture({ id: 2, packets: 3 })),
    at(10, picture({ packets: 130, open: false, whole: true }), picture({ id: 2, packets: 30 })),
  ];
  assert.deepEqual(steps, [[1], [], [1], [], [1, 2], []]);
});

test("a picture saved while it was coming gives way to the whole one", () => {
  const [half, whole] = [pictureOfBalloon(picture({}), 443.5e6, 1000), pictureOfBalloon(picture({ whole: true, last_s: 30 }), 443.5e6, 1000)];
  assert.equal(pictureKey(half), pictureKey(whole));
  assert.deepEqual([whole.kind, whole.from, whole.at, whole.last, whole.whole], ["ssdv", "DEMO-2", 3000, 31_000, true]);
});

test("a balloon with a camera is no radiosonde either", () => {
  assert.equal(titleOf("Wenet DEMO-2"), "Balloon Wenet DEMO-2");
});
