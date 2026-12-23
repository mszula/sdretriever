// Draws the landing page to HTML for the build (tools/static-landing.ts), without the app behind it.
import { renderToString } from "react-dom/server";

import { Landing, landingText, landingTitle } from "./components/Landing.tsx";
import { LANGS, locale, setLang, type Lang } from "./i18n.ts";
import { landingIn } from "./router.ts";

export type Drawn = { lang: Lang; locale: string; path: string; title: string; text: string; html: string };

export async function drawAll(): Promise<Drawn[]> {
  const pages: Drawn[] = [];
  for (const { id } of LANGS) {
    await setLang(id);
    // the same tree as in Front (App.tsx), down to the empty place of the receiver: React numbers the ids by it
    const html = renderToString(
      <div className="app">
        <Landing usb back={false} />
        {null}
      </div>,
    );
    pages.push({ lang: id, locale: locale(), path: landingIn(id), title: landingTitle(), text: landingText(), html });
  }
  return pages;
}
