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
import type { JournalEvent } from "../inventory.ts";
import type { Entry, Selection } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { count } from "../words.ts";

type Props = { entries: Entry[]; onSelect: (s: Selection) => void };

const FLAG_ON: Record<string, string> = {
  star: "Oznaczony jako ciekawy",
  watch: "Obserwujesz",
  hide: "Ukryty z listy",
};
const FLAG_OFF: Record<string, string> = {
  star: "Bez oznaczenia",
  watch: "Już nie obserwujesz",
  hide: "Z powrotem na liście",
};

function text(ev: JournalEvent): string {
  const what = ev.name ?? "sygnał";
  const at = ev.freq !== undefined ? ` (${formatFreq(ev.freq, ev.freq >= 1e9 ? 4 : 3)})` : "";
  switch (ev.kind) {
    case "session_start":
      return `Start skanu: ${ev.detail ?? ""}`;
    case "session_end":
      return `Koniec skanu${ev.count ? ` po ${count(ev.count, "minucie", "minutach", "minutach")}` : ""}`;
    case "new":
      return `Nowy sygnał: ${what}${at}`;
    case "new_many":
      return `${count(ev.count ?? 0, "nowy sygnał", "nowe sygnały", "nowych sygnałów")} naraz (pierwszy przegląd pasma)`;
    case "identified":
      return `Rozpoznany: ${what}${at}`;
    case "flag":
      return `${(ev.on ? FLAG_ON : FLAG_OFF)[ev.flag ?? "star"]}: ${what}${at}`;
    case "appeared":
      return `Pojawił się obserwowany: ${what}${at}`;
    case "gone":
      return `Ucichł obserwowany: ${what}${at}`;
    case "device":
      return `Nowe urządzenie: ${what}${at}`;
    case "sonde":
      return `Radiosonda ${ev.name}${at}`;
    case "call":
      return `Rozmowa DMR: ${ev.name}${at}`;
    case "station":
      return `Nowa stacja APRS: ${ev.name}${ev.detail ? ` (${ev.detail})` : ""}`;
    case "aircraft":
      if (ev.detail?.startsWith("VDL2: ")) return `Samolot w VDL2: ${ev.detail.slice(6)}`;
      return `Śledzenie samolotów: ${count(ev.count ?? 0, "samolot", "samoloty", "samolotów")}${ev.detail ? ` (${ev.detail})` : ""}`;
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

function iconOf(ev: JournalEvent): LucideIcon {
  if (ev.kind === "flag") return ev.flag === "watch" ? Bell : ev.flag === "hide" ? EyeOff : Star;
  return KIND_ICONS[ev.kind];
}

function day(t: number): string {
  const d = new Date(t);
  const today = new Date();
  const yesterday = new Date(Date.now() - 86_400_000);
  if (d.toDateString() === today.toDateString()) return "Dziś";
  if (d.toDateString() === yesterday.toDateString()) return "Wczoraj";
  return d.toLocaleDateString("pl-PL", { weekday: "long", day: "numeric", month: "long" });
}

export function Journal({ entries, onSelect }: Props) {
  useStore();
  const events = store.journal;
  if (!events.length) {
    return (
      <p className="note">
        Dziennik zapisze, co się dzieje w eterze: nowe sygnały, rozpoznania, Twoje oznaczenia i powroty obserwowanych
        nadajników. Zacznij skan, a pierwsze wpisy pojawią się po kilkunastu sekundach.
      </p>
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
                  <time dateTime={new Date(ev.at).toISOString()}>
                    {new Date(ev.at).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" })}
                  </time>
                  {(() => {
                    const Icon = iconOf(ev);
                    return <Icon className="icon" size={15} style={{ color: family ? FAMILIES[family].color : "var(--ink-3)" }} aria-hidden="true" />;
                  })()}
                  <span className="what">{text(ev)}</span>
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
