// Analogue FM voice (dsp/src/nfm.rs), DME or TACAN beacons (dsp/src/dme.rs) and analogue video (dsp/src/video.rs), as
// the cards and lists show them.
import { num, tr, trn } from "./i18n.ts";
import type { DmeReport, FmVoiceReport, Selcall, VideoReport } from "./radio/protocol.ts";

/** What was heard on an analogue channel: the squelch tone or code and the selective call of the latest capture that had
 *  one, and whether speech was ever heard. */
export type FmVoiceHeard = Omit<FmVoiceReport, "selcall"> & { selcall?: Selcall | null; at: number };
export type DmeHeard = DmeReport & { at: number };

export function mergeFmVoice(old: FmVoiceHeard | undefined, r: FmVoiceReport, now: number): FmVoiceHeard {
  const squelch = r.ctcss_hz !== null || r.dcs !== null ? { ctcss_hz: r.ctcss_hz, dcs: r.dcs } : { ctcss_hz: old?.ctcss_hz ?? null, dcs: old?.dcs ?? null };
  return { ...r, ...squelch, selcall: r.selcall ?? old?.selcall ?? null, speech: r.speech || !!old?.speech, at: now };
}

/** "CTCSS 88.5 Hz", "DCS 023", "DCS 023 inverted", or null with neither. */
export function squelchText(r: Pick<FmVoiceReport, "ctcss_hz" | "dcs">): string | null {
  if (r.ctcss_hz !== null) return `CTCSS ${num(r.ctcss_hz, 1)} Hz`;
  if (r.dcs) {
    const code = `DCS ${String(r.dcs.code).padStart(3, "0")}`;
    return r.dcs.inverted ? tr("{code} inverted", { code }) : code;
  }
  return null;
}

export function fmVoiceFacts(r: FmVoiceHeard): string[] {
  return [squelchText(r), r.selcall ? tr("selective calls ({system})", { system: r.selcall.system }) : null, r.speech ? tr("speech") : null].filter((x): x is string => x !== null);
}

/** "DME 84Y", "TACAN 41X". */
export const dmeName = (d: DmeReport) => `${d.tacan ? "TACAN" : "DME"} ${d.channel}${d.mode}`;

/** The paired VHF frequency in MHz, as charts print it: "113.75" (in the user's notation). */
export const pairedMhz = (d: DmeReport) => (d.paired_hz === null ? null : num(d.paired_hz / 1e6, 2));

/** Analogue video's standard in a few words: "625 lines, PAL, B/G, sound 5.5 MHz". */
export function videoFacts(v: VideoReport): string[] {
  return [
    trn(v.lines, "{n} line", "{n} lines"),
    v.colour ?? tr("black and white"),
    v.console ? tr("game console or home computer") : v.system,
    v.sound_mhz !== null && tr("sound {mhz} MHz", { mhz: num(v.sound_mhz, 1) }),
  ].filter((x): x is string => !!x);
}

export function dmeFacts(d: DmeReport): string[] {
  const paired = pairedMhz(d);
  return [
    d.reply ? tr("beacon replies") : tr("aircraft asking"),
    paired && tr("paired with {mhz} MHz", { mhz: paired }),
    tr("{rate} pulse pairs/s", { rate: Math.round(d.rate) }),
  ].filter((x): x is string => !!x);
}
