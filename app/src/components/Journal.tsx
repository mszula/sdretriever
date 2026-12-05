import {
  Bell,
  BellOff,
  BellRing,
  EyeOff,
  Play,
  Plane,
  PhoneCall,
  RadioTower,
  ScanSearch,
  Sparkles,
  Square,
  Star,
  Thermometer,
  Wind,
  type LucideIcon,
} from "lucide-react";
// The journal: what happened, newest first, a day at a time. A line about a signal that is on the air now opens
// its card.
import { formatFreq } from "../bands.ts";
import { FAMILIES, type Family } from "../classes.ts";
import { clock, longDate, tr, trn } from "../i18n.ts";
import type { Flag, JournalEvent } from "../inventory.ts";
import type { Entry, Selection } from "../signals.ts";
import { store, useStore } from "../store.ts";

type Props = { entries: Entry[]; onSelect: (s: Selection) => void };

const FLAG_ON: Record<Flag, (name: string) => string> = {
  star: (name) => tr("Interesting: {name}", { name }),
  watch: (name) => tr("Watching: {name}", { name }),
  hide: (name) => tr("Hidden: {name}", { name }),
};
const FLAG_OFF: Record<Flag, (name: string) => string> = {
  star: (name) => tr("No longer interesting: {name}", { name }),
  watch: (name) => tr("Stopped watching: {name}", { name }),
  hide: (name) => tr("Back on the list: {name}", { name }),
};

/** One line of the journal in words. */
export function journalText(ev: JournalEvent): string {
  const at = ev.freq !== undefined ? ` (${formatFreq(ev.freq, ev.freq >= 1e9 ? 4 : 3)})` : "";
  const name = `${ev.name ?? tr("signal")}${at}`;
  switch (ev.kind) {
    case "session_start":
      return ev.detail ? tr("Scan started ({detail})", { detail: ev.detail }) : tr("Scan started");
    case "session_end": {
      const minutes = ev.count ?? 0;
      return minutes ? trn(minutes, "Scan ended after {n} minute", "Scan ended after {n} minutes") : tr("Scan ended");
    }
    case "new":
      return tr("New signal: {name}", { name });
    case "new_many": {
      const n = ev.count ?? 0;
      return trn(n, "{n} new signal in the first sweep", "{n} new signals in the first sweep");
    }
    case "identified":
      return tr("Identified: {name}", { name });
    case "flag":
      return (ev.on ? FLAG_ON : FLAG_OFF)[ev.flag ?? "star"](name);
    case "appeared":
      return tr("Heard again: {name}", { name });
    case "gone":
      return tr("Went silent: {name}", { name });
    case "device":
      return tr("New device: {name}", { name });
    case "sonde":
      return tr("Radiosonde {name}", { name });
    case "call":
      return tr("DMR call: {name}", { name });
    case "station":
      return ev.detail
        ? tr("New APRS station: {name} ({detail})", { name: ev.name ?? "", detail: ev.detail })
        : tr("New APRS station: {name}", { name: ev.name ?? "" });
    case "aircraft": {
      if (ev.detail?.startsWith("VDL2: ")) return tr("Aircraft on VDL2: {name}", { name: ev.detail.slice(6) });
      const n = ev.count ?? 0;
      return ev.detail
        ? trn(n, "Aircraft tracking, {n} aircraft ({detail})", "Aircraft tracking, {n} aircraft ({detail})", { detail: ev.detail })
        : trn(n, "Aircraft tracking, {n} aircraft", "Aircraft tracking, {n} aircraft");
    }
  }
}

const KIND_ICONS: Record<JournalEvent["kind"], LucideIcon> = {
  session_start: Play,
  session_end: Square,
  new: Sparkles,
  new_many: Sparkles,
  identified: ScanSearch,
  flag: Star,
  appeared: BellRing,
  gone: BellOff,
  aircraft: Plane,
  device: Thermometer,
  station: RadioTower,
  call: PhoneCall,
  sonde: Wind,
};

export function iconOf(ev: JournalEvent): LucideIcon {
  if (ev.kind === "flag") return ev.flag === "watch" ? Bell : ev.flag === "hide" ? EyeOff : Star;
  return KIND_ICONS[ev.kind];
}

function day(t: number): string {
  const d = new Date(t);
  const today = new Date();
  const yesterday = new Date(Date.now() - 86_400_000);
  if (d.toDateString() === today.toDateString()) return tr("Today");
  if (d.toDateString() === yesterday.toDateString()) return tr("Yesterday");
  return longDate(t);
}

export function Journal({ entries, onSelect }: Props) {
  useStore();
  const events = store.journal;
  if (!events.length) {
    return (
      <p className="note">{tr("Empty. Start a scan to log new signals and identifications here.")}</p>
    );
  }
  const days: { label: string; items: JournalEvent[] }[] = [];
  for (const ev of events) {
    const label = day(ev.at);
    if (days.at(-1)?.label !== label) days.push({ label, items: [] });
    days.at(-1)!.items.push(ev);
  }
  // a line about a signal on the air now opens its card
  const live = (ev: JournalEvent) => entries.find((e) => e.emitter?.id !== undefined && e.emitter.id === ev.emitterId);
  return (
    <div className="journal">
      {days.map((d) => (
        <section key={d.label} aria-label={d.label}>
          <h3>{d.label}</h3>
          <ol>
            {d.items.map((ev) => {
              const e = live(ev);
              const family = (ev.family && ev.family in FAMILIES ? ev.family : null) as Family | null;
              const body = (
                <>
                  <time dateTime={new Date(ev.at).toISOString()}>{clock(ev.at)}</time>
                  {(() => {
                    const Icon = iconOf(ev);
                    return <Icon className="icon" size={15} style={{ color: family ? FAMILIES[family].color : "var(--ink-3)" }} aria-hidden="true" />;
                  })()}
                  <span className="what">{journalText(ev)}</span>
                </>
              );
              return (
                <li key={ev.id ?? ev.at} className={`ev ${ev.kind}`}>
                  {e ? (
                    <button onClick={() => onSelect({ radio: e.radio, freq: e.s.freq })}>{body}</button>
                  ) : (
                    <div>{body}</div>
                  )}
                </li>
              );
            })}
          </ol>
        </section>
      ))}
    </div>
  );
}
