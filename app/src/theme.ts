// Day, night, or whatever the system says. index.html sets the first one before anything is painted; from then on
// it is here. Canvases draw with colours read from the page, so they ask useTheme() when to draw again.
import { useSyncExternalStore } from "react";

export type Theme = "light" | "dark" | "auto";

const KEY = "sdretriever.theme";
const system = () => matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<() => void>();

export function themeChoice(): Theme {
  const t = localStorage.getItem(KEY);
  return t === "light" || t === "dark" ? t : "auto";
}

/** The theme on the page now. */
const themeNow = (): "light" | "dark" => (document.documentElement.dataset.theme === "dark" ? "dark" : "light");

function apply() {
  const t = themeChoice();
  const next = t === "auto" ? (system().matches ? "dark" : "light") : t;
  if (next === document.documentElement.dataset.theme) return;
  document.documentElement.dataset.theme = next;
  for (const f of listeners) f();
}

export function setTheme(t: Theme) {
  if (t === "auto") localStorage.removeItem(KEY);
  else localStorage.setItem(KEY, t);
  apply();
}

export function watchTheme() {
  apply();
  system().addEventListener("change", apply);
}

export function useTheme(): "light" | "dark" {
  return useSyncExternalStore((f) => {
    listeners.add(f);
    return () => void listeners.delete(f);
  }, themeNow);
}
