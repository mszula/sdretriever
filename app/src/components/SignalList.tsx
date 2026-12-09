import { EyeOff, Star } from "lucide-react";
import { useState } from "react";

import { formatFreq, formatWidth } from "../bands.ts";
import { categoryLabel } from "../ble.ts";
import { FAMILIES, classLabel, type Family } from "../classes.ts";
import { ago, tr, trn } from "../i18n.ts";
import { findEntry, kindShort, shownFreq, type Entry, type Selection } from "../signals.ts";
import type { BleReport } from "../radio/protocol.ts";
import { ismFacts, ismIdentity, ismModel } from "../ism.ts";
import { country } from "../tetra.ts";
import { FAMILY_ICONS, StateIcon, type RecognitionState } from "../icons.tsx";
import { activityOf } from "../activity.ts";
import { MIN_SWEEPS, radioLabel, softwareSweep, store, useStore, type RadioState, type Unchecked } from "../store.ts";

type Props = {
  entries: Entry[];
  selection: Selection;
  onSelect: (s: Selection) => void;
  showSpurs: boolean;
  onShowSpurs: (v: boolean) => void;
  scanning: boolean;
  radios: RadioState[];
  onFingerprint: () => void;
  /** What to say when nothing is on the list; null: say nothing (the page says it already). */
  empty?: string | null;
};

const ORDER = Object.keys(FAMILIES) as Family[];

/** Why a row stays unchecked, when it is not just waiting its turn. */
const UNCHECKED: Record<Unchecked, string | null> = {
  queued: null,
  get weak() {
    return tr("too weak to check");
  },
  get brief() {
    return tr("heard only for a moment");
  },
  get wide() {
    return tr("too wide for the radio to record");
  },
};
const PER_GROUP = 8;

export function SignalList(props: Props) {
  const { entries, selection, onSelect, showSpurs, onShowSpurs, scanning, radios, onFingerprint, empty } = props;
  const [open, setOpen] = useState<Set<Family>>(new Set());
  const [showHidden, setShowHidden] = useState(false);
  const spurs = entries.filter((e) => e.spur).length;
  const hidden = entries.filter((e) => e.emitter?.hidden).length;
  const shown = entries.filter((e) => (showSpurs || !e.spur) && (showHidden || !e.emitter?.hidden));
  const selected = findEntry(entries, selection);
  const flagged = (e: Entry) => (e.emitter?.starred || e.emitter?.watched ? 1 : 0);
  const groups = ORDER.map((f) => ({
    family: f,
    // what the user marked comes first, then the strongest
    items: shown.filter((e) => e.family === f).sort((a, b) => flagged(b) - flagged(a) || b.s.peak_db - a.s.peak_db),
  })).filter((g) => g.items.length);
  const fresh = shown.filter((e) => e.isNew && !e.spur).length;
  const known = shown.filter((e) => e.identity).length;
  // what recognition gets to: the recognised and those waiting their turn (not the too weak, brief or wide)
  const checkable = shown.filter((e) => e.identity || store.uncheckedWhy(e.s, e.radio) === "queued").length;
  const snap = useStore();
  const rec = snap.recognition;
  const stateOf = (e: Entry): RecognitionState => {
    // a target is keyed by its emitter, or by frequency when it had none yet when it was planned
    const keys = [e.emitter?.id !== undefined ? `e${e.emitter.id}` : "", `f${Math.round(e.s.freq / 1e3)}`].filter(Boolean);
    const has = (list: string[]) => keys.some((k) => list.includes(k));
    if (has(rec.capturing) || has(rec.analyzing)) return "now";
    if (has(rec.waiting)) return "waiting";
    return e.identity ? "done" : "never";
  };
  const now = shown.find((e) => stateOf(e) === "now");
  const hackrf = radios.find((r) => r.kind === "hackrf");
  const warming = scanning && hackrf && hackrf.status === "scanning" && hackrf.sweeps < MIN_SWEEPS.hackrf;
  // a software sweep's first pass takes up to a minute: its progress, so the empty list does not look stuck
  const firstPass = scanning && !warming ? radios.find((r) => softwareSweep(r.kind) && r.status === "scanning" && r.sweeps === 0) : undefined;

  return (
    <section aria-labelledby="around-title">
      <div className="pane-title">
        <h2 id="around-title" className="sr-only">
          {tr("Signals")}
        </h2>
        {fresh > 0 && <span className="count">{trn(fresh, "{n} new in this scan", "{n} new in this scan")}</span>}
        <span className="spacer" />
        {hidden > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showHidden} onChange={(e) => setShowHidden(e.target.checked)} />
            {tr("Show hidden ({n})", { n: hidden })}
          </label>
        )}
        {spurs > 0 && (
          <label className="toggle">
            <input type="checkbox" checked={showSpurs} onChange={(e) => onShowSpurs(e.target.checked)} />
            {tr("Show HackRF interference ({n})", { n: spurs })}
          </label>
        )}
      </div>

      {warming && hackrf && (
        <Progress
          value={hackrf.sweeps}
          max={MIN_SWEEPS.hackrf}
          label={tr("First look at the band, sweep {done} of {target}.", { done: hackrf.sweeps, target: MIN_SWEEPS.hackrf })}
        />
      )}
      {firstPass && <Progress value={Math.round(firstPass.progress * 100)} max={100} label={`${firstPass.name}: ${activityOf(snap, firstPass).text}`} />}
      {!warming && !firstPass && checkable > 0 && rec.enabled && known < checkable && (
        <Progress
          value={known}
          max={checkable}
          label={
            radios.length > 0 && radios.every((r) => store.busyWith(r.id) !== null)
              ? tr("Recognised {known} of {total}. The rest waits until you free the radio.", { known, total: checkable })
              : [
                  tr("Recognised {known} of {total}.", { known, total: checkable }),
                  now && tr("Now {freq}.", { freq: formatFreq(shownFreq(now), shownFreq(now) >= 1e9 ? 4 : 3) }),
                  rec.waiting.length > 0 && tr("{n} in the queue.", { n: rec.waiting.length }),
                ]
                  .filter(Boolean)
                  .join(" ")
          }
        />
      )}

      {shown.length > 40 && radios.some((r) => r.kind === "hackrf" && r.grid && !r.fingerprint && !r.recording) && (
        <p className="hint">
          {tr("Some of these are interference from the HackRF itself. Record its fingerprint (15 seconds without the antenna) and they go away.")}{" "}
          <button className="btn" onClick={onFingerprint}>
            {tr("Record fingerprint")}
          </button>
        </p>
      )}

      {shown.length === 0 && !warming && !firstPass && empty !== null && (
        <p className="note empty">
          {empty ??
            (scanning
              ? radios.some((r) => r.kind === "hackrf")
                ? tr("The first signals show up after a dozen seconds or so.")
                : tr("First look at the band: the signals show up after the first sweep, then each is recognised in turn.")
              : radios.length > 0
                ? tr("Start the scan and everything on the air nearby shows up here.")
                : tr("Connect a HackRF or an RTL-SDR to start."))}
        </p>
      )}

      {groups.map((g) => {
        const expanded = open.has(g.family);
        const visible = expanded ? g.items : g.items.filter((e, i) => i < PER_GROUP || e === selected);
        const toggle = () => {
          const next = new Set(open);
          if (expanded) next.delete(g.family);
          else next.add(g.family);
          setOpen(next);
        };
        return (
          <div className="group" key={g.family}>
            <h3>
              {(() => {
                const Icon = FAMILY_ICONS[g.family];
                return <Icon className="icon" size={16} style={{ color: FAMILIES[g.family].color }} aria-hidden="true" />;
              })()}
              {FAMILIES[g.family].label}
              <span className="n">{g.items.length}</span>
            </h3>
            {visible.map((e) => (
              <SignalRow key={e.key} e={e} active={e === selected} onSelect={onSelect} state={stateOf(e)} />
            ))}
            {g.items.length > PER_GROUP && (
              <button className="more" aria-expanded={expanded} onClick={toggle}>
                {expanded ? tr("Show only the strongest") : tr("Show all ({n})", { n: g.items.length })}
              </button>
            )}
          </div>
        );
      })}
    </section>
  );
}

function Progress({ value, max, label }: { value: number; max: number; label: string }) {
  return (
    <div className="progress">
      <div className="track" role="progressbar" aria-valuemin={0} aria-valuemax={max} aria-valuenow={value} aria-label={label}>
        <span style={{ width: `${Math.min(100, (value / Math.max(1, max)) * 100)}%` }} />
      </div>
      <span className="label">{label}</span>
    </div>
  );
}

function SignalRow({ e, active, onSelect, state }: { e: Entry; active: boolean; onSelect: (s: Selection) => void; state: RecognitionState }) {
  const s = e.s;
  const strength = Math.max(4, Math.min(100, (s.peak_db / 50) * 100));
  const name = e.emitter?.label || (e.identity ? classLabel(e.identity, e.rds) : null);
  return (
    <button
      className={`signal${e.spur ? " spur" : ""}`}
      aria-pressed={active}
      onClick={() => onSelect({ radio: e.radio, freq: s.freq })}
    >
      <span className="bar" style={{ background: e.color }} />
      <span className="state" title={state === "now" ? tr("Recognising") : state === "waiting" ? tr("Waiting to be recognised") : undefined}>
        <StateIcon state={state} family={e.family} color={e.color} />
      </span>
      <span className="what">
        <div className="name">
          {e.emitter?.starred && <Star className="icon mark" size={14} aria-label={tr("marked as interesting")} />}
          {e.emitter?.hidden && <EyeOff className="icon muted" size={14} aria-label={tr("hidden")} />}
          {name ?? <span className="pending">{e.hint ? `${e.hint.label}?` : tr("Not checked")}</span>}
          {e.emitter?.watched && <span className="watch">{tr("watched")}</span>}
          {e.isNew && !e.spur && <span className="new">{tr("new")}</span>}
        </div>
        <div className="sub">
          {e.rds?.rt
            ? e.rds.rt
            : e.identity?.ism?.devices.length
              ? e.identity.ism.devices.length === 1
                ? [ismIdentity(e.identity.ism.devices[0].message), ...ismFacts(e.identity.ism.devices[0].message).slice(0, 3)].filter(Boolean).join(", ")
                : e.identity.ism.devices.map((d) => [ismModel(d.message), ismIdentity(d.message)].filter(Boolean).join(" ")).join(", ")
              : e.identity?.dect
              ? e.identity.dect.bases.map((b) => `RFPI ${b.rfpi}`).join(", ")
              : e.identity?.tetra
              ? [
                  country(e.identity.tetra.mcc),
                  tr("colour {n}", { n: e.identity.tetra.colour }),
                  e.identity.tetra.sysinfo && tr("area {n}", { n: e.identity.tetra.sysinfo.location_area }),
                ]
                  .filter(Boolean)
                  .join(", ")
              : e.identity?.adsb
              ? e.identity.adsb.aircraft.map((a) => a.callsign || a.icao).join(", ")
              : e.identity?.ble
              ? bleSummary(e.identity.ble)
              : e.identity?.lte?.cell?.sib1
              ? `TAC ${e.identity.lte.cell.sib1.tac}, eNodeB ${e.identity.lte.cell.sib1.enb_id}-${e.identity.lte.cell.sib1.local_cell}, PCI ${e.identity.lte.cell.pci}`
              : e.identity?.lte?.cells.length
              ? `PCI ${e.identity.lte.cells.map((c) => c.pci).join(", ")}${e.identity.lte.earfcn !== null ? `, EARFCN ${e.identity.lte.earfcn}` : ""}`
              : [formatWidth(s.freq_hi - s.freq_lo), kindShort(s), !e.identity && UNCHECKED[store.uncheckedWhy(s, e.radio)]].filter(Boolean).join(", ")}
          {e.radio !== "hackrf" && `, ${radioLabel(e.radio)}`}
          {e.heardAt !== undefined && `, ${tr("found {when}", { when: ago(e.heardAt) })}`}
        </div>
      </span>
      <span className="freq">{formatFreq(shownFreq(e), shownFreq(e) >= 1e9 ? 4 : 3)}</span>
      <span className="strength" title={tr("Strength above the noise")}>
        <span className="track">
          <span className="fill" style={{ display: "block", width: `${strength}%`, background: e.color }} />
        </span>
        <span>+{s.peak_db.toFixed(0)} dB</span>
      </span>
    </button>
  );
}

/** "AirPlay, iPhone/iPad/Mac ×2, Find My": the kinds of devices heard, most frequent first. */
function bleSummary(ble: BleReport): string {
  const n = new Map<string, number>();
  for (const d of ble.devices) n.set(d.category, (n.get(d.category) ?? 0) + 1);
  return [...n]
    .sort((a, b) => b[1] - a[1])
    .map(([k, c]) => `${categoryLabel(k)}${c > 1 ? ` ×${c}` : ""}`)
    .join(", ");
}
