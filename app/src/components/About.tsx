// What the project is, for the first page and for "About the project": what it recognises, with which radios, how to
// support it and where the code is. The line at the bottom of every page says who makes it.
import { useEffect, useRef, useState, type ReactNode } from "react";

import { along, BANDS } from "../air.ts";
import { getLang, LANGS, msg, num, tr } from "../i18n.ts";
import { inkOfScreen, type Ink } from "../inks.ts";
import { AUTHOR, COFFEE, REPO } from "../project.ts";
import { href, linkTo, type Page } from "../router.ts";
import { SCREENS, type ScreenId } from "../screens.ts";
import { Device, Flow, Mug, Picture, Sign, type DeviceName, type SignName } from "./Pictures.tsx";

export function Out({ to, sign, className = "link", children }: { to: string; sign?: SignName; className?: string; children: ReactNode }) {
  return (
    <a className={className} href={to} target="_blank" rel="noreferrer">
      {sign && <Sign name={sign} />}
      {children}
    </a>
  );
}

export function Footer({ page }: { page: Page }) {
  // the first page has no keys of the other pages, and the same sections as "About the project"
  const first = page === "overview";
  const inside = (to: Page, text: string) => (
    <a className="link" href={href(to)} onClick={linkTo(to)}>
      {text}
    </a>
  );
  return (
    <footer className="foot">
      <span>{tr("Made by {name}", { name: AUTHOR })}</span>
      <Out to={REPO}>GitHub</Out>
      {COFFEE.length > 0 && <Out to={COFFEE[0].url}>{tr("Buy me a coffee")}</Out>}
      {first ? inside("settings", tr("Settings")) : page !== "about" && inside("about", tr("About the project"))}
      <a className="link" href={`${import.meta.env.BASE_URL}licences.txt`} target="_blank">
        {tr("Licences")}
      </a>
    </footer>
  );
}

// ---------- what it recognises ----------

const KINDS: [ScreenId, string][] = [
  ["radio", msg("FM with RDS, DAB+, AM, DRM")],
  ["tv", "DVB-T2, DVB-T, ISDB-T, ATSC"],
  ["cellular", "5G, LTE, NB-IoT, GSM"],
  ["wireless", msg("networks, channels, Bluetooth LE devices")],
  ["aviation", msg("aircraft, radiosondes, VOR, ACARS")],
  ["voice", "TETRA, DMR, AIS, APRS"],
  ["devices", msg("sensors, LoRaWAN, Meshtastic, Zigbee")],
];

export function Recognises() {
  const field = (ink: Ink | undefined, name: string, what: string) => (
    <li key={name} data-fam={ink}>
      <Flow name={ink ?? "rest"} />
      <Picture name={ink ?? "rest"} />
      <div>
        <h3>{name}</h3>
        <p>{what}</p>
      </div>
    </li>
  );
  return (
    <section aria-label={tr("What it recognises")}>
      <ul className="fields">
        {KINDS.map(([id, what]) => field(inkOfScreen(id), tr(SCREENS.find((s) => s.id === id)!.label), tr(what)))}
        {field(undefined, tr("Everything else"), tr("listening by hand, recording to SigMF"))}
      </ul>
    </section>
  );
}

// ---------- the radios ----------

type Reach = [loMhz: number, hiMhz: number];

/** `tested`: somebody has used it with the app, on real hardware. */
const MODELS: { name: string; device: DeviceName; reach: Reach[]; tested?: boolean }[] = [
  { name: "HackRF One", device: "hackrf", reach: [[1, 6000]], tested: true },
  { name: "RTL-SDR", device: "rtlsdr", reach: [[24, 1766]], tested: true },
  { name: "HackRF Pro", device: "hackrfPro", reach: [[0.1, 6000]] },
  { name: "Airspy R2, Mini", device: "airspy", reach: [[26, 1800]] },
  { name: "HydraSDR RFOne", device: "hydrasdr", reach: [[26, 1800]] },
  { name: "Airspy HF+", device: "airspyHf", reach: [[0.01, 31], [60, 260]] },
];

/** The bars share a log scale from 0.1 MHz to 6 GHz. */
const spot = (mhz: number): number => 100 * along(Math.max(mhz, 0.1), 0.1, 6000);
const span = (lo: number, hi: number) => ({ left: `${spot(lo)}%`, width: `${spot(hi) - spot(lo)}%` });
const mhzText = (v: number): string => num(v, v >= 1 ? 0 : v >= 0.1 ? 1 : 2);
const MARKS: [mhz: number, text: string][] = [[1, "1 MHz"], [10, "10"], [100, "100"], [1000, "1 GHz"], [6000, "6 GHz"]];

export function Radios() {
  const ref = useRef<HTMLElement>(null);
  // the bars slide in when they come into view
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const eye = new IntersectionObserver(([e]) => e.isIntersecting && setSeen(true), { threshold: 0.2 });
    eye.observe(ref.current!);
    return () => eye.disconnect();
  }, []);
  return (
    <section className="show-part" id="radios" ref={ref} data-wait={!seen || undefined}>
      <h2>{tr("Radios")}</h2>
      <ul className="models">
        <li className="marks" aria-hidden="true">
          <div>
            {MARKS.map(([mhz, text]) => (
              <span key={mhz} style={{ left: `${spot(mhz)}%` }}>
                {text}
              </span>
            ))}
          </div>
        </li>
        {MODELS.map(({ name, device, reach, tested }) => (
          <li key={name}>
            <Device name={device} />
            <div>
              <h3>{name}</h3>
              <p>
                {tested ? <b>{tr("tested")}</b> : tr("needs a tester")}, {reach.map(([lo, hi]) => `${mhzText(lo)}–${mhzText(hi)}`).join(", ")} MHz
              </p>
            </div>
            <div className="reach-bar" data-tested={tested} aria-hidden="true">
              {reach.map(([lo, hi]) => (
                <i key={lo} style={{ clipPath: `inset(0 ${100 - spot(hi)}% 0 ${spot(lo)}%)` }}>
                  {BANDS.filter(([from, to]) => to > lo && from < hi).map(([from, to, ink]) => (
                    <s key={from} data-fam={ink} style={span(Math.max(from, lo), Math.min(to, hi))} />
                  ))}
                </i>
              ))}
            </div>
          </li>
        ))}
      </ul>
      <div className="under">
        <p>{tr("An RTL-SDR takes in 2.4 MHz at a time, so it can't read 5G, LTE, Wi-Fi, Bluetooth, Zigbee or digital TV.")}</p>
        <Out to={`${REPO}/issues`} className="key outline">
          {tr("I have a radio that needs a tester")}
        </Out>
      </div>
    </section>
  );
}

// ---------- the coffee and the code ----------

export function Support() {
  const places = COFFEE.filter((c) => !c.lang || c.lang === getLang());
  return (
    <div className="support">
      {places.length > 0 && (
        <section className="coffee" id="coffee">
          <h2>{tr("SDRetriever is free")}</h2>
          <p>{tr("If you found it useful, you can buy me a coffee.")}</p>
          <div className="acts">
            {places.map(({ place, url }, i) => (
              <Out key={place} to={url} sign="cup" className={i ? "key outline" : "key dark"}>
                {tr("Coffee on {place}", { place })}
              </Out>
            ))}
          </div>
          <Mug />
        </section>
      )}
      <section className="source">
        <h2>{tr("The code is open")}</h2>
        <p>{tr("Free software under the GNU GPL, version 3 or later. The decoders are in Rust, the interface in TypeScript, in {n} languages.", { n: LANGS.length })}</p>
        <div className="acts">
          <Out to={REPO} sign="github" className="key">
            {tr("Code on GitHub")}
          </Out>
          <Out to={`${REPO}/issues`}>{tr("Report a bug")}</Out>
          <Out to={`${REPO}/blob/main/CONTRIBUTING.md`}>{tr("Add your language")}</Out>
        </div>
        <p className="small">
          {tr("Built on")}: <Out to="https://github.com/merbanan/rtl_433">rtl_433</Out>, <Out to="https://github.com/jtarrio/webrtlsdr">webrtlsdr</Out>
        </p>
        <Sign name="github" className="back" />
      </section>
    </div>
  );
}

/** The page "About the project": what the first page has below its picture, for when a radio is connected. */
export function About() {
  return (
    <>
      <h1>{tr("About the project")}</h1>
      <Recognises />
      <Radios />
      <Support />
    </>
  );
}
