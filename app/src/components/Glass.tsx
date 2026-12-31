// The top of every page: the glass, lit while a radio is connected, with what the radios are doing, the key that
// starts the scan and the dial; and the keys of the pages, which hang from it.
import { useEffect, useMemo, useRef, useState, type ChangeEvent } from "react";

import { activityOf, setupPart } from "../activity.ts";
import { bandAt, bands as planBands } from "../bands.ts";
import { withOutliers, type Segment } from "../dial.ts";
import type { GeoState } from "../geo.ts";
import { num, tr } from "../i18n.ts";
import { inkOfScreen } from "../inks.ts";
import { entryName, freqText } from "../names.ts";
import { REPO } from "../project.ts";
import { sweepsFrom } from "../radio/radios.ts";
import { CannotOpen, RECORDING_FILES } from "../recordings.ts";
import { href, isDemo, linkTo, select, type Page } from "../router.ts";
import { NAV_SCREENS, SCREENS, dialOf, screenOf, type ScreenId } from "../screens.ts";
import { kindShort, shownFreq, type Entry } from "../signals.ts";
import { liveBands, PRESETS, store, useStore, type RadioState, type Snapshot } from "../store.ts";
import { useTheme } from "../theme.ts";
import { DEFAULT_VIEW, Dial, fullView, resetView, zoomed, type Hover, type View } from "./Dial.tsx";
import { Out } from "./About.tsx";
import { Logo } from "./Mark.tsx";
import { PortaPackLine } from "./PortaPack.tsx";
import { IconButton, Key, LinkButton, SplitKey, Tag } from "./ui.tsx";

type Props = { page: Page; entries: Entry[]; selected?: Entry; view: View; onView: (v: View) => void };

/** Whether the page is laid out for a phone (the same width as in styles/app.css). */
export function useSmall(): boolean {
  const [small, setSmall] = useState(() => matchMedia("(max-width: 860px)").matches);
  useEffect(() => {
    const mq = matchMedia("(max-width: 860px)");
    const on = () => setSmall(mq.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);
  return small;
}

const isService = (page: Page): page is Exclude<ScreenId, "unknown"> => SCREENS.some((s) => s.id === page);

export function Glass({ page, entries, selected, view, onView }: Props) {
  const snap = useStore();
  const small = useSmall();
  const ref = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<Hover | null>(null);
  const radios = Object.values(snap.radios);
  const lit = radios.length > 0;
  useBrowserColour(ref, lit);

  const zoom = page === "spectrum";
  const segments = useSegments(page, entries, radios, view);
  const idle = !snap.scanning && !entries.length;
  const height = !lit ? 36 : zoom ? 210 : idle ? 60 : small ? (isService(page) ? 84 : 64) : isService(page) ? 122 : 84;
  const rows = !lit || (idle && !zoom) ? 0 : isService(page) ? 2 : small ? 3 : 4;

  return (
    <header className={`lid${lit ? "" : " lit-off"}`}>
      <div className="glass" ref={ref}>
        <div className="top">
          <Logo size={small ? 36 : 44} />
          <RadioStatus />
          <ScanKey />
        </div>
        <div className="scale">
          <Dial
            segments={segments}
            entries={entries}
            selected={selected}
            onSelect={select}
            height={height}
            rows={rows}
            grid={zoom && lit}
            onView={zoom ? onView : undefined}
            onHover={zoom ? setHover : undefined}
          />
        </div>
        {zoom && <Readout hover={hover} view={view} onView={onView} />}
      </div>
      <PageKeys page={page} entries={entries} />
    </header>
  );
}

/** The browser's own bar takes the colour of the glass. */
function useBrowserColour(ref: React.RefObject<HTMLElement | null>, lit: boolean) {
  const theme = useTheme();
  useEffect(() => {
    const colour = ref.current && getComputedStyle(ref.current).getPropertyValue("--glass").trim();
    if (colour) document.querySelector('meta[name="theme-color"]')?.setAttribute("content", colour);
  }, [lit, theme]);
}

/** What the dial shows on a page: a service's bands, the view the user zoomed to, or everything the radios reach. Of a
 *  recording, its own band on every page. */
function useSegments(page: Page, entries: Entry[], radios: RadioState[], view: View): Segment[] {
  const snap = useStore();
  const region = snap.region.id;
  const played = snap.playback !== null;
  const top = Math.max(0, ...radios.map((r) => r.maxHz)) || DEFAULT_VIEW.hi;
  const full = fullView();
  const lo = entries.some((e) => e.s.freq < DEFAULT_VIEW.lo) ? full.lo : DEFAULT_VIEW.lo;
  const mine = isService(page) ? entries.filter((e) => e.identity && !e.spur && !e.emitter?.hidden && screenOf(e) === page).map(shownFreq) : [];
  const key = mine.map((hz) => Math.round(hz / 1e5)).sort((a, b) => a - b).join(",");
  return useMemo(() => {
    if (page === "spectrum") return [view];
    if (played) return [full];
    if (isService(page)) return withOutliers(dialOf(page), mine);
    return [{ lo, hi: Math.min(full.hi, top) }];
  }, [page, view.lo, view.hi, key, lo, top, region, played]);
}

// ---------- what the radios are doing ----------

/** What holds a radio instead of the scan, and how to let it go. Listening ends in the receiver. */
function endOf(snap: Snapshot, id: string): (() => void) | null {
  if (snap.tracking?.radio === id) return () => store.endTracking();
  if (snap.sensing?.radio === id) return () => store.endSensing();
  if (snap.aprs?.radio === id) return () => store.endAprs();
  if (snap.dmr?.radio === id) return () => store.endDmr();
  if (snap.sonde?.radio === id) return () => store.endSonde();
  if (snap.vdl2?.radio === id) return () => store.endVdl2();
  if (snap.acars?.radio === id) return () => store.endAcars();
  if (snap.hfdl?.radio === id) return () => store.endHfdl();
  if (snap.aero?.radio === id) return () => store.endAero();
  if (snap.timecode?.radio === id) return () => store.endTimecode();
  if (snap.navtex?.radio === id) return () => store.endNavtex();
  if (snap.safetynet?.radio === id) return () => store.endSafetynet();
  if (snap.fax?.radio === id) return () => store.endFax();
  if (snap.geosat?.radio === id) return () => store.endGeosat();
  if (snap.hams?.radio === id) return () => store.endHams();
  if (snap.sstv?.radio === id) return () => store.endSstv();
  if (snap.dsc?.radio === id) return () => store.endDsc();
  if (snap.sarsat?.radio === id) return () => store.endSarsat();
  if (snap.trails?.radio === id) return () => store.endTrails();
  if (snap.hydrogen?.radio === id) return () => store.endHydrogen();
  if (snap.galileo?.radio === id) return () => store.endGalileo();
  if (snap.ais?.radio === id) return () => store.endAis();
  return null;
}

function RadioStatus() {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  const focus = snap.focus && !snap.playback ? SCREENS.find((s) => s.id === snap.focus) : undefined;
  const allBusy = snap.scanning && radios.length > 0 && radios.every((r) => store.busyWith(r.id) !== null);
  return (
    <div className="doing" role="group" aria-label={tr("What the radios are doing")}>
      <ul>
        {radios.map((r) => {
          const a = activityOf(snap, r);
          const end = endOf(snap, r.id);
          const setup = r.status === "error" && setupPart(r.error);
          // a sweep changes its words many times a minute: a screen reader hears about the rest
          const live = a.phase === "sweep" || a.phase === "recognize" ? "off" : "polite";
          return (
            <li key={r.id} title={r.status === "error" ? r.error : r.detail && tr(r.detail)}>
              <span className="lampdot" data-on={!["idle", "error", "connecting"].includes(a.phase)} data-fault={a.phase === "error" || undefined} aria-hidden="true" />
              <b>{r.name}</b>
              <span className="txt" aria-live={live}>
                {a.text}
              </span>
              {setup && <Out to={`${REPO}/blob/main/docs/setup.md#${setup}`}>{tr("What to do")}</Out>}
              {end && <LinkButton onClick={end}>{tr("End")}</LinkButton>}
              {end && store.hasLast(r.id) && <LinkButton onClick={() => store.keepLast(r.id)}>{tr("Keep the last seconds")}</LinkButton>}
            </li>
          );
        })}
        {!snap.playback && <Position g={snap.geo} />}
      </ul>
      <div className="also">
        {allBusy && <span>{tr("The scan waits until you finish.")}</span>}
        {focus && (
          <span>
            {tr("Scanning only {bands} MHz", { bands: focus.bands!.map(([a, b]) => `${a}–${b}`).join(", ") })}{" "}
            <LinkButton onClick={() => store.focusOn(null)}>{tr("Scan the whole band")}</LinkButton>
          </span>
        )}
        {snap.playback ? (
          <LinkButton onClick={() => void store.closeRecording()}>{tr("Close the recording")}</LinkButton>
        ) : isDemo() ? (
          <a className="link" href={import.meta.env.BASE_URL}>
            {tr("Leave the demo")}
          </a>
        ) : (
          // any number of radios, of any kind: each one sweeps, recognises and plays on its own
          snap.usbSupported && radios.length > 0 && <LinkButton onClick={connect}>{tr("Connect another radio")}</LinkButton>
        )}
        <OpenRecording />
        {!snap.playback && !isDemo() && <PortaPackLine state={snap.portapack} onSwitch={() => void store.portapack.toHackRf()} onConnect={connect} />}
      </div>
    </div>
  );
}

const connect = () => void store.connect().catch(() => {});

/** Picks a recording and plays it in place of the radios. */
function OpenRecording() {
  const [problem, setProblem] = useState<string | null>(null);
  const files = useRef<HTMLInputElement>(null);
  const open = async (e: ChangeEvent<HTMLInputElement>) => {
    const picked = [...(e.target.files ?? [])];
    e.target.value = ""; // the same file can be picked again
    if (!picked.length) return;
    setProblem(null);
    try {
      await store.openRecording(picked);
    } catch (err) {
      setProblem(err instanceof CannotOpen ? tr(err.message) : tr("The file couldn't be read."));
    }
  };
  return (
    <>
      <LinkButton onClick={() => files.current?.click()}>{tr("Open a recording")}</LinkButton>
      <input ref={files} type="file" hidden multiple accept={RECORDING_FILES} onChange={(e) => void open(e)} />
      {problem && <span role="alert">{problem}</span>}
    </>
  );
}

/** Where the listener is, once they turned it on (in the settings, or where a map needs it). */
function Position({ g }: { g: GeoState }) {
  if (g.status === "off") return null;
  const text =
    g.status === "ok"
      ? [`±${num(g.position.accuracy)} m`, g.source === "gps" && g.satellites !== undefined && tr("{n} sat.", { n: g.satellites })].filter(Boolean).join(", ")
      : g.status === "waiting"
        ? tr("finding your position…")
        : g.status === "denied"
          ? tr("blocked in the browser")
          : tr("no position");
  return (
    <li>
      <span className="lampdot" data-on={g.status === "ok"} data-fault={g.status === "denied" || g.status === "error" || undefined} aria-hidden="true" />
      <b>{g.status === "ok" && g.source === "gps" ? "GPS" : tr("Location")}</b>
      <span className="txt">{text}</span>
      {g.status === "error" && <LinkButton onClick={() => store.geo.start()}>{tr("Try again")}</LinkButton>}
    </li>
  );
}

// ---------- the key that starts the scan ----------

/** The label of the key: exactly what pressing it will scan. */
function scanText(snap: Snapshot): string {
  if (snap.focus) return tr("Scan {page} only", { page: tr(SCREENS.find((s) => s.id === snap.focus)!.label) });
  if (snap.presetId === "all") return tr("Scan the whole band");
  const { loMhz, hiMhz } = snap.settings;
  return loMhz <= 1 ? tr("Scan up to {hi} MHz", { hi: num(hiMhz) }) : tr("Scan {lo}–{hi} MHz", { lo: num(loMhz, loMhz % 1 ? 1 : 0), hi: num(hiMhz, hiMhz % 1 ? 1 : 0) });
}

function ScanKey() {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  if (snap.playback) {
    if (!radios.length) return null;
    return (
      <Key icon={snap.scanning ? "stop" : "play"} on={snap.scanning} onClick={() => (snap.scanning ? store.stop() : void store.start())}>
        {snap.scanning ? tr("Stop") : tr("Play the recording")}
      </Key>
    );
  }
  if (!radios.length) {
    if (!snap.usbSupported) return null;
    return <Key onClick={connect}>{tr("Connect a radio")}</Key>;
  }
  // the whole band is what the connected radios receive together
  const from = sweepsFrom(radios) / 1e6;
  const lo = from < 1 ? num(from, 1) : Math.round(from);
  const hi = Math.round(Math.min(6000, Math.max(...radios.map((r) => r.maxHz || 0)) / 1e6));
  const known = radios.some((r) => r.maxHz);
  const focus = snap.focus ? SCREENS.find((s) => s.id === snap.focus) : undefined;
  const options: [string, string][] = PRESETS.map((p) => [p.id, p.id === "all" && known ? tr("Whole band, {lo}–{hi} MHz", { lo, hi }) : tr(p.label)]);
  if (snap.presetId === "custom" && !focus) options.push(["custom", tr("Custom (Settings)")]);
  if (focus) options.push(["focus", tr("Only {page}: {bands} MHz", { page: tr(focus.label), bands: focus.bands!.map(([a, b]) => `${a}–${b}`).join(", ") })]);
  return (
    <SplitKey
      on={snap.scanning}
      icon={snap.scanning ? "stop" : "play"}
      other={snap.scanning ? scanText(snap) : tr("Stop scan")}
      pickLabel={tr("What to scan")}
      options={options}
      value={focus ? "focus" : snap.presetId}
      onPick={(v) => v !== "focus" && v !== "custom" && store.choosePreset(v)}
      disabled={!snap.scanning && !radios.some((r) => r.status === "ready" || r.status === "scanning" || r.status === "error")}
      onClick={() => (snap.scanning ? store.stop() : void store.start())}
    >
      {snap.scanning ? tr("Stop scan") : scanText(snap)}
    </SplitKey>
  );
}

// ---------- the spectrum page: what is under the cursor ----------

function Readout({ hover, view, onView }: { hover: Hover | null; view: View; onView: (v: View) => void }) {
  const snap = useStore();
  const all = resetView();
  const whole = view.lo === all.lo && view.hi === all.hi;
  // a session hears a couple of MHz: on a wide view that is a sliver, so one click brings it close
  const live = liveBands(snap)[0];
  const around = live && { lo: live.lo - (live.hi - live.lo) / 2, hi: live.hi + (live.hi - live.lo) / 2 };
  const there = around && view.hi - view.lo <= 2 * (around.hi - around.lo) && view.lo <= live.lo && view.hi >= live.hi;
  const e = hover?.entry;
  const facts = hover && [
    e ? (entryName(e) ?? tr("not checked")) : planBands().length > 0 && bandAt(hover.hz).label,
    e ? `+${num(e.s.peak_db)} dB, ${kindShort(e.s)}` : hover.level !== undefined && tr("level {level} dB", { level: num(hover.level) }),
  ];
  return (
    <div className="readout">
      {hover && <span className="at">{freqText(hover.hz)}</span>}
      <span className="txt">{facts ? facts.filter(Boolean).join(", ") : tr("Scroll to zoom, drag to pan, double-click to see it all.")}</span>
      <span className="acts">
        {around && !there && <LinkButton onClick={() => onView(around)}>{tr("Show the live band")}</LinkButton>}
        {!whole && <LinkButton onClick={() => onView(all)}>{tr("Full range")}</LinkButton>}
        <IconButton icon="minus" label={tr("Zoom out")} onClick={() => onView(zoomed(view, 1 / 0.6))} />
        <IconButton icon="plus" label={tr("Zoom in")} onClick={() => onView(zoomed(view, 0.6))} />
      </span>
    </div>
  );
}

// ---------- the pages ----------

function PageKeys({ page, entries }: { page: Page; entries: Entry[] }) {
  const snap = useStore();
  const ref = useRef<HTMLElement>(null);
  const counted = entries.filter((e) => !e.spur && !e.emitter?.hidden);
  // on a phone the keys scroll: the pressed one comes into view
  useEffect(() => {
    const nav = ref.current;
    const at = nav?.querySelector<HTMLElement>('[aria-current="page"]');
    if (nav && at) nav.scrollTo({ left: at.offsetLeft - (nav.clientWidth - at.clientWidth) / 2 });
  }, [page]);
  const link = (to: Page, text: string, more: { n?: number; screen?: ScreenId } = {}) => (
    <a key={to} href={href(to)} onClick={linkTo(to)} aria-current={to === page ? "page" : undefined} data-fam={more.screen && inkOfScreen(more.screen)}>
      {text}
      {!!more.n && <span className="n">{more.n}</span>}
      {more.screen && snap.focus === more.screen && <Tag>{tr("only this")}</Tag>}
    </a>
  );
  return (
    <nav className="pages" aria-label={tr("Pages")} ref={ref}>
      {link("overview", tr("Around you"))}
      {NAV_SCREENS.map((s) => link(s.id, tr(s.label), { n: counted.filter((e) => e.identity && screenOf(e) === s.id).length, screen: s.id }))}
      <span className="gap" />
      {link("spectrum", tr("Spectrum"), { n: counted.length })}
      {link("journal", tr("Journal"))}
      {link("settings", tr("Settings"))}
    </nav>
  );
}
