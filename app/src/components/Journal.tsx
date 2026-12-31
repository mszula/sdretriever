// The journal: what happened, newest first, a day at a time. A line about a signal that is on the air now opens
// its card.
import { formatFreq } from "../bands.ts";
import { FAMILIES, type Family } from "../classes.ts";
import { clock, longDate, tr, trn } from "../i18n.ts";
import { inkOf, signatureOf, type SignatureKind } from "../inks.ts";
import type { Flag, JournalEvent } from "../inventory.ts";
import type { Entry } from "../signals.ts";
import { titleOf } from "../sonde.ts";
import { store, useStore } from "../store.ts";
import { HoursSection } from "./Hours.tsx";
import { openCard } from "./parts.tsx";
import { Signature } from "./Signature.tsx";
import { Empty, Icon, PageHead, type IconName } from "./ui.tsx";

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
function journalText(ev: JournalEvent): string {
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
      return titleOf(name);
    case "call":
      return tr("Radio call: {name}", { name });
    case "station":
      return ev.detail
        ? tr("New APRS station: {name} ({detail})", { name: ev.name ?? "", detail: ev.detail })
        : tr("New APRS station: {name}", { name: ev.name ?? "" });
    case "alert":
      return ev.name ?? "";
    case "beacon":
      return tr("Distress beacon: {name} ({detail})", { name, detail: ev.detail ?? "" });
    case "ship":
      return tr("New ship: {name} ({detail})", { name, detail: ev.detail ?? "" });
    case "aircraft": {
      if (ev.detail?.startsWith("VDL2: ")) return tr("Aircraft on VDL2: {name}", { name: ev.detail.slice(6) });
      if (ev.detail?.startsWith("ACARS: ")) return tr("Aircraft on ACARS: {name}", { name: ev.detail.slice(7) });
      if (ev.detail?.startsWith("HFDL: ")) return tr("Aircraft on HFDL: {name}", { name: ev.detail.slice(6) });
      if (ev.detail?.startsWith("Aero: ")) return tr("Aircraft on Inmarsat Aero: {name}", { name: ev.detail.slice(6) });
      const n = ev.count ?? 0;
      return ev.detail
        ? trn(n, "Aircraft tracking, {n} aircraft ({detail})", "Aircraft tracking, {n} aircraft ({detail})", { detail: ev.detail })
        : trn(n, "Aircraft tracking, {n} aircraft", "Aircraft tracking, {n} aircraft");
    }
  }
}

/** What an event was about, when only its kind says so. */
const KIND_SIGNATURE: Partial<Record<JournalEvent["kind"], SignatureKind>> = { aircraft: "adsb", device: "sensor", station: "am", call: "dmr", sonde: "sonde", ship: "vdl2", beacon: "vdl2" };
const KIND_ICON: Partial<Record<JournalEvent["kind"], IconName>> = { session_start: "play", session_end: "stop", alert: "bell" };
const FLAG_ICON: Record<Flag, IconName> = { star: "star", watch: "bell", hide: "hide" };

/** One event: when, a sign of what kind of signal it was about, and what happened. */
export function JournalLine({ ev, entry }: { ev: JournalEvent; entry?: Entry }) {
  const family = ev.family && ev.family in FAMILIES ? (ev.family as Family) : undefined;
  const mhz = ev.freq !== undefined ? ev.freq / 1e6 : undefined;
  const own = KIND_SIGNATURE[ev.kind];
  const icon = ev.kind === "flag" ? FLAG_ICON[ev.flag ?? "star"] : KIND_ICON[ev.kind];
  const ink = own === "adsb" || own === "sonde" ? "air" : own === "sensor" ? "data" : own ? "voice" : family && inkOf(family, undefined, mhz);
  return (
    <li>
      <time dateTime={new Date(ev.at).toISOString()}>{clock(ev.at)}</time>
      {icon ? <Icon name={icon} /> : <Signature kind={own ?? signatureOf(undefined, family)} ink={ink} size={18} />}
      {entry ? (
        <button type="button" className="line-link" onClick={() => openCard(entry)}>
          {journalText(ev)}
        </button>
      ) : (
        <span>{journalText(ev)}</span>
      )}
    </li>
  );
}

function day(t: number): string {
  const d = new Date(t);
  const today = new Date();
  const yesterday = new Date(Date.now() - 86_400_000);
  if (d.toDateString() === today.toDateString()) return tr("Today");
  if (d.toDateString() === yesterday.toDateString()) return tr("Yesterday");
  return longDate(t);
}

export function Journal({ entries }: { entries: Entry[] }) {
  useStore();
  const events = store.journal;
  const days: { label: string; items: JournalEvent[] }[] = [];
  for (const ev of events) {
    const label = day(ev.at);
    if (days.at(-1)?.label !== label) days.push({ label, items: [] });
    days.at(-1)!.items.push(ev);
  }
  // a line about a signal on the air now opens its card
  const live = (ev: JournalEvent) => entries.find((e) => e.emitter?.id !== undefined && e.emitter.id === ev.emitterId);
  return (
    <div className="narrow">
      <PageHead title={tr("Journal")} sub={tr("What happened on the air, newest first.")} />
      <HoursSection entries={entries} />
      {!events.length && <Empty kind="unknown" title={tr("Nothing written yet")}>{tr("Start a scan to log new signals and identifications here.")}</Empty>}
      {days.map((d) => (
        <section key={d.label} className="day" aria-label={d.label}>
          <h2 className="t-heading">{d.label}</h2>
          <ol className="journal">
            {d.items.map((ev) => (
              <JournalLine key={ev.id ?? ev.at} ev={ev} entry={live(ev)} />
            ))}
          </ol>
        </section>
      ))}
    </div>
  );
}
