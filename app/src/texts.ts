// Texts sent to everybody: on the public channels of Meshtastic and MeshCore, and over FANET. A device's message keeps
// the last few of them in one field, a line each.
import { tr } from "./i18n.ts";
import type { IsmEvent } from "./radio/protocol.ts";

const KEPT = 5;

/** Oldest first. */
export const textsOf = (ev: IsmEvent): string[] => (typeof ev.text === "string" ? ev.text.split("\n") : []);

/** The texts of an older and a newer message; the same one again is most often a copy that another node passed on. */
export function mergeTexts(old: IsmEvent, ev: IsmEvent): { text?: string } {
  const texts = [...new Set([...textsOf(old), ...textsOf(ev)])].slice(-KEPT);
  return texts.length ? { text: texts.join("\n") } : {};
}

export const quoted = (text: string): string => tr("“{text}”", { text });

export function latestText(ev: IsmEvent): string | null {
  const last = textsOf(ev).at(-1);
  return last === undefined ? null : quoted(last);
}
