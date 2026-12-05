import { EyeOff, Star } from "lucide-react";
import { useState } from "react";

import { formatFreq, formatWidth } from "../bands.ts";
import { categoryLabel } from "../ble.ts";
import { FAMILIES, classLabel, type Family } from "../classes.ts";
import { findEntry, kindShort, plural, shownFreq, type Entry, type Selection } from "../signals.ts";
import type { BleReport } from "../radio/protocol.ts";
import { ismFacts, ismIdentity } from "../ism.ts";
import { country } from "../tetra.ts";
import { FAMILY_ICONS, StateIcon, type RecognitionState } from "../icons.tsx";
import { MIN_SWEEPS, store, useStore, type RadioState } from "../store.ts";

type Props = {
  entries: Entry[];
  selection: Selection;
  onSelect: (s: Selection) => void;
  showSpurs: boolean;
  onShowSpurs: (v: boolean) => void;
  scanning: boolean;
  radios: RadioState[];
  onFingerprint: () => void;
  /** What to say when nothing is on the list; null: say nothing (the page says it already). */
  empty?: string | null;
};

const ORDER = Object.keys(FAMILIES) as Family[];
const PER_GROUP = 8;

export function SignalList(props: Props) {
  const { entries, selection, onSelect, showSpurs, onShowSpurs, scanning, radios, onFingerprint, empty } = props;
  const [open, setOpen] = useState<Set<Family>>(new Set());
  const [showHidden, setShowHidden] = useState(false);
  const spurs = entries.filter((e) => e.spur).length;
  const hidden = entries.filter((e) => e.emitter?.hidden).length;
  const shown = entries.filter((e) => (showSpurs || !e.spur) && (showHidden || !e.emitter?.hidden));
  const selected = findEntry(entries, selection);
  const flagged = (e: Entry) => (e.emitter?.starred || e.emitter?.watched ? 1 : 0);
  const groups = ORDER.map((f) => ({
    family: f,
    // what the user marked comes first, then the strongest
    items: shown.filter((e) => e.family === f).sort((a, b) => flagged(b) - flagged(a) || b.s.peak_db - a.s.peak_db),
  })).filter((g) => g.items.length);
  const fresh = shown.filter((e) => e.isNew && !e.spur).length;
  const known = shown.filter((e) => e.identity).length;
  const rec = useStore().recognition;
  const stateOf = (e: Entry): RecognitionState => {
    // a target is keyed by its emitter, or by frequency when it had none yet when it was planned
    const keys = [e.emitter?.id !== undefined ? `e${e.emitter.id}` : "", `f${Math.round(e.s.freq / 1e3)}`].filter(Boolean);
    const has = (list: string[]) => keys.some((k) => list.includes(k));
    if (has(rec.capturing) || has(rec.analyzing)) return "now";
    if (has(rec.waiting)) return "waiting";
    return e.identity ? "done" : "never";
  };
  const now = shown.find((e) => stateOf(e) === "now");
  const hackrf = radios.find((r) => r.kind === "hackrf");
  const warming = scanning && hackrf && hackrf.status === "scanning" && hackrf.sweeps < MIN_SWEEPS.hackrf;

  return (
    <section aria-labelledby="around-title">
      <div className="pane-title">
        <h2 id="around-title" className="sr-only">
          Sygnały
        </h2>
        {fresh > 0 && <span className="count">{fresh} {plural(fresh, "nowy", "nowe", "nowych")} w tym skanie</span>}
        <span className="spacer" />
        {hidden > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showHidden} onChange={(e) => setShowHidden(e.target.checked)} />
            Pokaż ukryte ({hidden})
          </label>
        )}
        {spurs > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showSpurs} onChange={(e) => onShowSpurs(e.target.checked)} />
            Pokaż zakłócenia HackRF ({spurs})
          </label>
        )}
      </div>

      {warming && hackrf && (
        <Progress
          value={hackrf.sweeps}
          max={MIN_SWEEPS.hackrf}
          label={`Pierwszy przegląd pasma, przebieg ${hackrf.sweeps} z ${MIN_SWEEPS.hackrf}.`}
        />
      )}
      {!warming && shown.length > 0 && rec.enabled && known < shown.length && (
        <Progress
          value={known}
          max={shown.length}
          label={
            store.snap.listening || store.snap.tracking || store.snap.sensing
              ? `Rozpoznane ${known} z ${shown.length}. Reszta czeka, aż zwolnisz radio.`
              : [
                  `Rozpoznane ${known} z ${shown.length}.`,
                  now && `Teraz ${formatFreq(shownFreq(now), shownFreq(now) >= 1e9 ? 4 : 3)}.`,
                  rec.waiting.length > 0 && `W kolejce ${rec.waiting.length}.`,
                ]
                  .filter(Boolean)
                  .join(" ")
          }
        />
      )}

      {shown.length > 40 && radios.some((r) => r.kind === "hackrf" && r.grid && !r.fingerprint && !r.recording) && (
        <p className="hint">
          Część z nich to zakłócenia z samego HackRF. Nagraj jego odcisk (15 sekund bez anteny), a znikną.{" "}
          <button className="btn" onClick={onFingerprint}>
            Nagraj odcisk
          </button>
        </p>
      )}

      {shown.length === 0 && !warming && empty !== null && (
        <p className="note empty">
          {empty ??
            (scanning
              ? "Pierwsze sygnały pojawią się po kilkunastu sekundach."
              : radios.some((r) => r.status !== "absent")
                ? "Włącz skan, a tu pojawi się wszystko, co nadaje w okolicy."
                : "Podłącz HackRF albo RTL-SDR, żeby zacząć.")}
        </p>
      )}

      {groups.map((g) => {
        const expanded = open.has(g.family);
        const visible = expanded ? g.items : g.items.filter((e, i) => i < PER_GROUP || e === selected);
        const toggle = () => {
          const next = new Set(open);
          if (expanded) next.delete(g.family);
          else next.add(g.family);
          setOpen(next);
        };
        return (
          <div className="group" key={g.family}>
            <h3>
              {(() => {
                const Icon = FAMILY_ICONS[g.family];
                return <Icon className="icon" size={16} style={{ color: FAMILIES[g.family].color }} aria-hidden="true" />;
              })()}
              {FAMILIES[g.family].label}
              <span className="n">{g.items.length}</span>
            </h3>
            {visible.map((e) => (
              <SignalRow key={e.key} e={e} active={e === selected} onSelect={onSelect} state={stateOf(e)} />
            ))}
            {g.items.length > PER_GROUP && (
              <button className="more" aria-expanded={expanded} onClick={toggle}>
                {expanded ? "Pokaż tylko najsilniejsze" : `Pokaż wszystkie (${g.items.length})`}
              </button>
            )}
          </div>
        );
      })}
    </section>
  );
}

function Progress({ value, max, label }: { value: number; max: number; label: string }) {
  return (
    <div className="progress">
      <div className="track" role="progressbar" aria-valuemin={0} aria-valuemax={max} aria-valuenow={value} aria-label={label}>
        <span style={{ width: `${Math.min(100, (value / Math.max(1, max)) * 100)}%` }} />
      </div>
      <span className="label">{label}</span>
    </div>
  );
}

function SignalRow({ e, active, onSelect, state }: { e: Entry; active: boolean; onSelect: (s: Selection) => void; state: RecognitionState }) {
  const s = e.s;
  const strength = Math.max(4, Math.min(100, (s.peak_db / 50) * 100));
  const name = e.emitter?.label || (e.identity ? classLabel(e.identity, e.rds) : null);
  return (
    <button
      className={`signal${e.spur ? " spur" : ""}`}
      aria-pressed={active}
      onClick={() => onSelect({ radio: e.radio, freq: s.freq })}
    >
      <span className="bar" style={{ background: e.color }} />
      <span className="state" title={state === "now" ? "Rozpoznaję" : state === "waiting" ? "Czeka na rozpoznanie" : undefined}>
        <StateIcon state={state} family={e.family} color={e.color} />
      </span>
      <span className="freq">{formatFreq(shownFreq(e), shownFreq(e) >= 1e9 ? 4 : 3)}</span>
      <span className="what">
        <div className="name">
          {e.emitter?.starred && <Star className="icon mark" size={14} aria-label="oznaczony jako ciekawy" />}
          {e.emitter?.hidden && <EyeOff className="icon muted" size={14} aria-label="ukryty" />}
          {name ?? <span className="pending">{e.hint ? `${e.hint.label}?` : "Niesprawdzony"}</span>}
          {e.emitter?.watched && <span className="watch">obserwowany</span>}
          {e.isNew && !e.spur && <span className="new">nowy</span>}
        </div>
        <div className="sub">
          {e.rds?.rt
            ? e.rds.rt
            : e.identity?.ism?.devices.length
              ? e.identity.ism.devices.length === 1
                ? [ismIdentity(e.identity.ism.devices[0].message), ...ismFacts(e.identity.ism.devices[0].message).slice(0, 3)].filter(Boolean).join(", ")
                : e.identity.ism.devices.map((d) => `${d.model}${d.message.id !== undefined ? ` ${d.message.id}` : ""}`).join(", ")
              : e.identity?.dect
              ? e.identity.dect.bases.map((b) => `RFPI ${b.rfpi}`).join(", ")
              : e.identity?.tetra
              ? `${country(e.identity.tetra.mcc)}, kolor ${e.identity.tetra.colour}${e.identity.tetra.sysinfo ? `, obszar ${e.identity.tetra.sysinfo.location_area}` : ""}`
              : e.identity?.adsb
              ? e.identity.adsb.aircraft.map((a) => a.callsign || a.icao).join(", ")
              : e.identity?.ble
              ? bleSummary(e.identity.ble)
              : e.identity?.lte?.cell?.sib1
              ? `TAC ${e.identity.lte.cell.sib1.tac}, eNodeB ${e.identity.lte.cell.sib1.enb_id}-${e.identity.lte.cell.sib1.local_cell}, PCI ${e.identity.lte.cell.pci}`
              : e.identity?.lte?.cells.length
              ? `PCI ${e.identity.lte.cells.map((c) => c.pci).join(", ")}${e.identity.lte.earfcn !== null ? `, EARFCN ${e.identity.lte.earfcn}` : ""}`
              : `${formatWidth(s.freq_hi - s.freq_lo)}, ${kindShort(s)}`}
          {e.radio === "rtlsdr" && ", RTL-SDR"}
        </div>
      </span>
      <span className="strength" title="Siła ponad szumem">
        <span className="track">
          <span className="fill" style={{ display: "block", width: `${strength}%`, background: e.color }} />
        </span>
        <span>+{s.peak_db.toFixed(0)} dB</span>
      </span>
    </button>
  );
}

/** "AirPlay, iPhone/iPad/Mac ×2, Find My": the kinds of devices heard, most frequent first. */
function bleSummary(ble: BleReport): string {
  const n = new Map<string, number>();
  for (const d of ble.devices) n.set(d.category, (n.get(d.category) ?? 0) + 1);
  return [...n]
    .sort((a, b) => b[1] - a[1])
    .map(([k, c]) => `${categoryLabel(k)}${c > 1 ? ` ×${c}` : ""}`)
    .join(", ");
}
