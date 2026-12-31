// Pictures that came over the air, kept apart from the visit they belong to: they are big, and a visit is saved again
// whenever something is heard in it.
import type { BalloonPicture, FaxImage, FaxSummary, GeosatProduct } from "./radio/protocol.ts";

/** Times in ms since the epoch. */
export type HeardPicture = {
  /** A weather chart, a pass of a Meteor satellite, a picture of a geostationary one, or of a radio amateurs' balloon. */
  kind: "fax" | "lrpt" | "geosat" | "ssdv";
  /** Whose picture it is, where that is known. */
  from?: string;
  /** What a geostationary satellite's shows, and when it was taken. */
  product?: GeosatProduct;
  taken?: number;
  hz: number;
  /** When it began, and when the last of it came. */
  at: number;
  last: number;
  width: number;
  height: number;
  /** From its first line to its last. */
  whole: boolean;
  /** A data URL that the app made (encoded). */
  image: string;
};

/** As many of a kind are kept for a visit, the latest. */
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

/** A balloon's picture the same way. */
export const pictureOfBalloon = (p: BalloonPicture, hz: number, startedAt: number): Omit<HeardPicture, "image"> => ({
  kind: "ssdv",
  from: p.callsign,
  hz,
  at: Math.round(startedAt + p.at_s * 1000),
  last: Math.round(startedAt + p.last_s * 1000),
  width: p.width,
  height: p.height,
  whole: p.whole,
});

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
