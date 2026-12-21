import "./old-name.ts"; // first: it moves the settings the others read as they load

import "./styles/index.css";

import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import { App } from "./App.tsx";
import { getLang } from "./i18n.ts";
import { store } from "./store.ts";
import { watchTheme } from "./theme.ts";

document.documentElement.lang = getLang();
watchTheme();
void store.init();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
