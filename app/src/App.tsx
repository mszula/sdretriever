import { AudioWaveform, Menu, Play, Square } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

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
import { go, href, linkTo, select, useRoute, type Page } from "./router.ts";
import { SCREENS, screenOf, type ScreenId } from "./screens.ts";
import { currentEntries, findEntry, type Entry } from "./signals.ts";
import { store, useStore } from "./store.ts";
import { count } from "./words.ts";

const TITLES: Record<Page, string> = {
  overview: "Przegląd",
  journal: "Dziennik",
  settings: "Ustawienia",
  ...(Object.fromEntries(SCREENS.map((s) => [s.id, s.label])) as Record<ScreenId, string>),
};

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
    document.title = page === "overview" ? "eter" : `${TITLES[page]} - eter`;
  }, [page]);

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

  if (!snap.usbSupported) {
    return (
      <div className="unsupported">
        <h1>eter potrzebuje WebUSB</h1>
        <p className="note">Ta przeglądarka nie widzi urządzeń USB. Otwórz eter w Chrome albo Edge na komputerze.</p>
      </div>
    );
  }

  const showOnMap = (e: Entry) => {
    const w = Math.max(e.s.freq_hi - e.s.freq_lo, 200e3);
    setView({ lo: Math.max(FULL_VIEW.lo, e.s.freq_lo - w * 4), hi: Math.min(FULL_VIEW.hi, e.s.freq_hi + w * 4) });
    go("overview", { radio: e.radio, freq: e.s.freq });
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
    // before the scan the map already says what to do
    content = <Overview entries={entries} view={view} onView={setView} showSpurs={showSpurs} list={list(entries, snap.scanning ? undefined : null)} />;
  } else if (page === "journal") {
    content = (
      <>
        <PageHead title="Dziennik" sub="Co się działo w eterze, od najnowszych." />
        <Journal entries={entries} onSelect={select} />
      </>
    );
  } else if (page === "settings") {
    content = (
      <>
        <PageHead title="Ustawienia" sub="Zakres skanu, wzmocnienie, rozpoznawanie i zapisane sygnały." />
        <SettingsPanel key={`${snap.presetId}:${snap.settings.loMhz}:${snap.settings.hiMhz}:${snap.settings.binHz}`} />
      </>
    );
  } else {
    const mine = entries.filter((e) => screenOf(e) === page);
    content = (
      <>
        <ScreenHeader id={page} entries={mine} />
        <ScreenSummary id={page} entries={mine} onSelect={select} />
        {page !== "unknown" && mine.length > 0 && <h2 className="section-title">Wszystkie sygnały ({mine.length})</h2>}
        {list(mine, page === "unknown" ? (snap.scanning ? "Nic tu nie ma. Wszystko, co słychać, jest rozpoznane." : undefined) : null)}
      </>
    );
  }

  return (
    <div className="shell" data-card={selected ? "open" : undefined} data-listening={snap.listening ? "on" : undefined}>
      <header className="mobilebar">
        <button className="icon-btn" onClick={() => setMenu(true)} aria-label="Menu" aria-expanded={menu}>
          <Menu size={20} aria-hidden="true" />
        </button>
        <a className="brand" href={href("overview")} onClick={linkTo("overview")}>
          eter
        </a>
        <span className="mobile-page">{page === "overview" ? "" : TITLES[page]}</span>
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
      <Square className="icon" size={14} aria-hidden="true" /> Stop
    </button>
  ) : (
    <button className="btn scan" onClick={() => void store.start()}>
      <Play className="icon" size={14} aria-hidden="true" /> Skanuj
    </button>
  );
}

function Overview({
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
  const [waterfall, setWaterfall] = useState(() => localStorage.getItem("eter.waterfall") === "on");
  const toggle = () => {
    localStorage.setItem("eter.waterfall", waterfall ? "off" : "on");
    setWaterfall(!waterfall);
  };
  const real = entries.filter((e) => !e.spur);
  const known = real.filter((e) => e.identity).length;
  return (
    <>
      <PageHead
        title="Przegląd"
        sub={real.length ? `${count(real.length, "sygnał", "sygnały", "sygnałów")}, rozpoznane ${known}` : "Wszystko, co słychać, na jednej mapie."}
      />
      <div className="map-card">
        <SpectrumMap view={view} onView={onView} entries={entries} selection={selection} onSelect={select} showSpurs={showSpurs} />
        {waterfall && <Waterfall view={view} />}
        <div className="map-tools">
          <button className="link" aria-pressed={waterfall} onClick={toggle}>
            <AudioWaveform className="icon" size={14} aria-hidden="true" /> {waterfall ? "Ukryj wodospad" : "Pokaż wodospad"}
          </button>
          <span className="note small">Kółko przybliża, przeciąganie przesuwa, dwuklik wraca do całości.</span>
        </div>
      </div>
      {list}
    </>
  );
}
