// The project around the app: who makes it, where its code is and how to support it. If you publish a changed version,
// point REPO to your code: the licence asks for the source to be offered along with the app.
import type { Lang } from "./i18n.ts";

export const AUTHOR = "Mateusz Szuła";
export const REPO = "https://github.com/mszula/sdretriever";
/** Where to buy the author a coffee, the first one for links with no room for a choice. A place with a language is
 *  offered only in it: BLIK is how people pay in Poland. With an empty list nothing in the app offers a coffee. */
export const COFFEE: { place: string; url: string; lang?: Lang }[] = [
  { place: "Ko-fi", url: "https://ko-fi.com/mszula" },
  { place: "Suppi (BLIK)", url: "https://suppi.pl/mszula", lang: "pl" },
];
