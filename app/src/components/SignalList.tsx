import { useState } from "react";

import { CATEGORIES, formatFreq, formatWidth, type Category } from "../bands.ts";
import { ago, findEntry, kindShort, plural, type Entry, type Selection } from "../signals.ts";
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

const ORDER = Object.keys(CATEGORIES) as Category[];
const PER_GROUP = 8;

export function SignalList(props: Props) {
  const { entries, selection, onSelect, showSpurs, onShowSpurs, scanning, radios, onFingerprint } = props;
  const [open, setOpen] = useState<Set<Category>>(new Set());
  const spurs = entries.filter((e) => e.s.clock_spur).length;
  const shown = entries.filter((e) => showSpurs || !e.s.clock_spur);
  const selected = findEntry(entries, selection);
  const groups = ORDER.map((c) => ({
    category: c,
    items: shown.filter((e) => e.band.category === c).sort((a, b) => b.s.peak_db - a.s.peak_db),
  })).filter((g) => g.items.length);
  const fresh = shown.filter((e) => e.isNew && !e.s.clock_spur).length;

  return (
    <section aria-labelledby="around-title">
      <div className="pane-title">
        <h2 id="around-title">Wokół Ciebie</h2>
        {shown.length > 0 && (
          <span className="count">
            {shown.length} {plural(shown.length, "sygnał", "sygnały", "sygnałów")}
            {fresh > 0 && `, ${fresh} ${plural(fresh, "nowy", "nowe", "nowych")}`}
          </span>
        )}
        <span className="spacer" />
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
            : "Lista wypełni się po pierwszych przebiegach. Każdy sygnał trafia też do inwentarza w przeglądarce, więc przy następnym skanie zobaczysz, co jest nowe."}
        </p>
      )}

      {groups.map((g) => {
        const expanded = open.has(g.category);
        const visible = expanded ? g.items : g.items.filter((e, i) => i < PER_GROUP || e === selected);
        const toggle = () => {
          const next = new Set(open);
          if (expanded) next.delete(g.category);
          else next.add(g.category);
          setOpen(next);
        };
        return (
          <div className="group" key={g.category}>
            <h3>
              <span className="swatch" style={{ background: CATEGORIES[g.category].color }} />
              {CATEGORIES[g.category].label}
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
  return (
    <button
      className={`signal${s.clock_spur ? " spur" : ""}`}
      aria-pressed={active}
      onClick={() => onSelect({ radio: e.radio, freq: s.freq })}
    >
      <span className="bar" style={{ background: e.color }} />
      <span className="freq">{formatFreq(s.freq, s.freq >= 1e9 ? 4 : 3)}</span>
      <span className="what">
        <div className="name">
          {e.emitter?.label || e.band.label}
          {e.isNew && !s.clock_spur && <span className="new">nowy</span>}
        </div>
        <div className="sub">
          {formatWidth(s.freq_hi - s.freq_lo)}, {kindShort(s)}
          {!e.isNew && e.emitter && `, znany od ${ago(e.emitter.firstSeen).replace("przed chwilą", "chwili")}`}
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
