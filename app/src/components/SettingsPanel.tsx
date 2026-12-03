import { useState } from "react";

import type { RadioKind, ScanSettings } from "../radio/protocol.ts";
import type { GpsState } from "../gps.ts";
import { store, useStore, type RadioState } from "../store.ts";

const BIN_CHOICES = [25_000, 50_000, 100_000, 200_000, 500_000, 1_000_000];

export function SettingsPanel() {
  const snap = useStore();
  const [s, setS] = useState<ScanSettings>(snap.settings);
  const set = (patch: Partial<ScanSettings>) => setS({ ...s, ...patch });
  // gains apply at once, while scanning; the range and resolution wait for "Zastosuj" (they change the grid)
  const setHackrf = (patch: Partial<ScanSettings["hackrf"]>) => {
    const hackrf = { ...s.hackrf, ...patch };
    setS({ ...s, hackrf });
    store.setGains(hackrf, s.rtlGain);
  };
  const setRtlGain = (rtlGain: number | null) => {
    setS({ ...s, rtlGain });
    store.setGains(s.hackrf, rtlGain);
  };
  const valid = s.loMhz >= 1 && s.hiMhz <= 6000 && s.hiMhz - s.loMhz >= 20;

  return (
    <form
      className="settings"
      onSubmit={(e) => {
        e.preventDefault();
        if (valid) store.applySettings(s);
      }}
    >
      <fieldset>
        <legend>Zakres</legend>
        <label>
          Od, MHz
          <input type="number" min={1} max={5980} value={s.loMhz} onChange={(e) => set({ loMhz: +e.target.value })} />
        </label>
        <label>
          Do, MHz
          <input type="number" min={21} max={6000} value={s.hiMhz} onChange={(e) => set({ hiMhz: +e.target.value })} />
        </label>
        <label>
          Rozdzielczość
          <select value={s.binHz} onChange={(e) => set({ binHz: +e.target.value })}>
            {BIN_CHOICES.map((b) => (
              <option key={b} value={b}>
                {b >= 1e6 ? `${b / 1e6} MHz` : `${b / 1e3} kHz`}
              </option>
            ))}
          </select>
        </label>
      </fieldset>

      <fieldset>
        <legend>HackRF</legend>
        <p className="note">Wzmocnienie zmienia się od razu, w trakcie skanu.</p>
        <label>
          Wzmocnienie LNA <output>{s.hackrf.lna} dB</output>
          <input type="range" min={0} max={40} step={8} value={s.hackrf.lna} onChange={(e) => setHackrf({ lna: +e.target.value })} />
        </label>
        <label>
          Wzmocnienie VGA <output>{s.hackrf.vga} dB</output>
          <input type="range" min={0} max={62} step={2} value={s.hackrf.vga} onChange={(e) => setHackrf({ vga: +e.target.value })} />
        </label>
        <label className="check">
          <input type="checkbox" checked={s.hackrf.amp} onChange={(e) => setHackrf({ amp: e.target.checked })} />
          Wzmacniacz wejściowy (+11 dB, przy mocnych sygnałach przesteruje)
        </label>
      </fieldset>

      <fieldset>
        <legend>RTL-SDR</legend>
        <label className="check">
          <input type="checkbox" checked={s.rtlGain === null} onChange={(e) => setRtlGain(e.target.checked ? null : 30)} />
          Automatyczne wzmocnienie (poziomy między krokami będą skakać)
        </label>
        {s.rtlGain !== null && (
          <label>
            Wzmocnienie <output>{s.rtlGain} dB</output>
            <input type="range" min={0} max={50} step={1} value={s.rtlGain} onChange={(e) => setRtlGain(+e.target.value)} />
          </label>
        )}
      </fieldset>

      <fieldset>
        <legend>Rozpoznawanie</legend>
        <label className="check">
          <input
            type="checkbox"
            checked={snap.recognition.enabled}
            onChange={(e) => store.setRecognitionEnabled(e.target.checked)}
          />
          Rozpoznawaj sygnały automatycznie: w przerwach skanu HackRF nagrywa krótkie wycinki IQ i sprawdza, jak
          sygnał wygląda. Pewnie rozpoznane wraca do sprawdzenia tylko, gdy się zmieni.
        </label>
        <label className="check">
          <input type="checkbox" checked={snap.skipKnown} onChange={(e) => store.setSkipKnown(e.target.checked)} />
          Pomijaj w przemiatanu pasma znanych stałych nadajników (komórki, Wi-Fi, telewizja). Przebieg jest
          szybszy, ale zmian w tych pasmach eter nie zauważy.
        </label>
        {snap.skipKnown && <SkippedBands />}
        <label>
          Podpowiedzi z planu pasm
          <select value={snap.bandPlan} onChange={(e) => store.setBandPlan(e.target.value as "pl" | "off")}>
            <option value="pl">Polska</option>
            <option value="off">Wyłączone</option>
          </select>
        </label>
        <p className="note">
          Plan pasm różni się między krajami, więc służy tylko za podpowiedź. Rozpoznanie opiera się na cechach
          sygnału.
        </p>
      </fieldset>

      <Fingerprints radios={Object.values(snap.radios).filter((r) => r.status !== "absent")} scanning={snap.scanning} />

      <GpsSettings gps={snap.gps} />

      <fieldset>
        <legend>Inwentarz</legend>
        <p className="note">
          {store.inventory.emitters.size} zapamiętanych sygnałów, tylko w tej przeglądarce. Eksport zapisuje je do pliku
          JSON.
        </p>
        <div className="actions">
          <button type="button" className="btn" onClick={() => void store.exportInventory()}>
            Eksportuj
          </button>
          <button
            type="button"
            className="btn quiet"
            onClick={() => {
              if (confirm("Usunąć wszystkie zapamiętane sygnały razem z nazwami i notatkami? Tego nie da się cofnąć."))
                void store.forgetInventory();
            }}
          >
            Wyczyść inwentarz
          </button>
        </div>
      </fieldset>

      <div className="actions">
        <button className="btn primary" type="submit" disabled={!valid}>
          Zastosuj
        </button>
        {!valid && <span className="note">Zakres musi mieścić się w 1–6000 MHz i mieć co najmniej 20 MHz.</span>}
      </div>
    </form>
  );
}

/** A USB GPS receiver: where each observation was made, to a few metres instead of the browser's Wi-Fi guess. */
function GpsSettings({ gps }: { gps: GpsState }) {
  const connect = (
    <button type="button" className="btn" onClick={() => void store.gps.connect()}>
      Podłącz odbiornik GPS
    </button>
  );
  const disconnect = (
    <button type="button" className="btn quiet" onClick={() => void store.gps.disconnect()}>
      Odłącz
    </button>
  );
  let body;
  if (!store.gps.supported) {
    body = <p className="note">Ta przeglądarka nie ma Web Serial, więc odbiornika GPS nie podłączysz (potrzebny Chrome lub Edge).</p>;
  } else if (gps.status === "off") {
    body = (
      <>
        <p className="note">
          Odbiornik GPS na USB (taki, który wysyła zdania NMEA, np. z układem u-blox) daje pozycję z dokładnością do kilku
          metrów. Bez niego pozycja pochodzi z przeglądarki i bywa przybliżona do kilkudziesięciu metrów.
        </p>
        <div className="actions">{connect}</div>
      </>
    );
  } else if (gps.status === "opening") {
    body = <p className="note">Otwieram port i szukam prędkości transmisji…</p>;
  } else if (gps.status === "searching") {
    body = (
      <>
        <p className="note">
          Odbiornik odpowiada ({gps.baud} bodów), ale nie ma jeszcze pozycji. Pod dachem i przy pierwszym uruchomieniu
          szukanie satelitów trwa nawet kilka minut. Najlepiej przy oknie.
        </p>
        <div className="actions">{disconnect}</div>
      </>
    );
  } else if (gps.status === "fix") {
    const f = gps.fix;
    body = (
      <>
        <p className="note">
          Pozycja ±{Math.round(f.accuracy)} m
          {f.satellites !== undefined && `, ${f.satellites} satelitów`}
          {f.altitude !== undefined && `, ${Math.round(f.altitude)} m n.p.m.`}
          {f.speedKmh !== undefined && f.speedKmh >= 3 && `, ${Math.round(f.speedKmh)} km/h`}. Zastępuje lokalizację
          z przeglądarki.
        </p>
        <div className="actions">{disconnect}</div>
      </>
    );
  } else {
    body = (
      <>
        <p className="note">{gps.message}</p>
        <div className="actions">{connect}</div>
      </>
    );
  }
  return (
    <fieldset>
      <legend>Odbiornik GPS</legend>
      {body}
    </fieldset>
  );
}

/** The radio's own lines, recorded with the antenna off, so they stop showing up as transmitters. */
function Fingerprints({ radios, scanning }: { radios: RadioState[]; scanning: boolean }) {
  const [armed, setArmed] = useState<RadioKind | null>(null);
  return (
    <fieldset>
      <legend>Odcisk radia</legend>
      <p className="note">
        HackRF sam z siebie robi kreski: harmoniczne zegara i produkty mieszania. Odcisk zapamiętuje je dla
        bieżącego zakresu i wzmocnień, żeby nie udawały nadajników.
      </p>
      {radios.length === 0 && <p className="note">Podłącz radio, żeby nagrać jego odcisk.</p>}
      {radios.map((r) => (
        <div key={r.kind} className="fingerprint">
          <strong>{r.name}</strong>
          {r.recording ? (
            <>
              <span className="note">
                Nagrywam bez anteny: {r.recording.done} z {r.recording.target} przebiegów.
              </span>
              <button type="button" className="btn quiet" onClick={() => store.cancelFingerprint(r.kind)}>
                Przerwij
              </button>
            </>
          ) : armed === r.kind ? (
            <>
              <span className="note">
                {scanning
                  ? "Odkręć antenę, zostaw radio podłączone i kliknij Nagrywaj. Potrwa ok. 15 sekund."
                  : "Najpierw włącz skanowanie, odcisk nagrywa się w trakcie."}
              </span>
              <span className="actions">
                <button
                  type="button"
                  className="btn primary"
                  disabled={!scanning || !r.grid}
                  onClick={() => {
                    store.recordFingerprint(r.kind);
                    setArmed(null);
                  }}
                >
                  Nagrywaj
                </button>
                <button type="button" className="btn quiet" onClick={() => setArmed(null)}>
                  Anuluj
                </button>
              </span>
            </>
          ) : (
            <>
              <span className="note">
                {r.fingerprint
                  ? Date.now() - r.fingerprint.created < 120_000
                    ? "Odcisk nagrany. Przykręć antenę z powrotem."
                    : `Odcisk z ${new Date(r.fingerprint.created).toLocaleString("pl")}.`
                  : "Brak odcisku dla tych ustawień."}
              </span>
              <span className="actions">
                <button type="button" className="btn" onClick={() => setArmed(r.kind)}>
                  {r.fingerprint ? "Nagraj od nowa" : "Nagraj odcisk"}
                </button>
                {r.fingerprint && (
                  <button type="button" className="btn quiet" onClick={() => void store.deleteFingerprint(r.kind)}>
                    Usuń
                  </button>
                )}
              </span>
            </>
          )}
        </div>
      ))}
    </fieldset>
  );
}

function SkippedBands() {
  const bands = store.knownSteadyBands().filter(([a, b]) => b - a >= 20);
  return (
    <p className="note">
      {bands.length
        ? `Pomijane: ${bands.map(([a, b]) => `${Math.round(a)}–${Math.round(b)} MHz`).join(", ")} (tylko całe kroki po 20 MHz).`
        : "Nie ma jeszcze pewnie rozpoznanych szerokich pasm do pominięcia."}
    </p>
  );
}
