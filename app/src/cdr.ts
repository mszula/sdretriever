// CDR, China's digital radio in the FM band (dsp/src/cdr.rs): what a station said of itself, kept over captures. The
// tables come round every 0.64 s, but the headers of the programmes' sound need a cleaner signal than the tables do.
import { regionName } from "./countries.ts";
import { languageName } from "./drm.ts";
import { num, tr } from "./i18n.ts";
import type { CdrProgramme, CdrReport } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";

/** The station as last heard. */
export type CdrHeard = Pick<CdrReport, "mode" | "hybrid" | "bandwidth_hz" | "modulation" | "code_rate" | "bit_rate" | "neighbours" | "programmes"> & {
  network: { id: number; name: string | null; country: string | null; frequencies_hz: number[] } | null;
  at: number;
};

/** A name as the capture has it: Chinese characters come as the bytes sent, since only the browser has their table. */
function nameOf(n: NonNullable<CdrReport["network"]>): string | null {
  if (n.name || !n.name_gb) return n.name;
  const name = new TextDecoder("gb18030").decode(new Uint8Array(n.name_gb)).trim();
  return name && !/[\p{Cc}\uFFFD]/u.test(name) ? name : null;
}

/** Adds a capture to what was heard here before: a programme keeps the coding an earlier capture read, unless the
 *  station now belongs to another network. */
export function mergeCdr(old: CdrHeard | undefined, r: CdrReport, now: number): CdrHeard {
  const network = r.network && { id: r.network.id, name: nameOf(r.network), country: r.network.country, frequencies_hz: r.network.frequencies_hz };
  const was = old && (!network || !old.network || network.id === old.network.id) ? old : undefined;
  const before = (p: CdrProgramme) => was?.programmes.find((o) => p.id !== null && o.id === p.id);
  const programmes = r.programmes.map((p) => (p.streams.length ? p : (before(p) ?? p)));
  const { mode, hybrid, bandwidth_hz, modulation, code_rate, bit_rate } = r;
  return {
    mode, hybrid, bandwidth_hz, modulation, code_rate, bit_rate,
    network: network ?? was?.network ?? null,
    neighbours: r.neighbours.length ? r.neighbours : (was?.neighbours ?? []),
    programmes: programmes.length ? programmes : (was?.programmes ?? []),
    at: now,
  };
}

export const cdrName = (c: CdrHeard): string | null => c.network?.name ?? null;

/** What to call an entry's CDR: a label given to an FM station is that station's, not its digital neighbour's. */
export const cdrTitle = (e: Entry): string | null => (e.identity?.class === "cdr" && e.emitter?.label) || (e.identity?.cdr ? cdrName(e.identity.cdr) : null);

/** A programme by its number: its name goes in the electronic guide, which is not read. */
export const programmeName = (p: CdrProgramme): string => (p.id === null ? "?" : `ID ${p.id}`);

/** "stereo, 48 kHz, 31.8 kb/s, Chinese": how a programme is sent. */
export function cdrFacts(p: CdrProgramme): string[] {
  const s = p.streams[0];
  return [
    s?.channels && (s.channels === "stereo" ? tr("stereo") : s.channels === "mono" ? tr("mono") : s.channels),
    s?.sample_rate_hz && `${num(s.sample_rate_hz / 1e3, s.sample_rate_hz % 1e3 ? 2 : 0)} kHz`,
    p.bit_rate && `${num(p.bit_rate / 1e3, 1)} kb/s`,
    s?.language && languageName(s.language),
    p.data && tr("data"),
  ].filter((v): v is string => !!v);
}

/** The network's name and its country. */
export const cdrNetwork = (c: CdrHeard): string => [cdrName(c) ?? (c.network && `ID ${c.network.id}`), c.network?.country && (c.network.country === "CHN" ? regionName("CN") : c.network.country)].filter(Boolean).join(", ");

/** Where else its network and the neighbouring ones are, away from `freq`. */
export const cdrElsewhere = (c: CdrHeard, freq: number): number[] =>
  [...new Set([...(c.network?.frequencies_hz ?? []), ...c.neighbours.flatMap((n) => n.frequencies_hz)])].filter((f) => Math.abs(f - freq) > 50e3).sort((a, b) => a - b);

/** One entry for each CDR station. The sweep may find its two bands and the FM station between them, and all three carry
 *  what was read: a band stands for the station where there is one. */
export function cdrStations(entries: Entry[]): Entry[] {
  const by = new Map<number, Entry>();
  for (const e of entries.filter((x) => x.identity?.cdr)) {
    const channel = Math.round((e.identity!.channelHz ?? e.identity!.freqHz ?? e.s.freq) / 1e5);
    const was = by.get(channel);
    if (!was || (was.identity!.class !== "cdr" && e.identity!.class === "cdr")) by.set(channel, e);
  }
  return [...by.values()];
}
