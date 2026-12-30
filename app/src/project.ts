// The project around the app: who makes it, where its code is and how to support it. If you publish a changed version,
// point REPO to your code: the licence asks for the source to be offered along with the app.
import type { Lang } from "./i18n.ts";

export const AUTHOR = "Mateusz Szuła";
export const REPO = "https://github.com/mszula/sdretriever";
/** The author's other projects, and the place to talk about all of them. */
export const HOME = "https://dx9.eu/";
export const DISCORD = "https://discord.dx9.eu/";
/** The background of the maps. This and ORBITS are the two outside services the app asks for anything (tools/csp.ts
 *  allows no other). One constant, so a self-hosted or commercial tile server is a one-line change (OSM's own servers
 *  are fine for personal use, not for heavy traffic). */
export const TILES = "https://tile.openstreetmap.org/{z}/{x}/{y}.png";
/** The orbit of a satellite, whose number goes at the end. Asked only once the user wants to know the passes. */
export const ORBITS = "https://celestrak.org/NORAD/elements/gp.php?FORMAT=csv&CATNR=";
/** Where to buy the author a coffee, the first one for links with no room for a choice. A place with a language is
 *  offered only in it: BLIK is how people pay in Poland. With an empty list nothing in the app offers a coffee. */
export const COFFEE: { place: string; url: string; lang?: Lang }[] = [
  { place: "Ko-fi", url: "https://ko-fi.com/mszula" },
  { place: "Suppi (BLIK)", url: "https://suppi.pl/mszula", lang: "pl" },
];
