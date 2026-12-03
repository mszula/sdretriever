import { AudioWaveform, Radar, ScrollText } from "lucide-react";
import { useMemo, useState } from "react";

import { ListenBar } from "./components/ListenBar.tsx";
import { Journal } from "./components/Journal.tsx";
import { Waterfall } from "./components/Waterfall.tsx";
import { ScreenHeader, ScreenSummary, screenColor } from "./components/Screens.tsx";
import { SettingsPanel } from "./components/SettingsPanel.tsx";
import { SignalDetail } from "./components/SignalDetail.tsx";
import { SignalList } from "./components/SignalList.tsx";
import { DEFAULT_VIEW, FULL_VIEW, SpectrumMap, type View } from "./components/SpectrumMap.tsx";
import { TopBar } from "./components/TopBar.tsx";
import { SCREENS, screenOf, type ScreenId } from "./screens.ts";
import { currentEntries, findEntry, plural, type Entry, type Selection } from "./signals.ts";
import { useStore } from "./store.ts";

export function App() {
  const snap = useStore();
  const [view, setView] = useState<View>(DEFAULT_VIEW);
  const [selection, setSelection] = useState<Selection>(null);
  const [showSpurs, setShowSpurs] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [waterfall, setWaterfall] = useState(() => localStorage.getItem("eter.waterfall") === "on");
  const toggleWaterfall = () => {
    localStorage.setItem("eter.waterfall", waterfall ? "off" : "on");
    setWaterfall(!waterfall);
  };
  const [pane, setPane] = useState<"around" | "journal" | ScreenId>("around");

  const entries = useMemo(
    () => currentEntries(snap.radios, snap.sessionStart, snap.bandPlan),
    // the inventory changes on its own schedule; inventoryVersion says when
    [snap.radios, snap.sessionStart, snap.inventoryVersion, snap.bandPlan],
  );

  if (!snap.usbSupported) {
    return (
      <div className="unsupported">
        <h1>eter potrzebuje WebUSB</h1>
        <p className="note">
          Ta przeglądarka nie daje stronom dostępu do urządzeń USB. Otwórz eter w Chrome albo Edge na komputerze.
        </p>
      </div>
    );
  }

  const showOnMap = (e: Entry) => {
    const w = Math.max(e.s.freq_hi - e.s.freq_lo, 200e3);
    const lo = Math.max(FULL_VIEW.lo, e.s.freq_lo - w * 4);
    setView({ lo, hi: Math.min(FULL_VIEW.hi, e.s.freq_hi + w * 4) });
  };

  // selecting marks the signal on the map; zooming is the card's "Przybliż na mapie"
  const select = (s: Selection) => setSelection(s);

  return (
    <div className="app">
      <TopBar settingsOpen={settingsOpen} onSettings={() => setSettingsOpen(!settingsOpen)} />
      {settingsOpen && <SettingsPanel />}
      <div>
        <SpectrumMap
          view={view}
          onView={setView}
          entries={entries}
          selection={selection}
          onSelect={select}
          showSpurs={showSpurs}
        />
        {waterfall && <Waterfall view={view} />}
        <Stats waterfall={waterfall} onWaterfall={toggleWaterfall} />
        <ListenBar />
      </div>
      <nav className="screens" role="tablist" aria-label="Widok">
        <button role="tab" aria-selected={pane === "around"} onClick={() => setPane("around")}>
          <Radar className="icon" size={18} aria-hidden="true" /> Wokół Ciebie
          <span className="n">{entries.length}</span>
        </button>
        {SCREENS.map((sc) => {
          const n = entries.filter((e) => screenOf(e) === sc.id).length;
          const Icon = sc.icon;
          return (
            <button key={sc.id} role="tab" aria-selected={pane === sc.id} onClick={() => setPane(sc.id)}>
              <Icon className="icon" size={18} style={{ color: n ? screenColor(sc.id) : undefined }} aria-hidden="true" /> {sc.label}
              {n > 0 && <span className="n">{n}</span>}
              {snap.focus === sc.id && <span className="focus-dot" title="Skan tylko w tym paśmie" />}
            </button>
          );
        })}
        <button role="tab" aria-selected={pane === "journal"} onClick={() => setPane("journal")}>
          <ScrollText className="icon" size={18} aria-hidden="true" /> Dziennik
        </button>
      </nav>
      <main className="lower">
        <div>
          {pane === "journal" ? (
            <Journal entries={entries} onSelect={select} />
          ) : (
            <>
              {pane !== "around" && (
                <>
                  <ScreenHeader id={pane} entries={entries.filter((e) => screenOf(e) === pane)} />
                  <ScreenSummary id={pane} entries={entries.filter((e) => screenOf(e) === pane)} onSelect={select} />
                </>
              )}
              <SignalList
                entries={pane === "around" ? entries : entries.filter((e) => screenOf(e) === pane)}
                selection={selection}
                onSelect={select}
                showSpurs={showSpurs}
                onShowSpurs={setShowSpurs}
                scanning={snap.scanning}
                radios={Object.values(snap.radios)}
                onFingerprint={() => {
                  setSettingsOpen(true);
                  window.scrollTo({ top: 0, behavior: "smooth" });
                }}
              />
            </>
          )}
        </div>
        <SignalDetail entry={findEntry(entries, selection)} onShow={showOnMap} />
      </main>
    </div>
  );
}

function Stats({ waterfall, onWaterfall }: { waterfall: boolean; onWaterfall: () => void }) {
  const snap = useStore();
  const radios = Object.values(snap.radios).filter((r) => r.status !== "absent");
  if (!radios.length) return null;
  const rec = snap.recognition;
  return (
    <div className="stats">
      {snap.listening && (
        <span>
          Słuchasz {snap.listening.station?.ps.trim() || `${(snap.listening.freqHz / 1e6).toFixed(2).replace(".", ",")} MHz`}, skan
          wstrzymany
        </span>
      )}
      {snap.sensing && (
        <span>
          Nasłuchujesz urządzeń na {(snap.sensing.freqHz / 1e6).toFixed(3).replace(".", ",")} MHz ({snap.sensing.devices.length} usłyszanych), skan wstrzymany
        </span>
      )}
      {snap.tracking && (
        <span>
          Śledzisz samoloty na 1090 MHz ({snap.tracking.aircraft.length} w ostatniej minucie), skan wstrzymany
        </span>
      )}
      {snap.scanning && rec.enabled && !snap.listening && !snap.tracking && !snap.sensing && (rec.busy || rec.queued > 0) && (
        <span>
          Rozpoznaję: nagrywam wycinek IQ{rec.queued > 0 && `, w kolejce ${rec.queued}`}
        </span>
      )}
      <button className="link waterfall-toggle" aria-pressed={waterfall} onClick={onWaterfall}>
        <AudioWaveform className="icon" size={14} aria-hidden="true" /> {waterfall ? "Ukryj wodospad" : "Pokaż wodospad"}
      </button>
      {radios.map((r) => (
        <span key={r.kind} className={r.status === "error" ? "err" : undefined}>
          {r.status === "error"
            ? `${r.name}: ${r.error}`
            : r.sweeps > 0
              ? [
                  `${r.name}: przebieg co ${(r.sweepMs / 1000).toFixed(1).replace(".", ",")} s`,
                  r.mbps > 0 && `${r.mbps.toFixed(1).replace(".", ",")} MB/s z USB`,
                  `${r.signals.length} ${plural(r.signals.length, "sygnał", "sygnały", "sygnałów")}`,
                ]
                  .filter(Boolean)
                  .join(", ")
              : `${r.name}: ${r.detail || "gotowe"}`}
        </span>
      ))}
    </div>
  );
}
