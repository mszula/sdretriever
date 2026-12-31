// DAB in words.
import { position } from "./dsc.ts";
import { num, tr } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { DabService, DabWarning, SoundCodec } from "./radio/protocol.ts";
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
export function codecText(c: SoundCodec, bitrateKbps?: number | null): string {
  return [c.name, `${num(c.sample_rate / 1e3, 0)} kHz`, c.channels > 1 ? tr("stereo") : tr("mono"), bitrateKbps ? `${bitrateKbps} kb/s` : null]
    .filter(Boolean)
    .join(", ");
}

type Point = { lat: number; lon: number };

/** Whether a warning is meant for `home`; null when that place or the whole of the warning's area isn't known. */
export function warnsHere(w: DabWarning, home: Point | null): boolean | null {
  if (!home || w.stage === null) return null;
  if (w.complete && !w.areas.length) return w.ensemble ? null : true;
  const eastOf = (west: number) => (((home.lon - west) % 360) + 360) % 360;
  if (w.areas.some(([south, west, north, east]) => home.lat >= south && home.lat <= north && eastOf(west) <= east - west)) return true;
  return w.complete ? false : null;
}

/** The station that reads a warning, when it is one of this ensemble. */
export const warningStation = (w: DabWarning, services: DabService[]): DabService | undefined =>
  w.subchannel === null ? undefined : services.find((s) => s.subchannel === w.subchannel && s.kind !== "data");

/** Who reads a warning, for whom and how sure that is. */
export function warningText(w: DabWarning, services: DabService[], home: Point | null): string {
  const middle = w.areas.map(([south, west, north, east]) => ({ lat: (south + north) / 2, lon: (west + east) / 2 }));
  const nearest = home && middle.map((m) => offset(home, m)).sort((a, b) => a.m - b.m)[0];
  const here = warnsHere(w, home);
  return [
    w.ensemble ? tr("on another multiplex, EId {eid}", { eid: w.ensemble }) : warningStation(w, services)?.label,
    here === true && tr("for where you are"),
    here === false && nearest && tr("for an area {distance} {direction} of you", { distance: formatDistance(nearest.m), direction: compass(nearest.deg) }),
    here === null && middle[0] && tr("for the area around {place}", { place: position(middle[0].lat, middle[0].lon) }),
    w.stage === "critical" && tr("the most urgent kind"),
    w.stage === "test" && tr("a test"),
    w.stage === null && tr("it may be a test"),
  ]
    .filter(Boolean)
    .join(", ");
}
