// Weather satellites that stay over one place (dsp/src/geosat.rs, xrit.rs): what their files are called, and what a card
// keeps of what they sent. The pictures go with the visit's other pictures (pictures.ts).
import { num, tr } from "./i18n.ts";
import type { HeardPicture } from "./pictures.ts";
import type { GeosatProduct, GeosatReport, GeosatSummary } from "./radio/protocol.ts";

/** Where they send, the world over. */
export const geosatRange = (hz: number) => hz >= 1670e6 && hz <= 1710e6;
/** About as wide as GOES's. */
export const GEOSAT_WIDTH_HZ = 1.2e6;
/** As wide as the HRIT of GOES and Elektro-L, which fills a narrow capture. */
export const isGeosat = (s: { freq: number; freq_lo: number; freq_hi: number; kind: string }) =>
  geosatRange(s.freq) && s.kind !== "bursts" && s.freq_hi - s.freq_lo > 600e3 && s.freq_hi - s.freq_lo < 2.5e6;

/** A kind of file, and when the last one came. */
export type GeosatFile = GeosatProduct & { at: number; locked?: boolean; unread?: boolean };
export type GeosatText = { name: string; text: string; at: number };
/** What came from one, the latest first. */
export type GeosatHeard = Pick<GeosatReport, "satellite" | "spacecraft"> & { mode: GeosatReport["mode"]; files: GeosatFile[]; texts: GeosatText[]; at: number };

const MOST_FILES = 80;
const MOST_TEXTS = 20;

export const productKey = (p: GeosatProduct): string => [p.kind, p.code, p.satellite, p.region, p.sector, p.channel, p.um].join("|");

/** `news` before `old`, each once by its key, the latest first. */
function latest<T extends { at: number }>(old: T[], news: T[], key: (x: T) => string, most: number): T[] {
  const by = new Map(old.map((x) => [key(x), x]));
  for (const x of news) if (x.at >= (by.get(key(x))?.at ?? 0)) by.set(key(x), x);
  return [...by.values()].sort((a, b) => b.at - a.at).slice(0, most);
}

function merged(old: GeosatHeard | undefined, r: Pick<GeosatHeard, "satellite" | "spacecraft" | "mode" | "files" | "texts">, now: number): GeosatHeard {
  return {
    mode: r.mode,
    satellite: r.satellite ?? old?.satellite ?? null,
    spacecraft: r.spacecraft ?? old?.spacecraft ?? null,
    files: latest(old?.files ?? [], r.files, productKey, MOST_FILES),
    texts: latest(old?.texts ?? [], r.texts, (t) => `${t.name}|${t.at}`, MOST_TEXTS),
    at: now,
  };
}

/** What a capture read. */
export const mergeGeosat = (old: GeosatHeard | undefined, r: GeosatReport, now: number): GeosatHeard =>
  merged(old, { ...r, files: r.products.map((p) => ({ ...p, at: now })), texts: [] }, now);

/** What a session that began at `startedAt` read so far; null before its first frame. */
export function geosatOf(s: GeosatSummary, startedAt: number, old: GeosatHeard | undefined, now: number): GeosatHeard | null {
  if (!s.mode) return null;
  const time = (sec: number) => Math.round(startedAt + sec * 1000);
  const files = s.products.map(({ files: _, last_s, locked, unread, ...p }) => ({ ...p, at: time(last_s), ...(locked && { locked }), ...(unread && { unread }) }));
  return merged(old, { ...s, mode: s.mode, files, texts: s.texts.map((t) => ({ name: t.name, text: t.text, at: time(t.at_s) })) }, now);
}

const SERIES = { goes_hrit: "GOES", elektro_lrit: "Elektro-L", elektro_hrit: "Elektro-L", gk2a_lrit: "GK-2A" };
/** "GOES-19", or the series while no file has said which. */
export const geosatName = (h: { mode: GeosatReport["mode"] | null; satellite: string | null }): string => h.satellite ?? (h.mode ? SERIES[h.mode] : tr("Weather satellite"));

/** What GOES's products other than the channels' own pictures show. */
const SHOWS: Record<string, string | undefined> = {
  get ACHT() { return tr("temperature of the cloud tops"); },
  get ACHA() { return tr("height of the cloud tops"); },
  get CTP() { return tr("pressure at the cloud tops"); },
  get ACTP() { return tr("water or ice in the clouds"); },
  get RRQPE() { return tr("rain"); },
  get SST() { return tr("temperature of the sea"); },
  get LST() { return tr("temperature of the ground"); },
  get TPW() { return tr("water in the air"); },
};

/** "Whole Earth, 10.3 µm"; the name in the file where that is all there is. */
export function productName(p: GeosatProduct): string {
  const where = p.region === "disk" ? tr("Whole Earth") : p.region === "conus" ? tr("United States") : p.region === "mesoscale" ? tr("Close-up {n}", { n: p.sector ?? 1 }) : null;
  const what = p.um ? `${num(p.um, p.um < 3 ? 2 : 1)} µm` : (SHOWS[p.code] ?? p.code);
  return [where, what].filter(Boolean).join(", ") || tr("Picture");
}

/** A picture of a session that began at `startedAt`, all but its image. */
export const pictureOfGeosat = (p: GeosatSummary["pictures"][number], hz: number, startedAt: number): Omit<HeardPicture, "image"> => ({
  kind: "geosat",
  ...(p.product.satellite && { from: p.product.satellite }),
  product: p.product,
  ...(p.time_ms !== null && { taken: p.time_ms }),
  hz,
  at: Math.round(startedAt + p.at_s * 1000),
  last: Math.round(startedAt + p.last_s * 1000),
  width: p.width,
  height: p.height,
  whole: p.whole,
});
