import "./old-name.ts"; // first: it moves the settings the others read as they load

import "./styles/index.css";

import { StrictMode } from "react";
import { createRoot, hydrateRoot } from "react-dom/client";

import { App } from "./App.tsx";
import { getLang, loadLang } from "./i18n.ts";
import { moveOldAddress } from "./router.ts";
import { store } from "./store.ts";
import { watchTheme } from "./theme.ts";
import { updates, type RadioUse } from "./updates.ts";

function radioUse(): RadioUse {
  const radios = Object.values(store.snap.radios);
  if (!radios.length) return "none";
  return store.working() || radios.some((r) => r.status === "connecting") ? "working" : "idle";
}

const page = document.documentElement;
// drawn by the build in the language of the file, which is not always the one of the browser
const drawnIn = page.lang;
page.lang = getLang();
moveOldAddress();
watchTheme();
// a version that waited comes in before a radio opens; the dev server has no service worker
if (import.meta.env.PROD) {
  if (await updates.start().catch(() => false)) await new Promise(() => {}); // the page is reloading
  store.subscribe(() => updates.radio(radioUse()));
  const register = () => void updates.register(`${import.meta.env.BASE_URL}sw.js`).catch((e) => console.error("the app will not work offline", e));
  if (document.readyState === "complete") register();
  else window.addEventListener("load", register);
}
await loadLang().catch(async (e) => {
  // the network dropped it, or a version published this very moment took it away. No radio is open yet, so the page tries
  // once more from the start, as index.html does for the script itself
  const [visit] = performance.getEntriesByType("navigation") as PerformanceNavigationTiming[];
  if (visit?.type !== "reload") {
    location.reload();
    await new Promise(() => {});
  }
  console.error("the translation did not load, the interface stays in English", e);
});
const ready = store.init();

const root = document.getElementById("root")!;
const app = (
  <StrictMode>
    <App />
  </StrictMode>
);
// index.html hid the landing page the build drew, if this is another page ("app") or a radio may be about to open it
if (page.dataset.wait === "app") root.replaceChildren();
if (root.hasChildNodes() && drawnIn === getLang()) hydrateRoot(root, app);
else {
  root.replaceChildren();
  createRoot(root).render(app);
}
if (page.dataset.wait === "app") delete page.dataset.wait;
else if (page.dataset.wait)
  void Promise.race([ready, new Promise((r) => setTimeout(r, 1500))]).finally(() => setTimeout(() => delete page.dataset.wait));
