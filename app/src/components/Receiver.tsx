// The receiver while something plays: digits to tune by (the wheel, the arrows, or typed in), mode, channel width,
// squelch with the level of the channel, volume, recording, and the level writ large to find a transmitter by. It stays
// at the bottom whatever page is open, and the recordings stay there when nothing plays any more, with the last seconds of
// other sessions that were kept.
import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

import { formatFreq } from "../bands.ts";
import { radioText, stationName } from "../bulletins.ts";
import { audioServices, codecText, warningStation, warningText } from "../dab.ts";
import { hdKind, hdPlayable, hdProgramName, hdSong } from "../hdradio.ts";
import { drmPlayable, serviceName, whySilent } from "../drm.ts";
import { locale, num, tr, trn } from "../i18n.ts";
import { MODES, formatStep, hdSettings, modeInfo, settingsFor } from "../listen.ts";
import type { ListenMode, SquelchKind } from "../radio/protocol.ts";
import { dabBlock } from "../screens.ts";
import { lasting } from "../sound.ts";
import { listenerAt, store, useStore, type KeptFile, type Listening } from "../store.ts";
import { stationClock } from "../timecode.ts";
import { IconButton, Key, KeyGroup, LinkButton, Select, Slider } from "./ui.tsx";

const MIN_HZ = 1e6;
/** How long the ship that spoke last is shown. */
const SIGNED_FOR_MS = 60_000;
const CALLED_FOR_MS = 15_000;
const MAX_HZ = 6e9;
/** The range of the level scale, dB full scale. */
const LEVEL_LO = -110;
const LEVEL_HI = -10;

/** How much of the level the finder keeps: a reading comes every 250 ms (listen-chain.ts). */
const FIND_READINGS = 240;
const FIND_EVERY_S = 0.25;

/** The digits from 1 GHz down to 1 Hz, as place values. */
const PLACES = [1e9, 1e8, 1e7, 1e6, 1e5, 1e4, 1e3, 1e2, 1e1, 1];

const within = (hz: number) => Math.min(MAX_HZ, Math.max(MIN_HZ, hz));

export function Receiver() {
  const { listening: l, sounds, kept, justKept } = useStore();
  const last = kept.filter((k) => justKept.includes(k.id)).reverse();
  if (!l && !sounds.length && !last.length) return null;
  return (
    <Chassis>
      {l && (l.settings.mode === "dab" ? <DabReceiver l={l} /> : l.settings.mode === "drm" ? <DrmReceiver l={l} /> : l.settings.mode === "air" ? <AirReceiver l={l} /> : <Tuner l={l} />)}
      {sounds.length > 0 && <Sounds />}
      {last.length > 0 && <Kept files={last} />}
    </Chassis>
  );
}

/** The page above learns how much of the window the receiver takes (--receiver), so an open card ends above it. */
function Chassis({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const root = document.documentElement;
    const ro = new ResizeObserver(() => root.style.setProperty("--receiver", `${ref.current?.offsetHeight ?? 0}px`));
    ro.observe(ref.current!);
    return () => {
      ro.disconnect();
      root.style.removeProperty("--receiver");
    };
  }, []);
  return (
    <div className="playing" ref={ref}>
      <section className="receiver" aria-label={tr("Receiver")}>
        {children}
      </section>
    </div>
  );
}

const StopKey = () => (
  <Key on icon="stop" onClick={() => void store.endListening()}>
    {tr("Stop listening")}
  </Key>
);

function Volume() {
  const { volume } = useStore();
  const text = `${num(volume * 100)}%`;
  return (
    <label>
      {tr("Volume")}
      <Slider label={tr("Volume")} value={volume} min={0} max={1} step={0.05} text={text} onChange={(v) => store.setVolume(v)} />
    </label>
  );
}

const megabytes = (bytes: number) => `${num(bytes / 1e6, bytes < 1e7 ? 1 : 0)} MB`;

function RecordKey() {
  const { taping } = useStore();
  const on = taping !== null;
  // the time stands inside the key, which keeps room for it: beside it, it would move the keys under the pointer
  const [start, end] = [tr("Record"), `${tr("Stop recording")} ${lasting(taping ?? 0)}`];
  return (
    <Key light className="tape" on={on} icon="record" other={on ? start : end} onClick={() => (on ? store.endSound() : store.recordSound())}>
      {on ? end : start}
    </Key>
  );
}

/** Keeps what the radio received a moment ago: samples, which can be opened, played and decoded again. */
function KeepLastKey({ l }: { l: Listening }) {
  return (
    <Key light icon="record" disabled={!store.hasLast(l.radio)} onClick={() => store.keepLast(l.radio)}>
      {tr("Keep the last seconds")}
    </Key>
  );
}

/** The last seconds of sessions, to download. They are in the settings too, and stay there. */
function Kept({ files }: { files: KeptFile[] }) {
  return (
    <ul className="sounds">
      {files.map((k) => (
        <li key={k.id}>
          <KeptText k={k} />
          <a className="btn" href={k.url} download={k.file}>
            {tr("Download recording")}
          </a>
          <IconButton icon="close" label={tr("Close")} onClick={() => store.closeKept(k)} />
        </li>
      ))}
    </ul>
  );
}

export const KeptText = ({ k, when }: { k: KeptFile; when?: string }) => (
  <span>
    {k.name && <b>{k.name} </b>}
    {[formatFreq(k.hz), k.seconds < 10 ? `${num(k.seconds, 1)} s` : lasting(k.seconds), megabytes(k.blob.size), when].filter(Boolean).join(", ")}
  </span>
);

/** What was recorded, to download. */
function Sounds() {
  const { sounds } = useStore();
  return (
    <ul className="sounds">
      {sounds.map((s) => (
        <li key={s.url}>
          <span>
            {s.name && <b>{s.name} </b>}
            {`${formatFreq(s.freqHz)}, ${lasting(s.seconds)}, ${megabytes(s.bytes)}`}
          </span>
          <a className="btn" href={s.url} download={s.file}>
            {tr("Download recording")}
          </a>
          <IconButton icon="close" label={tr("Remove recording")} onClick={() => store.removeSound(s)} />
        </li>
      ))}
    </ul>
  );
}

function Tuner({ l }: { l: Listening }) {
  const s = l.settings;
  const [place, setPlace] = useState(() => closestPlace(modeInfo(s.mode).step));
  const [typed, setTyped] = useState<string | null>(null);
  // a new mode brings its own tuning step
  useEffect(() => setPlace(closestPlace(modeInfo(s.mode).step)), [s.mode]);

  const step = (dir: number, by = place) => store.tune({ freqHz: within(Math.round(l.freqHz / by) * by + dir * by) });
  const wide = s.mode === "wfm";
  const station = stationName(l.station);
  const { hdProgram } = s;
  const digital = wide && hdProgram !== undefined ? l.hd?.programs.find((p) => p.number === hdProgram) ?? { number: hdProgram } : null;
  const programs = wide && l.hd ? hdPlayable(l.hd) : [];
  const state = !l.live ? tr("Tuning…") : wide ? [station || tr("FM station"), digital && hdProgramName(digital)].filter(Boolean).join(" ") : l.open ? tr("Hearing a signal") : tr("Silence");
  const level = l.powerDb === null ? null : Math.min(LEVEL_HI, Math.max(LEVEL_LO, l.powerDb));
  const [finding, setFinding] = useState(false);
  return (
    <>
      <div className="freq">
        {typed !== null ? (
          <FreqInput
            text={typed}
            onDone={(hz) => {
              setTyped(null);
              if (hz !== null) store.tune({ freqHz: within(hz) });
            }}
          />
        ) : (
          <Tuning hz={l.freqHz} place={place} onPlace={setPlace} onStep={step} onType={setTyped} />
        )}
        <div className="under">
          <span>{tr("step {step}", { step: formatStep(place) })}</span>
          <LinkButton onClick={() => setTyped(typed === null ? (l.freqHz / 1e6).toLocaleString(locale(), { maximumFractionDigits: 6, useGrouping: false }) : null)}>
            {tr("Enter a frequency")}
          </LinkButton>
        </div>
      </div>
      <div className="now" aria-live="polite">
        <b>{state}</b>
        {wide && !digital && radioText(l.station) && <span>{radioText(l.station)}</span>}
        {digital && <DigitalNow l={l} song={"title" in digital ? hdSong(digital) : null} />}
        {wide && l.stereo && <span aria-live="off">{tr("stereo")}</span>}
        {!wide && <span>{modeInfo(s.mode).label}</span>}
        {l.clock && <span>{`${l.clock.id}: ${stationClock(l.clock, (Date.now() - l.clock.last) / 1000)} UTC`}</span>}
        {l.typed && <span aria-live="off">{l.typed}</span>}
        {l.signed && Date.now() - l.signed.at < SIGNED_FOR_MS && <span>{tr("Ship {name}", { name: [l.signed.ship, l.signed.country].filter(Boolean).join(", ") })}</span>}
        {l.bus && Date.now() - l.bus.at < CALLED_FOR_MS && <span>{l.bus.name}</span>}
        {l.called && Date.now() - l.called.at < CALLED_FOR_MS && <span>{tr("selective call ({system})", { system: l.called.system })}</span>}
        {wide && l.station?.alarm && <span className="warning">{tr("Public warning")}</span>}
        {l.warning && l.warning.until > Date.now() && <span className="warning">{l.warning.text}</span>}
      </div>
      <StopKey />
      <div className="panel">
        <KeyGroup<ListenMode>
          label={tr("Modulation")}
          value={s.mode}
          onPick={(m) => store.tune({ settings: settingsFor(m, s) })}
          options={MODES.map((m) => [m.mode, m.short, m.label])}
        />
        {programs.length > 0 && (
          <KeyGroup
            label={tr("Programme")}
            value={String(hdProgram ?? 0)}
            onPick={(n) => store.tune({ settings: hdSettings(Number(n) || undefined, s) })}
            options={[["0", "FM"], ...programs.map((p): [string, string, string?] => [String(p.number), hdProgramName(p), hdKind(p) ?? undefined])]}
          />
        )}
        {modeInfo(s.mode).widths.length > 1 && (
          <KeyGroup
            label={tr("Channel width")}
            value={String(s.bandwidthHz)}
            onPick={(w) => store.tune({ settings: { ...s, bandwidthHz: Number(w) } })}
            options={[...modeInfo(s.mode).widths].sort((a, b) => a - b).map((w) => [String(w), formatStep(w)])}
          />
        )}
        {!wide && (
          <>
            <KeyGroup<SquelchKind>
              label={tr("Squelch")}
              value={s.squelch}
              onPick={(squelch) => store.tune({ settings: { ...s, squelch } })}
              options={[
                ["off", tr("No squelch")],
                ["auto", tr("Auto")],
                ["level", tr("Threshold")],
              ]}
            />
            <div className="sq">
              <span>{s.squelch === "level" ? tr("Squelch threshold, {db} dB", { db: num(s.squelchDb) }) : level === null ? tr("Level of the channel") : tr("Level of the channel, {db} dB", { db: num(level) })}</span>
              <Slider
                label={tr("Squelch threshold")}
                min={LEVEL_LO}
                max={LEVEL_HI}
                value={s.squelchDb}
                live={level ?? LEVEL_LO}
                disabled={s.squelch !== "level"}
                text={`${num(s.squelchDb)} dB`}
                onChange={(v) => store.tune({ settings: { ...s, squelchDb: v } })}
              />
            </div>
          </>
        )}
        <Volume />
        <Key light on={finding} icon="lamp" aria-pressed={finding} onClick={() => setFinding(!finding)}>
          {tr("Find the transmitter")}
        </Key>
        <RecordKey />
        <KeepLastKey l={l} />
      </div>
      {/* another frequency, mode or width is another level: the finder starts over */}
      {finding && <Finder key={`${l.freqHz}|${s.mode}|${s.bandwidthHz}`} level={l.live ? level : null} />}
    </>
  );
}

/** What the programme of HD Radio plays, or why it isn't heard yet. The first one is on FM too, which fills in. */
function DigitalNow({ l, song }: { l: Listening; song: string | null }) {
  const { plays, error } = l.hdSound ?? { plays: false, error: null };
  const waiting = l.settings.hdProgram === 1 ? tr("FM until the digital sound comes") : tr("Waiting for the audio…");
  return <span>{error ? tr("The browser can't decode this audio: {error}", { error }) : plays ? song : l.live && waiting}</span>;
}

/** The level of the channel large, with its peak and the last minute, and a beep that rises with it: walking about
 *  with the radio, it grows towards the transmitter. The radio picks its gain when it tunes and keeps it while it
 *  listens there, so the readings compare. */
function Finder({ level }: { level: number | null }) {
  const { volume } = useStore();
  const [readings, setReadings] = useState<number[]>([]);
  const [peak, setPeak] = useState<number | null>(null);
  const [beep, setBeep] = useState(false);
  const latest = useRef(level);
  latest.current = level;
  useEffect(() => {
    if (level === null) return;
    setReadings((r) => [...r, level].slice(-FIND_READINGS));
    setPeak((p) => (p === null ? level : Math.max(p, level)));
  }, [level]);
  useBeep(beep, latest, volume);
  return (
    <div className="finder">
      <b className="level">{level === null ? "–" : `${num(level)} dB`}</b>
      <span>
        {peak !== null && tr("peak {db} dB", { db: num(peak) })}{" "}
        <LinkButton onClick={() => setPeak(level)}>{tr("Reset")}</LinkButton>
      </span>
      <LevelTrace values={readings} />
      <Key light on={beep} icon="lamp" aria-pressed={beep} onClick={() => setBeep(!beep)}>
        {tr("Beep")}
      </Key>
    </div>
  );
}

/** The readings, oldest on the left, on a scale that fits them (at least 20 dB), so a few dB of walking show. */
function LevelTrace({ values }: { values: number[] }) {
  const [w, h] = [240, 40];
  const mid = (Math.min(...values) + Math.max(...values)) / 2;
  const span = Math.max(20, Math.max(...values) - Math.min(...values) + 6);
  const y = (v: number) => h / 2 - ((v - mid) / span) * (h - 4);
  const pts = values.map((v, i) => `${(w - 2 - (values.length - 1 - i) * ((w - 4) / (FIND_READINGS - 1))).toFixed(1)},${y(v).toFixed(1)}`);
  return (
    <svg className="trace" width={w} height={h} viewBox={`0 0 ${w} ${h}`} role="img" aria-label={tr("Level over the last {s} s", { s: num(FIND_READINGS * FIND_EVERY_S) })}>
      {pts.length > 1 && <polyline points={pts.join(" ")} />}
    </svg>
  );
}

/** Short beeps four times a second, higher the stronger the channel: 300 Hz at the bottom of the scale, 1800 at the
 *  top. Beside the audio, at its volume. */
function useBeep(on: boolean, level: { current: number | null }, volume: number) {
  const loud = useRef(volume);
  loud.current = volume;
  useEffect(() => {
    if (!on) return;
    const ctx = new AudioContext();
    const timer = setInterval(() => {
      const v = level.current;
      if (v === null || ctx.state !== "running") return;
      const t = ctx.currentTime;
      const osc = ctx.createOscillator();
      const amp = ctx.createGain();
      osc.frequency.value = 300 + ((v - LEVEL_LO) / (LEVEL_HI - LEVEL_LO)) * 1500;
      amp.gain.setValueAtTime(0, t);
      amp.gain.linearRampToValueAtTime(0.15 * loud.current, t + 0.005);
      amp.gain.setValueAtTime(0.15 * loud.current, t + 0.07);
      amp.gain.linearRampToValueAtTime(0, t + 0.08);
      osc.connect(amp).connect(ctx.destination);
      osc.start(t);
      osc.stop(t + 0.09);
    }, 250);
    return () => {
      clearInterval(timer);
      void ctx.close();
    };
  }, [on, level]);
}

/** The picture a station sends along: a cover, the presenter, the weather. In full in a tab of its own. */
function StationPicture({ file, station }: { file: Blob; station: string }) {
  const [url, setUrl] = useState<string>();
  useEffect(() => {
    const u = URL.createObjectURL(file);
    setUrl(u);
    return () => URL.revokeObjectURL(u);
  }, [file]);
  return (
    <a className="slide" href={url} target="_blank" rel="noreferrer">
      <img src={url} alt={tr("Picture from {station}", { station })} />
    </a>
  );
}

/** A DRM station: the service and what is on, its other services to switch to, how the signal is doing. */
function DrmReceiver({ l }: { l: Listening }) {
  const st = l.drm ?? null;
  const services = drmPlayable(st?.services ?? []);
  const id = l.settings.drmId;
  const service = st?.services.find((s) => s.id === id);
  const audio = st?.services.filter((s) => s.audio) ?? [];
  const silent = audio.length > 0 && !services.length ? whySilent(audio[0]) : null;
  const state = silent ?? (!l.live || !st ? tr("Tuning…") : !st.synced ? tr("Looking for the DRM signal…") : !st.decoding ? tr("Reading the station list…") : !st.audio.ok ? tr("Waiting for the audio…") : null);
  const facts = [
    st?.bandwidth_hz && formatStep(st.bandwidth_hz),
    st?.codec && codecText(st.codec),
    !state && st && tr("reception {pct}%", { pct: Math.round(st.fac_quality * 100) }),
    st && st.audio.lost > 0 && tr("{lost} of {total} lost", { lost: st.audio.lost, total: st.audio.ok + st.audio.lost }),
  ];
  return (
    <>
      <div className="freq">
        <span className="tuning still">{formatFreq(l.freqHz, 3)}</span>
        <div className="under">
          <span>{["DRM", ...facts].filter(Boolean).join(", ")}</span>
        </div>
      </div>
      <div className="now" aria-live="polite">
        <b>{service ? serviceName(service) : modeInfo("drm").label}</b>
        <span>{l.soundError ? tr("The browser can't decode this audio: {error}", { error: l.soundError }) : (state ?? st?.text)}</span>
      </div>
      <StopKey />
      <div className="panel">
        {services.length > 1 && (
          <Select
            label={tr("Station")}
            hideLabel
            width={260}
            value={String(id ?? "")}
            options={services.map((s) => [String(s.id), serviceName(s)])}
            onChange={(e) => store.tune({ settings: { ...l.settings, drmId: Number(e.target.value) } })}
          />
        )}
        <Volume />
        <RecordKey />
        <KeepLastKey l={l} />
      </div>
    </>
  );
}

/** A DAB ensemble: the station and what is on, the ensemble's other stations to switch to (no retuning), how the
 *  signal is doing. */
function DabReceiver({ l }: { l: Listening }) {
  const home = listenerAt(useStore());
  const st = l.dab ?? null;
  const stations = audioServices(st?.services ?? []);
  const sid = l.settings.dabSid ?? st?.sid ?? null;
  const station = st?.services.find((x) => x.sid === sid) ?? null;
  const block = dabBlock(l.freqHz);
  const name = station?.label ?? (sid ? `SId ${sid}` : tr("DAB radio"));
  const slide = l.slide?.sid === sid ? l.slide?.file : undefined;
  const state = !l.live || !st ? tr("Tuning…") : !st.synced ? tr("Looking for the DAB signal…") : !st.decoding ? tr("Reading the station list…") : !st.codec ? tr("Waiting for the audio…") : null;
  const facts = [
    st?.ensemble ?? tr("DAB ensemble"),
    formatFreq(l.freqHz, 3),
    st?.codec && codecText(st.codec, station?.bitrate_kbps),
    !state && st && tr("reception {pct}%", { pct: Math.round(st.fic_quality * 100) }),
    st && st.audio.lost > 0 && tr("{lost} of {total} lost", { lost: st.audio.lost, total: st.audio.ok + st.audio.lost }),
  ];
  return (
    <>
      <div className="freq">
        <span className="tuning still">{block ?? "DAB"}</span>
        <div className="under">
          <span>{facts.filter(Boolean).join(", ")}</span>
        </div>
      </div>
      <div className="now pictured">
        {slide && <StationPicture file={slide} station={name} />}
        <div className="now" aria-live="polite">
          <b>{name}</b>
          <span>{l.soundError ? tr("The browser can't decode this audio: {error}", { error: l.soundError }) : (state ?? st?.label)}</span>
          {st?.warnings.map((w) => {
            const by = warningStation(w, stations);
            return (
              <span key={w.ensemble ?? w.subchannel} className="warning">
                {[tr("Public warning"), warningText(w, stations, home)].join(": ")}
                {by && by.sid !== sid && <> <LinkButton onClick={() => store.tune({ settings: { ...l.settings, dabSid: by.sid } })}>{tr("Listen to it")}</LinkButton></>}
              </span>
            );
          })}
        </div>
      </div>
      <StopKey />
      <div className="panel">
        {stations.length > 1 && (
          <Select
            label={tr("Station")}
            hideLabel
            width={260}
            value={sid ?? ""}
            options={stations.map((x) => [x.sid, x.label ?? `SId ${x.sid}`])}
            onChange={(e) => store.tune({ settings: { ...l.settings, dabSid: e.target.value } })}
          />
        )}
        <Volume />
        <RecordKey />
        <KeepLastKey l={l} />
      </div>
    </>
  );
}

/** The whole airband: the channel somebody speaks on, and keys to stay on it or never to hear it again. */
function AirReceiver({ l }: { l: Listening }) {
  const air = l.air ?? null;
  const skipped = l.settings.skip?.length ?? 0;
  const state = !l.live ? tr("Tuning…") : l.open ? tr("Hearing a signal") : tr("Silence");
  return (
    <>
      <div className="freq">
        <span className="tuning still">{air ? num(air / 1e6, 3, true) : "118–137"}<span className="unit">MHz</span></span>
        <div className="under">
          <span>{modeInfo("air").label}</span>
          {skipped > 0 && <LinkButton onClick={() => void store.playSkippedAir()}>{trn(skipped, "Play {n} skipped channel again", "Play {n} skipped channels again")}</LinkButton>}
        </div>
      </div>
      <div className="now" aria-live="polite">
        <b>{state}</b>
      </div>
      <StopKey />
      <div className="panel">
        <Key light disabled={!air} onClick={() => air && void store.skipAirChannel(air)}>
          {tr("Skip this channel")}
        </Key>
        <Key light disabled={!air} onClick={() => air && store.listen(air, settingsFor("am"))}>
          {tr("Only this channel")}
        </Key>
        <Volume />
        <RecordKey />
        <KeepLastKey l={l} />
      </div>
    </>
  );
}

function closestPlace(step: number): number {
  return PLACES.reduce((best, p) => (Math.abs(Math.log10(p / step)) < Math.abs(Math.log10(best / step)) ? p : best), 1e3);
}

type TuningProps = { hz: number; place: number; onPlace: (p: number) => void; onStep: (dir: number, by?: number) => void; onType: (digit: string) => void };

/** The frequency as digits: the wheel over a digit, or the arrows, tune by that digit's place; typing a digit
 *  starts a new frequency. */
function Tuning({ hz, place, onPlace, onStep, onType }: TuningProps) {
  const ref = useRef<HTMLDivElement>(null);
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e) => {
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-place]");
    if (!t) return;
    e.preventDefault();
    const p = Number(t.dataset.place);
    onPlace(p);
    onStep(e.deltaY < 0 ? 1 : -1, p);
  };
  // React listens to the wheel passively, and the page must not scroll while it tunes
  useEffect(() => {
    const el = ref.current!;
    const h = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", h, { passive: false });
    return () => el.removeEventListener("wheel", h);
  }, []);

  const digits = String(Math.round(hz)).padStart(10, "0");
  const lead = digits.search(/[1-9]/);
  // the decimal separator between the MHz and kHz digits, as the language writes it
  const sep = num(1.5, 1).replace(/\d/g, "");
  return (
    <div
      ref={ref}
      className="tuning"
      role="spinbutton"
      tabIndex={0}
      aria-label={tr("Frequency")}
      aria-valuenow={hz}
      aria-valuemin={MIN_HZ}
      aria-valuemax={MAX_HZ}
      aria-valuetext={tr("{freq} MHz, step {step}", { freq: num(hz / 1e6, 6), step: formatStep(place) })}
      onKeyDown={(e) => {
        const i = PLACES.indexOf(place);
        if (e.ctrlKey || e.metaKey || e.altKey) return;
        if (e.key === "ArrowUp") onStep(1);
        else if (e.key === "ArrowDown") onStep(-1);
        else if (e.key === "PageUp") onStep(10);
        else if (e.key === "PageDown") onStep(-10);
        else if (e.key === "ArrowLeft" && i > 0) onPlace(PLACES[i - 1]);
        else if (e.key === "ArrowRight" && i < PLACES.length - 1) onPlace(PLACES[i + 1]);
        else if (/^\d$/.test(e.key)) onType(e.key);
        else return;
        e.preventDefault();
      }}
    >
      {PLACES.map((p, i) =>
        i < lead && i < 1 ? null : (
          <Fragment key={p}>
            <span data-place={p} data-active={p === place} className={i < lead && i < 3 ? "lead" : p < 1e3 ? "fine" : undefined} onClick={() => onPlace(p)}>
              {digits[i]}
            </span>
            {p === 1e6 && <span>{sep}</span>}
            {(p === 1e9 || p === 1e3) && <span className="gap" />}
          </Fragment>
        ),
      )}
      <span className="unit">MHz</span>
    </div>
  );
}

function FreqInput({ text: first, onDone }: { text: string; onDone: (hz: number | null) => void }) {
  const [text, setText] = useState(first);
  const done = useRef(false);
  const finish = (hz: number | null) => {
    if (done.current) return;
    done.current = true;
    onDone(hz);
  };
  const parse = (t: string): number | null => {
    const v = Number(t.replace(/\s/g, "").replace(",", "."));
    return Number.isFinite(v) && v > 0 ? Math.round(v * 1e6) : null;
  };
  return (
    <form
      className="tuning typed"
      onSubmit={(e) => {
        e.preventDefault();
        finish(parse(text));
      }}
    >
      <input
        autoFocus
        // a digit typed on the dial is the first one of the new frequency; a whole frequency is there to replace
        onFocus={(e) => first.length > 1 && e.target.select()}
        inputMode="decimal"
        aria-label={tr("Frequency in MHz")}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "Escape") return;
          e.preventDefault();
          finish(null);
        }}
        onBlur={() => finish(parse(text))}
      />
      <span className="unit">MHz</span>
    </form>
  );
}
