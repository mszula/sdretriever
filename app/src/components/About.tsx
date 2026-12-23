// What the project is, for the first page and for "About the project": what it recognises, with which radios, by what
// rules, and where the code is. The line at the bottom of every page says who makes it.
import { LANGS, msg, num, tr } from "../i18n.ts";
import { inkOfScreen, signatureOfScreen } from "../inks.ts";
import { AUTHOR, COFFEE, REPO } from "../project.ts";
import { href, linkTo, type Page } from "../router.ts";
import { SCREENS, type ScreenId } from "../screens.ts";
import { useStore } from "../store.ts";
import { Signature } from "./Signature.tsx";
import { Part } from "./ui.tsx";

function Out({ to, children, button }: { to: string; children: string; button?: boolean }) {
  return (
    <a className={button ? "btn" : "link"} href={to} target="_blank" rel="noreferrer">
      {children}
    </a>
  );
}

/** Where the code is and, once there is an address for it, how to support the author. */
export function ProjectLinks() {
  return (
    <>
      <Out to={REPO}>GitHub</Out>
      {COFFEE && <Out to={COFFEE}>{tr("Buy me a coffee")}</Out>}
    </>
  );
}

export function Footer({ page }: { page: Page }) {
  const snap = useStore();
  // the first page without a radio has the same parts
  const here = page === "about" || (page === "overview" && !Object.keys(snap.radios).length);
  return (
    <footer className="foot">
      <span>{tr("Made by {name}", { name: AUTHOR })}</span>
      <ProjectLinks />
      {!here && (
        <a className="link" href={href("about")} onClick={linkTo("about")}>
          {tr("About the project")}
        </a>
      )}
      <a className="link" href={`${import.meta.env.BASE_URL}licences.txt`} target="_blank">
        {tr("Licences")}
      </a>
    </footer>
  );
}

export function AboutParts() {
  return (
    <>
      <Recognises />
      <Radios />
      <Rules />
      <Code />
    </>
  );
}

// ---------- what it recognises ----------

/** Lists of names that are the same in every language are not marked for translation. */
const KINDS: [ScreenId, string][] = [
  ["radio", msg("FM with RDS, DAB+, AM, DRM")],
  ["tv", "DVB-T2, DVB-T, ISDB-T, ATSC"],
  ["cellular", "5G, LTE, NB-IoT, GSM"],
  ["wireless", msg("networks, channels, Bluetooth LE devices")],
  ["aviation", msg("aircraft, radiosondes, VOR, ACARS")],
  ["voice", "TETRA, DMR, AIS, APRS"],
  ["devices", msg("sensors, LoRaWAN, Meshtastic, Zigbee")],
];

function Recognises() {
  return (
    <Part title={tr("What it recognises")}>
      <ul className="kinds">
        {KINDS.map(([id, what]) => (
          <li key={id}>
            <Signature kind={signatureOfScreen(id)} ink={inkOfScreen(id)} size={36} />
            <div>
              <b>{tr(SCREENS.find((s) => s.id === id)!.label)}</b>
              <span>{tr(what)}</span>
            </div>
          </li>
        ))}
        <li>
          <Signature kind="unknown" size={36} />
          <div>
            <b>{tr("Everything else")}</b>
            <span>{tr("listening by hand, recording to SigMF")}</span>
          </div>
        </li>
      </ul>
      <div className="line">
        <Out to={`${REPO}/blob/main/docs/decoders.md`}>{tr("All decoders")}</Out>
      </div>
    </Part>
  );
}

// ---------- the radios ----------

type Reach = [loMhz: number, hiMhz: number];

/** `tested`: somebody has used it with the app, on real hardware. */
const MODELS: { name: string; reach: Reach[]; tested?: boolean }[] = [
  { name: "HackRF One", reach: [[1, 6000]], tested: true },
  { name: "RTL-SDR", reach: [[24, 1766]], tested: true },
  { name: "HackRF Pro", reach: [[0.1, 6000]] },
  { name: "Airspy R2, Mini", reach: [[26, 1800]] },
  { name: "HydraSDR RFOne", reach: [[26, 1800]] },
  { name: "Airspy HF+", reach: [[0.01, 31], [60, 260]] },
];

/** The bars share a log scale from 0.1 MHz to 6 GHz. */
const along = (mhz: number): number => (100 * Math.log(Math.max(mhz, 0.1) / 0.1)) / Math.log(6000 / 0.1);
const mhzText = (v: number): string => num(v, v >= 1 ? 0 : v >= 0.1 ? 1 : 2);

function Radios() {
  return (
    <Part title={tr("Radios")}>
      <table className="radios">
        <thead>
          <tr>
            <th scope="col">{tr("Model")}</th>
            <th scope="col">{tr("Range")}</th>
            <th scope="col">{tr("On hardware")}</th>
          </tr>
        </thead>
        <tbody>
          {MODELS.map(({ name, reach, tested }) => (
            <tr key={name}>
              <th scope="row">{name}</th>
              <td>
                {reach.map(([lo, hi]) => `${mhzText(lo)}–${mhzText(hi)}`).join(", ")} MHz
                <div className="reach-bar" data-tested={tested} aria-hidden="true">
                  {reach.map(([lo, hi]) => (
                    <i key={lo} style={{ left: `${along(lo)}%`, width: `${along(hi) - along(lo)}%` }} />
                  ))}
                </div>
              </td>
              <td className={tested ? undefined : "muted"}>{tested ? tr("tested") : tr("needs a tester")}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p>{tr("An RTL-SDR takes in 2.4 MHz at a time, so it can't read 5G, LTE, Wi-Fi, Bluetooth, Zigbee or digital TV.")}</p>
      <div className="line">
        <Out to={`${REPO}/issues`}>{tr("I have a radio that needs a tester")}</Out>
      </div>
    </Part>
  );
}

// ---------- the rules and the code ----------

function Rules() {
  return (
    <Part title={tr("Principles")}>
      <dl className="facts">
        <dt>{tr("Transmitting")}</dt>
        <dd>{tr("never, SDRetriever only receives")}</dd>
        <dt>{tr("Server and account")}</dt>
        <dd>{tr("there are none")}</dd>
        <dt>{tr("Results")}</dt>
        <dd>{tr("stay in your browser")}</dd>
        <dt>{tr("Network connections")}</dt>
        <dd>{tr("only the background of maps, from OpenStreetMap")}</dd>
        <dt>{tr("Non-public networks")}</dt>
        <dd>{tr("only how they introduce themselves, no calls or messages")}</dd>
      </dl>
    </Part>
  );
}

function Code() {
  return (
    <Part title={tr("Code")}>
      <p>{tr("Free software under the GNU GPL, version 3 or later. The decoders are in Rust, the interface in TypeScript, in {n} languages.", { n: LANGS.length })}</p>
      <div className="line middle">
        <Out to={REPO} button>
          {tr("Code on GitHub")}
        </Out>
        <Out to={`${REPO}/issues`}>{tr("Report a bug")}</Out>
        <Out to={`${REPO}/blob/main/CONTRIBUTING.md`}>{tr("Add your language")}</Out>
      </div>
      <dl className="facts">
        <dt>{tr("Built on")}</dt>
        <dd>
          <Out to="https://github.com/merbanan/rtl_433">rtl_433</Out>, <Out to="https://github.com/jtarrio/webrtlsdr">webrtlsdr</Out>
        </dd>
        <dt>{tr("Learned from")}</dt>
        <dd>osmo-tetra, gr-dect2, gr-gsm, gr-lora_sdr, srsRAN, dumpvdl2, dump1090, Dire Wolf, rs1729</dd>
      </dl>
    </Part>
  );
}
