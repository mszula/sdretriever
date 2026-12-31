// Sound as pieces of an MP4 file (ISO/IEC 14496-12, fragmented), the form in which a page hands coded frames to the
// browser's media element: a head that says what the sound is, then frames with their place in time.
import type { SoundCodec } from "./radio/protocol.ts";

type Part = Uint8Array | number[];

const text = (s: string) => [...s].map((c) => c.charCodeAt(0));
const u16 = (v: number) => [v >> 8, v & 0xff];
const u32 = (v: number) => [(v >>> 24) & 0xff, (v >>> 16) & 0xff, (v >>> 8) & 0xff, v & 0xff];
const zeros = (n: number) => new Array<number>(n).fill(0);

function joined(parts: Part[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

function box(name: string, ...parts: Part[]): Uint8Array {
  const inside = joined(parts);
  return joined([u32(8 + inside.length), text(name), inside]);
}

/** A box with a version and flags. */
const full = (name: string, version: number, flags: number, ...parts: Part[]) => box(name, u32(version * 2 ** 24 + flags), ...parts);

/** A descriptor of MPEG-4 Systems; none here is longer than 127 bytes. */
const descriptor = (tag: number, ...parts: Part[]) => {
  const inside = joined(parts);
  return joined([[tag, inside.length], inside]);
};

const MATRIX = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000].flatMap(u32);

/** The head: one track of sound. Its clock ticks once a sample. */
export function mp4Head(c: SoundCodec): Uint8Array<ArrayBuffer> {
  const config = descriptor(5, c.description);
  const esds = full("esds", 0, 0, descriptor(3, [0, 0, 0], descriptor(4, [0x40, 0x15], zeros(11), config), descriptor(6, [2])));
  // the rate has 16 bits here; the decoder goes by the configuration
  const mp4a = box("mp4a", zeros(6), u16(1), zeros(8), u16(c.channels), u16(16), zeros(4), u16(c.sample_rate), u16(0), esds);
  const table = box(
    "stbl",
    full("stsd", 0, 0, u32(1), mp4a),
    full("stts", 0, 0, u32(0)),
    full("stsc", 0, 0, u32(0)),
    full("stsz", 0, 0, u32(0), u32(0)),
    full("stco", 0, 0, u32(0)),
  );
  const media = box(
    "mdia",
    full("mdhd", 0, 0, zeros(8), u32(c.sample_rate), u32(0), [0x55, 0xc4, 0, 0]),
    full("hdlr", 0, 0, zeros(4), text("soun"), zeros(13)),
    box("minf", full("smhd", 0, 0, zeros(4)), box("dinf", full("dref", 0, 0, u32(1), full("url ", 0, 1))), table),
  );
  const track = box("trak", full("tkhd", 0, 7, zeros(8), u32(1), zeros(4), u32(0), zeros(8), zeros(4), u16(0x100), u16(0), MATRIX, zeros(8)), media);
  return joined([
    box("ftyp", text("iso5"), u32(0), text("iso5"), text("mp42")),
    box(
      "moov",
      full("mvhd", 0, 0, zeros(8), u32(c.sample_rate), u32(0), u32(0x10000), u16(0x100), zeros(10), MATRIX, zeros(24), u32(2)),
      track,
      box("mvex", full("trex", 0, 0, u32(1), u32(1), u32(0), u32(0), u32(0))),
    ),
  ]);
}

/** Frames that follow one another from sample `at` on. `whole` tells where decoding may begin. */
export function mp4Piece(n: number, at: number, frames: Uint8Array[], samples: number, whole: (frame: Uint8Array) => boolean): Uint8Array<ArrayBuffer> {
  const each = frames.flatMap((f) => [...u32(samples), ...u32(f.length), ...u32(whole(f) ? 0x02000000 : 0x01010000)]);
  const moof = (dataAt: number) =>
    box(
      "moof",
      full("mfhd", 0, 0, u32(n)),
      box(
        "traf",
        full("tfhd", 0, 0x020000, u32(1)),
        full("tfdt", 1, 0, u32(Math.floor(at / 2 ** 32)), u32(at % 2 ** 32)),
        full("trun", 0, 0x000701, u32(frames.length), u32(dataAt), each),
      ),
    );
  return joined([moof(moof(0).length + 8), box("mdat", ...frames)]);
}
