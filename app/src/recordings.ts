// Opens IQ recordings: SigMF (an archive, or its two files), raw samples whose name says the frequency and the sample
// rate, as most programs name them, and WAV. Only the description is read here; the samples stay in the file until they
// are played (radio/recording-radio.ts), so a recording may be larger than the memory.
import { msg } from "./i18n.ts";

/** How a sample is written, I before Q. The names are SigMF's, in which every one but the 8-bit ones says its byte order. */
export type SampleFormat = "ci8" | "cu8" | "ci16_le" | "ci16_be" | "cf32_le" | "cf32_be";

/** Bytes of a sample, I and Q together. */
export const SAMPLE_BYTES: Record<SampleFormat, number> = { ci8: 2, cu8: 2, ci16_le: 4, ci16_be: 4, cf32_le: 8, cf32_be: 8 };

export type Recording = {
  /** The file's name without its extension. */
  name: string;
  /** The samples and nothing else, a whole number of them. */
  samples: Blob;
  format: SampleFormat;
  sampleRate: number;
  /** What it was tuned to. */
  centerHz: number;
};

/** A recording that can't be opened; `message` is a key for `tr`. */
export class CannotOpen extends Error {}

const NOT_ONE = msg("SDRetriever opens IQ recordings: SigMF, WAV or raw samples.");
const NO_SAMPLES = msg("Pick both files of the recording together: .sigmf-meta and .sigmf-data.");
const NO_TUNING = msg("The file name has to say the frequency and the sample rate, for example 433.92MHz_2.4MSps.cs8.");
const NO_FREQUENCY = msg("The recording doesn't say what frequency it was made on.");
const NOT_IQ = msg("This WAV has one channel, and an IQ recording has two.");
const TOO_SHORT = msg("The recording is empty or too short.");

/** What the shortest recording worth opening holds, seconds. */
const SHORTEST_S = 0.02;

/** Opens what the user picked: one file, or the two of a SigMF recording. */
export async function openRecording(files: readonly File[]): Promise<Recording> {
  const ending = (e: string) => files.find((f) => f.name.toLowerCase().endsWith(e));
  const [meta, data, archive] = [ending(".sigmf-meta"), ending(".sigmf-data"), ending(".sigmf")];
  const first = files[0];
  if (!first) throw new CannotOpen(NOT_ONE);
  let r: Recording;
  if (meta || data) {
    if (!meta || !data) throw new CannotOpen(NO_SAMPLES);
    r = described(await meta.text(), data, stem(meta.name));
  } else if (archive) r = await fromArchive(archive);
  else r = (await fromWav(first)) ?? fromRaw(first);
  const bytes = SAMPLE_BYTES[r.format];
  const count = Math.floor(r.samples.size / bytes);
  if (count < r.sampleRate * SHORTEST_S) throw new CannotOpen(TOO_SHORT);
  return { ...r, samples: r.samples.slice(0, count * bytes) };
}

const stem = (name: string): string => name.replace(/\.[^.]*$/, "");

/** A number a radio could be at: a rate or a frequency. */
const sane = (hz: unknown): hz is number => typeof hz === "number" && Number.isFinite(hz) && hz >= 0 && hz < 1e12;

// ---------- SigMF ----------

type Meta = {
  global?: Record<string, unknown>;
  captures?: Record<string, unknown>[];
};

/** The recording that `json` (a .sigmf-meta) describes. */
function described(json: string, data: Blob, name: string): Recording {
  let meta: Meta;
  try {
    meta = JSON.parse(json) as Meta;
  } catch {
    throw new CannotOpen(NOT_ONE);
  }
  const datatype = meta?.global?.["core:datatype"];
  const sampleRate = meta?.global?.["core:sample_rate"];
  const channels = meta?.global?.["core:num_channels"] ?? 1;
  const centerHz = meta?.captures?.[0]?.["core:frequency"];
  if (typeof datatype !== "string" || !Object.hasOwn(SAMPLE_BYTES, datatype) || channels !== 1) throw new CannotOpen(NOT_ONE);
  if (!sane(sampleRate) || !sampleRate) throw new CannotOpen(NOT_ONE);
  if (!sane(centerHz) || !centerHz) throw new CannotOpen(NO_FREQUENCY);
  return { name, samples: data, format: datatype as SampleFormat, sampleRate, centerHz };
}

const BLOCK = 512;

/** The first recording of a ".sigmf" archive, a tar: its files are found by their headers, without reading them. */
async function fromArchive(file: File): Promise<Recording> {
  const found = new Map<string, Blob>();
  let long: string | null = null; // a name too long for the header comes in an entry of its own before the file's
  for (let at = 0; at + BLOCK <= file.size; ) {
    const h = new Uint8Array(await file.slice(at, at + BLOCK).arrayBuffer());
    const text = (from: number, length: number) => new TextDecoder().decode(h.subarray(from, from + length)).replace(/\0.*$/s, "");
    if (!h[0]) break; // the end of the archive
    if (text(257, 5) !== "ustar") throw new CannotOpen(NOT_ONE);
    const size = tarSize(h.subarray(124, 136));
    const body = file.slice(at + BLOCK, at + BLOCK + size);
    const kind = String.fromCharCode(h[156]);
    if (kind === "L") long = (await body.text()).replace(/\0.*$/s, "");
    else if (kind === "x") long = /^\d+ path=(.*)$/m.exec(await body.text())?.[1] ?? null;
    else {
      const folder = text(345, 155);
      const name = long ?? (folder && text(263, 2) === "00" ? `${folder}/${text(0, 100)}` : text(0, 100));
      if (kind === "0" || kind === "\0") found.set(name, body);
      long = null;
    }
    at += BLOCK + Math.ceil(size / BLOCK) * BLOCK;
  }
  for (const [name, meta] of found) {
    if (!name.endsWith(".sigmf-meta")) continue;
    const data = found.get(name.replace(/meta$/, "data"));
    if (data) return described(await meta.text(), data, stem(file.name));
  }
  throw new CannotOpen(NOT_ONE);
}

/** The size of a file in a tar: octal digits, or binary with the top bit set for one of 8 GB or more. */
function tarSize(field: Uint8Array): number {
  if (field[0] & 0x80) return field.subarray(1).reduce((n, b) => n * 256 + b, 0);
  const n = parseInt(new TextDecoder().decode(field).replace(/[^0-7].*$/s, "") || "0", 8);
  return Number.isFinite(n) ? n : 0;
}

// ---------- raw samples ----------

/** What the extensions mean. */
const RAW: Record<string, SampleFormat> = {
  cs8: "ci8", c8: "ci8", sc8: "ci8", ci8: "ci8", s8: "ci8", hackrf: "ci8",
  cu8: "cu8", u8: "cu8",
  cs16: "ci16_le", c16: "ci16_le", sc16: "ci16_le", ci16: "ci16_le", s16: "ci16_le", sc16q11: "ci16_le",
  cf32: "cf32_le", fc32: "cf32_le", cfile: "cf32_le", f32: "cf32_le", c32: "cf32_le", fc: "cf32_le",
};
/** Extensions that say nothing: the name may, and if it doesn't, it is an RTL-SDR's bytes more often than not. */
const VAGUE = ["iq", "raw", "bin", "dat"];

function fromRaw(file: File): Recording {
  const extension = /\.([a-z0-9]+)$/i.exec(file.name)?.[1].toLowerCase() ?? "";
  const name = stem(file.name);
  const said = Object.keys(RAW).find((k) => new RegExp(`(^|[^a-z0-9])${k}([^a-z0-9]|$)`, "i").test(name));
  const format = VAGUE.includes(extension) ? (said ? RAW[said] : "cu8") : RAW[extension];
  if (!format) throw new CannotOpen(NOT_ONE);
  const tuned = tuning(name);
  if (!tuned) throw new CannotOpen(NO_TUNING);
  return { name, samples: file, format, ...tuned };
}

const UNIT: Record<string, number> = { "": 1, k: 1e3, m: 1e6, g: 1e9 };

/** The frequency and the sample rate that a file's name says, in one of the ways programs write them:
 *  "433.92MHz_2.4MSps", "g001_433.92M_250k" (rtl_433), "gqrx_20260102_030405_433920000_2400000_fc" (Gqrx),
 *  "SDRSharp_20260102_030405Z_433920000Hz_IQ" (SDR#, which leaves the rate to the WAV), "433920kHz_2280000sps". */
export function tuning(name: string): { centerHz: number; sampleRate: number } | null {
  const said = numbers(name);
  const rate = said.find((n) => n.unit === "rate");
  const hz = said.find((n) => n.unit === "hz");
  if (rate && hz) return { centerHz: hz.value, sampleRate: rate.value };
  // the frequency goes first where neither has a unit of its own, and is the higher of the two
  const rest = said.filter((n) => n.unit !== "rate" && n !== hz);
  if (hz && rest.length && rest[0].value >= 1e3) return { centerHz: hz.value, sampleRate: rest[0].value };
  const plain = said.filter((n) => n.unit === null && n.value >= 1e3);
  if (rate && plain.length) return { centerHz: plain[0].value, sampleRate: rate.value };
  if (plain.length < 2 || plain[0].value < plain[1].value) return null;
  return { centerHz: plain[0].value, sampleRate: plain[1].value };
}

/** The numbers in a name with what they count; dates and times left out. */
function numbers(name: string): { value: number; unit: "hz" | "rate" | null }[] {
  const text = name.replace(/(?<!\d)(19|20)\d{2}[-_]?(0[1-9]|1[0-2])[-_]?([0-2]\d|3[01])([T_-]?([01]\d|2[0-3])[-_:]?[0-5]\d([-_:]?[0-5]\d)?Z?)?(?!\d)/gi, " ");
  const out: { value: number; unit: "hz" | "rate" | null }[] = [];
  for (const m of text.matchAll(/(?<![a-z0-9.])(?:fs?|sr|cf|freq|rate)?[=-]?(\d+(?:\.\d+)?)\s?([kmg]?)(hz|sps|s\/s|sa\/s|samples)?(?![a-z0-9])/gi)) {
    const unit = m[3]?.toLowerCase();
    const value = Number(m[1]) * UNIT[m[2].toLowerCase()];
    if (sane(value) && value > 0) out.push({ value, unit: unit === "hz" ? "hz" : unit ? "rate" : null });
  }
  return out;
}

// ---------- WAV ----------

/** A stereo WAV, I on the left. The frequency is in the chunk SDR programs add ("auxi") or in the name. Null: not a WAV. */
async function fromWav(file: File): Promise<Recording | null> {
  const head = new DataView(await file.slice(0, 12).arrayBuffer());
  if (head.byteLength < 12) return null;
  const tag = (v: DataView, at: number) => String.fromCharCode(...new Uint8Array(v.buffer, v.byteOffset + at, 4));
  if (!["RIFF", "RF64"].includes(tag(head, 0)) || tag(head, 8) !== "WAVE") return null;
  let format: SampleFormat | undefined;
  let sampleRate = 0;
  let centerHz: number | undefined;
  let samples: Blob | undefined;
  let long = 0; // RF64: the size of samples past 4 GB
  for (let at = 12; at + 8 <= file.size; ) {
    const h = new DataView(await file.slice(at, at + 8).arrayBuffer());
    const id = tag(h, 0);
    let size = h.getUint32(4, true);
    if (id === "data") {
      // programs that were stopped short leave the size at 0 or at its greatest
      if (size === 0 || size === 0xffffffff) size = long || file.size - at - 8;
      samples = file.slice(at + 8, at + 8 + size);
    } else if (size <= 4096) {
      const v = new DataView(await file.slice(at + 8, at + 8 + size).arrayBuffer());
      if (id === "ds64" && v.byteLength >= 16) long = Number(v.getBigUint64(8, true));
      if (id === "fmt " && v.byteLength >= 16) {
        if (v.getUint16(2, true) !== 2) throw new CannotOpen(NOT_IQ);
        sampleRate = v.getUint32(4, true);
        // "extensible" says the kind further on
        const kind = v.getUint16(0, true) === 0xfffe && v.byteLength >= 26 ? v.getUint16(24, true) : v.getUint16(0, true);
        format = ({ "1/8": "cu8", "1/16": "ci16_le", "3/32": "cf32_le" } as const)[`${kind}/${v.getUint16(14, true)}` as "1/8"];
      }
      // two times of 16 bytes, then the frequency
      if (id === "auxi" && v.byteLength >= 36) centerHz = v.getUint32(32, true) || undefined;
    }
    at += 8 + size + (size % 2);
  }
  if (!format || !samples || !sane(sampleRate) || !sampleRate) throw new CannotOpen(NOT_ONE);
  const name = stem(file.name);
  const inName = numbers(name);
  centerHz ??= (inName.find((n) => n.unit === "hz") ?? inName.find((n) => n.value >= 100e3))?.value;
  if (centerHz === undefined) throw new CannotOpen(NO_TUNING);
  return { name, samples, format, sampleRate, centerHz };
}

// ---------- samples ----------

/** Samples as floats, I and Q in ±1. */
export function floats(b: ArrayBuffer, format: SampleFormat): Float32Array<ArrayBuffer> {
  if (format === "ci8") return Float32Array.from(new Int8Array(b), (v) => v / 128);
  if (format === "cu8") return Float32Array.from(new Uint8Array(b), (v) => (v - 127.5) / 127.5);
  if (format === "cf32_le") return new Float32Array(b);
  const v = new DataView(b);
  if (format === "cf32_be") return Float32Array.from({ length: b.byteLength >> 2 }, (_, i) => v.getFloat32(4 * i));
  const little = format === "ci16_le";
  return Float32Array.from({ length: b.byteLength >> 1 }, (_, i) => v.getInt16(2 * i, little) / 32768);
}

/** What to offer in a file chooser: everything `openRecording` knows. */
export const RECORDING_FILES = [".sigmf", ".sigmf-meta", ".sigmf-data", ".wav", ...[...VAGUE, ...Object.keys(RAW)].map((e) => `.${e}`)].join(",");
