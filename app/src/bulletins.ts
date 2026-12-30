// What is sent to everybody in words: a mobile network's Cell Broadcast (dsp/src/cbs.rs), weather for pilots on UAT
// (dsp/src/uat.rs) and traffic messages in RDS (dsp/src/tmc.rs).
import { tr, trn } from "./i18n.ts";
import type { BroadcastPage, Bulletin, RdsStation } from "./radio/protocol.ts";

export type HeardPage = BroadcastPage & { at: number };

const KEPT_PAGES = 30;

/** The pages heard over time; one that came again is the same page. An earthquake's first word goes when its text comes. */
export function mergePages(old: HeardPage[] | undefined, pages: BroadcastPage[] | undefined, now: number): HeardPage[] {
  const message = (p: BroadcastPage) => `${p.id}|${p.serial}`;
  const key = (p: BroadcastPage) => `${message(p)}|${p.page}`;
  const told = new Set([...(old ?? []), ...(pages ?? [])].filter((p) => p.text).map(message));
  const news = (pages ?? []).filter((p) => p.text || !told.has(message(p)));
  const fresh = new Set(news.map(key));
  return [...(old ?? []).filter((p) => !fresh.has(key(p)) && (p.text || !told.has(message(p)))), ...news.map((p) => ({ ...p, at: now }))].slice(-KEPT_PAGES);
}

/** What a warning without a text is about: 3GPP TS 23.041, 9.4.1.2.2. */
function wordless(p: BroadcastPage): string {
  if (p.id === 0x1100) return tr("Earthquake");
  if (p.id === 0x1101) return tr("Tsunami");
  return p.id === 0x1102 || p.id === 0x1103 ? tr("Earthquake and tsunami") : cellMessageKind(p.kind);
}

export type CellMessage = { key: string; kind: BroadcastPage["kind"]; text: string; at: number };

/** Whole messages, alerts first, then the latest; a page not heard yet leaves an ellipsis. */
export function cellMessages(pages: HeardPage[] | undefined): CellMessage[] {
  const by = new Map<string, HeardPage[]>();
  for (const p of pages ?? []) by.set(`${p.id}|${p.serial}`, [...(by.get(`${p.id}|${p.serial}`) ?? []), p]);
  return [...by]
    .map(([key, list]) => ({
      key,
      kind: list[0].kind,
      text: Array.from({ length: list[0].of }, (_, k) => list.find((p) => p.page === k + 1)?.text ?? "…").join(" ") || wordless(list[0]),
      at: Math.max(...list.map((p) => p.at)),
    }))
    .sort((a, b) => Number(b.kind === "alert") - Number(a.kind === "alert") || b.at - a.at);
}

export function cellMessageKind(kind: BroadcastPage["kind"]): string {
  if (kind === "alert") return tr("Alert");
  return kind === "test" ? tr("Test alert") : tr("Message to everybody");
}

export type HeardBulletin = Bulletin & { at: number };

const KEPT_WEATHER = 60;

/** The latest report of each kind for each place, those heard last first. */
export function mergeWeather(old: HeardBulletin[] | undefined, fresh: Bulletin[] | undefined, now: number): HeardBulletin[] {
  const same = (a: Bulletin, b: Bulletin) => a.kind === b.kind && a.place === b.place;
  return [...(fresh ?? []).map((w) => ({ ...w, at: now })), ...(old ?? []).filter((o) => !fresh?.some((w) => same(o, w)))].slice(0, KEPT_WEATHER);
}

/** A station's name once it came whole. It is sent in four parts, and until each was heard `ps` has gaps: "RADI  1". */
export const stationName = (rds: RdsStation | null | undefined): string => (rds?.ps_complete ? rds.ps.trim() : "");

/** A station's RadioText once it came whole. It is sent in up to 16 parts over ten seconds or so, more than a capture
 *  lasts. Of a text stored before the decoder told, only one with a part missing goes. */
export const radioText = (rds: RdsStation | null | undefined): string => (rds?.rt && (rds.rt_complete ?? !/^ | {4}/.test(rds.rt)) ? rds.rt.trim() : "");

/** The latest reading of a station, with what an earlier one heard when this one was too short for it: the whole name and
 *  text, the traffic. A text from before a warning says nothing about it, nor does the warning's once it is over. */
export function mergeRds(old: RdsStation | null | undefined, fresh: RdsStation): RdsStation {
  if (old?.pi !== fresh.pi) return fresh;
  return {
    ...fresh,
    ...(old.ps_complete && !fresh.ps_complete && { ps: old.ps, ps_complete: true }),
    ...(radioText(old) && !fresh.rt_complete && !old.alarm === !fresh.alarm && { rt: old.rt, rt_complete: true }),
    ...(old.traffic?.length && !fresh.traffic?.length && { tmc: true, traffic: old.traffic }),
  };
}

/** What stays of a station when a newer version of the recognition heard none. The older ones took chance bits of noise
 *  for a group, which gave a programme code (PI) and nothing else: that goes, unless the signal is an FM station. */
export function keepRds(old: RdsStation | undefined, cls: string): RdsStation | undefined {
  return cls.startsWith("fm_broadcast") || old?.ps.trim() || old?.rt ? old : undefined;
}

/** "2 roadworks, 1 traffic jam". */
export function trafficText(traffic: NonNullable<RdsStation["traffic"]>): string {
  return traffic.map(({ kind, count: n }) => {
    switch (kind) {
      case "jam": return trn(n, "{n} traffic jam", "{n} traffic jams");
      case "incident": return trn(n, "{n} accident or breakdown", "{n} accidents or breakdowns");
      case "closed": return trn(n, "{n} road closed", "{n} roads closed");
      case "lanes": return trn(n, "{n} lane closed", "{n} lanes closed");
      case "roadworks": return trn(n, "{n} roadworks", "{n} roadworks");
      case "hazard": return trn(n, "{n} hazard on the road", "{n} hazards on the road");
      case "surface": return trn(n, "{n} slippery or bad road", "{n} slippery or bad roads");
      case "weather": return trn(n, "{n} weather warning", "{n} weather warnings");
      case "event": return trn(n, "{n} event", "{n} events");
      case "transport": return trn(n, "{n} public transport notice", "{n} public transport notices");
      case "vehicle": return trn(n, "{n} dangerous or large vehicle", "{n} dangerous or large vehicles");
      case "signals": return trn(n, "{n} broken signal", "{n} broken signals");
      default: return trn(n, "{n} other notice", "{n} other notices");
    }
  }).join(", ");
}
