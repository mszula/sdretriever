// Every signal of a page as a row, by family: what the user marked first, then the strongest.
import { useState } from "react";

import { activityOf } from "../activity.ts";
import { FAMILIES, type Family } from "../classes.ts";
import { tr, trn } from "../i18n.ts";
import { entryFacts, entryInk, entryName, entrySignature, freqText } from "../names.ts";
import { RADIOS } from "../radio/radios.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { NoUsb } from "./NoUsb.tsx";
import { Rows, type Row } from "./parts.tsx";
import { Button, Icon, LinkButton, Notice, Progress, Switch, Tag } from "./ui.tsx";

type Props = {
  entries: Entry[];
  selected?: Entry;
  showSpurs: boolean;
  onShowSpurs: (v: boolean) => void;
  onFingerprint: () => void;
  /** Say so when nothing is on the list (false: the page says it already). */
  empty?: boolean;
};

const ORDER = Object.keys(FAMILIES) as Family[];
const PER_GROUP = 8;

export function SignalList({ entries, selected, showSpurs, onShowSpurs, onFingerprint, empty = true }: Props) {
  const snap = useStore();
  const [open, setOpen] = useState<Set<Family>>(new Set());
  const [showHidden, setShowHidden] = useState(false);
  const spurs = entries.filter((e) => e.spur).length;
  const hidden = entries.filter((e) => e.emitter?.hidden).length;
  const shown = entries.filter((e) => (showSpurs || !e.spur) && (showHidden || !e.emitter?.hidden));
  const flagged = (e: Entry) => (e.emitter?.starred || e.emitter?.watched ? 1 : 0);
  const groups = ORDER.map((f) => ({
    family: f,
    items: shown.filter((e) => e.family === f).sort((a, b) => flagged(b) - flagged(a) || b.s.peak_db - a.s.peak_db),
  })).filter((g) => g.items.length);
  const fresh = shown.filter((e) => e.isNew && !e.spur).length;

  const rec = snap.recognition;
  const stateOf = (e: Entry): "now" | "waiting" | null => {
    // a target is keyed by its emitter, or by frequency when it had none yet when it was planned
    const keys = [e.emitter?.id !== undefined ? `e${e.emitter.id}` : "", `f${Math.round(e.s.freq / 1e3)}`].filter(Boolean);
    const has = (list: string[]) => keys.some((k) => list.includes(k));
    if (has(rec.capturing) || has(rec.analyzing)) return "now";
    return has(rec.waiting) ? "waiting" : null;
  };
  const rowOf = (e: Entry): Row => {
    const state = stateOf(e);
    const name = entryName(e);
    return {
      key: e.key,
      kind: entrySignature(e),
      ink: entryInk(e),
      now: state === "now",
      dim: !name || e.spur,
      name: (
        <>
          {e.emitter?.starred && <Mark name="star" label={tr("marked as interesting")} />}
          {e.emitter?.hidden && <Mark name="hide" label={tr("hidden")} />}
          {name ?? (e.hint ? `${e.hint.label}?` : tr("Not checked"))}
          {e.emitter?.watched && <Tag plain>{tr("watched")}</Tag>}
          {e.isNew && !e.spur && <Tag>{tr("new")}</Tag>}
        </>
      ),
      sub: [state === "now" ? tr("recognising") : state === "waiting" && tr("queued for recognition"), entryFacts(e)].filter(Boolean).join(", "),
      side: freqText(shownFreq(e)),
      db: e.s.peak_db,
      entry: e,
    };
  };

  return (
    <section aria-label={tr("Signals")}>
      <ScanProgress shown={shown} />
      {(fresh > 0 || hidden > 0 || spurs > 0) && (
        <div className="list-tools">
          {fresh > 0 && <span className="muted">{trn(fresh, "{n} new in this scan", "{n} new in this scan")}</span>}
          {hidden > 0 && (
            <Switch checked={showHidden} onChange={(e) => setShowHidden(e.target.checked)}>
              {tr("Show hidden ({n})", { n: hidden })}
            </Switch>
          )}
          {spurs > 0 && (
            <Switch checked={showSpurs} onChange={(e) => onShowSpurs(e.target.checked)}>
              {tr("Show interference ({n})", { n: spurs })}
            </Switch>
          )}
        </div>
      )}

      {shown.length > 40 && Object.values(snap.radios).some((r) => RADIOS[r.kind].clockSpurs && r.grid && !r.fingerprint && !r.recording) && (
        <Notice title={tr("Some of these may come from the HackRF itself")} action={<Button onClick={onFingerprint}>{tr("Record fingerprint")}</Button>}>
          {tr("Record its fingerprint, 15 seconds without the antenna, and they go away.")}
        </Notice>
      )}

      {empty && shown.length === 0 && <Nothing />}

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
          <section className="family" key={g.family}>
            <h3>
              {FAMILIES[g.family].label} <span className="n">{g.items.length}</span>
            </h3>
            <Rows items={visible.map(rowOf)} selected={selected} />
            {g.items.length > PER_GROUP && (
              <LinkButton aria-expanded={expanded} onClick={toggle}>
                {expanded ? tr("Show only the strongest") : tr("Show all ({n})", { n: g.items.length })}
              </LinkButton>
            )}
          </section>
        );
      })}
    </section>
  );
}

function Mark({ name, label }: { name: "star" | "hide"; label: string }) {
  return (
    <span className="mark-icon" role="img" aria-label={label} title={label}>
      <Icon name={name} />
    </span>
  );
}

function Nothing() {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  if (!snap.usbSupported && !snap.playback && !radios.length) return <NoUsb />;
  return (
    <p className="muted">
      {snap.scanning
        ? radios.some((r) => !RADIOS[r.kind].sweep.software)
          ? tr("The first signals show up after a dozen seconds or so.")
          : tr("First look at the band: the signals show up after the first sweep, then each is recognised in turn.")
        : snap.playback
          ? tr("Play the recording and the signals in it show up here.")
        : radios.length > 0
          ? tr("Start the scan and everything on the air nearby shows up here.")
          : tr("Connect a HackRF or an RTL-SDR to start.")}
    </p>
  );
}

/** How far the first look at the band, or recognition, has got. */
function ScanProgress({ shown }: { shown: Entry[] }) {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  const rec = snap.recognition;
  // the glass says how far the first sweeps are; an empty list says it too, so that it does not look stuck
  const fast = !shown.length && radios.find((r) => !RADIOS[r.kind].sweep.software && r.status === "scanning" && r.sweeps < RADIOS[r.kind].sweep.minSweeps);
  if (snap.scanning && fast) {
    const { minSweeps } = RADIOS[fast.kind].sweep;
    return (
      <div className="list-tools">
        <Progress value={fast.sweeps / minSweeps} label={tr("First look at the band, sweep {done} of {target}.", { done: fast.sweeps, target: minSweeps })} />
      </div>
    );
  }
  // a software sweep's first pass takes up to a minute
  const first = snap.scanning && !shown.length ? radios.find((r) => RADIOS[r.kind].sweep.software && r.status === "scanning" && r.sweeps === 0) : undefined;
  if (first) {
    return (
      <div className="list-tools">
        <Progress value={first.progress} label={`${first.name}: ${activityOf(snap, first).text}`} />
      </div>
    );
  }
  const known = shown.filter((e) => e.identity).length;
  // what recognition gets to: the recognised and those waiting their turn (not the too weak, brief or wide)
  const checkable = shown.filter((e) => e.identity || store.uncheckedWhy(e.s, e.radio) === "queued").length;
  if (!rec.enabled || !checkable || known >= checkable) return null;
  const busy = radios.length > 0 && radios.every((r) => store.busyWith(r.id) !== null);
  return (
    <div className="list-tools">
      <Progress
        value={known / checkable}
        label={
          busy
            ? tr("Recognised {known} of {total}. The rest waits until you free the radio.", { known, total: checkable })
            : [tr("Recognised {known} of {total}.", { known, total: checkable }), rec.waiting.length > 0 && tr("{n} in the queue.", { n: rec.waiting.length })].filter(Boolean).join(" ")
        }
      />
    </div>
  );
}
