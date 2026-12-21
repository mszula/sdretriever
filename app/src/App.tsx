import { AudioWaveform, Menu, Play, Square } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import { Brand } from "./components/Brand.tsx";
import { Home } from "./components/Home.tsx";
import { Journal } from "./components/Journal.tsx";
import { ListenBar } from "./components/ListenBar.tsx";
import { PageHead } from "./components/PageHead.tsx";
import { ScreenHeader, ScreenSummary } from "./components/Screens.tsx";
import { SettingsPanel } from "./components/SettingsPanel.tsx";
import { Sidebar } from "./components/Sidebar.tsx";
import { SignalDetail } from "./components/SignalDetail.tsx";
import { SignalList } from "./components/SignalList.tsx";
import { DEFAULT_VIEW, FULL_VIEW, SpectrumMap, type View } from "./components/SpectrumMap.tsx";
import { Waterfall } from "./components/Waterfall.tsx";
import { go, select, useRoute, type Page } from "./router.ts";
import { SCREENS, screenOf } from "./screens.ts";
import { currentEntries, findEntry, type Entry } from "./signals.ts";
import { store, useStore } from "./store.ts";
import { tr, trn } from "./i18n.ts";

function title(page: Page): string {
  if (page === "overview") return tr("Around you");
  if (page === "spectrum") return tr("Spectrum");
  if (page === "journal") return tr("Journal");
  if (page === "settings") return tr("Settings");
  return tr(SCREENS.find((s) => s.id === page)!.label);
}

export function App() {
  const snap = useStore();
  const { page, selection } = useRoute();
  const [view, setView] = useState<View>(DEFAULT_VIEW);
  const [showSpurs, setShowSpurs] = useState(false);
  const [menu, setMenu] = useState(false);

  const entries = useMemo(
    () => currentEntries(snap.radios, snap.sessionStart, snap.bandPlan),
    // the inventory changes on its own schedule; inventoryVersion says when
    [snap.radios, snap.sessionStart, snap.inventoryVersion, snap.bandPlan],
  );
  const selected = findEntry(entries, selection);

  useEffect(() => {
    setMenu(false);
    document.title = page === "overview" ? "SDRetriever" : `${title(page)} - SDRetriever`;
  }, [page, snap.lang]);

  // Esc closes the card (the map and the receiver's dial handle their own keys first)
  useEffect(() => {
    if (!selected) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if ((e.target as HTMLElement).closest("input, textarea, select, canvas, .dial")) return;
      select(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected]);

  const showOnMap = (e: Entry) => {
    const w = Math.max(e.s.freq_hi - e.s.freq_lo, 200e3);
    setView({ lo: Math.max(FULL_VIEW.lo, e.s.freq_lo - w * 4), hi: Math.min(FULL_VIEW.hi, e.s.freq_hi + w * 4) });
    go("spectrum", { radio: e.radio, freq: e.s.freq });
  };

  const list = (shown: Entry[], empty?: string | null) => (
    <SignalList
      entries={shown}
      empty={empty}
      selection={selection}
      onSelect={select}
      showSpurs={showSpurs}
      onShowSpurs={setShowSpurs}
      scanning={snap.scanning}
      radios={Object.values(snap.radios)}
      onFingerprint={() => {
        go("settings");
        setTimeout(() => document.getElementById("odcisk")?.scrollIntoView({ block: "start" }), 50);
      }}
    />
  );

  let content;
  if (page === "overview") {
    content = <Home entries={entries} />;
  } else if (page === "spectrum") {
    // before the scan the map already says what to do
    content = <Spectrum entries={entries} view={view} onView={setView} showSpurs={showSpurs} list={list(entries, snap.scanning ? undefined : null)} />;
  } else if (page === "journal") {
    content = (
      <>
        <PageHead title={tr("Journal")} sub={tr("What happened on the air, newest first.")} />
        <Journal entries={entries} onSelect={select} />
      </>
    );
  } else if (page === "settings") {
    content = (
      <>
        <PageHead title={tr("Settings")} sub={tr("Language, region, scan range, gain and saved signals.")} />
        <SettingsPanel key={`${snap.presetId}:${snap.settings.loMhz}:${snap.settings.hiMhz}:${snap.settings.binHz}`} />
      </>
    );
  } else {
    const mine = entries.filter((e) => screenOf(e) === page);
    content = (
      <>
        <ScreenHeader id={page} entries={mine} />
        <ScreenSummary id={page} entries={mine} onSelect={select} />
        {mine.length > 0 && (
          <details className="all-signals">
            <summary>{tr("All signals ({n})", { n: mine.length })}</summary>
            {list(mine, null)}
          </details>
        )}
      </>
    );
  }

  return (
    <div className="shell" data-card={selected ? "open" : undefined} data-listening={snap.listening ? "on" : undefined}>
      <header className="mobilebar">
        <button className="icon-btn" onClick={() => setMenu(true)} aria-label={tr("Menu")} aria-expanded={menu}>
          <Menu size={20} aria-hidden="true" />
        </button>
        <Brand markOnly={page !== "overview"} />
        <span className="mobile-page">{page === "overview" ? "" : title(page)}</span>
        <ScanButton />
      </header>
      <Sidebar page={page} entries={entries} open={menu} onClose={() => setMenu(false)} />
      {menu && <div className="scrim" onClick={() => setMenu(false)} aria-hidden="true" />}
      <div className="main">
        <main className="page" key={page}>
          {content}
        </main>
        {selected && (
          <>
            <div className="scrim card-scrim" onClick={() => select(null)} aria-hidden="true" />
            <SignalDetail entry={selected} onShow={showOnMap} onClose={() => select(null)} />
          </>
        )}
        <ListenBar />
      </div>
    </div>
  );
}

function ScanButton() {
  const snap = useStore();
  const ready = Object.values(snap.radios).some((r) => r.status === "ready" || r.status === "scanning" || r.status === "error");
  if (!ready && !snap.scanning) return null;
  return snap.scanning ? (
    <button className="btn scan on" onClick={() => store.stop()}>
      <Square className="icon" size={14} aria-hidden="true" /> {tr("Stop")}
    </button>
  ) : (
    <button className="btn scan" onClick={() => void store.start()}>
      <Play className="icon" size={14} aria-hidden="true" /> {tr("Scan")}
    </button>
  );
}

function Spectrum({
  entries,
  view,
  onView,
  showSpurs,
  list,
}: {
  entries: Entry[];
  view: View;
  onView: (v: View) => void;
  showSpurs: boolean;
  list: React.ReactNode;
}) {
  const { selection } = useRoute();
  const [waterfall, setWaterfall] = useState(() => localStorage.getItem("sdretriever.waterfall") === "on");
  const toggle = () => {
    localStorage.setItem("sdretriever.waterfall", waterfall ? "off" : "on");
    setWaterfall(!waterfall);
  };
  const real = entries.filter((e) => !e.spur);
  const known = real.filter((e) => e.identity).length;
  const total = real.length;
  return (
    <>
      <PageHead
        title={tr("Spectrum")}
        sub={
          real.length
            ? trn(total, "{n} signal, {known} recognised", "{n} signals, {known} recognised", { known })
            : tr("Every signal on one map, with what the band plan says lives there.")
        }
      />
      <div className="map-card">
        <SpectrumMap view={view} onView={onView} entries={entries} selection={selection} onSelect={select} showSpurs={showSpurs} />
        {waterfall && <Waterfall view={view} />}
        <div className="map-tools">
          <button className="link" aria-pressed={waterfall} onClick={toggle}>
            <AudioWaveform className="icon" size={14} aria-hidden="true" /> {waterfall ? tr("Hide waterfall") : tr("Show waterfall")}
          </button>
          <span className="note small">{tr("Scroll to zoom, drag to pan, double-click to see it all.")}</span>
        </div>
      </div>
      {list}
    </>
  );
}
