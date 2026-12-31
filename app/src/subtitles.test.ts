import assert from "node:assert/strict";
import { test } from "node:test";
import type { TvText } from "./radio/protocol.ts";
import { pickSubtitles, SubtitleQueue } from "./subtitles.ts";
import { TvClock } from "./tv-video.ts";

const text = (kind: TvText["kind"], language: string, hearing = false): TvText => ({ kind, language, hearing, page: 888 });

test("subtitles in the reader's language come first, as pictures if they can", () => {
  const texts = [text("teletext", "pol"), text("page", "ger"), text("page", "pol", true), text("page", "pol"), text("pictures", "pol", true), text("pictures", "eng")];
  assert.equal(pickSubtitles(texts, ["pl-PL", "en-US"]), 3);
  assert.equal(pickSubtitles(texts, ["en-US", "pl"]), 5);
  assert.equal(pickSubtitles(texts, ["de"]), 1);
  // none in a language of the reader's: the first that is not for the deaf
  assert.equal(pickSubtitles(texts, ["fr"]), 5);
  assert.equal(pickSubtitles([text("page", "?!"), text("page", "pol")], ["fr"]), 0);
  assert.equal(pickSubtitles([text("teletext", "pol")], ["pl"]), null);
  assert.equal(pickSubtitles([], ["pl"]), null);
});

test("each stands from its time until the next one or its end", () => {
  const clock = new TvClock();
  const q = new SubtitleQueue();
  const [one, two] = [() => {}, () => {}];
  q.push({ at: 5000, ms: 1000, draw: two });
  q.push({ at: 1000, ms: 9000, draw: one });
  q.push({ at: 3000, ms: 9000, draw: null });
  // no picture and no sound yet: nobody knows when that is
  assert.equal(q.next(clock, 0), undefined);
  clock.sound(300, 0, 0); // 700 ms ahead, so 1000 comes at 1400
  assert.equal(q.next(clock, 1300), undefined);
  assert.equal(q.next(clock, 1400), one);
  assert.equal(q.next(clock, 1500), undefined);
  assert.equal(q.next(clock, 3400), null);
  assert.equal(q.next(clock, 5400), two);
  assert.equal(q.next(clock, 6300), undefined);
  assert.equal(q.next(clock, 6400), null);
  assert.equal(q.next(clock, 6500), undefined);
});

test("one that is over before anybody saw it is not shown, and one for the same time replaces it", () => {
  const clock = new TvClock();
  clock.sound(0, 0, 0);
  const q = new SubtitleQueue();
  const [one, two] = [() => {}, () => {}];
  q.push({ at: 1000, ms: 500, draw: one });
  assert.equal(q.next(clock, 9000), null);
  q.push({ at: 9000, ms: 5000, draw: one });
  q.push({ at: 9000, ms: 5000, draw: two });
  // a stream that started over: its old times never come
  q.push({ at: 900_000, ms: 5000, draw: one });
  assert.equal(q.next(clock, 9800), two);
  assert.equal(q.next(clock, 900_800), null);
});
