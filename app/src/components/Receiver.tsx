// The receiver while something plays: digits to tune by (the wheel, the arrows, or typed in), mode, channel width,
// squelch with the level of the channel, volume. It stays at the bottom whatever page is open.
import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

import { formatFreq } from "../bands.ts";
import { audioServices, codecText } from "../dab.ts";
import { locale, num, tr } from "../i18n.ts";
import { MODES, formatStep, modeInfo, settingsFor } from "../listen.ts";
import type { ListenMode, SquelchKind } from "../radio/protocol.ts";
import { dabBlock } from "../screens.ts";
import { store, useStore, type Listening } from "../store.ts";
import { Key, KeyGroup, LinkButton, Select, Slider } from "./ui.tsx";

const MIN_HZ = 1e6;
const MAX_HZ = 6e9;
/** The range of the level scale, dB full scale. */
const LEVEL_LO = -110;
const LEVEL_HI = -10;

/** The digits from 1 GHz down to 1 Hz, as place values. */
const PLACES = [1e9, 1e8, 1e7, 1e6, 1e5, 1e4, 1e3, 1e2, 1e1, 1];

const within = (hz: number) => Math.min(MAX_HZ, Math.max(MIN_HZ, hz));

export function Receiver() {
  const l = useStore().listening;
  if (!l) return null;
  return <Chassis>{l.settings.mode === "dab" ? <DabReceiver l={l} /> : <Tuner l={l} />}</Chassis>;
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

function Tuner({ l }: { l: Listening }) {
  const s = l.settings;
  const [place, setPlace] = useState(() => closestPlace(modeInfo(s.mode).step));
  const [typed, setTyped] = useState<string | null>(null);
  // a new mode brings its own tuning step
  useEffect(() => setPlace(closestPlace(modeInfo(s.mode).step)), [s.mode]);

  const step = (dir: number, by = place) => store.tune({ freqHz: within(Math.round(l.freqHz / by) * by + dir * by) });
  const wide = s.mode === "wfm";
  const station = l.station?.ps.trim();
  const state = !l.live ? tr("Tuning…") : wide ? station || tr("FM station") : l.open ? tr("Hearing a signal") : tr("Silence");
  const level = l.powerDb === null ? null : Math.min(LEVEL_HI, Math.max(LEVEL_LO, l.powerDb));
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
        {wide && l.station?.rt && <span>{l.station.rt.trim()}</span>}
        {!wide && <span>{modeInfo(s.mode).label}</span>}
      </div>
      <StopKey />
      <div className="panel">
        <KeyGroup<ListenMode>
          label={tr("Modulation")}
          value={s.mode}
          onPick={(m) => store.tune({ settings: settingsFor(m, s) })}
          options={MODES.map((m) => [m.mode, m.short, m.label])}
        />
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
      </div>
    </>
  );
}

/** A DAB ensemble: the station and what is on, the ensemble's other stations to switch to (no retuning), how the
 *  signal is doing. */
function DabReceiver({ l }: { l: Listening }) {
  const st = l.dab ?? null;
  const stations = audioServices(st?.services ?? []);
  const sid = l.settings.dabSid ?? st?.sid ?? null;
  const station = st?.services.find((x) => x.sid === sid) ?? null;
  const block = dabBlock(l.freqHz);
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
      <div className="now" aria-live="polite">
        <b>{station?.label ?? (sid ? `SId ${sid}` : tr("DAB radio"))}</b>
        <span>{l.dabError ? tr("The browser can't decode this audio: {error}", { error: l.dabError }) : (state ?? st?.label)}</span>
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
