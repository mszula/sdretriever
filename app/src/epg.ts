// The programme guide: what television channels show in the coming days, as their multiplexes say it over and over
// (dsp/src/epg.rs). It comes in while a programme is watched and stays with the visit, until what it says is over.
import type { Channel } from "./channels.ts";
import { locale } from "./i18n.ts";
import type { TvGuideNews } from "./radio/protocol.ts";
import { multiplexOf } from "./tv.ts";
import type { Visit } from "./visits.ts";

/** Something a channel shows; `at` in ms since the epoch. */
export type GuideEvent = { at: number; for_s: number; title: string };

/** A channel by its network (ATSC has none), its transport stream and its service. */
export type GuideChannel = { network: number | null; ts: number; service: number; /** In the order they begin. */ events: GuideEvent[] };

export type TvGuide = {
  /** When the guide last came, ms since the epoch: in a recording, by the multiplex's clock when it was made. */
  now: number;
  channels: GuideChannel[];
};

const DAY_MS = 86_400_000;
/** Broadcasters give a week or so. A clock or a date gone wrong must not fill the visit. */
const MOST_DAYS = 9;
const MOST_OF_A_CHANNEL = 500;
const MOST = 6000;
const LONGEST_TITLE = 160;

const end = (e: GuideEvent) => e.at + e.for_s * 1000;
const same = (a: GuideChannel, b: GuideChannel) => a.network === b.network && a.ts === b.ts && a.service === b.service;

/** What is over goes, and what there is too much of, the furthest days first. */
function tidy(channels: GuideChannel[], now: number): TvGuide {
  const kept = channels.map((c) => ({ ...c, events: c.events.filter((e) => end(e) > now && e.at < now + MOST_DAYS * DAY_MS).slice(0, MOST_OF_A_CHANNEL) }));
  const all = kept.flatMap((c) => c.events.map((e) => e.at));
  const last = all.length > MOST ? all.sort((a, b) => a - b)[MOST] : Infinity;
  return { now, channels: kept.map((c) => ({ ...c, events: c.events.filter((e) => e.at < last) })).filter((c) => c.events.length) };
}

/** Where the later word on a time differs, it holds: a match that ran on moves everything after it. */
function over(old: GuideEvent[], news: GuideEvent[]): GuideEvent[] {
  return [...old.filter((o) => !news.some((n) => o.at === n.at || (o.at < end(n) && n.at < end(o)))), ...news].sort((a, b) => a.at - b.at);
}

function join(old: GuideChannel[], news: GuideChannel[], now: number): TvGuide {
  const out = [...old];
  for (const c of news) {
    const i = out.findIndex((x) => same(x, c));
    if (i < 0) out.push(c);
    else out[i] = { ...c, events: over(out[i].events, c.events) };
  }
  return tidy(out, now);
}

/** Two guides of one visit as one. */
export const joinGuides = (a: TvGuide, b: TvGuide): TvGuide => (a.now <= b.now ? join(a.channels, b.channels, b.now) : join(b.channels, a.channels, a.now));

const QUARTER_MS = 15 * 60_000;

/** Adds what the multiplex said since the last time. `clock`: the time here, when it is received off the air. Some
 *  broadcasters count in their own time where UTC belongs, and their clock tells by how much. */
export function addGuide(old: TvGuide | undefined, news: TvGuideNews, clock: number | null): TvGuide {
  const theirs = news.utc * 1000;
  const ahead = clock !== null ? Math.round((theirs - clock) / QUARTER_MS) * QUARTER_MS : 0;
  const channels = news.channels.map((c) => ({
    network: c.original_network_id,
    ts: c.ts_id,
    service: c.service,
    events: c.events.map((e) => ({ at: e.at * 1000 - ahead, for_s: e.for_s, title: e.title.normalize("NFC").slice(0, LONGEST_TITLE) })),
  }));
  return join(old?.channels ?? [], channels, clock ?? theirs);
}

/** The time that the guide of a visit is read at. */
export const guideTime = (v: Visit | null | undefined, now = Date.now()): number => (v?.recording !== undefined && v.guide ? v.guide.now : now);

/** What a channel shows from `now` on. The network's number may differ between the tables of a multiplex, and then the
 *  two others tell the channel. */
export function guideOf(guide: TvGuide | undefined, c: Channel, now: number): GuideEvent[] {
  const ts = multiplexOf(c.entry.identity)?.ts;
  const of = (guide?.channels ?? []).filter((x) => x.service === c.service.id && x.ts === ts?.ts_id);
  const own = of.find((x) => x.network === ts?.original_network_id) ?? of[0];
  return own?.events.filter((e) => end(e) > now) ?? [];
}

/** What is on at `now`, of events that may only begin later. */
export const onNow = (events: GuideEvent[], now: number): GuideEvent | null => events.find((e) => e.at <= now && now < end(e)) ?? null;

/** Events by the day they begin, as days are here; what is on at `now` goes with today. */
export function byDay(events: GuideEvent[], now: number): { day: string; today: boolean; events: GuideEvent[] }[] {
  const f = new Intl.DateTimeFormat(locale(), { weekday: "long", day: "numeric", month: "long" });
  const today = f.format(now);
  const out: { day: string; today: boolean; events: GuideEvent[] }[] = [];
  for (const e of events) {
    const day = f.format(Math.max(e.at, now));
    if (out.at(-1)?.day !== day) out.push({ day, today: day === today, events: [] });
    out.at(-1)!.events.push(e);
  }
  return out;
}
