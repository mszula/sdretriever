import { useState } from "react";

import type { RadioId, ScanSettings } from "../radio/protocol.ts";
import type { GpsState } from "../gps.ts";
import { formatFreq, planLabel } from "../bands.ts";
import { dateTime, LANGS, num, tr, trn, type Lang } from "../i18n.ts";
import { country } from "../countries.ts";
import { aprsHz, regionById, REGIONS, type RegionId } from "../region.ts";
import { store, useStore, type RadioState } from "../store.ts";

const BIN_CHOICES = [25_000, 50_000, 100_000, 200_000, 500_000, 1_000_000];

export function SettingsPanel() {
  const snap = useStore();
  const [s, setS] = useState<ScanSettings>(snap.settings);
  const set = (patch: Partial<ScanSettings>) => setS({ ...s, ...patch });
  // gains apply at once, while scanning; the range and resolution wait for "Apply" (they change the grid)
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
  const saved = store.inventory.total;

  return (
    <div className="settings">
      <section className="set">
        <h2>{tr("Language")}</h2>
        <label>
          {tr("Interface language")}
          <select value={snap.lang} onChange={(e) => store.setLang(e.target.value as Lang)}>
            {LANGS.map((l) => (
              <option key={l.id} value={l.id} lang={l.id}>
                {l.label}
              </option>
            ))}
          </select>
        </label>
      </section>

      <form
        className="set"
        onSubmit={(e) => {
          e.preventDefault();
          if (valid) store.applySettings(s);
        }}
      >
        <h2>{tr("Scan range")}</h2>
        <div className="row">
          <label>
            {tr("From, MHz")}
            <input type="number" min={1} max={5980} value={s.loMhz} onChange={(e) => set({ loMhz: +e.target.value })} />
          </label>
          <label>
            {tr("To, MHz")}
            <input type="number" min={21} max={6000} value={s.hiMhz} onChange={(e) => set({ hiMhz: +e.target.value })} />
          </label>
          <label>
            {tr("Resolution")}
            <select value={s.binHz} onChange={(e) => set({ binHz: +e.target.value })}>
              {BIN_CHOICES.map((b) => (
                <option key={b} value={b}>
                  {b >= 1e6 ? `${num(b / 1e6)} MHz` : `${num(b / 1e3)} kHz`}
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="actions">
          <button className="btn primary" type="submit" disabled={!valid || !changed}>
            {tr("Apply")}
          </button>
          {!valid && <span className="note small">{tr("The range must fit in 1–6000 MHz and span at least 20 MHz.")}</span>}
          {valid && <span className="note small">{tr("A finer resolution makes a slower sweep.")}</span>}
        </div>
      </form>

      <RegionSettings />

      <section className="set">
        <h2>HackRF</h2>
        <p className="note small">{tr("Gain applies at once, also while scanning.")}</p>
        <label className="check">
          <input type="checkbox" checked={s.hackrf.auto} onChange={(e) => setHackrf({ auto: e.target.checked })} />
          <span>
            {tr("Automatic gain")}
            <small>{tr("HackRF raises it until it hears the noise. Where a strong transmitter would clip, it sweeps separately at a lower one.")}</small>
          </span>
        </label>
        {!s.hackrf.auto && (
          <>
            <label>
              LNA <output>{s.hackrf.lna} dB</output>
              <input type="range" min={0} max={40} step={8} value={s.hackrf.lna} onChange={(e) => setHackrf({ lna: +e.target.value })} />
            </label>
            <label>
              VGA <output>{s.hackrf.vga} dB</output>
              <input type="range" min={0} max={62} step={2} value={s.hackrf.vga} onChange={(e) => setHackrf({ vga: +e.target.value })} />
            </label>
          </>
        )}
        <label className="check">
          <input type="checkbox" checked={s.hackrf.amp} onChange={(e) => setHackrf({ amp: e.target.checked })} />
          <span>
            {tr("Input amplifier, +11 dB")}
            <small>{tr("Strong signals will overload the receiver.")}</small>
          </span>
        </label>
        <p className="note small">{tr("Captures, listening and decoding set the gain on their own for each frequency.")}</p>
      </section>

      <section className="set">
        <h2>RTL-SDR, Airspy</h2>
        <label className="check">
          <input type="checkbox" checked={s.rtlGain === null} onChange={(e) => setRtlGain(e.target.checked ? null : 30)} />
          <span>
            {tr("Automatic gain")}
            <small>{tr("RTL-SDR sets it for each step of the sweep: lower where a strong transmitter would clip, higher in a quiet place. Airspy uses its own AGC, so its levels jump between steps.")}</small>
          </span>
        </label>
        {s.rtlGain !== null && (
          <label>
            {tr("Gain")} <output>{s.rtlGain} dB</output>
            <input type="range" min={0} max={50} step={1} value={s.rtlGain} onChange={(e) => setRtlGain(+e.target.value)} />
          </label>
        )}
        <p className="note small">{tr("Captures, listening and decoding set the gain on their own for each frequency.")}</p>
      </section>

      <section className="set">
        <h2>{tr("Recognition")}</h2>
        <label className="check">
          <input type="checkbox" checked={snap.recognition.enabled} onChange={(e) => store.setRecognitionEnabled(e.target.checked)} />
          <span>
            {tr("Recognise signals automatically")}
            <small>{tr("After a while of sweeping the scan pauses, and the signals found are checked one by one.")}</small>
          </span>
        </label>
        <label className="check">
          <input type="checkbox" checked={snap.skipKnown} onChange={(e) => store.setSkipKnown(e.target.checked)} />
          <span>
            {tr("Skip known steady transmitters")}
            <small>{tr("Cellular, Wi-Fi and TV. The scan is faster, but you won't notice changes in those bands.")}</small>
          </span>
        </label>
        {snap.skipKnown && <SkippedBands />}
      </section>

      <Fingerprints radios={Object.values(snap.radios)} scanning={snap.scanning} />

      <GpsSettings gps={snap.gps} />

      <section className="set">
        <h2>{tr("Saved signals")}</h2>
        <p className="note small">{trn(saved, "{n} signal in this browser, with your names and notes.", "{n} signals in this browser, with your names and notes.")}</p>
        <div className="actions">
          <button type="button" className="btn" onClick={() => void store.exportInventory()}>
            {tr("Download as JSON")}
          </button>
          <button
            type="button"
            className="btn quiet danger"
            onClick={() => {
              if (confirm(tr("Delete all saved signals with their names and notes? This can't be undone.")))
                void store.forgetInventory();
            }}
          >
            {tr("Delete all")}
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
      ? tr("Set by hand.")
      : r.source === "network"
        ? r.country !== null
          ? tr("Recognised from the mobile network: {country}.", { country: country(r.country) })
          : tr("Recognised from the mobile network.")
        : r.source === "timezone"
          ? tr("Guessed from the time zone. The first GSM or LTE cell read will confirm it.")
          : tr("Unknown where you are. Pick a region or wait for the first cell to be read.");
  return (
    <section className="set">
      <h2>{tr("Region")}</h2>
      <label>
        {tr("Where you are")}
        <select className="wide" value={r.choice} onChange={(e) => store.setRegion(e.target.value as RegionId | "auto")}>
          <option value="auto">{r.choice === "auto" ? tr("Automatic ({region})", { region: tr(guessed.label) }) : tr("Automatic")}</option>
          {REGIONS.map((x) => (
            <option key={x.id} value={x.id}>
              {tr(x.label)}
            </option>
          ))}
        </select>
      </label>
      <p className="note small">{why}</p>
      <p className="note small">
        {tr("The region sets the APRS channel ({aprs}), VDL2 channels, TV channel numbers and the band plan: {plan}.", {
          aprs: formatFreq(aprsHz()),
          plan: planLabel(guessed.plan),
        })}
      </p>
      <label className="check">
        <input type="checkbox" checked={snap.bandPlan === "on"} onChange={(e) => store.setBandPlan(e.target.checked ? "on" : "off")} />
        <span>
          {tr("Band plan hints")}
          <small>{tr("On the map and next to unchecked signals. Recognition doesn't use them.")}</small>
        </span>
      </label>
    </section>
  );
}

/** A USB GPS receiver: where each observation was made, to a few metres instead of the browser's Wi-Fi guess. */
function GpsSettings({ gps }: { gps: GpsState }) {
  const connect = (
    <button type="button" className="btn" onClick={() => void store.gps.connect()}>
      {tr("Connect a GPS receiver")}
    </button>
  );
  const disconnect = (
    <button type="button" className="btn quiet" onClick={() => void store.gps.disconnect()}>
      {tr("Disconnect")}
    </button>
  );
  let body;
  if (!store.gps.supported) {
    body = <p className="note small">{tr("A GPS receiver works only in Chrome and Edge.")}</p>;
  } else if (gps.status === "off") {
    body = (
      <>
        <p className="note small">
          {tr("A USB receiver (NMEA, e.g. u-blox) gives your position to a few metres. The browser is off by tens of metres.")}
        </p>
        <div className="actions">{connect}</div>
      </>
    );
  } else if (gps.status === "opening") {
    body = <p className="note small">{tr("Connecting to the receiver…")}</p>;
  } else if (gps.status === "searching") {
    body = (
      <>
        <p className="note small" title={tr("{baud} baud", { baud: gps.baud })}>
          {tr("The receiver works and is looking for satellites. Indoors this can take a few minutes, best by a window.")}
        </p>
        <div className="actions">{disconnect}</div>
      </>
    );
  } else if (gps.status === "fix") {
    const f = gps.fix;
    body = (
      <>
        <p className="note small">
          {[
            tr("Position ±{m} m", { m: Math.round(f.accuracy) }),
            f.satellites !== undefined && satellites(f.satellites),
            f.altitude !== undefined && tr("{m} m above sea level", { m: Math.round(f.altitude) }),
            f.speedKmh !== undefined && f.speedKmh >= 3 && `${Math.round(f.speedKmh)} km/h`,
          ]
            .filter(Boolean)
            .join(", ")}
          .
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
      <h2>{tr("GPS receiver")}</h2>
      {body}
    </section>
  );
}

/** The radio's own lines, recorded with the antenna off, so they stop showing up as transmitters. */
function Fingerprints({ radios, scanning }: { radios: RadioState[]; scanning: boolean }) {
  const [armed, setArmed] = useState<RadioId | null>(null);
  return (
    <section className="set" id="odcisk">
      <h2>{tr("Radio fingerprint")}</h2>
      <p className="note small">
        {tr("HackRF makes some interference of its own. The fingerprint remembers it, so it doesn't pose as transmitters. It holds for the current range and gain.")}
      </p>
      {radios.length === 0 && <p className="note small">{tr("Connect a radio to record its fingerprint.")}</p>}
      {radios.map((r) => (
        <div key={r.id} className="fingerprint">
          <strong>{r.name}</strong>
          {r.recording ? (
            <>
              <span className="note">
                {tr("Recording, sweep {done} of {target}.", { done: r.recording.done, target: r.recording.target })}
              </span>
              <button type="button" className="btn quiet" onClick={() => store.cancelFingerprint(r.id)}>
                {tr("Cancel")}
              </button>
            </>
          ) : armed === r.id ? (
            <>
              <span className="note">
                {scanning
                  ? tr("Unscrew the antenna and click Record. It takes about 15 seconds.")
                  : tr("Start the scan first.")}
              </span>
              <span className="actions">
                <button
                  type="button"
                  className="btn primary"
                  disabled={!scanning || !r.grid}
                  onClick={() => {
                    store.recordFingerprint(r.id);
                    setArmed(null);
                  }}
                >
                  {tr("Record")}
                </button>
                <button type="button" className="btn quiet" onClick={() => setArmed(null)}>
                  {tr("Cancel")}
                </button>
              </span>
            </>
          ) : (
            <>
              <span className="note">
                {r.fingerprint
                  ? Date.now() - r.fingerprint.created < 120_000
                    ? tr("Fingerprint recorded. Put the antenna back on.")
                    : tr("Fingerprint from {date}.", { date: dateTime(r.fingerprint.created) })
                  : tr("No fingerprint for these settings.")}
              </span>
              <span className="actions">
                <button type="button" className="btn" onClick={() => setArmed(r.id)}>
                  {r.fingerprint ? tr("Record again") : tr("Record fingerprint")}
                </button>
                {r.fingerprint && (
                  <button type="button" className="btn quiet" onClick={() => void store.deleteFingerprint(r.id)}>
                    {tr("Delete")}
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
        ? tr("Skipping {bands} MHz.", { bands: bands.map(([a, b]) => `${Math.round(a)}–${Math.round(b)}`).join(", ") })
        : tr("Nothing to skip yet.")}
    </p>
  );
}

const satellites = (n: number) => trn(n, "{n} satellite", "{n} satellites");
