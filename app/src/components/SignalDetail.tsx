import { useEffect, useState } from "react";

import { formatFreq, formatWidth } from "../bands.ts";
import { FAMILIES, classLabel, confidenceLabel, evidenceText, ptyName } from "../classes.ts";
import type { RdsStation } from "../radio/protocol.ts";
import { ago, kindText, type Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";

type Props = { entry: Entry | undefined; onShow: (e: Entry) => void };

const FM_CLASSES = new Set(["fm_broadcast", "fm_broadcast_mono"]);

export function SignalDetail({ entry, onShow }: Props) {
  const snap = useStore();
  if (!entry) {
    return (
      <aside className="detail">
        <p className="note">
          Wybierz sygnał z listy albo kliknij go na mapie. Zobaczysz, co to jest i po czym to poznać, jak nadaje i od
          kiedy go słychać, i możesz go nazwać po swojemu.
        </p>
      </aside>
    );
  }
  const { s, emitter, identity } = entry;
  const rds = snap.listening && snap.listening.emitterId === emitter?.id ? (snap.listening.station ?? entry.rds) : entry.rds;
  const last = emitter?.places.at(-1);
  const hackrf = snap.radios.hackrf;
  const canListen = !!identity && FM_CLASSES.has(identity.class) && hackrf.status !== "absent" && entry.radio === "hackrf";
  const listeningHere = snap.listening && Math.abs(snap.listening.freqHz - s.freq) < 150e3;
  const canRecognize = snap.scanning && snap.recognition.enabled && !snap.listening && hackrf.status === "scanning";
  const evidence = identity?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];

  return (
    <aside className="detail" aria-live="polite">
      <div className="band">
        <span className="swatch" style={{ background: entry.color }} />
        {FAMILIES[entry.family].label}
      </div>
      <div className="big">{formatFreq(s.freq, s.freq >= 1e9 ? 4 : 3)}</div>
      <p className="title">
        {emitter?.label || (identity ? classLabel(identity, rds) : "Jeszcze nie wiadomo, co to jest")}
      </p>

      {rds && <RdsBlock rds={rds} />}

      {(canListen || listeningHere) && (
        <div className="listen">
          {listeningHere ? (
            <>
              <span className="note">
                {snap.listening!.live ? "Słuchasz. Skan jest wstrzymany." : "Stroję radio…"}
                {snap.listening!.powerDb !== null && ` Sygnał ${snap.listening!.powerDb.toFixed(0)} dB.`}
              </span>
              <button className="btn primary" onClick={() => void store.endListening()}>
                Przestań słuchać
              </button>
            </>
          ) : (
            <button className="btn primary" onClick={() => store.listen(s.freq, emitter?.id)}>
              Słuchaj
            </button>
          )}
        </div>
      )}

      {identity ? (
        <section className="why">
          <h4>
            Po czym to poznać <span className="conf">({confidenceLabel(identity.confidence)})</span>
          </h4>
          <ul>
            {evidence.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
          <p className="note small">Sprawdzone {ago(identity.at)} na nagraniu IQ.</p>
        </section>
      ) : (
        <p className="note">
          {snap.recognition.enabled
            ? "eter nagra krótki wycinek IQ i sprawdzi, jak ten sygnał wygląda: szerokość, obwiednię, OFDM, pilot FM."
            : "Automatyczne rozpoznawanie jest wyłączone w Ustawieniach."}
        </p>
      )}

      {entry.spur && (
        <p className="warn">
          Wąska, stała kreska przy wielokrotności 10 MHz: najpewniej harmoniczna zegara samego HackRF, a nie
          nadajnik. Bywa jednak prawdziwą stacją, np. radiem FM na 90,0 MHz.
        </p>
      )}

      <dl>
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
        {entry.hint && (
          <>
            <dt>Plan pasm (Polska)</dt>
            <dd>{entry.hint.label}, tylko podpowiedź</dd>
          </>
        )}
        <dt>Radio</dt>
        <dd>{entry.radio === "hackrf" ? hackrf.name : snap.radios.rtlsdr.name}</dd>
        {emitter && (
          <>
            <dt>Pierwszy raz</dt>
            <dd>{new Date(emitter.firstSeen).toLocaleString("pl")}</dd>
            <dt>Ostatnio</dt>
            <dd>{ago(emitter.lastSeen)}</dd>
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
        {canRecognize && (
          <button className="btn" onClick={() => store.recognizeNow(s)}>
            {identity ? "Sprawdź jeszcze raz" : "Rozpoznaj teraz"}
          </button>
        )}
      </div>
    </aside>
  );
}

function RdsBlock({ rds }: { rds: RdsStation }) {
  const pty = ptyName(rds.pty, false);
  return (
    <div className="rds">
      <div className="ps">{rds.ps.trim() || "…"}</div>
      {rds.rt && <div className="rt">{rds.rt}</div>}
      <div className="meta">
        PI {rds.pi.toString(16).toUpperCase().padStart(4, "0")}
        {pty && pty !== "brak" && `, ${pty}`}
        {rds.tp && ", komunikaty drogowe"}
        {rds.af_mhz.length > 0 && `, też na ${rds.af_mhz.map((f) => f.toFixed(1).replace(".", ",")).join("; ")} MHz`}
      </div>
    </div>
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
