// The interface language. Source strings are English and stay in the code: tr("Scan"), trn(n, "{n} signal",
// "{n} signals"), msg("FM radio") for strings kept in tables and translated where they are shown. Other
// languages map the English source to their text in src/locales/<lang>/; a missing one shows the English
// source, and src/i18n.test.ts fails on it. A dictionary loads when its language is in use, so the page carries
// only one: main.tsx waits for loadLang() before the first render, and setLang() before it switches.
//
// Numbers, frequencies, times and plurals follow the language too (Intl), so Polish gets "104,500 MHz" and
// "5 sygnałów", English "104.500 MHz" and "5 signals".
export type Lang = "en" | "de" | "es" | "fr" | "it" | "pl" | "pt-BR";

/** A translation: the text, or one text per plural category the language has (Intl.PluralRules). */
export type Entry = string | Partial<Record<Intl.LDMLPluralRule, string>>;
export type Dict = Record<string, Entry>;

/** The languages to choose from, each named in itself, with the locale for Intl formatting. English uses British
 *  conventions: a 24-hour clock and day before month. */
export const LANGS: { id: Lang; label: string; locale: string }[] = [
  { id: "en", label: "English", locale: "en-GB" },
  { id: "de", label: "Deutsch", locale: "de-DE" },
  { id: "es", label: "Español", locale: "es-ES" },
  { id: "fr", label: "Français", locale: "fr-FR" },
  { id: "it", label: "Italiano", locale: "it-IT" },
  { id: "pl", label: "Polski", locale: "pl-PL" },
  { id: "pt-BR", label: "Português (Brasil)", locale: "pt-BR" },
];

const LOADERS: Record<Exclude<Lang, "en">, () => Promise<{ dict: Dict }>> = {
  de: () => import("./locales/de/index.ts"),
  es: () => import("./locales/es/index.ts"),
  fr: () => import("./locales/fr/index.ts"),
  it: () => import("./locales/it/index.ts"),
  pl: () => import("./locales/pl/index.ts"),
  "pt-BR": () => import("./locales/pt-BR/index.ts"),
};
const DICTS: Partial<Record<Lang, Dict>> = {};
const KEY = "sdretriever.lang";

/** The first of the user's languages that the interface has, whatever the country ("de-AT" is German). */
export function pickLang(wanted: readonly string[]): Lang {
  const primary = (l: string) => l.toLowerCase().split("-")[0];
  for (const w of wanted) {
    const found = LANGS.find((l) => primary(l.id) === primary(w));
    if (found) return found.id;
  }
  return "en";
}

/** The language in the address of a landing page (/de/, /pt-br/). It counts for that visit only and is not kept. */
export function langOfPath(pathname: string): Lang | undefined {
  const last = pathname.split("/").filter(Boolean).at(-1)?.toLowerCase();
  return LANGS.find((l) => l.id.toLowerCase() === last)?.id;
}

function detect(): Lang {
  const named = typeof location !== "undefined" ? langOfPath(location.pathname) : undefined;
  if (named) return named;
  const stored = typeof localStorage !== "undefined" ? localStorage.getItem(KEY) : null;
  const known = LANGS.find((l) => l.id === stored);
  if (known) return known.id;
  return pickLang(typeof navigator !== "undefined" ? (navigator.languages ?? [navigator.language]).filter(Boolean) : []);
}

let lang: Lang = detect();
/** The language asked for last, while its dictionary loads. */
let wanted: Lang = lang;
let rules = new Intl.PluralRules(lang);

export function getLang(): Lang {
  return lang;
}

/** Loads the dictionary of a language, by default the current one. Until then its strings show in English. */
export async function loadLang(l: Lang = lang): Promise<void> {
  if (l !== "en" && !DICTS[l]) DICTS[l] = (await LOADERS[l]()).dict;
}

/** Switches the language once its dictionary is here (the store re-renders the page). */
export async function setLang(l: Lang): Promise<void> {
  wanted = l;
  await loadLang(l);
  if (wanted !== l) return; // another one was picked meanwhile
  lang = l;
  rules = new Intl.PluralRules(l);
  formats.clear();
  if (typeof localStorage !== "undefined") localStorage.setItem(KEY, l);
  if (typeof document !== "undefined") document.documentElement.lang = l;
}

/** Keeps the language of a landing page (/de/) for somebody who goes on into the app, where the address has none. */
export function keepLang() {
  if (!localStorage.getItem(KEY) && lang !== pickLang(navigator.languages)) localStorage.setItem(KEY, lang);
}

/** The locale for Intl formatting. */
export function locale(): string {
  return LANGS.find((l) => l.id === lang)!.locale;
}

/** Marks a string kept in a table for translation where it is shown (tr(label)); returns it as is. */
export function msg(source: string): string {
  return source;
}

function fill(s: string, params?: Record<string, string | number>): string {
  if (!params) return s;
  return s.replace(/\{(\w+)\}/g, (m, k: string) => (params[k] === undefined ? m : String(params[k])));
}

/** The text of an English source string in the current language, with {placeholders} filled in. */
export function tr(source: string, params?: Record<string, string | number>): string {
  const e = DICTS[lang]?.[source];
  return fill(typeof e === "string" ? e : source, params);
}

/** A count with its noun: English gives the one and other forms, a translation every form its language needs.
 *  {n} is the number, formatted for the language. */
export function trn(n: number, one: string, other: string, params?: Record<string, string | number>): string {
  const cat = rules.select(n);
  const e = DICTS[lang]?.[one];
  let s: string;
  if (e && typeof e === "object") s = e[cat] ?? e.many ?? e.other ?? (cat === "one" ? one : other);
  else s = (lang === "en" ? cat : new Intl.PluralRules("en").select(n)) === "one" ? one : other;
  return fill(s, { n: num(n, Number.isInteger(n) ? 0 : 1, true), ...params });
}

// ---------- numbers and time ----------

const formats = new Map<string, Intl.NumberFormat>();

/** A number with `digits` decimals in the language's notation and a real minus; `group` adds thousands separators. */
export function num(v: number, digits = 0, group = false): string {
  const k = `${digits}|${group}`;
  let f = formats.get(k);
  if (!f) formats.set(k, (f = new Intl.NumberFormat(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: group })));
  return f.format(v).replace("-", "−");
}

/** "18:53" or "18:53:07". */
export function clock(t: number, seconds = false): string {
  return new Date(t).toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit", ...(seconds ? { second: "2-digit" } : {}) });
}

/** Date and time, as the language writes them. */
export function dateTime(t: number): string {
  return new Date(t).toLocaleString(locale());
}

/** "Wednesday, 3 December" for headings. */
export function longDate(t: number): string {
  return new Date(t).toLocaleDateString(locale(), { weekday: "long", day: "numeric", month: "long" });
}

/** "just now", "3 minutes ago", "yesterday". */
export function ago(t: number): string {
  const s = (t - Date.now()) / 1000;
  if (s > -60) return tr("just now");
  const rtf = new Intl.RelativeTimeFormat(lang, { numeric: "auto" });
  if (s > -3600) return rtf.format(Math.round(s / 60), "minute");
  if (s > -86400) return rtf.format(Math.round(s / 3600), "hour");
  return rtf.format(Math.round(s / 86400), "day");
}
