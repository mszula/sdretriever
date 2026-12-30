// Dev only: the first time that a decoder reads some kind of signal off a real radio, the samples it read go to
// skany/first through the dev server. Most decoders have only seen synthetic signals, and a recording is what a later
// change to one is checked against (dsp/examples/recordings.rs). One of each kind, and never a voice: those are
// people talking.
import { DECODED } from "./confirmed.ts";
import { PULSES } from "./pulses.ts";
import type { FromRadio, Identified } from "./radio/protocol.ts";
import type { Kind } from "./radio/sessions.ts";

/** Not under the test runner either, where Vite's `import.meta.env` is not there. */
export const KEEPS_FIRSTS = typeof import.meta.env !== "undefined" && import.meta.env.DEV === true;

/** Data among the classes of two-way radio. */
const NO_VOICE = new Set(["ais", "dsc", "sarsat"]);

/** What decoders read in a capture: the classes they stood behind, and each model of device. */
export function kindsIn(results: readonly Pick<Identified, "classification" | "ism" | "broadcasts">[]): string[] {
  const kinds = results.flatMap(({ classification: c, ism, broadcasts }) => [
    ...(c.confidence >= DECODED && (c.family !== "voice" || NO_VOICE.has(c.class)) && c.class !== "ism_device" ? [c.class] : []),
    ...(broadcasts?.length ? ["lte_warnings"] : []),
    ...(ism ?? []).map((e) => e.model).filter((m) => m !== PULSES),
  ]);
  return [...new Set(kinds)];
}

/** What a monitor has read, by what it says every second. */
export function kindsHeard(m: FromRadio): string[] {
  const some = (is: boolean, kind: string) => (is ? [kind] : []);
  switch (m.type) {
    case "acars":
      return some(m.summary.count > 0, "acars");
    case "ais":
      return some(m.summary.messages > 0, "ais");
    case "aprs":
      return some(m.packets > 0, "aprs");
    case "fax":
      return some(m.summary.pictures.some((p) => p.lines > 100), "fax");
    case "hams":
      return [...new Set(m.summary.stations.map((s) => s.mode))];
    case "hfdl":
      return some(m.summary.bursts > 0, "hfdl");
    case "meteorPass":
      return some(m.summary.packets > 0, "meteor");
    case "navtex":
      return some(m.summary.messages.some((x) => x.whole), "navtex");
    case "sondes":
      return m.sondes.length ? ["sonde"] : [];
    case "timecode":
      return m.summary.stations.map((s) => s.id);
    case "vdl2":
      return some(m.summary.frames > 0, "vdl2");
    default:
      return [];
  }
}

/** How long a monitor's transmissions last, s: so much of the stream is kept to go back to. */
const LASTS: Partial<Record<Kind, number>> = { fax: 122, hams: 122, navtex: 122, timecode: 122, hfdl: 12, meteor: 12 };
export const lasts = (kind: Kind): number => LASTS[kind] ?? 5;

/** The end of a stream: at least the last `bytes` of it, if so much came. */
export class Tail {
  private readonly parts: Uint8Array<ArrayBuffer>[] = [];
  private held = 0;
  private readonly bytes: number;

  constructor(bytes: number) {
    this.bytes = bytes;
  }

  push(b: Uint8Array) {
    this.parts.push(b.slice());
    this.held += b.length;
    while (this.held - this.parts[0].length >= this.bytes) this.held -= this.parts.shift()!.length;
  }

  all(): Uint8Array<ArrayBuffer>[] {
    return [...this.parts];
  }
}

/** Named the way dsp/examples/recordings.rs reads the frequency and the rate from. */
export const fileOf = (kind: string, { centerHz, fs }: { centerHz: number; fs: number }) =>
  `${Math.round(centerHz / 1e3)}kHz_${Math.round(fs)}sps_${kind.replace(/[^\w.-]+/g, "-")}.cs8`;

/** The kind in such a name: the frequency and the rate differ from one time to another. */
const kindOf = (file: string) => file.split("_").slice(2).join("_");

let had: Promise<Set<string>> | null = null;

/** Sends the samples to the dev server, unless it has a recording of that kind. */
export async function keepFirst(kinds: readonly string[], at: { centerHz: number; fs: number }, cs8: () => BlobPart[]) {
  if (!KEEPS_FIRSTS || !kinds.length) return;
  try {
    const known = await (had ??= fetch("/__dump").then(async (r) => new Set(((await r.json()) as string[]).map(kindOf))));
    const files = kinds.map((k) => fileOf(k, at)).filter((f) => !known.has(kindOf(f)));
    if (!files.length) return;
    // several kinds read in one capture are one recording, under the first one's name
    for (const f of files) known.add(kindOf(f));
    await fetch(`/__dump?first&name=${encodeURIComponent(files[0])}`, { method: "POST", body: new Blob(cs8()) });
  } catch (e) {
    had = null;
    console.warn("no recording kept", e);
  }
}
