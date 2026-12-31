// node --experimental-strip-types --test src/epg.test.ts
import assert from "node:assert/strict";
import { test } from "node:test";

import type { Channel } from "./channels.ts";
import { addGuide, byDay, guideOf, guideTime, joinGuides, onNow, type TvGuide } from "./epg.ts";
import type { TvGuideNews } from "./radio/protocol.ts";

/** 22 December 2026, noon UTC. */
const NOON = 1_797_940_800_000;
const MIN = 60_000;
const DAY = 86_400_000;

type Told = TvGuideNews["channels"][number]["events"];
/** Begins so many minutes after noon, lasts so long. */
const event = (after: number, minutes: number, title: string): Told[number] => ({ at: NOON / 1000 + after * 60, for_s: minutes * 60, title });
const news = (events: Told, more: Partial<TvGuideNews["channels"][number]> = {}, utc = NOON / 1000): TvGuideNews => ({
  utc,
  channels: [{ original_network_id: 1, ts_id: 2, service: 3, events, ...more }],
});
const shown = (g: TvGuide) => g.channels.map((c) => c.events.map((e) => [(e.at - NOON) / MIN, e.title]));

test("a guide fills in, and what is told later holds", () => {
  let g = addGuide(undefined, news([event(-30, 60, "Match"), event(30, 30, "News")]), NOON);
  g = addGuide(g, news([event(60, 90, "Film")]), NOON + MIN);
  assert.deepEqual(shown(g), [[[-30, "Match"], [30, "News"], [60, "Film"]]]);
  // the match runs on: what began meanwhile begins later
  g = addGuide(g, news([event(-30, 80, "Match"), event(50, 30, "News")]), NOON + 2 * MIN);
  assert.deepEqual(shown(g), [[[-30, "Match"], [50, "News"]]]);
  // and an hour later it is over
  g = addGuide(g, news([event(80, 60, "Film")], {}, NOON / 1000 + 3600), NOON + 60 * MIN);
  assert.deepEqual(shown(g), [[[50, "News"], [80, "Film"]]]);
});

test("a visit doesn't grow without limit", () => {
  const half = Array.from({ length: 3000 }, (_, i) => event(i * 5, 5, `${i}`));
  const g = addGuide(undefined, { utc: NOON / 1000, channels: Array.from({ length: 30 }, (_, service) => ({ original_network_id: null, ts_id: 1, service, events: half })) }, NOON);
  const n = g.channels.reduce((a, c) => a + c.events.length, 0);
  assert.ok(n <= 6000 && n > 5900, String(n));
  // the furthest go, of every channel alike
  assert.ok(g.channels.every((c) => c.events.length === g.channels[0].events.length));
  // a year ahead is a mistake
  assert.deepEqual(addGuide(undefined, news([event(365 * 1440, 60, "Next year")]), NOON).channels, []);
});

test("a clock that counts in the time of the place is made up for off the air, not in a recording", () => {
  // nine hours ahead, and half a minute old
  const japan = news([event(540, 30, "News")], {}, (NOON + 540 * MIN - 30_000) / 1000);
  assert.deepEqual(shown(addGuide(undefined, japan, NOON)), [[[0, "News"]]]);
  const taped = addGuide(undefined, japan, null);
  assert.deepEqual([taped.now, shown(taped)], [NOON + 540 * MIN - 30_000, [[[540, "News"]]]]);
});

test("in a recording it is the time the recording was made", () => {
  const guide = addGuide(undefined, news([event(0, 30, "News")]), null);
  const visit = { id: 1, start: 1, last: 1, guide };
  assert.equal(guideTime(visit, NOON + 9 * DAY), NOON + 9 * DAY);
  assert.equal(guideTime({ ...visit, recording: "a|1" }, NOON + 9 * DAY), NOON);
  assert.equal(guideTime(null, 5), 5);
});

test("a channel finds its guide", () => {
  const channel = (network: number | null, ts_id: number | null, id: number) => {
    const ts = { ts_id, original_network_id: network, network_id: null, services: [] };
    return { service: { id }, entry: { key: "x", identity: { dvbt: { bandwidth_mhz: 8, data: { ts } } } } } as unknown as Channel;
  };
  const g = addGuide(addGuide(undefined, news([event(0, 30, "Ours")]), NOON), news([event(0, 30, "Theirs")], { original_network_id: 9 }), NOON);
  const titles = (c: Channel, now = NOON) => guideOf(g, c, now).map((e) => e.title);
  assert.deepEqual(titles(channel(1, 2, 3)), ["Ours"]);
  assert.deepEqual(titles(channel(9, 2, 3)), ["Theirs"]);
  // the description table never came, and the network is not known by its own number
  assert.deepEqual(titles(channel(null, 2, 3)), ["Ours"]);
  assert.deepEqual(titles(channel(1, 2, 4)), []);
  assert.deepEqual(titles(channel(1, null, 3)), []);
  assert.deepEqual(titles(channel(1, 2, 3), NOON + 31 * MIN), []);
  assert.deepEqual(guideOf(undefined, channel(1, 2, 3), NOON), []);
});

test("days begin at midnight here, and what is on now is today's", () => {
  const at = (day: number, h: number) => new Date(2026, 11, day, h).getTime();
  const now = at(22, 1);
  const events = [
    { at: at(21, 23), for_s: 3 * 3600, title: "Late film" },
    { at: at(22, 9), for_s: 3600, title: "Morning" },
    { at: at(23, 0), for_s: 3600, title: "Midnight" },
  ];
  assert.deepEqual(byDay(events, now).map((d) => d.events.map((e) => e.title)), [["Late film", "Morning"], ["Midnight"]]);
  assert.equal(onNow(events, now)?.title, "Late film");
  assert.equal(onNow(events, at(22, 3)), null);
});

test("two copies of a guide make one", () => {
  const a = addGuide(undefined, news([event(0, 30, "News"), event(30, 30, "Weather")]), NOON);
  const b = addGuide(undefined, news([event(30, 60, "Match")], {}, NOON / 1000 + 600), NOON + 10 * MIN);
  assert.deepEqual(shown(joinGuides(a, b)), [[[0, "News"], [30, "Match"]]]);
  assert.deepEqual(joinGuides(b, a), joinGuides(a, b));
});
