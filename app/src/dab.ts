// DAB in words.
import { num, tr } from "./i18n.ts";
import type { DabCodec, DabService } from "./radio/protocol.ts";
import type { Listening } from "./store.ts";

export function dabKind(kind: DabService["kind"]): string {
  switch (kind) {
    case "dab+":
      return "DAB+";
    case "dab":
      return "DAB (MP2)";
    case "data":
      return tr("data");
    default:
      return "";
  }
}

/** The stations of an ensemble with something to hear (DAB+ or MP2), in the order given. */
export const audioServices = (services: DabService[]): DabService[] => services.filter((s) => s.kind === "dab+" || s.kind === "dab");

/** The DAB station being listened to, by name, once the ensemble has said it. */
export function dabStation(l: Listening): string | null {
  if (l.settings.mode !== "dab") return null;
  const sid = l.settings.dabSid ?? l.dab?.sid;
  return l.dab?.services.find((s) => s.sid === sid)?.label ?? null;
}

/** "HE-AAC v2, 48 kHz, stereo, 64 kb/s". */
export function codecText(c: DabCodec, bitrateKbps?: number | null): string {
  return [c.name, `${num(c.sample_rate / 1e3, 0)} kHz`, c.channels > 1 ? tr("stereo") : tr("mono"), bitrateKbps ? `${bitrateKbps} kb/s` : null]
    .filter(Boolean)
    .join(", ");
}
