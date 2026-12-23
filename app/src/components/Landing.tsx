// The first page before there is a radio: the retriever with the dial in its mouth and what it hears, live (air.ts),
// the keys that connect a radio or open the demo, and below them what the project is.
import { useEffect, useRef, useState, type MouseEvent } from "react";

import { playAir } from "../air.ts";
import { getLang, tr, type Lang } from "../i18n.ts";
import { COFFEE, REPO } from "../project.ts";
import type { Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { Footer, Out, Radios, Recognises, Support } from "./About.tsx";
import { PageKeys } from "./Glass.tsx";
import { CHIN, EAR, HEAD, Logo, MUZZLE, NOSE } from "./Mark.tsx";
import { Sign, Stick } from "./Pictures.tsx";
import { heat } from "./Waterfall.tsx";

const DEMO = `${import.meta.env.BASE_URL}?demo`;

/** `started`: a radio has worked since the page was opened, and is gone now. */
export function Landing({ entries, started }: { entries: Entry[]; started: boolean }) {
  return (
    <main className="show">
      <Hero entries={entries} started={started} />
      <Recognises />
      <Laptop />
      <Radios />
      <Support />
      <Footer page="overview" />
    </main>
  );
}

const toCoffee = (e: MouseEvent) => {
  e.preventDefault();
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  document.getElementById("coffee")?.scrollIntoView({ behavior: calm ? "auto" : "smooth" });
};

function Hero({ entries, started }: { entries: Entry[]; started: boolean }) {
  const snap = useStore();
  const ref = useRef<HTMLElement>(null);
  useEffect(() => playAir(ref.current!, heat(ref.current!)), [snap.lang]);
  useEffect(() => {
    // the browser's own bar takes the colour of the page
    const night = getComputedStyle(ref.current!).getPropertyValue("--night").trim();
    document.querySelector('meta[name="theme-color"]')?.setAttribute("content", night);
  }, []);

  return (
    <section className="hero" ref={ref}>
      <div>
        {/* the keys belong to the app, not to this page: they stay only for the results of a radio just unplugged */}
        {started && <PageKeys page="overview" entries={entries} />}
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
        <p>{tr("Plug in a HackRF or an RTL-SDR. SDRetriever sweeps the band and tells you what it hears: radio and TV stations, cell towers, Wi-Fi, aircraft and weather sensors.")}</p>
        <div className="acts">
          {snap.usbSupported && (
            <button type="button" className="key gold" onClick={() => void store.connect().catch(() => {})}>
              <Sign name="usb" />
              {tr("Connect a radio")}
            </button>
          )}
          <a className={`key ${snap.usbSupported ? "outline" : "gold"}`} href={DEMO}>
            <Sign name="play" />
            {tr("Try the demo")}
          </a>
        </div>
        {!snap.usbSupported && <p className="small">{tr("This browser can't talk to USB radios. Open SDRetriever in Chrome or Edge on a computer.")}</p>}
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
          <svg preserveAspectRatio="none" />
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

/** Pictures of the app at ?demo, two minutes into a scan, 1280 by 800 at a scale of 1.25. */
const picture = (lang: Lang) => `${import.meta.env.BASE_URL}landing/${lang}.webp`;

/** The demo on a laptop, in the language of the page, or in English where a new language has no picture yet. */
function Laptop() {
  const lang = getLang();
  const [missing, setMissing] = useState<Lang>();
  return (
    <section className="laptop">
      <header>
        <h2>{tr("You don't need to know the frequencies")}</h2>
        <div>
          <p>{tr("SDRetriever goes through the whole band by itself and recognises the signals one by one. You get a list of what's on the air.")}</p>
          <a className="key dark" href={DEMO}>
            <Sign name="play" />
            {tr("Open the demo")}
          </a>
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
