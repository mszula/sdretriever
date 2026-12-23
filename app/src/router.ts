// Pages as real addresses: the landing page at / (and in one language at /de/, /pl/…), the app at /app, /radio,
// /cellular, /settings… and the open signal card as ?s=hackrf:104500, so the back button closes it. The demo flag
// (?demo) travels with every link. The paths are English on purpose: they stay the same whatever language the
// interface is in.
import { useSyncExternalStore, type MouseEvent } from "react";
import { flushSync } from "react-dom";

import { kindOfId } from "./radio/radios.ts";
import type { ScreenId } from "./screens.ts";
import type { Selection } from "./signals.ts";

/** The landing page, about the project; and the app: its first page ("Around you"), the spectrum (the expert's view with
 *  every signal), a group's page, the journal, the settings. Unknown signals live on the spectrum page; /unknown leads
 *  there. */
export type Page = "landing" | "overview" | "spectrum" | Exclude<ScreenId, "unknown"> | "journal" | "settings";

const PATHS: Record<Page, string> = {
  landing: "",
  overview: "app",
  spectrum: "spectrum",
  radio: "radio",
  tv: "tv",
  cellular: "cellular",
  wireless: "wireless",
  aviation: "aviation",
  voice: "voice",
  devices: "devices",
  journal: "journal",
  settings: "settings",
};

// neither is there under the test runner, and there is no address where the landing page is drawn for the build
const BASE = (import.meta.env?.BASE_URL ?? "/").replace(/\/$/, "");
const here = () => (typeof location === "undefined" ? `${BASE}/` : location.pathname + location.search);

/** The address on show. It follows the browser's, a moment later where the change is animated. */
let shown = here();
const listeners = new Set<() => void>();

function subscribe(onChange: () => void) {
  listeners.add(onChange);
  return () => void listeners.delete(onChange);
}

const routeOf = (at: string): Route => {
  const i = at.indexOf("?");
  return parse(i < 0 ? at : at.slice(0, i), i < 0 ? "" : at.slice(i));
};

let crossing: ViewTransition | null = null;

/** Shows the page of the browser's address. Between the landing page and the app the retriever shrinks into the logo and
 *  its stick becomes the dial, or the other way round (styles/crossing.css). `also` happens together with the change. */
function arrive({ also, top }: { also?: () => void; top?: boolean } = {}) {
  const change = () => {
    shown = here();
    also?.();
    for (const l of listeners) l();
    if (top) window.scrollTo({ top: 0, behavior: "instant" });
  };
  const root = document.documentElement;
  const across = (routeOf(shown).page === "landing") !== (routeOf(here()).page === "landing");
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches || root.dataset.wait !== undefined;
  if (!across || still || !("startViewTransition" in document)) return change();
  root.dataset.crossing = routeOf(here()).page === "landing" ? "out" : "in";
  const mine = (crossing = document.startViewTransition(() => flushSync(change)));
  const over = () => {
    if (crossing === mine) delete root.dataset.crossing;
  };
  mine.ready.catch(() => {}); // skipped: the page changes all the same
  mine.finished.then(over, over);
}

if (typeof window !== "undefined") window.addEventListener("popstate", () => arrive());

/** Started from the landing page, without loading the page again: it lasts, whatever address a step back leads to. */
let demo = false;

/** The app on a synthetic radio (?demo). */
export const isDemo = (): boolean => demo || (typeof location !== "undefined" && new URLSearchParams(location.search).has("demo"));

export type Route = { page: Page; selection: Selection };

export function parse(pathname: string, search: string): Route {
  const slug = pathname.slice(BASE.length).replace(/^\/+|\/+$/g, "");
  const query = new URLSearchParams(search);
  const page: Page = slug === "unknown" ? "spectrum" : ((Object.keys(PATHS) as Page[]).find((p) => PATHS[p] === slug) ?? "landing");
  const m = /^(.+):(\d+)$/.exec(query.get("s") ?? "");
  return { page, selection: m && kindOfId(m[1]) ? { radio: m[1], freq: Number(m[2]) * 1e3 } : null };
}

export function useRoute(): Route {
  const now = () => shown;
  return routeOf(useSyncExternalStore(subscribe, now, now));
}

/** The app used to live at /: its old addresses, /?demo and /?s=…, still open it. */
export function moveOldAddress() {
  if (routeOf(here()).page !== "landing" || !/[?&](demo|s=)/.test(location.search)) return;
  history.replaceState(null, "", `${BASE}/${PATHS.overview}${location.search}`);
  shown = here();
}

/** The address of a page, with a signal card open or not. */
export function href(page: Page, selection: Selection = null): string {
  const q: string[] = [];
  if (isDemo()) q.push("demo");
  if (selection) q.push(`s=${selection.radio}:${Math.round(selection.freq / 1e3)}`);
  const qs = q.join("&");
  return `${BASE}/${PATHS[page]}${qs ? `?${qs}` : ""}`;
}

export function go(page: Page, selection: Selection = null, replace = false) {
  const to = href(page, selection);
  if (to === here()) return;
  if (replace) history.replaceState(null, "", to);
  else history.pushState(null, "", to);
  arrive({ top: !selection && !replace });
}

/** Opens the app on the synthetic radio, without loading the page again; `start` connects it. */
export function goDemo(start: () => void) {
  demo = true;
  history.pushState(null, "", `${BASE}/${PATHS.overview}?demo`);
  arrive({ also: start, top: true });
}

/** The landing page in a language of its own; English is at the root. */
export const landingIn = (lang: string): string => `${BASE}/${lang === "en" ? "" : `${lang.toLowerCase()}/`}`;

export function goLanding(lang: string) {
  history.replaceState(null, "", landingIn(lang) + location.search);
  arrive();
}

/** Opens a signal card on the current page. Opening one from none is a step back can undo; switching between
 *  cards replaces it, so back closes the card instead of walking through every signal clicked. */
export function select(selection: Selection) {
  const { page, selection: open } = parse(location.pathname, location.search);
  if (!selection && open && history.state?.card) {
    history.back();
    return;
  }
  const to = href(page, selection);
  if (to === here()) return;
  if (open || !selection) history.replaceState(selection ? { card: true } : null, "", to);
  else history.pushState({ card: true }, "", to);
  arrive();
}

/** onClick for an <a href> that navigates in place (a plain click; modified clicks open a new tab as usual). */
export function linkTo(page: Page) {
  return (e: MouseEvent<HTMLAnchorElement>) => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    go(page);
  };
}
