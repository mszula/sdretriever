// What the project is, on the landing page: what it recognises, with which radios, how to support it and where the code
// is. The line at the bottom of every page says who makes it. As in Landing.tsx, nothing here may need the store.
import { useEffect, useRef, useState, type ReactNode } from "react";

import { along, BANDS } from "../air.ts";
import { getLang, LANGS, msg, num, tr, type Lang } from "../i18n.ts";
import type { Ink } from "../inks.ts";
import { AUTHOR, COFFEE, DISCORD, HOME, REPO } from "../project.ts";
import { href, landingIn, linkTo, type Page } from "../router.ts";
import { updates, useUpdates } from "../updates.ts";
import { BUILD, COUNTS_VISITS } from "../version.ts";
import { Device, Flow, Mug, Picture, Sign, type DeviceName, type SignName } from "./Pictures.tsx";
import { LinkButton, Why } from "./ui.tsx";

export function Out({ to, sign, className = "link", children }: { to: string; sign?: SignName; className?: string; children: ReactNode }) {
  return (
    <a className={className} href={to} target="_blank" rel="noreferrer">
      {sign && <Sign name={sign} />}
      {children}
    </a>
  );
}

export function Footer({ page }: { page: Page }) {
  const inside = (to: Page, text: string) => (
    <a className="link" href={href(to)} onClick={linkTo(to)}>
      {text}
    </a>
  );
  return (
    <footer className="foot">
      <span>{tr("Made by {name}", { name: AUTHOR })}</span>
      <Out to={HOME}>dx9.eu</Out>
      <Out to={DISCORD}>Discord</Out>
      <Out to={REPO}>GitHub</Out>
      {COFFEE.length > 0 && <Out to={COFFEE[0].url}>{tr("Buy me a coffee")}</Out>}
      {page === "landing" ? inside("settings", tr("Settings")) : inside("landing", tr("About the project"))}
      <a className="link" href={`${import.meta.env.BASE_URL}licences.txt`} target="_blank">
        {tr("Licences")}
      </a>
      <Version />
    </footer>
  );
}

/** Which version this is, with its code: the licence asks for the source of exactly what runs here. When a newer one
 *  waits, the way to it. */
function Version() {
  const { waiting, radio, elsewhere } = useUpdates();
  const why =
    radio === "working"
      ? tr("Stop the radio first, because the update reloads the page.")
      : elsewhere
        ? tr("The app has a radio in another tab. Close that tab first, because the update reloads it too.")
        : null;
  const text = [BUILD.version, BUILD.date].filter(Boolean).join(" · ");
  return (
    <>
      {waiting && (
        <Why reason={why}>
          <LinkButton disabled={radio === "working"} onClick={() => void updates.update()}>
            {tr("Update to the new version")}
          </LinkButton>
        </Why>
      )}
      {BUILD.commit ? <Out to={`${REPO}/tree/${BUILD.commit}`}>{text}</Out> : <span>{text}</span>}
    </>
  );
}

// ---------- what it recognises ----------

/** The pages of the app, by ink; the names are those of screens.ts. */
const KINDS: [ink: Ink, name: string, what: string][] = [
  ["radio", msg("Radio"), msg("FM with RDS, HD Radio, DAB+, AM, DRM, CDR")],
  ["tv", msg("TV"), "DVB-T2, DVB-T, DVB-S, DVB-S2, ISDB-T, ATSC 1.0, ATSC 3.0, DTMB"],
  ["cell", msg("Cellular"), "5G, LTE, NB-IoT, 3G, GSM"],
  ["wifi", msg("Wi-Fi and Bluetooth"), msg("networks, channels, Bluetooth LE devices")],
  ["air", msg("Aviation"), msg("aircraft, radiosondes, VOR, ACARS")],
  ["voice", msg("Radio comms"), "TETRA, DMR, AIS, APRS"],
  ["data", msg("Devices"), msg("sensors, LoRaWAN, Meshtastic, Zigbee")],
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
        {KINDS.map(([ink, name, what]) => field(ink, tr(name), tr(what)))}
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
        {COUNTS_VISITS && <p className="small">{tr("This site counts visits, without cookies and without anything your radio receives.")}</p>}
        <Sign name="github" className="back" />
      </section>
    </div>
  );
}

// ---------- the languages ----------

/** The landing page in the other languages, each at an address of its own, where a search finds it. */
export function Languages({ onPick }: { onPick?: (l: Lang) => void }) {
  return (
    <nav className="tongues" aria-label={tr("Language")}>
      {LANGS.map(({ id, label }) => (
        <a
          key={id}
          href={landingIn(id)}
          hrefLang={id}
          lang={id}
          aria-current={id === getLang() ? "true" : undefined}
          onClick={(e) => {
            if (!onPick || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
            e.preventDefault();
            onPick(id);
          }}
        >
          {label}
        </a>
      ))}
    </nav>
  );
}
