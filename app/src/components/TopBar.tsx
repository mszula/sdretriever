import { MapPin, Play, Settings, Square, Usb } from "lucide-react";
import type { GeoState } from "../geo.ts";
import { plural } from "../signals.ts";
import type { RadioKind } from "../radio/protocol.ts";
import { PRESETS, store, useStore, type RadioState } from "../store.ts";

type Props = { settingsOpen: boolean; onSettings: () => void };

export function TopBar({ settingsOpen, onSettings }: Props) {
  const snap = useStore();
  const anyReady = Object.values(snap.radios).some((r) => r.status === "ready" || r.status === "scanning" || r.status === "error");
  return (
    <header className="topbar">
      <h1 className="brand">
        eter
        <small>co nadaje wokół Ciebie</small>
      </h1>
      <RadioChip r={snap.radios.hackrf} />
      <RadioChip r={snap.radios.rtlsdr} />
      <GeoChip g={snap.geo} />
      <span className="spacer" />
      <select
        className="btn"
        aria-label="Zakres skanowania"
        value={snap.presetId}
        onChange={(e) => store.choosePreset(e.target.value)}
      >
        {PRESETS.map((p) => (
          <option key={p.id} value={p.id}>
            {p.label}
          </option>
        ))}
        {snap.presetId === "custom" && <option value="custom">Własne ustawienia</option>}
      </select>
      <button className="btn" aria-expanded={settingsOpen} onClick={onSettings}>
        <Settings className="icon" size={16} aria-hidden="true" /> Ustawienia
      </button>
      {snap.scanning ? (
        <button className="btn primary" onClick={() => store.stop()}>
          <Square className="icon" size={15} aria-hidden="true" /> Zatrzymaj
        </button>
      ) : (
        <button className="btn primary" disabled={!anyReady} onClick={() => void store.start()}>
          <Play className="icon" size={15} aria-hidden="true" /> Skanuj
        </button>
      )}
    </header>
  );
}

const NAMES: Record<RadioKind, string> = { hackrf: "HackRF", rtlsdr: "RTL-SDR" };

function RadioChip({ r }: { r: RadioState }) {
  if (r.status === "absent") {
    return (
      <button className="chip add" onClick={() => void store.connect(r.kind).catch(() => {})}>
        <Usb className="icon" size={14} aria-hidden="true" /> Podłącz {NAMES[r.kind]}
      </button>
    );
  }
  const meta =
    r.status === "connecting"
      ? "łączenie"
      : r.status === "error"
        ? "błąd"
        : r.status === "scanning"
          ? `${r.sweeps} ${plural(r.sweeps, "przebieg", "przebiegi", "przebiegów")}`
          : "gotowe";
  return (
    <span className="chip" data-status={r.status} title={r.error ?? r.detail}>
      <span className="dot" />
      {r.name}
      <span className="meta">{meta}</span>
    </span>
  );
}

function GeoChip({ g }: { g: GeoState }) {
  if (g.status === "ok" && g.source === "gps") {
    return (
      <span className="chip" data-status="ready" title="Pozycja z odbiornika GPS na USB (Ustawienia → GPS)">
        <span className="dot" />
        GPS
        <span className="meta">
          ±{Math.round(g.position.accuracy)} m{g.satellites !== undefined ? `, ${g.satellites} sat.` : ""}
        </span>
      </span>
    );
  }
  if (g.status === "ok") {
    return (
      <button className="chip" data-status="ready" title="Kliknij, żeby wyłączyć lokalizację" onClick={() => store.geo.stop()}>
        <span className="dot" />
        Lokalizacja
        <span className="meta">±{Math.round(g.position.accuracy)} m</span>
      </button>
    );
  }
  const text =
    g.status === "waiting"
      ? "Szukam pozycji"
      : g.status === "denied"
        ? "Lokalizacja zablokowana w Chrome"
        : g.status === "error"
          ? "Brak pozycji, spróbuj ponownie"
          : "Włącz lokalizację";
  return (
    <button className="chip add" onClick={() => store.geo.start()} disabled={g.status === "waiting"}>
      <MapPin className="icon" size={14} aria-hidden="true" /> {text}
    </button>
  );
}
