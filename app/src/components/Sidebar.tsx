// The left column: the radios and the scan button on top, the pages below. On a phone it slides in from the
// left. Each page of a service group carries its colour from the map, so the menu doubles as the map's legend.
import { AudioWaveform, LogOut, MapPin, Play, Radar, ScrollText, Settings, Square, Usb, X } from "lucide-react";

import type { GeoState } from "../geo.ts";
import { num, tr } from "../i18n.ts";
import type { RadioKind } from "../radio/protocol.ts";
import { href, linkTo, type Page } from "../router.ts";
import { NAV_SCREENS, screenOf } from "../screens.ts";
import type { Entry } from "../signals.ts";
import { PRESETS, store, useStore, type RadioState } from "../store.ts";
import { screenColor } from "./Screens.tsx";

type Props = { page: Page; entries: Entry[]; open: boolean; onClose: () => void };

export function Sidebar({ page, entries, open, onClose }: Props) {
  const snap = useStore();
  const counted = entries.filter((e) => !e.spur && !e.emitter?.hidden);
  return (
    <aside className="sidebar" data-open={open} aria-label={tr("Menu")}>
      <div className="side-top">
        <a className="brand" href={href("overview")} onClick={linkTo("overview")}>
          eter
          <small>{tr("what's on the air around you")}</small>
        </a>
        <button className="icon-btn side-close" onClick={onClose} aria-label={tr("Close menu")}>
          <X size={18} aria-hidden="true" />
        </button>
      </div>

      <RadioPanel />

      <nav className="nav" aria-label={tr("Pages")}>
        <NavLink page="overview" current={page}>
          <Radar className="icon" size={17} aria-hidden="true" /> {tr("Around you")}
        </NavLink>
        <div className="nav-services">
          {NAV_SCREENS.map((sc) => {
            const n = counted.filter((e) => screenOf(e) === sc.id).length;
            const Icon = sc.icon;
            return (
              <NavLink key={sc.id} page={sc.id} current={page} n={n} color={screenColor(sc.id)} focus={snap.focus === sc.id}>
                <Icon className="icon" size={17} aria-hidden="true" /> {tr(sc.label)}
              </NavLink>
            );
          })}
        </div>
        <NavLink page="spectrum" current={page} n={counted.length}>
          <AudioWaveform className="icon" size={17} aria-hidden="true" /> {tr("Spectrum")}
        </NavLink>
        <NavLink page="journal" current={page}>
          <ScrollText className="icon" size={17} aria-hidden="true" /> {tr("Journal")}
        </NavLink>
        <NavLink page="settings" current={page}>
          <Settings className="icon" size={17} aria-hidden="true" /> {tr("Settings")}
        </NavLink>
      </nav>
    </aside>
  );
}

function NavLink({
  page,
  current,
  n,
  color,
  focus,
  children,
}: {
  page: Page;
  current: Page;
  n?: number;
  color?: string;
  focus?: boolean;
  children: React.ReactNode;
}) {
  return (
    <a
      className="nav-link"
      href={href(page)}
      onClick={linkTo(page)}
      aria-current={page === current ? "page" : undefined}
      style={color ? ({ "--swatch": color } as React.CSSProperties) : undefined}
      data-empty={n === 0 || undefined}
    >
      {children}
      {focus && (
        <span className="focus-tag" title={tr("The scan covers only this page's bands")}>
          {tr("only this")}
        </span>
      )}
      {n !== undefined && n > 0 && <span className="n">{n}</span>}
    </a>
  );
}

const NAMES: Record<RadioKind, string> = { hackrf: "HackRF", rtlsdr: "RTL-SDR" };

function RadioPanel() {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  const anyReady = radios.some((r) => r.status === "ready" || r.status === "scanning" || r.status === "error");
  const connected = radios.filter((r) => r.status !== "absent");
  const demo = new URLSearchParams(location.search).has("demo");
  return (
    <section className="radio-panel" aria-label={tr("Radio")}>
      <ul className="devices-list">
        {radios
          .filter((r) => r.status !== "absent")
          .map((r) => (
            <Device key={r.kind} r={r} />
          ))}
        <Geo g={snap.geo} />
      </ul>
      <div className="connect">
        {demo ? (
          <a className="link" href={import.meta.env.BASE_URL}>
            <LogOut className="icon" size={14} aria-hidden="true" /> {tr("Leave the demo")}
          </a>
        ) : (
          snap.usbSupported &&
          radios
            .filter((r) => r.status === "absent")
            .map((r) => (
              <button key={r.kind} className="link" onClick={() => void store.connect(r.kind).catch(() => {})}>
                <Usb className="icon" size={14} aria-hidden="true" /> {tr("Connect {radio}", { radio: NAMES[r.kind] })}
              </button>
            ))
        )}
      </div>

      {connected.length > 0 && (
        <>
          <label className="range">
            <span>{tr("Range")}</span>
            <select value={snap.presetId} onChange={(e) => store.choosePreset(e.target.value)}>
              {PRESETS.map((p) => (
                <option key={p.id} value={p.id}>
                  {tr(p.label)}
                </option>
              ))}
              {snap.presetId === "custom" && <option value="custom">{tr("Custom (Settings)")}</option>}
            </select>
          </label>
          {snap.scanning ? (
            <button className="btn scan on" onClick={() => store.stop()}>
              <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop scan")}
            </button>
          ) : (
            <button className="btn scan" disabled={!anyReady} onClick={() => void store.start()}>
              <Play className="icon" size={15} aria-hidden="true" /> {tr("Scan")}
            </button>
          )}
        </>
      )}
      <Busy />
    </section>
  );
}

function Device({ r }: { r: RadioState }) {
  const meta =
    r.status === "connecting"
      ? tr("connecting…")
      : r.status === "error"
        ? radioError(r.error)
        : r.status === "scanning"
          ? r.sweeps > 0
            ? tr("scanning, a sweep every {s} s", { s: num(r.sweepMs / 1000, 1) })
            : r.progress > 0
              ? tr("first sweep, {p}% done", { p: Math.floor(r.progress * 100) })
              : tr("starting the scan…")
          : tr("ready");
  return (
    <li className="device" data-status={r.status} title={r.status === "error" ? r.error : r.detail && tr(r.detail)}>
      <span className="dot" aria-hidden="true" />
      <span className="name">{r.name}</span>
      <span className="meta">{meta}</span>
    </li>
  );
}

/** Chrome's USB errors in words that say what to do. */
function radioError(e: string | undefined): string {
  if (!e) return tr("error");
  if (/claimInterface|Unable to claim|Could not connect to the RTL-SDR/i.test(e)) return tr("in use by another tab or program");
  if (/stopped responding/i.test(e)) return tr("stopped responding, plug it in again");
  if (/disconnected|NotFoundError|No device selected/i.test(e)) return tr("disconnected");
  if (/Access denied|SecurityError/i.test(e)) return tr("no USB access");
  return e;
}

function Geo({ g }: { g: GeoState }) {
  if (g.status === "ok") {
    return (
      <li className="device" data-status="ready">
        <span className="dot" aria-hidden="true" />
        <span className="name">{g.source === "gps" ? "GPS" : tr("Location")}</span>
        <span className="meta">
          ±{Math.round(g.position.accuracy)} m
          {g.source === "gps" && g.satellites !== undefined ? `, ${tr("{n} sat.", { n: g.satellites })}` : ""}
        </span>
        {g.source !== "gps" && (
          <button className="link quiet" onClick={() => store.geo.stop()}>
            {tr("Turn off")}
          </button>
        )}
      </li>
    );
  }
  const text =
    g.status === "waiting"
      ? tr("Finding your position…")
      : g.status === "denied"
        ? tr("Location blocked in Chrome")
        : g.status === "error"
          ? tr("No position, try again")
          : tr("Turn on location");
  return (
    <li className="device off">
      <button className="link" onClick={() => store.geo.start()} disabled={g.status === "waiting"}>
        <MapPin className="icon" size={14} aria-hidden="true" /> {text}
      </button>
    </li>
  );
}

/** What holds the radio instead of the scan, with a way out. */
function Busy() {
  const snap = useStore();
  const mhz = (hz: number, d = 3) => `${num(hz / 1e6, d)} MHz`;
  const what: [string, () => void][] = [];
  if (snap.listening)
    what.push([tr("Listening to {name}", { name: snap.listening.station?.ps.trim() || mhz(snap.listening.freqHz, 2) }), () => void store.endListening()]);
  if (snap.tracking) what.push([tr("Tracking aircraft ({n})", { n: snap.tracking.aircraft.length }), () => store.endTracking()]);
  if (snap.sensing) what.push([tr("Listening on {freq}", { freq: mhz(snap.sensing.freqHz) }), () => store.endSensing()]);
  if (snap.dmr) what.push([`DMR ${mhz(snap.dmr.freqHz, 4)}`, () => store.endDmr()]);
  if (snap.sonde) what.push([tr("Radiosonde {freq}", { freq: mhz(snap.sonde.freqHz) }), () => store.endSonde()]);
  if (snap.aprs) what.push([`APRS ${mhz(snap.aprs.freqHz)}`, () => store.endAprs()]);
  if (snap.vdl2) what.push(["VDL2 136 MHz", () => store.endVdl2()]);
  if (!what.length) return null;
  return (
    <div className="busy">
      {what.map(([text, end]) => (
        <div key={text} className="busy-row">
          <span className="lamp on" aria-hidden="true" />
          <span>{text}</span>
          <button className="link" onClick={end}>
            {tr("End")}
          </button>
        </div>
      ))}
      {snap.scanning && <p className="note small">{tr("The scan waits until you finish.")}</p>}
    </div>
  );
}
