import { useRef, useState, type ChangeEvent, type ReactNode } from "react";

import { ALERT_KINDS } from "../alerts.ts";
import { canStayAwake } from "../awake.ts";
import { formatFreq, planLabel } from "../bands.ts";
import { clockPpm } from "../clock.ts";
import { NotACopy } from "../copy.ts";
import { country } from "../countries.ts";
import type { GpsState } from "../gps.ts";
import { dateTime, LANGS, num, tr, trn, type Lang } from "../i18n.ts";
import type { RadioId, ScanSettings } from "../radio/protocol.ts";
import { lnaSteps, RADIOS, sweepsFrom } from "../radio/radios.ts";
import { nearestStep, SOFTWARE_FROM_HZ } from "../radio/spec.ts";
import { aprsHz, regionById, REGIONS, type RegionId } from "../region.ts";
import { COMING } from "../announce.ts";
import { kindLabel } from "../kinds.ts";
import { store, useStore, whyNoNotice, type RadioState } from "../store.ts";
import { KeptText } from "./Receiver.tsx";
import { setTheme, themeChoice, type Theme } from "../theme.ts";
import { Button, Checkbox, Field, IconButton, Key, KeyGroup, Part, Select, SliderField, Switch, Why } from "./ui.tsx";

const BIN_CHOICES = [25_000, 50_000, 100_000, 200_000, 500_000, 1_000_000];

export function SettingsPanel() {
  const snap = useStore();
  // a recording has no gain, no clock and no antenna of its own
  const radios = Object.values(snap.radios).filter((r) => !RADIOS[r.kind].file);
  // the range is set in whole MHz: from 0 for a radio that receives below 1 MHz
  const from = Math.min(1, Math.floor(sweepsFrom(radios) / 1e6));
  return (
    <>
      <Part title={tr("Language")}>
        <Select label={tr("Interface language")} width={240} value={snap.lang} onChange={(e) => store.setLang(e.target.value as Lang)} options={LANGS.map((l) => [l.id, l.label])} />
      </Part>
      <Appearance />
      {/* a preset picked on the glass is a new starting point for the fields */}
      <ScanRange from={from} key={`${from}:${snap.presetId}:${snap.settings.loMhz}:${snap.settings.hiMhz}:${snap.settings.binHz}`} />
      <RegionSettings />
      <Gains />
      <AntennaPower radios={radios} />
      <ShortWave radios={radios} />
      <Part title={tr("Recognition")}>
        <Switch
          checked={snap.recognition.enabled}
          onChange={(e) => store.setRecognitionEnabled(e.target.checked)}
          hint={tr("After a while of sweeping the scan pauses, and the signals found are checked one by one.")}
        >
          {tr("Recognise signals automatically")}
        </Switch>
        <Switch
          checked={snap.skipKnown}
          onChange={(e) => store.setSkipKnown(e.target.checked)}
          hint={tr("Cellular, Wi-Fi and TV. The scan is faster, but you won't notice changes in those bands.")}
        >
          {tr("Skip known steady transmitters")}
        </Switch>
        {snap.skipKnown && <SkippedBands />}
      </Part>
      <Fingerprints radios={radios} scanning={snap.scanning} />
      <Clocks radios={radios} />
      <LocationSettings />
      <GpsSettings gps={snap.gps} />
      <Notices />
      <LongScans />
      <Recordings />
      <SavedSignals />
    </>
  );
}

function Appearance() {
  const [theme, pick] = useState<Theme>(themeChoice);
  return (
    <Part title={tr("Appearance")}>
      <div>
        <KeyGroup<Theme>
          label={tr("Appearance")}
          value={theme}
          onPick={(t) => {
            setTheme(t);
            pick(t);
          }}
          options={[
            ["light", tr("Day")],
            ["dark", tr("Night")],
            ["auto", tr("Same as the system")],
          ]}
        />
      </div>
    </Part>
  );
}

/** The range and resolution wait for "Apply": they change the grid of the scan. */
function ScanRange({ from }: { from: number }) {
  const cur = useStore().settings;
  const lo = Math.max(from, cur.loMhz);
  const [s, setS] = useState({ loMhz: lo, hiMhz: cur.hiMhz, binHz: cur.binHz });
  const set = (patch: Partial<typeof s>) => setS({ ...s, ...patch });
  const valid = s.loMhz >= from && s.hiMhz <= 6000 && s.hiMhz - s.loMhz >= 20;
  const changed = s.loMhz !== lo || s.hiMhz !== cur.hiMhz || s.binHz !== cur.binHz;
  const why = !valid ? tr("The range must fit in {lo}–6000 MHz and span at least 20 MHz.", { lo: from }) : !changed ? tr("This is the range in use. A finer resolution makes a slower sweep.") : null;
  return (
    <Part title={tr("Scan range")}>
      <form
        className="stack"
        onSubmit={(e) => {
          e.preventDefault();
          if (valid && changed) store.applySettings({ ...cur, ...s });
        }}
      >
        <div className="line">
          <Field label={tr("From")} unit="MHz" width={140} type="number" min={from} max={5980} value={s.loMhz} onChange={(e) => set({ loMhz: +e.target.value })} />
          <Field label={tr("To")} unit="MHz" width={140} type="number" min={21} max={6000} value={s.hiMhz} onChange={(e) => set({ hiMhz: +e.target.value })} />
          <Select
            label={tr("Resolution")}
            width={150}
            value={s.binHz}
            onChange={(e) => set({ binHz: +e.target.value })}
            options={BIN_CHOICES.map((b) => [b, b >= 1e6 ? `${num(b / 1e6)} MHz` : `${num(b / 1e3)} kHz`])}
          />
        </div>
        <Why reason={why}>
          <Button type="submit" disabled={!!why}>
            {tr("Apply")}
          </Button>
        </Why>
      </form>
    </Part>
  );
}

/** Gains apply at once, also while scanning. */
function Gains() {
  const { settings: s, radios } = useStore();
  const setHackrf = (patch: Partial<ScanSettings["hackrf"]>) => store.setGains({ ...s.hackrf, ...patch }, s.rtlGain);
  const setRtlGain = (g: number | null) => store.setGains(s.hackrf, g);
  const auto = s.hackrf.auto;
  const rtlAuto = s.rtlGain === null;
  const dB = (v: number) => `${num(v)} dB`;
  const lna = lnaSteps(Object.values(radios));
  const at = lna.indexOf(nearestStep(lna, s.hackrf.lna));
  return (
    <>
      <Part title="HackRF" note={tr("Gain applies at once, also while scanning.")}>
        <Switch
          checked={auto}
          onChange={(e) => setHackrf({ auto: e.target.checked })}
          hint={tr("HackRF raises it until it hears the noise. Where a strong transmitter would clip, it sweeps separately at a lower one.")}
        >
          {tr("Automatic gain")}
        </Switch>
        {!auto && (
          <>
            <SliderField label={tr("{stage} gain", { stage: "LNA" })} min={0} max={lna.length - 1} step={1} value={at} text={dB(lna[at])} onChange={(i) => setHackrf({ lna: lna[i] })} />
            <SliderField label={tr("{stage} gain", { stage: "VGA" })} min={0} max={62} step={2} value={s.hackrf.vga} text={dB(s.hackrf.vga)} onChange={(vga) => setHackrf({ vga })} />
          </>
        )}
        <Switch checked={s.hackrf.amp} onChange={(e) => setHackrf({ amp: e.target.checked })} hint={tr("Strong signals will overload the receiver.")}>
          {tr("Input amplifier, +11 dB")}
        </Switch>
        <p className="t-small muted">{tr("Captures, listening and decoding set the gain on their own for each frequency.")}</p>
      </Part>
      <Part title="RTL-SDR, Airspy, HydraSDR" note={tr("Gain applies at once, also while scanning.")}>
        <Switch
          checked={rtlAuto}
          onChange={(e) => setRtlGain(e.target.checked ? null : 30)}
          hint={tr("Set for each step of the sweep: lower where a strong transmitter would clip, higher in a quiet place.")}
        >
          {tr("Automatic gain")}
        </Switch>
        {s.rtlGain !== null && <SliderField label={tr("Gain")} min={0} max={50} step={1} value={s.rtlGain} text={dB(s.rtlGain)} onChange={setRtlGain} />}
        <p className="t-small muted">{tr("Captures, listening and decoding set the gain on their own for each frequency.")}</p>
      </Part>
    </>
  );
}

/** DC on each radio's antenna socket. Off whenever a radio is plugged in, so it never reaches an antenna unasked. */
function AntennaPower({ radios }: { radios: RadioState[] }) {
  return (
    <Part title={tr("Antenna power")} note={tr("Off whenever a radio is plugged in.")}>
      <p className="muted">{tr("For active antennas and amplifiers powered over the coax, like most GPS antennas.")}</p>
      <p>{tr("An antenna that shorts DC, like many loops and some dipoles, can damage the radio with the power on.")}</p>
      {radios.length === 0 && <p>{tr("Connect a radio first.")}</p>}
      {radios.map((r) => {
        const power = RADIOS[r.kind].antennaPower;
        // switching off always works
        const why = r.antennaPower ? null : store.whyNotAntennaPower(r.id);
        const volts = power && num(power.volts, 1);
        return (
          <Why key={r.id} reason={why}>
            <Switch
              checked={r.antennaPower}
              disabled={!!why}
              onChange={(e) => store.setAntennaPower(r.id, e.target.checked)}
              hint={volts && (power.someModels ? tr("{volts} V, only on models with a bias tee.", { volts }) : tr("{volts} V on the antenna socket.", { volts }))}
            >
              {r.name}
            </Switch>
          </Why>
        );
      })}
    </Part>
  );
}

/** What a radio that starts at 24 MHz has before it for short waves. Only for such radios: the others have them or can't. */
function ShortWave({ radios }: { radios: RadioState[] }) {
  const deaf = radios.filter((r) => RADIOS[r.kind].shortWaves && (r.shortWaves || r.minHz > SOFTWARE_FROM_HZ));
  if (!deaf.length) return null;
  return (
    <Part title={tr("Short waves")}>
      <p className="muted">{tr("RTL-SDR Blog V3 receives up to 14.4 MHz by itself. With a converter a radio hears only what comes through it.")}</p>
      {deaf.map((r) => (
        <Select
          key={r.id}
          label={r.name}
          width={280}
          value={r.shortWaves ?? ""}
          onChange={(e) => void store.setShortWaves(r.id, RADIOS[r.kind].shortWaves?.find((w) => String(w) === e.target.value))}
          options={[["", tr("Not received")], ...RADIOS[r.kind].shortWaves!.map((w): [string, string] => [String(w), w === "direct" ? tr("It is a Blog V3") : tr("Converter, {mhz} MHz", { mhz: `+${num(w / 1e6)}` })])]}
        />
      ))}
    </Part>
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
    <Part title={tr("Region")}>
      <Select
        label={tr("Where you are")}
        width={360}
        value={r.choice}
        onChange={(e) => store.setRegion(e.target.value as RegionId | "auto")}
        options={[["auto", r.choice === "auto" ? tr("Automatic ({region})", { region: tr(guessed.label) }) : tr("Automatic")], ...REGIONS.map((x): [string, string] => [x.id, tr(x.label)])]}
        hint={why}
      />
      <p className="muted">
        {tr("The region sets the APRS channel ({aprs}), VDL2 channels, TV channel numbers and the band plan: {plan}.", { aprs: formatFreq(aprsHz()), plan: planLabel(guessed.plan) })}
      </p>
      <Checkbox
        checked={snap.bandPlan === "on"}
        onChange={(e) => store.setBandPlan(e.target.checked ? "on" : "off")}
        hint={tr("On the dial and next to unchecked signals. Recognition doesn't use them.")}
      >
        {tr("Band plan hints")}
      </Checkbox>
    </Part>
  );
}

/** The browser's position: for places on the map and for noticing that the user has moved. */
function LocationSettings() {
  const { geo } = useStore();
  return (
    <Part title={tr("Location")}>
      <Switch
        checked={geo.status !== "off"}
        onChange={(e) => (e.target.checked ? store.geo.start() : store.geo.stop())}
        hint={tr("SDRetriever then keeps the place of each reading, estimates where a signal transmits from and notices when you are somewhere else. It stays in this browser.")}
      >
        {tr("Use my location")}
      </Switch>
      {geo.status === "denied" && <p className="muted">{tr("The browser blocks it. Allow location for this page in the address bar.")}</p>}
    </Part>
  );
}

/** A USB GPS receiver: where each observation was made, to a few metres instead of the browser's Wi-Fi guess. */
function GpsSettings({ gps }: { gps: GpsState }) {
  const connect = <Button onClick={() => void store.gps.connect()}>{tr("Connect a GPS receiver")}</Button>;
  const disconnect = <Button onClick={() => void store.gps.disconnect()}>{tr("Disconnect")}</Button>;
  const [text, action]: [ReactNode, ReactNode] = !store.gps.supported
    ? [tr("A GPS receiver works only in Chrome and Edge."), null]
    : gps.status === "off"
      ? [tr("A USB receiver (NMEA, e.g. u-blox) gives your position to a few metres. The browser is off by tens of metres."), connect]
      : gps.status === "opening"
        ? [tr("Connecting to the receiver…"), null]
        : gps.status === "searching"
          ? [tr("The receiver works and is looking for satellites. Indoors this can take a few minutes, best by a window."), disconnect]
          : gps.status === "fix"
            ? [
                `${[
                  tr("Position ±{m} m", { m: Math.round(gps.fix.accuracy) }),
                  gps.fix.satellites !== undefined && trn(gps.fix.satellites, "{n} satellite", "{n} satellites"),
                  gps.fix.altitude !== undefined && tr("{m} m above sea level", { m: Math.round(gps.fix.altitude) }),
                  gps.fix.speedKmh !== undefined && gps.fix.speedKmh >= 3 && `${Math.round(gps.fix.speedKmh)} km/h`,
                ]
                  .filter(Boolean)
                  .join(", ")}.`,
                disconnect,
              ]
            : [gps.message, connect];
  return (
    <Part title={tr("GPS receiver")}>
      <p>{text}</p>
      {action && <div className="line">{action}</div>}
    </Part>
  );
}

/** How far each radio's clock is off, from the DAB ensembles and GSM cells it decoded (clock.ts). */
function Clocks({ radios }: { radios: RadioState[] }) {
  if (!radios.length) return null;
  return (
    <Part title={tr("Radio clock")} id="zegar">
      <p className="muted">{tr("How far the radio tunes off, measured on DAB ensembles and GSM and 3G cells, whose frequency is exact. Tuning and the frequencies shown make up for it.")}</p>
      {radios.map((r) => {
        const ppm = clockPpm(r.clock);
        const last = r.clock.at(-1);
        return (
          <p key={r.id}>
            <strong>{r.name}</strong>{" "}
            {ppm === null || !last
              ? tr("Not measured yet.")
              : trn(r.clock.length, "{ppm} ppm, from {n} reading, the last on {date}.", "{ppm} ppm, from {n} readings, the last on {date}.", {
                  ppm: `${ppm > 0 ? "+" : ""}${num(ppm, 1)}`,
                  date: dateTime(last.at),
                })}
          </p>
        );
      })}
    </Part>
  );
}

/** The radio's own lines, recorded with the antenna off, so they stop showing up as transmitters. */
function Fingerprints({ radios, scanning }: { radios: RadioState[]; scanning: boolean }) {
  const [armed, setArmed] = useState<RadioId | null>(null);
  return (
    <Part title={tr("Radio fingerprint")} id="odcisk">
      <p className="muted">
        {tr("HackRF makes some interference of its own. The fingerprint remembers it, so it doesn't pose as transmitters. It holds for the current range and gain.")}
      </p>
      {radios.length === 0 && <p>{tr("Connect a radio to record its fingerprint.")}</p>}
      {radios.map((r) => {
        const text = r.recording
          ? tr("Recording, sweep {done} of {target}.", { done: r.recording.done, target: r.recording.target })
          : armed === r.id
            ? tr("Unscrew the antenna and press Record. It takes about 15 seconds.")
            : r.fingerprint
              ? Date.now() - r.fingerprint.created < 120_000
                ? tr("Fingerprint recorded. Put the antenna back on.")
                : tr("Fingerprint from {date}.", { date: dateTime(r.fingerprint.created) })
              : tr("No fingerprint for these settings.");
        return (
          <div key={r.id} className="stack">
            <p>
              <strong>{r.name}</strong> {text}
            </p>
            <div className="line">
              {r.recording ? (
                <Button onClick={() => store.cancelFingerprint(r.id)}>{tr("Cancel")}</Button>
              ) : armed === r.id ? (
                <>
                  <Why reason={scanning && r.grid ? null : tr("Start the scan first.")}>
                    <Key
                      icon="record"
                      disabled={!scanning || !r.grid}
                      onClick={() => {
                        store.recordFingerprint(r.id);
                        setArmed(null);
                      }}
                    >
                      {tr("Record")}
                    </Key>
                  </Why>
                  <Button onClick={() => setArmed(null)}>{tr("Cancel")}</Button>
                </>
              ) : (
                <>
                  <Button onClick={() => setArmed(r.id)}>{r.fingerprint ? tr("Record again") : tr("Record fingerprint")}</Button>
                  {r.fingerprint && <Button onClick={() => void store.deleteFingerprint(r.id)}>{tr("Delete")}</Button>}
                </>
              )}
            </div>
          </div>
        );
      })}
    </Part>
  );
}

function SkippedBands() {
  const bands = store.knownSteadyBands().filter(([a, b]) => b - a >= 20);
  return (
    <p className="muted">
      {bands.length ? tr("Skipping {bands} MHz.", { bands: bands.map(([a, b]) => `${Math.round(a)}–${Math.round(b)}`).join(", ") }) : tr("Nothing to skip yet.")}
    </p>
  );
}

/** Notifications: of what is urgent as soon as it is read, and of the kinds of signals that come and go. */
function Notices() {
  const { announced, tellMe } = useStore();
  const why = whyNoNotice();
  return (
    <Part title={tr("Notifications")}>
      <Why reason={why}>
        {ALERT_KINDS.map(({ kind, label, hint }) => (
          <Switch key={kind} checked={tellMe.includes(kind)} disabled={!!why} onChange={(e) => void store.setTellMe(kind, e.target.checked)} hint={hint?.()}>
            {label()}
          </Switch>
        ))}
        <p className="muted">{tr("Kinds of signals, when one is heard after an hour of silence:")}</p>
        <div className="kinds">
          {COMING.map((k) => (
            <Checkbox key={k} checked={announced.includes(k)} disabled={!!why} onChange={(e) => store.setAnnounced(k, e.target.checked)}>
              {kindLabel(k)}
            </Checkbox>
          ))}
        </div>
      </Why>
    </Part>
  );
}

/** For a scan that runs through the night. */
function LongScans() {
  const { awake, awakeRefused } = useStore();
  if (!canStayAwake()) return null;
  return (
    <Part title={tr("Long scans")}>
      <Switch checked={awake} onChange={(e) => store.setAwake(e.target.checked)} hint={tr("While a radio works and this page is in front. The screen stays on.")}>
        {tr("Don't let the computer fall asleep")}
      </Switch>
      {awakeRefused && <p role="alert">{tr("The browser refused. The battery may be low.")}</p>}
    </Part>
  );
}

/** The recordings of IQ in this browser, and whether signals get theirs by themselves. */
function Recordings() {
  const { kept, keepFirst, keptFull } = useStore();
  return (
    <Part title={tr("Recordings")} note={kept.length ? `${num(kept.reduce((n, k) => n + k.blob.size, 0) / 1e6)} MB` : undefined}>
      <Switch checked={keepFirst} onChange={(e) => store.setKeepFirst(e.target.checked)} hint={tr("From when it is first read. They stay in this browser.")}>
        {tr("Keep a recording of each kind of signal")}
      </Switch>
      {keptFull && <p role="alert">{tr("There is no more room for recordings. Remove some first.")}</p>}
      {kept.length > 0 && (
        <>
          <ul className="files">
            {kept.map((k) => (
              <li key={k.id}>
                <KeptText k={k} when={dateTime(k.at)} />
                <a className="btn" href={k.url} download={k.file}>
                  {tr("Download recording")}
                </a>
                <IconButton icon="close" label={tr("Remove recording")} onClick={() => void store.removeKept(k)} />
              </li>
            ))}
          </ul>
          {kept.length > 1 && (
            <div className="line">
              <Button
                onClick={() => {
                  if (confirm(tr("Delete all recordings? This can't be undone."))) void store.removeKept(...kept);
                }}
              >
                {tr("Delete all")}
              </Button>
            </div>
          )}
        </>
      )}
    </Part>
  );
}

function SavedSignals() {
  const saved = store.inventory.total;
  const [said, setSaid] = useState<{ text: string; failed?: boolean } | null>(null);
  const file = useRef<HTMLInputElement>(null);
  const add = async (e: ChangeEvent<HTMLInputElement>) => {
    const picked = e.target.files?.[0];
    e.target.value = ""; // the same file can be picked again
    if (!picked) return;
    setSaid(null);
    try {
      const { added, unread } = await store.importInventory(picked);
      const text = added ? trn(added, "Added {n} signal to your sessions.", "Added {n} signals to your sessions.") : tr("There are no new signals in this copy.");
      setSaid({ text: unread ? `${text} ${trn(unread, "{n} entry in it couldn't be read.", "{n} entries in it couldn't be read.")}` : text });
    } catch (err) {
      setSaid({ text: err instanceof NotACopy ? tr(err.message) : tr("The signals couldn't be added."), failed: true });
    }
  };
  return (
    <Part title={tr("Saved signals")}>
      <p>{trn(saved, "{n} signal in this browser, with your names and notes.", "{n} signals in this browser, with your names and notes.")}</p>
      <div className="line">
        <Button onClick={() => void store.exportInventory()}>{tr("Download as JSON")}</Button>
        <Button onClick={() => file.current?.click()}>{tr("Add from JSON")}</Button>
        <input ref={file} type="file" hidden accept=".json,application/json" onChange={(e) => void add(e)} />
        <Button
          onClick={() => {
            if (confirm(tr("Delete all saved signals with their names and notes? This can't be undone."))) void store.forgetInventory();
          }}
        >
          {tr("Delete all")}
        </Button>
      </div>
      {said && <p role={said.failed ? "alert" : "status"}>{said.text}</p>}
    </Part>
  );
}
