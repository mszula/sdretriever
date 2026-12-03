import { useEffect, useState } from "react";

import { CATEGORIES, formatFreq, formatWidth } from "../bands.ts";
import { ago, kindText, type Entry } from "../signals.ts";
import { store } from "../store.ts";

type Props = { entry: Entry | undefined; onShow: (e: Entry) => void };

export function SignalDetail({ entry, onShow }: Props) {
  if (!entry) {
    return (
      <aside className="detail">
        <p className="note">
          Wybierz sygnał z listy albo kliknij go na mapie. Zobaczysz, co to za pasmo, jak nadaje i od kiedy go
          słychać, i możesz go nazwać po swojemu.
        </p>
      </aside>
    );
  }
  const { s, band, emitter } = entry;
  const last = emitter?.places.at(-1);
  return (
    <aside className="detail" aria-live="polite">
      <div className="band">
        <span className="swatch" style={{ background: entry.color }} />
        {CATEGORIES[band.category].label}
      </div>
      <div className="big">{formatFreq(s.freq, s.freq >= 1e9 ? 4 : 3)}</div>
      <p className="title">{emitter?.label || band.label}</p>

      {s.clock_spur && (
        <p className="warn">
          Wąska, stała kreska przy wielokrotności 10 MHz: najpewniej harmoniczna zegara samego HackRF, a nie
          nadajnik. Bywa jednak prawdziwą stacją, np. radiem FM na 90,0 MHz.
        </p>
      )}

      <dl>
        <dt>Pasmo</dt>
        <dd>{band.label}</dd>
        <dt>Szerokość</dt>
        <dd>
          {formatWidth(s.freq_hi - s.freq_lo)} ({formatFreq(s.freq_lo)} do {formatFreq(s.freq_hi)})
        </dd>
        <dt>Nad tłem</dt>
        <dd>
          szczyt +{s.peak_db.toFixed(1)} dB, średnio +{s.mean_db.toFixed(1)} dB
        </dd>
        <dt>Charakter</dt>
        <dd>{kindText(s)}</dd>
        <dt>Radio</dt>
        <dd>{entry.radio === "hackrf" ? store.snap.radios.hackrf.name : store.snap.radios.rtlsdr.name}</dd>
        {emitter && (
          <>
            <dt>Pierwszy raz</dt>
            <dd>{new Date(emitter.firstSeen).toLocaleString("pl")}</dd>
            <dt>Ostatnio</dt>
            <dd>{ago(emitter.lastSeen)}</dd>
            <dt>W inwentarzu</dt>
            <dd>
              {emitter.seen} {emitter.seen === 1 ? "analiza" : "analiz"}, najmocniej +{emitter.peakDb.toFixed(0)} dB
            </dd>
            <dt>Miejsca</dt>
            <dd>
              {last
                ? `${emitter.places.length}, ostatnio ${last.lat.toFixed(5)}, ${last.lon.toFixed(5)} (±${Math.round(last.accuracy)} m)`
                : "brak, włącz lokalizację"}
            </dd>
          </>
        )}
      </dl>

      {emitter && <NameForm key={emitter.id} emitterId={emitter.id!} />}
      <div className="actions">
        <button className="btn" onClick={() => onShow(entry)}>
          Pokaż na mapie
        </button>
      </div>
    </aside>
  );
}

function NameForm({ emitterId }: { emitterId: number }) {
  const e = store.inventory.emitters.get(emitterId);
  const [label, setLabel] = useState(e?.label ?? "");
  const [note, setNote] = useState(e?.note ?? "");
  const [saved, setSaved] = useState(false);
  useEffect(() => setSaved(false), [label, note]);
  if (!e) return null;
  const dirty = label !== (e.label ?? "") || note !== (e.note ?? "");
  return (
    <form
      onSubmit={(ev) => {
        ev.preventDefault();
        void store.inventory.update({ ...e, label: label.trim() || undefined, note: note.trim() || undefined }).then(() => setSaved(true));
      }}
    >
      <label>
        Twoja nazwa
        <input type="text" value={label} placeholder="np. stacja pogodowa sąsiada" onChange={(x) => setLabel(x.target.value)} />
      </label>
      <label>
        Notatka
        <textarea value={note} onChange={(x) => setNote(x.target.value)} />
      </label>
      <div className="actions">
        <button className="btn primary" type="submit" disabled={!dirty}>
          Zapisz
        </button>
        {saved && <span className="note">Zapisane</span>}
      </div>
    </form>
  );
}
