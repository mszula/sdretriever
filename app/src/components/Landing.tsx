// The landing page: the retriever with the dial in its mouth and what it hears, live (air.ts), the keys that lead into the
// app, and below them what the project is. The build draws it to HTML in every language (tools/static-landing.ts), so
// nothing here may need the store, a browser or a radio to render: App.tsx says what depends on them.
import { useEffect, useRef, useState, type MouseEvent } from "react";

import { bareStick, playAir } from "../air.ts";
import { heat } from "../heat.ts";
import { getLang, tr, type Lang } from "../i18n.ts";
import type { PortaPackState } from "../portapack.ts";
import { COFFEE, REPO } from "../project.ts";
import { href, linkTo } from "../router.ts";
import { Footer, Languages, Out, Radios, Recognises, Support } from "./About.tsx";
import { CHIN, EAR, HEAD, Logo, Mark, MUZZLE, NOSE } from "./Mark.tsx";
import { Sign, Stick } from "./Pictures.tsx";
import { PortaPackLine } from "./PortaPack.tsx";

export type Ways = {
  /** Whether the browser can talk to a radio. */
  usb: boolean;
  /** What is there to go back to: the app with a radio at work, or only what it heard before. */
  back: "app" | "results" | false;
  onConnect?: () => void;
  /** A HackRF that shows its PortaPack's menu, and what switches it over. */
  portapack?: PortaPackState;
  onSwitch?: () => void;
  onDemo?: () => void;
};

export const landingTitle = (): string => `SDRetriever: ${tr("SDR scanner in the browser, for HackRF and RTL-SDR")}`;
export const landingText = (): string =>
  tr("Plug in a HackRF or an RTL-SDR. SDRetriever sweeps the band and tells you what it hears: radio and TV stations, cell towers, Wi-Fi, aircraft and weather sensors.");

/** For a click that does something in place; with a modifier the link opens as links do. */
const inPlace = (act?: () => void) => (e: MouseEvent) => {
  if (!act || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
  e.preventDefault();
  act();
};

export function Landing({ onLang, ...ways }: Ways & { onLang?: (l: Lang) => void }) {
  // whoever comes back from the app has just seen the retriever arrive: it doesn't jump in once more
  const [arrived] = useState(() => typeof document !== "undefined" && document.documentElement.dataset.crossing !== undefined);
  return (
    <main className="show" data-arrived={arrived || undefined}>
      <Hero {...ways} arrived={arrived} />
      <Recognises />
      <Laptop {...ways} />
      <Radios />
      <Support />
      <Languages onPick={onLang} />
      <Footer page="landing" />
    </main>
  );
}

const toCoffee = (e: MouseEvent) => {
  e.preventDefault();
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.getElementById("coffee")?.scrollIntoView({ behavior: calm ? "auto" : "smooth" });
};

const BARE_STICK = { __html: bareStick() };

/** The way into the demo, or back to whatever runs already. */
function DemoKey({ back, onDemo, className, text }: Ways & { className: string; text: string }) {
  return back === "app" ? (
    <a className={className} href={href("overview")} onClick={linkTo("overview")}>
      {tr("Back to the app")}
    </a>
  ) : (
    <a className={className} href={`${import.meta.env.BASE_URL}app?demo`} onClick={inPlace(onDemo)}>
      <Sign name="play" />
      {text}
    </a>
  );
}

function Hero({ arrived, ...ways }: Ways & { arrived: boolean }) {
  const { usb, back, onConnect, portapack, onSwitch } = ways;
  const ref = useRef<HTMLElement>(null);
  useEffect(() => playAir(ref.current!, heat(ref.current!), arrived), []);
  useEffect(() => {
    // the browser's own bar takes the colour of the page
    const night = getComputedStyle(ref.current!).getPropertyValue("--night").trim();
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", night);
  }, []);

  return (
    <section className="hero" ref={ref}>
      <div>
        <div className="hero-top">
          <Logo bare />
          <Out to={REPO} sign="github" className="with-sign">
            <span>GitHub</span>
          </Out>
          {COFFEE.length > 0 && (
            <a className="with-sign" href="#coffee" onClick={toCoffee}>
              <Sign name="cup" />
              <span>{tr("Buy me a coffee")}</span>
            </a>
          )}
        </div>
      </div>
      <div className="hero-say">
        <h1>{tr("What's on the air around you")}</h1>
        <p>{landingText()}</p>
        <div className="acts">
          {usb && back !== "app" && (
            <button type="button" className="key gold" onClick={onConnect}>
              <Sign name="usb" />
              {tr("Connect a radio")}
            </button>
          )}
          <DemoKey {...ways} className={`key ${usb && back !== "app" ? "outline" : "gold"}`} text={tr("Try the demo")} />
          {back === "results" && (
            <a className="link" href={href("overview")} onClick={linkTo("overview")}>
              {tr("Earlier results")}
            </a>
          )}
        </div>
        {portapack && back !== "app" && (
          <p className="small">
            <PortaPackLine state={portapack} onSwitch={() => onSwitch?.()} onConnect={() => onConnect?.()} />
          </p>
        )}
        {!usb && back !== "app" && <p className="small">{tr("This browser can't talk to USB radios. Open SDRetriever in Chrome or Edge on a computer.")}</p>}
      </div>
      <div className="air-band" aria-hidden="true">
        <canvas className="air-peaks" />
        <div className="air-needle over" />
        <svg className="air-dog mark" viewBox="-28 -26 56 50">
          <path className="ear left" d={EAR} />
          <g transform="scale(-1 1)">
            <path className="ear left" d={EAR} />
          </g>
          <path className="head" d={HEAD} />
          <path className="chin" d={CHIN} />
        </svg>
        <div className="air-stick">
          <svg viewBox="0 0 1000 100" preserveAspectRatio="none" dangerouslySetInnerHTML={BARE_STICK} />
        </div>
        <div className="air-needle" />
        <svg className="air-dog mark" viewBox="-28 -26 56 50">
          <path className="muzzle" d={MUZZLE} />
          <path className="dark nose" d={NOSE} />
          <g className="eyes">
            <g>
              <circle className="dark" cx="-7.8" cy="-8" r="2.7" />
              <circle className="dark" cx="7.8" cy="-8" r="2.7" />
              <circle className="glint" cx="-7" cy="-9" r="0.8" />
              <circle className="glint" cx="8.6" cy="-9" r="0.8" />
            </g>
          </g>
        </svg>
        <div className="air-whole">
          <Mark size={400} />
        </div>
      </div>
      <div className="air-fall" aria-hidden="true">
        <canvas />
        <div className="air-names" />
        <div className="air-needle read">
          <span />
        </div>
      </div>
    </section>
  );
}

/** Pictures of the app at /app?demo, two minutes into a scan, 1280 by 800 at a scale of 1.25. */
const picture = (lang: Lang) => `${import.meta.env.BASE_URL}landing/${lang}.webp`;

/** The demo on a laptop, in the language of the page, or in English where a new language has no picture yet. */
function Laptop(ways: Ways) {
  const lang = getLang();
  const [missing, setMissing] = useState<Lang>();
  return (
    <section className="laptop">
      <header>
        <h2>{tr("You don't need to know the frequencies")}</h2>
        <div>
          <p>{tr("SDRetriever goes through the whole band by itself and recognises the signals one by one. You get a list of what's on the air.")}</p>
          <DemoKey {...ways} className="key dark" text={tr("Open the demo")} />
        </div>
      </header>
      <div className="machine">
        <img
          src={picture(lang === missing ? "en" : lang)}
          onError={() => setMissing(lang)}
          width={1600}
          height={1000}
          loading="lazy"
          alt={tr("SDRetriever at work: the dial with the names of stations, and the list of recognised signals")}
        />
        <div className="base" />
        <Stick />
      </div>
    </section>
  );
}
