import { useState } from "react";

import type { RadioKind, ScanSettings } from "../radio/protocol.ts";
import type { GpsState } from "../gps.ts";
import { formatFreq, PLAN_LABELS } from "../bands.ts";
import { country } from "../countries.ts";
import { aprsHz, regionById, REGIONS, type RegionId } from "../region.ts";
import { plural } from "../signals.ts";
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
  const cur = snap.settings;
  const changed = s.loMhz !== cur.loMhz || s.hiMhz !== cur.hiMhz || s.binHz !== cur.binHz;

  return (
    <div className="settings">
      <form
        className="set"
        onSubmit={(e) => {
          e.preventDefault();
          if (valid) store.applySettings(s);
        }}
      >
        <h2>Zakres skanu</h2>
        <div className="row">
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
        </div>
        <div className="actions">
          <button className="btn primary" type="submit" disabled={!valid || !changed}>
            Zastosuj
          </button>
          {!valid && <span className="note small">Zakres musi mieścić się w 1–6000 MHz i mieć co najmniej 20 MHz.</span>}
          {valid && <span className="note small">Drobniejsza rozdzielczość to wolniejszy przebieg.</span>}
        </div>
      </form>

      <RegionSettings />

      <section className="set">
        <h2>HackRF</h2>
        <p className="note small">Wzmocnienie działa od razu, także w trakcie skanu.</p>
        <label>
          LNA <output>{s.hackrf.lna} dB</output>
          <input type="range" min={0} max={40} step={8} value={s.hackrf.lna} onChange={(e) => setHackrf({ lna: +e.target.value })} />
        </label>
        <label>
          VGA <output>{s.hackrf.vga} dB</output>
          <input type="range" min={0} max={62} step={2} value={s.hackrf.vga} onChange={(e) => setHackrf({ vga: +e.target.value })} />
        </label>
        <label className="check">
          <input type="checkbox" checked={s.hackrf.amp} onChange={(e) => setHackrf({ amp: e.target.checked })} />
          <span>
            Wzmacniacz wejściowy, +11 dB
            <small>Przy silnych sygnałach przesteruje odbiornik.</small>
          </span>
        </label>
      </section>

      <section className="set">
        <h2>RTL-SDR</h2>
        <label className="check">
          <input type="checkbox" checked={s.rtlGain === null} onChange={(e) => setRtlGain(e.target.checked ? null : 30)} />
          <span>
            Automatyczne wzmocnienie
            <small>Poziomy na mapie będą skakać między krokami.</small>
          </span>
        </label>
        {s.rtlGain !== null && (
          <label>
            Wzmocnienie <output>{s.rtlGain} dB</output>
            <input type="range" min={0} max={50} step={1} value={s.rtlGain} onChange={(e) => setRtlGain(+e.target.value)} />
          </label>
        )}
      </section>

      <section className="set">
        <h2>Rozpoznawanie</h2>
        <label className="check">
          <input type="checkbox" checked={snap.recognition.enabled} onChange={(e) => store.setRecognitionEnabled(e.target.checked)} />
          <span>
            Rozpoznawaj sygnały same
            <small>HackRF co chwilę przerywa skan, żeby sprawdzić nowy sygnał.</small>
          </span>
        </label>
        <label className="check">
          <input type="checkbox" checked={snap.skipKnown} onChange={(e) => store.setSkipKnown(e.target.checked)} />
          <span>
            Pomijaj znane stałe nadajniki
            <small>Komórki, Wi-Fi i telewizja. Skan jest szybszy, ale zmian w tych pasmach nie zauważysz.</small>
          </span>
        </label>
        {snap.skipKnown && <SkippedBands />}
      </section>

      <Fingerprints radios={Object.values(snap.radios).filter((r) => r.status !== "absent")} scanning={snap.scanning} />

      <GpsSettings gps={snap.gps} />

      <section className="set">
        <h2>Zapisane sygnały</h2>
        <p className="note small">
          {store.inventory.emitters.size} {plural(store.inventory.emitters.size, "sygnał", "sygnały", "sygnałów")} w tej przeglądarce, razem z
          Twoimi nazwami i notatkami.
        </p>
        <div className="actions">
          <button type="button" className="btn" onClick={() => void store.exportInventory()}>
            Pobierz jako JSON
          </button>
          <button
            type="button"
            className="btn quiet danger"
            onClick={() => {
              if (confirm("Usunąć wszystkie zapisane sygnały razem z nazwami i notatkami? Tego nie da się cofnąć."))
                void store.forgetInventory();
            }}
          >
            Usuń wszystkie
          </button>
        </div>
      </section>
    </div>
  );
}

/** Where the user is: the APRS channel, VDL2 channels, TV numbering and band plan follow. */
function RegionSettings() {
  const snap = useStore();
  const r = snap.region;
  const guessed = regionById(r.id);
  const why =
    r.source === "user"
      ? "Ustawione ręcznie."
      : r.source === "network"
        ? `Rozpoznane po sieci komórkowej${r.country !== null ? `: ${country(r.country)}` : ""}.`
        : r.source === "timezone"
          ? "Zgadnięte ze strefy czasowej. Pierwsza odczytana komórka GSM albo LTE to potwierdzi."
          : "Nie wiadomo, gdzie jesteś. Wybierz region albo poczekaj na pierwszą odczytaną komórkę.";
  return (
    <section className="set">
      <h2>Region</h2>
      <label>
        Gdzie jesteś
        <select className="wide" value={r.choice} onChange={(e) => store.setRegion(e.target.value as RegionId | "auto")}>
          <option value="auto">Automatycznie{r.choice === "auto" ? ` (${guessed.label})` : ""}</option>
          {REGIONS.map((x) => (
            <option key={x.id} value={x.id}>
              {x.label}
            </option>
          ))}
        </select>
      </label>
      <p className="note small">{why}</p>
      <p className="note small">
        Od regionu zależy kanał APRS ({formatFreq(aprsHz())}), kanały VDL2, numeracja kanałów TV i plan pasm:{" "}
        {PLAN_LABELS[guessed.plan]}.
      </p>
      <label className="check">
        <input type="checkbox" checked={snap.bandPlan === "on"} onChange={(e) => store.setBandPlan(e.target.checked ? "on" : "off")} />
        <span>
          Podpowiedzi z planu pasm
          <small>Na mapie i przy niesprawdzonych sygnałach. Rozpoznawanie z nich nie korzysta.</small>
        </span>
      </label>
    </section>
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
    body = <p className="note small">Odbiornik GPS działa tylko w Chrome i Edge.</p>;
  } else if (gps.status === "off") {
    body = (
      <>
        <p className="note small">
          Odbiornik na USB (NMEA, np. u-blox) podaje pozycję co do kilku metrów. Przeglądarka myli się o kilkadziesiąt.
        </p>
        <div className="actions">{connect}</div>
      </>
    );
  } else if (gps.status === "opening") {
    body = <p className="note small">Łączę się z odbiornikiem…</p>;
  } else if (gps.status === "searching") {
    body = (
      <>
        <p className="note small" title={`${gps.baud} bodów`}>
          Odbiornik działa i szuka satelitów. Pod dachem może to potrwać kilka minut, najlepiej przy oknie.
        </p>
        <div className="actions">{disconnect}</div>
      </>
    );
  } else if (gps.status === "fix") {
    const f = gps.fix;
    body = (
      <>
        <p className="note small">
          Pozycja ±{Math.round(f.accuracy)} m
          {f.satellites !== undefined && `, ${f.satellites} satelitów`}
          {f.altitude !== undefined && `, ${Math.round(f.altitude)} m n.p.m.`}
          {f.speedKmh !== undefined && f.speedKmh >= 3 && `, ${Math.round(f.speedKmh)} km/h`}.
        </p>
        <div className="actions">{disconnect}</div>
      </>
    );
  } else {
    body = (
      <>
        <p className="note small">{gps.message}</p>
        <div className="actions">{connect}</div>
      </>
    );
  }
  return (
    <section className="set">
      <h2>Odbiornik GPS</h2>
      {body}
    </section>
  );
}

/** The radio's own lines, recorded with the antenna off, so they stop showing up as transmitters. */
function Fingerprints({ radios, scanning }: { radios: RadioState[]; scanning: boolean }) {
  const [armed, setArmed] = useState<RadioKind | null>(null);
  return (
    <section className="set" id="odcisk">
      <h2>Odcisk radia</h2>
      <p className="note small">
        HackRF sam wytwarza trochę zakłóceń. Odcisk je zapamiętuje, żeby nie udawały nadajników. Działa dla obecnego
        zakresu i wzmocnienia.
      </p>
      {radios.length === 0 && <p className="note small">Podłącz radio, żeby nagrać jego odcisk.</p>}
      {radios.map((r) => (
        <div key={r.kind} className="fingerprint">
          <strong>{r.name}</strong>
          {r.recording ? (
            <>
              <span className="note">
                Nagrywam, przebieg {r.recording.done} z {r.recording.target}.
              </span>
              <button type="button" className="btn quiet" onClick={() => store.cancelFingerprint(r.kind)}>
                Przerwij
              </button>
            </>
          ) : armed === r.kind ? (
            <>
              <span className="note">
                {scanning
                  ? "Odkręć antenę i kliknij Nagrywaj. To potrwa ok. 15 sekund."
                  : "Najpierw włącz skan."}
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
                  : "Nie ma odcisku dla tych ustawień."}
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
    </section>
  );
}

function SkippedBands() {
  const bands = store.knownSteadyBands().filter(([a, b]) => b - a >= 20);
  return (
    <p className="note small">
      {bands.length
        ? `Pomijam ${bands.map(([a, b]) => `${Math.round(a)}–${Math.round(b)}`).join(", ")} MHz.`
        : "Na razie nie ma czego pomijać."}
    </p>
  );
}
