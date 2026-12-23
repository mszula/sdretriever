// Pages as real addresses: /radio, /cellular, /settings… and the open signal card as ?s=hackrf:104500, so the
// back button closes it. The demo flag (?demo) travels with every link. The paths are English on purpose: they
// stay the same whatever language the interface is in.
import { useSyncExternalStore, type MouseEvent } from "react";

import { kindOfId } from "./radio/radios.ts";
import type { ScreenId } from "./screens.ts";
import type { Selection } from "./signals.ts";

/** The home page ("Around you"), the spectrum (the expert's view with every signal), a group's page, the journal,
 *  the settings, about the project. Unknown signals live on the spectrum page; /unknown leads there. */
export type Page = "overview" | "spectrum" | Exclude<ScreenId, "unknown"> | "journal" | "settings" | "about";

const PATHS: Record<Page, string> = {
  overview: "",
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
  about: "about",
};

const BASE = import.meta.env.BASE_URL.replace(/\/$/, "");
const CHANGE = "sdretriever:navigate";

function subscribe(onChange: () => void) {
  window.addEventListener("popstate", onChange);
  window.addEventListener(CHANGE, onChange);
  return () => {
    window.removeEventListener("popstate", onChange);
    window.removeEventListener(CHANGE, onChange);
  };
}

const snapshot = () => location.pathname + location.search;

/** The app on a synthetic radio (?demo). */
export const isDemo = (): boolean => new URLSearchParams(location.search).has("demo");

export type Route = { page: Page; selection: Selection };

export function parse(pathname: string, search: string): Route {
  const slug = pathname.slice(BASE.length).replace(/^\/+|\/+$/g, "");
  const page = slug === "unknown" ? "spectrum" : ((Object.keys(PATHS) as Page[]).find((p) => PATHS[p] === slug) ?? "overview");
  const m = /^(.+):(\d+)$/.exec(new URLSearchParams(search).get("s") ?? "");
  return { page, selection: m && kindOfId(m[1]) ? { radio: m[1], freq: Number(m[2]) * 1e3 } : null };
}

export function useRoute(): Route {
  const at = useSyncExternalStore(subscribe, snapshot);
  const i = at.indexOf("?");
  return parse(i < 0 ? at : at.slice(0, i), i < 0 ? "" : at.slice(i));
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
  if (to === snapshot()) return;
  if (replace) history.replaceState(null, "", to);
  else history.pushState(null, "", to);
  window.dispatchEvent(new Event(CHANGE));
  if (!selection && !replace) window.scrollTo({ top: 0 });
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
  if (to === snapshot()) return;
  if (open || !selection) history.replaceState(selection ? { card: true } : null, "", to);
  else history.pushState({ card: true }, "", to);
  window.dispatchEvent(new Event(CHANGE));
}

/** onClick for an <a href> that navigates in place (a plain click; modified clicks open a new tab as usual). */
export function linkTo(page: Page) {
  return (e: MouseEvent<HTMLAnchorElement>) => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    go(page);
  };
}
