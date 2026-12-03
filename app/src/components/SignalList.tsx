import { useState } from "react";

import { formatFreq, formatWidth } from "../bands.ts";
import { categoryLabel } from "../ble.ts";
import { FAMILIES, classLabel, type Family } from "../classes.ts";
import { ago, findEntry, kindShort, plural, shownFreq, type Entry, type Selection } from "../signals.ts";
import type { BleReport } from "../radio/protocol.ts";
import type { RadioState } from "../store.ts";

type Props = {
  entries: Entry[];
  selection: Selection;
  onSelect: (s: Selection) => void;
  showSpurs: boolean;
  onShowSpurs: (v: boolean) => void;
  scanning: boolean;
  radios: RadioState[];
  onFingerprint: () => void;
};

const ORDER = Object.keys(FAMILIES) as Family[];
const PER_GROUP = 8;

export function SignalList(props: Props) {
  const { entries, selection, onSelect, showSpurs, onShowSpurs, scanning, radios, onFingerprint } = props;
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

  return (
    <section aria-labelledby="around-title">
      <div className="pane-title">
        <h2 id="around-title">Wokół Ciebie</h2>
        {shown.length > 0 && (
          <span className="count">
            {shown.length} {plural(shown.length, "sygnał", "sygnały", "sygnałów")}, rozpoznanych {known}
            {fresh > 0 && `, ${fresh} ${plural(fresh, "nowy", "nowe", "nowych")}`}
          </span>
        )}
        <span className="spacer" />
        {hidden > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showHidden} onChange={(e) => setShowHidden(e.target.checked)} />
            Pokaż {hidden} {plural(hidden, "ukryty", "ukryte", "ukrytych")}
          </label>
        )}
        {spurs > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showSpurs} onChange={(e) => onShowSpurs(e.target.checked)} />
            Pokaż {spurs} {plural(spurs, "możliwy prążek", "możliwe prążki", "możliwych prążków")} zegara HackRF
          </label>
        )}
      </div>

      {shown.length > 40 && radios.some((r) => r.kind === "hackrf" && r.grid && !r.fingerprint && !r.recording) && (
        <p className="hint">
          Część tych kresek robi sam HackRF. Nagraj odcisk radia (ok. 15 sekund bez anteny), a znikną z listy.{" "}
          <button className="btn" onClick={onFingerprint}>
            Nagraj odcisk radia
          </button>
        </p>
      )}

      {shown.length === 0 && (
        <p className="note">
          {scanning
            ? "Detektor zbiera przebiegi: z HackRF potrzebuje ok. 20 (15 sekund), żeby odróżnić sygnał od szumu."
            : "Lista wypełni się po pierwszych przebiegach. Potem eter nagrywa krótkie wycinki IQ i rozpoznaje sygnały po tym, jak wyglądają, a nie po częstotliwości."}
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
              <span className="swatch" style={{ background: FAMILIES[g.family].color }} />
              {FAMILIES[g.family].label}
              <span className="n">{g.items.length}</span>
            </h3>
            {visible.map((e) => (
              <SignalRow key={e.key} e={e} active={e === selected} onSelect={onSelect} />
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

function SignalRow({ e, active, onSelect }: { e: Entry; active: boolean; onSelect: (s: Selection) => void }) {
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
      <span className="freq">{formatFreq(shownFreq(e), shownFreq(e) >= 1e9 ? 4 : 3)}</span>
      <span className="what">
        <div className="name">
          {e.emitter?.starred && <span className="mark" title="Oznaczony jako ciekawy">★ </span>}
          {name ?? <span className="pending">{e.hint ? `${e.hint.label}?` : "Jeszcze nie sprawdzony"}</span>}
          {e.emitter?.watched && <span className="watch">obserwowany</span>}
          {e.isNew && !e.spur && <span className="new">nowy</span>}
        </div>
        <div className="sub">
          {e.rds?.rt
            ? e.rds.rt
            : e.identity?.ism?.devices.length
              ? e.identity.ism.devices.map((d) => `${d.model}${d.message.id !== undefined ? ` ${d.message.id}` : ""}`).join(", ")
              : e.identity?.dect
              ? e.identity.dect.bases.map((b) => `RFPI ${b.rfpi}`).join(", ")
              : e.identity?.tetra
              ? `MCC ${e.identity.tetra.mcc}, MNC ${e.identity.tetra.mnc}, kolor ${e.identity.tetra.colour}${e.identity.tetra.sysinfo ? `, obszar ${e.identity.tetra.sysinfo.location_area}` : ""}`
              : e.identity?.adsb
              ? e.identity.adsb.aircraft.map((a) => a.callsign || a.icao).join(", ")
              : e.identity?.ble
              ? bleSummary(e.identity.ble)
              : e.identity?.lte?.cells.length
              ? `PCI ${e.identity.lte.cells.map((c) => c.pci).join(", ")}${e.identity.lte.earfcn !== null ? `, EARFCN ${e.identity.lte.earfcn}` : ""}`
              : `${formatWidth(s.freq_hi - s.freq_lo)}, ${kindShort(s)}`}
          {!e.rds?.rt && !e.isNew && e.emitter && `, znany od ${ago(e.emitter.firstSeen).replace("przed chwilą", "chwili")}`}
          {e.radio === "rtlsdr" && ", RTL-SDR"}
        </div>
      </span>
      <span className="strength" title="Szczyt nad lokalnym tłem">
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
