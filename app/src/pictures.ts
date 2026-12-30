// Pictures that came over the air, kept apart from the visit they belong to: they are big, and a visit is saved again
// whenever something is heard in it.
import type { FaxImage, FaxSummary, SstvPicture } from "./radio/protocol.ts";

/** Times in ms since the epoch. */
export type HeardPicture = {
  /** A weather chart, or a radio amateur's (SSTV). */
  kind: "fax" | "sstv";
  hz: number;
  /** When it began, and when the last of it came. */
  at: number;
  last: number;
  width: number;
  height: number;
  /** From its first line to its last. */
  whole: boolean;
  /** How it was sent: "Martin 1". */
  mode?: string;
  /** A data URL that the app made (encoded). */
  image: string;
};

/** As many are kept for a visit, the latest. */
export const KEEP_PICTURES = 30;

/** Tells a picture from the others of its visit. */
export const pictureKey = (p: Pick<HeardPicture, "kind" | "hz" | "at">): string => `${p.kind}|${p.hz}|${p.at}`;

/** The app's own pictures and nothing else: one from a copy goes on the page as an address. */
export const isPictureUrl = (x: unknown): x is string => typeof x === "string" && /^data:image\/(?:jpeg|webp|png);base64,[\w+/=]+$/.test(x);

/** A chart of a stream that began at `startedAt`, all but its image. */
export const chartOf = (p: FaxSummary["pictures"][number], startedAt: number): Omit<HeardPicture, "image" | "height"> => ({
  kind: "fax",
  hz: p.hz,
  at: Math.round(startedAt + p.at_s * 1000),
  last: Math.round(startedAt + p.last_s * 1000),
  width: p.width,
  whole: p.whole,
});

/** One in what was being listened to, that began `at`, all but its image. */
export const sentAsSound = (p: SstvPicture, hz: number, at: number): Omit<HeardPicture, "image"> => ({
  kind: "sstv",
  hz,
  at,
  last: Date.now(),
  width: p.width,
  height: p.height,
  whole: p.whole,
  mode: p.mode,
});

/** Where radio amateurs send pictures all over the world, and the space station now and then. */
export const SSTV_CHANNELS: { hz: number; mode: "usb" | "nfm"; space?: true }[] = [
  { hz: 14.23e6, mode: "usb" },
  { hz: 21.34e6, mode: "usb" },
  { hz: 28.68e6, mode: "usb" },
  { hz: 145.8e6, mode: "nfm", space: true },
];

/** Something to put on a canvas. */
export type Rgba = { width: number; height: number; rgba: Uint8ClampedArray };

/** A chart's shades of grey as one. */
export function rgbaOf({ width, height, grey }: Omit<FaxImage, "id">): Rgba {
  const rgba = new Uint8ClampedArray(4 * grey.length).fill(255);
  for (let i = 0; i < grey.length; i++) rgba[4 * i] = rgba[4 * i + 1] = rgba[4 * i + 2] = grey[i];
  return { width, height, rgba };
}

/** A picture as a data URL; null where there is no canvas (the tests). */
export async function encoded(p: Rgba, type: "image/jpeg" | "image/webp", quality: number): Promise<string | null> {
  if (typeof OffscreenCanvas === "undefined" || typeof FileReader === "undefined") return null;
  const canvas = new OffscreenCanvas(p.width, p.height);
  canvas.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(p.rgba), p.width, p.height), 0, 0);
  const blob = await canvas.convertToBlob({ type, quality });
  return new Promise((done) => {
    const r = new FileReader();
    r.onload = () => done(typeof r.result === "string" ? r.result : null);
    r.onerror = () => done(null);
    r.readAsDataURL(blob);
  });
}
