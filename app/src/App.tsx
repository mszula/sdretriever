import { useEffect, useMemo, useState } from "react";

import { About, Footer } from "./components/About.tsx";
import { DEFAULT_VIEW, fullView, type View } from "./components/Dial.tsx";
import { Glass } from "./components/Glass.tsx";
import { Home } from "./components/Home.tsx";
import { Journal } from "./components/Journal.tsx";
import { Landing } from "./components/Landing.tsx";
import { Receiver } from "./components/Receiver.tsx";
import { ScreenHeader, ScreenSummary } from "./components/Screens.tsx";
import { SettingsPanel } from "./components/SettingsPanel.tsx";
import { SignalDetail } from "./components/SignalDetail.tsx";
import { SignalList } from "./components/SignalList.tsx";
import { More, PageHead, Switch } from "./components/ui.tsx";
import { Waterfall } from "./components/Waterfall.tsx";
import { dronesOf } from "./drones.ts";
import { tr, trn } from "./i18n.ts";
import { heardDevices } from "./ism.ts";
import { go, isDemo, select, useRoute, type Page } from "./router.ts";
import { SCREENS, screenOf } from "./screens.ts";
import { currentEntries, findEntry, type Entry } from "./signals.ts";
import { store, useStore } from "./store.ts";

function title(page: Page): string {
  if (page === "overview") return tr("Around you");
  if (page === "spectrum") return tr("Spectrum");
  if (page === "journal") return tr("Journal");
  if (page === "settings") return tr("Settings");
  if (page === "about") return tr("About the project");
  return tr(SCREENS.find((s) => s.id === page)!.label);
}

export function App() {
  const snap = useStore();
  const { page, selection } = useRoute();
  const [view, setView] = useState<View>(DEFAULT_VIEW);
  const [showSpurs, setShowSpurs] = useState(false);

  const entries = useMemo(
    () => currentEntries(snap.radios, snap.sessionStart, snap.bandPlan),
    // the inventory changes on its own schedule; inventoryVersion says when
    [snap.radios, snap.sessionStart, snap.inventoryVersion, snap.bandPlan],
  );
  const selected = findEntry(entries, selection);
  const alone = useAlone();
  const lit = Object.keys(snap.radios).length > 0;
  const [started, setStarted] = useState(false);
  if (lit && !started) setStarted(true);

  useEffect(() => {
    document.title = page === "overview" ? "SDRetriever" : `${title(page)} - SDRetriever`;
  }, [page, snap.lang]);

  // Esc closes the card (the dial and the receiver's digits handle their own keys first)
  useEffect(() => {
    if (!selected) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      if ((e.target as HTMLElement).closest("input, textarea, select, .dial")) return;
      select(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selected]);

  const showOnDial = (e: Entry) => {
    const w = Math.max(e.s.freq_hi - e.s.freq_lo, 200e3);
    const full = fullView();
    setView({ lo: Math.max(full.lo, e.s.freq_lo - w * 4), hi: Math.min(full.hi, e.s.freq_hi + w * 4) });
    go("spectrum", { radio: e.radio, freq: e.s.freq });
    window.scrollTo({ top: 0 });
  };

  const list = (shown: Entry[], empty = true) => (
    <SignalList
      entries={shown}
      empty={empty}
      selected={selected}
      showSpurs={showSpurs}
      onShowSpurs={setShowSpurs}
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
    content = (
      <>
        <SpectrumHead entries={entries} view={view} />
        {list(entries)}
      </>
    );
  } else if (page === "journal") {
    content = <Journal entries={entries} />;
  } else if (page === "settings") {
    content = (
      <>
        <PageHead title={tr("Settings")} sub={tr("Language, region, scan range, gain and saved signals.")} />
        <SettingsPanel />
      </>
    );
  } else if (page === "about") {
    content = <About />;
  } else {
    const mine = entries.filter((e) => screenOf(e) === page);
    const devices = heardDevices(entries, store.devicesBeside());
    content = (
      <>
        <ScreenHeader id={page} />
        <ScreenSummary id={page} entries={mine} drones={dronesOf(entries)} devices={devices} selected={selected} />
        {mine.length > 0 && <More title={tr("All signals ({n})", { n: mine.length })}>{list(mine, false)}</More>}
      </>
    );
  }

  if (page === "overview" && !lit) return <div className="app">{alone && <Landing entries={entries} started={started} />}</div>;
  return (
    <div className="app">
      <Glass page={page} entries={entries} selected={selected} view={view} onView={setView} />
      <div className="desk" data-card={selected ? "open" : undefined}>
        <main className={page === "about" ? "show" : "main"} key={page}>
          {content}
        </main>
        {selected && (
          <div className="card-column">
            <SignalDetail entry={selected} onShow={showOnDial} onClose={() => select(null)} />
          </div>
        )}
      </div>
      <Footer page={page} />
      <Receiver />
    </div>
  );
}

/** Whether no radio is about to connect by itself, as the demo and the radios allowed earlier do a moment after the page
 *  opens. Until then there is nothing to show: the first page would only flash. */
function useAlone(): boolean {
  const [alone, setAlone] = useState(false);
  useEffect(() => {
    const yes = () => setAlone(true);
    const late = setTimeout(yes, 1500);
    if (!isDemo()) void Promise.resolve(navigator.usb?.getDevices()).then((d) => d?.length || yes(), yes);
    return () => clearTimeout(late);
  }, []);
  return alone;
}

const WATERFALL_KEY = "sdretriever.waterfall";

/** The spectrum itself is on the glass; here its waterfall, on the same axis, and how many signals there are. */
function SpectrumHead({ entries, view }: { entries: Entry[]; view: View }) {
  const [waterfall, setWaterfall] = useState(() => localStorage.getItem(WATERFALL_KEY) === "on");
  const real = entries.filter((e) => !e.spur);
  const known = real.filter((e) => e.identity).length;
  return (
    <>
      {waterfall && (
        <div className="fall">
          <Waterfall segments={[view]} />
        </div>
      )}
      <PageHead
        row
        title={tr("Spectrum")}
        sub={
          real.length
            ? trn(real.length, "{n} signal, {known} recognised", "{n} signals, {known} recognised", { known })
            : tr("Every signal on one dial, with what the band plan says lives there.")
        }
      >
        <Switch
          checked={waterfall}
          onChange={(e) => {
            localStorage.setItem(WATERFALL_KEY, e.target.checked ? "on" : "off");
            setWaterfall(e.target.checked);
          }}
        >
          {tr("Show waterfall")}
        </Switch>
      </PageHead>
    </>
  );
}
