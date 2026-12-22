// Pagers (POCSAG, FLEX) and the end-of-train devices of North America's freight trains (dsp/src/pager.rs, eot.rs),
// kept over captures. Pagers are counted only: their addresses and messages belong to whoever is paged.
import { tr, trn } from "./i18n.ts";
import type { EotReport, EotUnit, PagerSummary } from "./radio/protocol.ts";

/** A pager channel: the latest capture that heard it, and the pages of all of them. */
export type PagerHeard = PagerSummary & { at: number; total: number };

export function mergePager(old: PagerHeard | undefined, s: PagerSummary, now: number): PagerHeard {
  return { ...s, at: now, total: (old?.total ?? 0) + s.pages };
}

/** "POCSAG 1200", "FLEX 3200/4". */
export function pagerName(p: PagerSummary): string {
  const protocol = p.protocols[0] ?? "POCSAG";
  const rate = p.rates[0];
  if (!rate) return protocol;
  return protocol === "FLEX" && p.levels ? `FLEX ${rate}/${p.levels}` : `${protocol} ${rate}`;
}

/** What the pages were: numbers, text, beeps. */
export function pagerFacts(p: PagerHeard): string[] {
  const kinds = [
    p.numeric > 0 && trn(p.numeric, "{n} numeric", "{n} numeric"),
    p.alpha > 0 && trn(p.alpha, "{n} text", "{n} text"),
    p.tone > 0 && trn(p.tone, "{n} beep", "{n} beeps"),
  ].filter((v): v is string => !!v);
  if (!p.pages) return [tr("idle")];
  return [trn(p.pages, "{n} page", "{n} pages"), trn(p.receivers, "{n} receiver", "{n} receivers"), ...(kinds.length ? [kinds.join(" / ")] : [])];
}

/** The devices heard on the end-of-train channel, each with its latest state and when it was heard (ms). */
export type EotHeard = { units: (EotUnit & { seen: number })[]; at: number };

export function mergeEot(old: EotHeard | undefined, r: EotReport, now: number): EotHeard {
  const by = new Map((old?.units ?? []).map((u) => [u.unit, u]));
  for (const u of r.units) by.set(u.unit, { ...u, packets: u.packets + (by.get(u.unit)?.packets ?? 0), seen: Math.round(now - Math.max(0, r.seconds - u.last_s) * 1000) });
  return { units: [...by.values()].sort((a, b) => b.seen - a.seen).slice(0, 50), at: now };
}

/** "82 psi, moving, battery low". */
export function eotFacts(u: EotUnit): string[] {
  const battery = { ok: null, low: tr("battery low"), very_low: tr("battery very low") };
  return [
    tr("brake pipe {psi} psi", { psi: u.pressure_psi }),
    u.moving ? tr("moving") : tr("standing"),
    u.marker_light && tr("marker light on"),
    u.arming === "arming" ? tr("being armed") : u.arming === "armed" && tr("armed"),
    u.battery && battery[u.battery],
  ].filter((v): v is string => !!v);
}
