// Digital voice in words: DMR, P25, NXDN and dPMR of the professionals, D-STAR, YSF and M17 of the amateurs
// (dsp/src/dmr.rs, voice.rs). Who talks to whom, and an amateur's text to everybody and position; never the voice.
import { tr, trn } from "./i18n.ts";
import type { DmrHeard, VoiceHeard } from "./inventory.ts";
import type { DmrCall, DmrSummary, VoiceCall, VoiceReport } from "./radio/protocol.ts";
import { quoted } from "./texts.ts";

/** Where these modes are used: professional radio on VHF and UHF, amateur bands from 144 to 1300 MHz. */
export function digitalVoiceRange(hz: number): boolean {
  return [[66e6, 88e6], [136e6, 174e6], [380e6, 512e6], [746e6, 941e6], [1240e6, 1300e6]].some(([lo, hi]) => hz >= lo && hz <= hi);
}

/** Who the DMR bursts came from, by the code the decoder gives. */
function sourceName(x: string): string {
  switch (x) {
    case "bs":
      return tr("repeater");
    case "ms":
      return tr("handhelds");
    case "direct":
      return tr("direct mode");
    case "rc":
      return tr("reverse channel");
    default:
      return x;
  }
}

/** Whether DMR is what was heard last on a channel. One that carried DMR once and NXDN since is an NXDN channel. */
export const dmrLast = (dmr: Pick<DmrHeard, "at"> | undefined, voice: Pick<VoiceHeard, "at"> | undefined): boolean => !!dmr && (!voice || dmr.at >= voice.at);

/** The modes heard on a channel, the one heard last first. */
export function modesHeard(dmr: Pick<DmrHeard, "at"> | undefined, voice: Pick<VoiceHeard, "at" | "modes"> | undefined): string[] {
  const d = dmr ? ["DMR"] : [];
  const v = voice?.modes ?? [];
  return dmrLast(dmr, voice) ? [...d, ...v] : [...v, ...d];
}

export const sourcesText = (s: string[]): string => s.map(sourceName).join(", ");

type Untimed<T> = Omit<T, "first_s" | "last_s">;

/** "group 26001 ← radio 2600123, slot 1, encrypted". */
export function dmrCallText(c: Untimed<DmrCall>): string {
  const who = c.group ? tr("group {id}", { id: c.target }) : tr("to radio {id}", { id: c.target });
  return [
    tr("{target} ← radio {source}", { target: who, source: c.source }),
    c.slot && tr("slot {slot}", { slot: c.slot }),
    c.emergency && tr("EMERGENCY"),
    c.privacy && tr("encrypted"),
  ]
    .filter(Boolean)
    .join(", ");
}

/** Modes with numbers for names, as in DMR. */
const NUMBERED = new Set(["P25", "NXDN", "dPMR"]);

/** "everyone ← N0CALL, via N0RPT B" for the amateur modes, the professional ones the way DMR is. */
export function voiceCallText(c: Untimed<VoiceCall>): string {
  const numbered = NUMBERED.has(c.mode);
  const to =
    c.to === null
      ? null
      : numbered
        ? c.group === false
          ? tr("to radio {id}", { id: c.to })
          : tr("group {id}", { id: c.to })
        : ["CQCQCQ", "ALL"].includes(c.to)
          ? tr("everyone")
          : c.to;
  const from = c.from === null ? null : numbered ? tr("radio {id}", { id: c.from }) : c.from;
  return [
    from === null && to === null ? tr("a call, nobody named yet") : to === null ? from : from === null ? to : `${to} ← ${from}`,
    c.via.length > 0 && tr("via {digi}", { digi: c.via.join(", ") }),
    c.emergency && tr("EMERGENCY"),
    c.encrypted && tr("encrypted"),
    c.text && quoted(c.text),
    c.lat != null && c.lon != null && tr("at {lat}, {lon}", { lat: c.lat.toFixed(4), lon: c.lon.toFixed(4) }),
  ]
    .filter(Boolean)
    .join(", ");
}

/** A call from either decoder, ready for a list. */
export type CallLine = { mode: string; text: string; first: number; last: number; ended: boolean };

type Session = { startedAt: number; summary: DmrSummary | null; voice: VoiceReport | null } | null;

/** The saved calls and this session's, oldest first. */
export function callLines(dmr: DmrHeard | null, voice: VoiceHeard | null, live: Session): CallLine[] {
  const at = (s: number) => live!.startedAt + s * 1000;
  return [
    ...(dmr?.calls ?? []).map((c) => ({ mode: "DMR", text: dmrCallText(c), first: c.first, last: c.last, ended: c.ended })),
    ...(voice?.calls ?? []).map((c) => ({ mode: c.mode, text: voiceCallText(c), first: c.first, last: c.last, ended: c.ended })),
    ...(live?.summary?.calls ?? []).map((c) => ({ mode: "DMR", text: dmrCallText(c), first: at(c.first_s), last: at(c.last_s), ended: c.ended })),
    ...(live?.voice?.calls ?? []).map((c) => ({ mode: c.mode, text: voiceCallText(c), first: at(c.first_s), last: at(c.last_s), ended: c.ended })),
  ].sort((a, b) => a.first - b.first);
}

/** DMR's part of a session, or null when it is only chance: its sync turns up in M17 and YSF now and then, though
 *  never with a call or a colour code. */
export const dmrPart = (summary: DmrSummary, voice: VoiceReport): DmrSummary | null =>
  voice.frames && !summary.calls.length && !summary.colour_codes.length ? null : summary;

/** What was heard since monitoring began, or null: nothing yet. */
export function heardText(summary: DmrSummary | null, voice: VoiceReport | null, seconds: number): string | null {
  if (summary?.bursts)
    return trn(summary.bursts, "{n} burst in {seconds} s, {voice} with voice. Scan paused.", "{n} bursts in {seconds} s, {voice} with voice. Scan paused.", {
      seconds: Math.round(seconds),
      voice: summary.voice,
    });
  if (voice?.frames)
    return trn(voice.frames, "{n} {mode} frame in {seconds} s. Scan paused.", "{n} {mode} frames in {seconds} s. Scan paused.", { mode: voice.modes.join(", "), seconds: Math.round(seconds) });
  return null;
}
