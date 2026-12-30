// When things are on the air, hour by hour: bars for one of them, a table for those that come and go.
import { useMemo, useState, type ReactNode } from "react";

import { HOUR_MS, hoursOf, rhythmOf, sharesOf, type HourShare } from "../hours.ts";
import { clock, num, tr, trn } from "../i18n.ts";
import type { Emitter } from "../inventory.ts";
import { entryInk, entryName, freqText } from "../names.ts";
import { knownEntries, shownFreq, type Entry } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { hoursVisible } from "../zwave.ts";
import { openCard } from "./parts.tsx";
import { More } from "./ui.tsx";

const LISTED = 12;
/** Hours between the times written under a chart of `n`. */
const stepOf = (n: number): number => (n > 12 ? 6 : n > 6 ? 3 : 1);
const span = (at: number): string => `${clock(at)}–${clock(at + HOUR_MS)}`;

export type HourBar = { at: number; /** Null: nobody listened. */ value: number | null; text: string };

/** Bars, one an hour. The line under them is about the bar pointed at, or the highest. `top`: a full bar. */
export function HourBars({ bars, label, top }: { bars: HourBar[]; label: string; top?: number }) {
  const [at, setAt] = useState<number | null>(null);
  const known = bars.filter((b) => b.value !== null);
  if (!known.length) return null;
  const most = known.reduce((a, b) => (b.value! > a.value! ? b : a));
  const full = top ?? Math.max(1, most.value!);
  const about = known.find((b) => b.at === at) ?? most;
  const step = stepOf(bars.length);
  return (
    <div className="hours-chart">
      <ol className="hours" aria-label={label} onPointerLeave={() => setAt(null)}>
        {bars.map((b) => (
          <li key={b.at} data-on={about.at === b.at || undefined} aria-label={`${span(b.at)}: ${b.value === null ? tr("not listening") : b.text}`} onPointerEnter={() => setAt(b.at)}>
            {b.value !== null && <i style={{ height: `${(100 * b.value) / full}%` }} />}
            {new Date(b.at).getHours() % step === 0 && <small aria-hidden>{clock(b.at)}</small>}
          </li>
        ))}
      </ol>
      <p className="t-small muted">{`${span(about.at)}: ${about.text}`}</p>
    </div>
  );
}

const shareText = (share: number): string => (share ? tr("heard {n}% of the time", { n: num(Math.max(1, share * 100)) }) : tr("silent"));

/** The hours of the current visit for one signal; null when they say nothing yet, or whether somebody is at home. */
export function rhythmFor(e: Emitter): { shares: HourShare[]; steady: boolean } | null {
  const looks = store.inventory.visit?.looks;
  if (!looks || e.visit !== store.inventory.visit?.id) return null;
  if (e.identity?.class === "zwave" && !hoursVisible((e.identity.ism?.devices ?? []).map((d) => d.message))) return null;
  const shares = sharesOf(looks, e.hours, e.freq, hoursOf(looks));
  const rhythm = rhythmOf(shares);
  return rhythm === "short" ? null : { shares, steady: rhythm === "steady" };
}

/** One signal's hours, for its card. */
export function SignalHours({ shares }: { shares: HourShare[] }) {
  return <HourBars label={tr("Hour by hour")} top={1} bars={shares.map(({ at, share }) => ({ at, value: share, text: share === null ? "" : shareText(share) }))} />;
}

type Line = { entry: Entry; shares: HourShare[] };

function Table({ lines, hours, live }: { lines: Line[]; hours: number[]; live: (e: Entry) => Entry | undefined }) {
  const [on, setOn] = useState<{ line: Line; k: number } | null>(null);
  const step = stepOf(hours.length);
  const about = on && on.line.shares[on.k];
  return (
    <div className="when" onPointerLeave={() => setOn(null)}>
      <table>
        <thead>
          <tr>
            <td />
            {hours.map((at) => (
              <th key={at} scope="col" aria-label={span(at)}>
                {new Date(at).getHours() % step === 0 && <span>{clock(at)}</span>}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {lines.map((line) => {
            const e = live(line.entry);
            const name: ReactNode = (
              <>
                {entryName(line.entry)} <small>{freqText(shownFreq(line.entry))}</small>
              </>
            );
            return (
              <tr key={line.entry.key} data-fam={entryInk(line.entry)}>
                <th scope="row">
                  {e ? (
                    <button type="button" className="line-link" onClick={() => openCard(e)}>
                      {name}
                    </button>
                  ) : (
                    <span>{name}</span>
                  )}
                </th>
                {line.shares.map(({ at, share }, k) => (
                  <td key={at} aria-label={share === null ? tr("not listening") : shareText(share)} data-on={(on?.line.entry.key === line.entry.key && on.k === k) || undefined} onPointerEnter={() => setOn({ line, k })}>
                    {share !== null && <i>{share > 0 && <b style={{ opacity: 0.25 + 0.75 * share }} />}</i>}
                  </td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
      <p className="t-small muted" aria-hidden>
        {about ? `${entryName(on.line.entry)}, ${span(about.at)}: ${about.share === null ? tr("not listening") : shareText(about.share)}` : tr("The stronger the colour, the more often it was heard.")}
      </p>
    </div>
  );
}

/** What comes and goes in the current visit; nothing until there are two hours to compare. */
export function HoursSection({ entries }: { entries: Entry[] }) {
  const snap = useStore();
  const { lines, steady, hours } = useMemo(() => {
    const hours = hoursOf(store.inventory.visit?.looks);
    let steady = 0;
    const lines: Line[] = [];
    for (const entry of hours.length > 1 ? knownEntries(store.inventory.emitters, Infinity) : []) {
      const r = entry.emitter && rhythmFor(entry.emitter);
      if (r?.steady) steady++;
      else if (r) lines.push({ entry, shares: r.shares });
    }
    return { hours, steady, lines: lines.sort((a, b) => a.entry.s.freq - b.entry.s.freq) };
  }, [snap.inventoryVersion]);
  if (!lines.length) return null;
  const live = (e: Entry) => entries.find((x) => x.emitter?.id !== undefined && x.emitter.id === e.emitter?.id);
  return (
    <section className="day" aria-label={tr("Hour by hour")}>
      <h2 className="t-heading">{tr("Hour by hour")}</h2>
      <Table lines={lines.slice(0, LISTED)} hours={hours} live={live} />
      {lines.length > LISTED && (
        <More title={trn(lines.length - LISTED, "{n} more signal", "{n} more signals")}>
          <Table lines={lines.slice(LISTED)} hours={hours} live={live} />
        </More>
      )}
      {steady > 0 && <p>{trn(steady, "{n} signal was there every hour.", "{n} signals were there every hour.")}</p>}
    </section>
  );
}
