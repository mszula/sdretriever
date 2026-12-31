// HD Radio, the digital sidebands of FM stations in North America (dsp/src/hdradio.rs): what a station said of itself and
// what its programmes play, kept over captures. The name comes round several times a second, a song's title takes longer
// than most captures last.
import { ptyName } from "./classes.ts";
import type { HdProgram, HdStation } from "./radio/protocol.ts";
import type { Entry } from "./signals.ts";

/** The station as last heard. */
export type HdHeard = Pick<HdStation, "mode" | "name" | "slogan" | "message" | "alert" | "programs"> & { at: number };

/** Adds what was heard now to what was heard here before, unless another station has taken the frequency. An alert lasts
 *  only as long as it is sent. */
export function mergeHd(old: HdHeard | undefined, r: HdStation, now: number): HdHeard {
  const was = old && (!r.name || !old.name || r.name === old.name) ? old : undefined;
  const programs = new Map((was?.programs ?? []).map((p) => [p.number, p]));
  for (const p of r.programs) {
    const before = programs.get(p.number);
    const { title, artist, album } = p.title || p.artist ? p : (before ?? p);
    programs.set(p.number, { number: p.number, kind: p.kind ?? before?.kind ?? null, title, artist, album, sound: p.sound ?? before?.sound ?? null });
  }
  return {
    mode: r.mode,
    name: r.name ?? was?.name ?? null,
    slogan: r.slogan ?? was?.slogan ?? null,
    message: r.message ?? was?.message ?? null,
    alert: r.alert,
    programs: [...programs.values()].sort((a, b) => a.number - b.number),
    at: now,
  };
}

export const hdProgramName = (p: Pick<HdProgram, "number">): string => `HD${p.number}`;

/** The programmes that can be played, as far as is known: the all-digital modes put them elsewhere, and so do some stations
 *  with the third and the fourth. */
export const hdPlayable = (h: Pick<HdHeard, "mode" | "programs">): HdProgram[] => ([1, 2, 3, 11].includes(h.mode) ? h.programs.filter((p) => p.sound !== false) : []);

/** "The Subcarriers – Sideband Blues", or null before a title was read. */
export const hdSong = (p: HdProgram): string | null => [p.artist, p.title].filter(Boolean).join(" – ") || null;

/** The kind of a programme; 0 is "none". */
export const hdKind = (p: HdProgram): string | null => (p.kind ? ptyName(p.kind, true) : null);

/** The programmes in one line, each with what it plays. */
export const hdPrograms = (h: HdHeard): string => h.programs.map((p) => [hdProgramName(p), hdSong(p) ?? hdKind(p)].filter(Boolean).join(" ")).join(", ");

/** Where the station's FM signal is: in the middle of its channel, whichever of its sidebands the entry is. */
export const hdHz = (e: Entry): number => e.identity?.channelHz ?? e.identity?.freqHz ?? e.s.freq;

/** One entry for each HD Radio station. The sweep may find its two sidebands apart from the FM station between them, and
 *  all three carry what was read: the FM station stands for them where there is one, since it can be listened to. */
export function hdStations(entries: Entry[]): Entry[] {
  const by = new Map<number, Entry>();
  for (const e of entries.filter((x) => x.identity?.hd)) {
    const channel = Math.round(hdHz(e) / 1e5);
    const was = by.get(channel);
    if (!was || (was.identity!.class === "hd_radio" && e.identity!.class !== "hd_radio")) by.set(channel, e);
  }
  return [...by.values()];
}
