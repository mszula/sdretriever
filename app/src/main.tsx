import "./old-name.ts"; // first: it moves the settings the others read as they load

import "./styles/index.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App.tsx";
import { getLang, loadLang } from "./i18n.ts";
import { store } from "./store.ts";
import { watchTheme } from "./theme.ts";

document.documentElement.lang = getLang();
watchTheme();
await loadLang().catch((e) => console.error("the translation did not load, the interface stays in English", e));
void store.init();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
