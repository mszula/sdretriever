// The receiver while listening: a dial with a digit to tune by (wheel, arrows), mode, channel width, squelch with
// the channel's level, volume. It stays under the map whatever is selected, so any frequency can be tuned to.
import { Headphones, Pencil, Square, Volume2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { formatFreq } from "../bands.ts";
import { audioServices, codecText } from "../dab.ts";
import { locale, num, tr } from "../i18n.ts";
import { MODES, formatStep, modeInfo, settingsFor } from "../listen.ts";
import type { SquelchKind } from "../radio/protocol.ts";
import { dabBlock } from "../screens.ts";
import { store, useStore, type Listening } from "../store.ts";

const MIN_HZ = 1e6;
const MAX_HZ = 6e9;
/** dB full scale shown on the level meter. */
const METER_LO = -110;
const METER_HI = -10;

/** The dial's digits from 1 GHz down to 1 Hz, as place values. */
const PLACES = [1e9, 1e8, 1e7, 1e6, 1e5, 1e4, 1e3, 1e2, 1e1, 1];

export function ListenBar() {
  const snap = useStore();
  const l = snap.listening;
  const [place, setPlace] = useState(() => modeInfo(l?.settings.mode ?? "nfm").step);
  const [editing, setEditing] = useState(false);
  const mode = l?.settings.mode;

  // a new mode brings its own tuning step
  useEffect(() => {
    if (mode) setPlace(closestPlace(modeInfo(mode).step));
  }, [mode]);

  if (!l) return null;
  if (l.settings.mode === "dab") return <DabReceiver l={l} volume={snap.volume} />;
  const s = l.settings;
  const info = modeInfo(s.mode);
  const step = (dir: number, by = place) => {
    const f = Math.min(MAX_HZ, Math.max(MIN_HZ, Math.round(l.freqHz / by) * by + dir * by));
    store.tune({ freqHz: f });
  };
  const setSquelch = (squelch: SquelchKind) => store.tune({ settings: { ...s, squelch } });
  const level = l.powerDb;
  const pct = (db: number) => ((Math.min(METER_HI, Math.max(METER_LO, db)) - METER_LO) / (METER_HI - METER_LO)) * 100;
  const title = l.station?.ps.trim();

  return (
    <section className="receiver" aria-label={tr("Receiver")}>
      <div className="rx-head">
        <span className={`lamp${l.live && l.open ? " on" : ""}`} aria-hidden="true" />
        <Headphones className="icon" size={16} aria-hidden="true" />
        <span className="rx-state">
          {!l.live ? tr("Tuning…") : s.mode === "wfm" ? (title ? title : tr("FM station")) : l.open ? tr("Hearing a signal") : tr("Silence")}
        </span>
        {l.station?.rt && s.mode === "wfm" && <span className="rx-rt">{l.station.rt.trim()}</span>}
      </div>

      <div className="rx-dial">
        {editing ? (
          <FreqInput
            hz={l.freqHz}
            onDone={(hz) => {
              setEditing(false);
              if (hz !== null) store.tune({ freqHz: Math.min(MAX_HZ, Math.max(MIN_HZ, hz)) });
            }}
          />
        ) : (
          <Dial hz={l.freqHz} place={place} onPlace={setPlace} onStep={step} />
        )}
        <button className="rx-edit" onClick={() => setEditing(!editing)} aria-label={tr("Enter a frequency")} title={tr("Enter a frequency")}>
          <Pencil size={14} aria-hidden="true" />
        </button>
        <span className="rx-step">{tr("step {step}", { step: formatStep(place) })}</span>
      </div>

      <div className="rx-controls">
        <div className="rx-group" role="radiogroup" aria-label={tr("Modulation")}>
          {MODES.map((m) => (
            <button
              key={m.mode}
              role="radio"
              aria-checked={s.mode === m.mode}
              title={m.label}
              onClick={() => store.tune({ settings: settingsFor(m.mode, s) })}
            >
              {m.short}
            </button>
          ))}
        </div>

        {info.widths.length > 1 && (
          <div className="rx-group" role="radiogroup" aria-label={tr("Channel width")}>
            {[...info.widths].sort((a, b) => a - b).map((w) => (
              <button key={w} role="radio" aria-checked={s.bandwidthHz === w} onClick={() => store.tune({ settings: { ...s, bandwidthHz: w } })}>
                {formatStep(w)}
              </button>
            ))}
          </div>
        )}

        {s.mode !== "wfm" && (
          <div className="rx-squelch">
            <div className="rx-group" role="radiogroup" aria-label={tr("Squelch")}>
              {(
                [
                  ["off", tr("No squelch")],
                  ["auto", tr("Auto")],
                  ["level", tr("Threshold")],
                ] as const
              ).map(([k, label]) => (
                <button key={k} role="radio" aria-checked={s.squelch === k} onClick={() => setSquelch(k)}>
                  {label}
                </button>
              ))}
            </div>
            <div className="rx-meter" aria-hidden="true">
              <span className={`fill${l.open ? " open" : ""}`} style={{ width: `${level === null ? 0 : pct(level)}%` }} />
              {s.squelch === "level" && <span className="mark" style={{ left: `${pct(s.squelchDb)}%` }} />}
            </div>
            {s.squelch === "level" && (
              <input
                type="range"
                min={METER_LO}
                max={METER_HI}
                step={1}
                value={s.squelchDb}
                aria-label={tr("Squelch threshold")}
                aria-valuetext={`${s.squelchDb} dB`}
                onChange={(e) => store.tune({ settings: { ...s, squelchDb: Number(e.target.value) } })}
              />
            )}
            <span className="rx-level">{level === null ? "…" : `${level.toFixed(0)} dB`}</span>
          </div>
        )}

        <label className="rx-volume">
          <Volume2 size={16} aria-hidden="true" />
          <span className="sr-only">{tr("Volume")}</span>
          <input type="range" min={0} max={1} step={0.05} value={snap.volume} onChange={(e) => store.setVolume(Number(e.target.value))} />
        </label>

        <button className="btn rx-stop" onClick={() => void store.endListening()}>
          <Square className="icon" size={14} aria-hidden="true" /> {tr("Stop listening")}
        </button>
      </div>
    </section>
  );
}

/** Listening to a DAB ensemble: the station and what is on, the ensemble's other stations to switch to (no
 *  retuning), how the signal is doing. */
function DabReceiver({ l, volume }: { l: Listening; volume: number }) {
  const st = l.dab ?? null;
  const stations = audioServices(st?.services ?? []);
  const sid = l.settings.dabSid ?? st?.sid ?? null;
  const station = st?.services.find((x) => x.sid === sid) ?? null;
  const block = dabBlock(l.freqHz);
  const playing = !!(l.live && st?.synced && st.decoding && st.codec);
  const name = station?.label ?? (sid ? `SId ${sid}` : null);
  const state = !l.live || !st ? tr("Tuning…") : !st.synced ? tr("Looking for the DAB signal…") : !st.decoding ? tr("Reading the station list…") : !st.codec ? tr("Waiting for the audio…") : null;
  const where = [st?.ensemble ?? tr("DAB ensemble"), block && tr("block {block}", { block }), formatFreq(l.freqHz, 3)].filter(Boolean).join(" · ");
  return (
    <section className="receiver" aria-label={tr("Receiver")}>
      <div className="rx-head">
        <span className={`lamp${playing ? " on" : ""}`} aria-hidden="true" />
        <Headphones className="icon" size={16} aria-hidden="true" />
        <span className="rx-state">{where}</span>
        {st?.label && <span className="rx-rt">{st.label}</span>}
      </div>

      <div className="rx-dab" aria-live="polite">
        <span className="rx-station">{name ?? tr("DAB radio")}</span>
        <span className="rx-dab-facts">
          {state ??
            [
              st?.codec && codecText(st.codec, station?.bitrate_kbps),
              st && tr("reception {pct} %", { pct: Math.round(st.fic_quality * 100) }),
              st && st.audio.lost > 0 && tr("{lost} of {total} lost", { lost: st.audio.lost, total: st.audio.ok + st.audio.lost }),
            ]
              .filter(Boolean)
              .join(" · ")}
        </span>
        {l.dabError && <span className="rx-dab-facts warn">{tr("The browser can't decode this audio: {error}", { error: l.dabError })}</span>}
      </div>

      <div className="rx-controls">
        {stations.length > 1 && (
          <select
            className="btn rx-pick"
            aria-label={tr("Station")}
            value={sid ?? ""}
            onChange={(e) => store.tune({ settings: { ...l.settings, dabSid: e.target.value } })}
          >
            {stations.map((x) => (
              <option key={x.sid} value={x.sid}>
                {x.label ?? `SId ${x.sid}`}
              </option>
            ))}
          </select>
        )}

        <label className="rx-volume">
          <Volume2 size={16} aria-hidden="true" />
          <span className="sr-only">{tr("Volume")}</span>
          <input type="range" min={0} max={1} step={0.05} value={volume} onChange={(e) => store.setVolume(Number(e.target.value))} />
        </label>

        <button className="btn rx-stop" onClick={() => void store.endListening()}>
          <Square className="icon" size={14} aria-hidden="true" /> {tr("Stop listening")}
        </button>
      </div>
    </section>
  );
}

function closestPlace(step: number): number {
  return PLACES.reduce((best, p) => (Math.abs(Math.log10(p / step)) < Math.abs(Math.log10(best / step)) ? p : best), 1e3);
}

/** The frequency as digits: the wheel over a digit, or the arrows, tune by that digit's place. */
function Dial({ hz, place, onPlace, onStep }: { hz: number; place: number; onPlace: (p: number) => void; onStep: (dir: number, by?: number) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const wheel = useRef<(e: WheelEvent) => void>(() => {});
  wheel.current = (e: WheelEvent) => {
    const t = (e.target as HTMLElement).closest<HTMLElement>("[data-place]");
    if (!t) return;
    e.preventDefault();
    const p = Number(t.dataset.place);
    onPlace(p);
    onStep(e.deltaY < 0 ? 1 : -1, p);
  };
  // React's wheel listener is passive: preventDefault (keep the page still) needs a native one
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const h = (e: WheelEvent) => wheel.current(e);
    el.addEventListener("wheel", h, { passive: false });
    return () => el.removeEventListener("wheel", h);
  }, []);

  const digits = String(Math.round(hz)).padStart(10, "0");
  const lead = digits.search(/[1-9]/);
  const mhz = num(hz / 1e6, 6);
  // the decimal separator between the MHz and kHz digits, as the language writes it
  const sep = num(1.5, 1).replace(/\d/g, "");
  return (
    <div
      ref={ref}
      className="dial"
      role="spinbutton"
      tabIndex={0}
      aria-label={tr("Frequency")}
      aria-valuenow={hz}
      aria-valuemin={MIN_HZ}
      aria-valuemax={MAX_HZ}
      aria-valuetext={tr("{freq} MHz, step {step}", { freq: mhz, step: formatStep(place) })}
      onKeyDown={(e) => {
        const i = PLACES.indexOf(place);
        if (e.key === "ArrowUp") onStep(1);
        else if (e.key === "ArrowDown") onStep(-1);
        else if (e.key === "PageUp") onStep(10);
        else if (e.key === "PageDown") onStep(-10);
        else if (e.key === "ArrowLeft" && i > 0) onPlace(PLACES[i - 1]);
        else if (e.key === "ArrowRight" && i < PLACES.length - 1) onPlace(PLACES[i + 1]);
        else return;
        e.preventDefault();
      }}
    >
      {PLACES.map((p, i) => (
        <span key={p} className="dgroup">
          <span
            data-place={p}
            className={`d${i < lead && i < 3 ? " lead" : ""}${p === place ? " active" : ""}`}
            onClick={() => onPlace(p)}
          >
            {digits[i]}
          </span>
          {p === 1e6 && <span className="sep">{sep}</span>}
          {(p === 1e9 || p === 1e3) && <span className="gap" />}
        </span>
      ))}
      <span className="unit">MHz</span>
    </div>
  );
}

function FreqInput({ hz, onDone }: { hz: number; onDone: (hz: number | null) => void }) {
  const [text, setText] = useState((hz / 1e6).toLocaleString(locale(), { maximumFractionDigits: 6, useGrouping: false }));
  const done = useRef(false);
  const finish = (v: number | null) => {
    if (done.current) return;
    done.current = true;
    onDone(v);
  };
  const parse = (t: string): number | null => {
    const v = Number(t.replace(/\s/g, "").replace(",", "."));
    return Number.isFinite(v) && v > 0 ? Math.round(v * 1e6) : null;
  };
  return (
    <form
      className="dial-input"
      onSubmit={(e) => {
        e.preventDefault();
        finish(parse(text));
      }}
    >
      <input
        autoFocus
        onFocus={(e) => e.target.select()}
        inputMode="decimal"
        aria-label={tr("Frequency in MHz")}
        value={text}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && finish(null)}
        onBlur={() => finish(parse(text))}
      />
      <span className="unit">MHz</span>
    </form>
  );
}
