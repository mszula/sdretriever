// "Around you": the first page. Without a radio it says what SDRetriever does and offers the demo; with one, what is on
// the air, by group, in names (stations, networks, aircraft, sensors) rather than frequencies, and what changed
// lately. The spectrum with every raw signal is a page of its own.
import { ChevronRight, History, MapPin, Play, Usb } from "lucide-react";
import { useMemo, useState } from "react";

import { activityOf } from "../activity.ts";
import { formatFreq } from "../bands.ts";
import { classLabel, FAMILIES } from "../classes.ts";
import { clock, tr, trn } from "../i18n.ts";
import { ismFacts, ismModel } from "../ism.ts";
import { operatorName } from "../plmn.ts";
import { go, href, linkTo, select } from "../router.ts";
import { NAV_SCREENS, screenOf, tvChannel, tvChannelCentre, wifiChannel, type ScreenId } from "../screens.ts";
import { knownEntries, shownFreq, type Entry } from "../signals.ts";
import { skyOf, store, useStore } from "../store.ts";
import type { Identity, SeenNetwork } from "../inventory.ts";
import type { Aircraft, IsmDevice } from "../radio/protocol.ts";
import { visitName, type Visit } from "../visits.ts";
import { ssidLabel } from "../wifi.ts";
import { ActivityStrip } from "./ActivityStrip.tsx";
import { label as aircraftLabel } from "./AircraftMap.tsx";
import { iconOf, journalText } from "./Journal.tsx";
import { PageHead } from "./PageHead.tsx";
import { screenColor } from "./Screens.tsx";

type Item = { key: string; label: string; sub?: string; entry?: Entry };
type Digest = { headline: string; items: Item[] };
/** What a visit heard besides signals. */
type Beside = { sky: (saved: Identity["adsb"]) => Aircraft[]; aprs: number; devices: IsmDevice[] };

const f = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);
const byStrength = (a: Entry, b: Entry) => b.s.peak_db - a.s.peak_db;
/** "Orange" from "Orange (260-03)". */
const brand = (mcc: string, mnc: string) => operatorName(mcc, mnc).replace(/ \(.*\)$/, "");

export function isDemo(): boolean {
  return new URLSearchParams(location.search).has("demo");
}

export function Home({ entries }: { entries: Entry[] }) {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  if (!radios.length) return <Welcome />;

  const real = entries.filter((e) => !e.spur && !e.emitter?.hidden);
  const known = real.filter((e) => e.identity).length;
  // before the first sweeps of a session: what earlier scans recognised, as a reminder (not clickable: there is no
  // live signal behind it to open)
  const before = real.length ? [] : knownEntries();
  const source = real.length ? real : before;
  const digests = source.length
    ? digestsOf(source, {
        sky: (saved) => skyOf(snap, saved),
        aprs: store.inventory.aprs.size,
        // saved from monitoring, and heard right now
        devices: [...store.inventory.devices.values(), ...(snap.sensing?.devices ?? [])],
      })
    : [];
  const still = !real.length;
  const unknown = real.filter((e) => e.identity && screenOf(e) === "unknown").length;
  // only what recognition will get to is "not checked yet": the rest says why it will not
  const why = (e: Entry) => (e.identity ? null : store.uncheckedWhy(e.s, e.radio));
  const pending = real.filter((e) => why(e) === "queued").length;
  const weak = real.filter((e) => why(e) === "weak").length;
  const brief = real.filter((e) => why(e) === "brief").length;
  const wide = real.filter((e) => why(e) === "wide").length;
  const onlySticks = radios.every((r) => r.kind === "rtlsdr");

  return (
    <>
      <PageHead
        title={tr("Around you")}
        sub={
          real.length
            ? trn(real.length, "{n} signal, {known} recognised", "{n} signals, {known} recognised", { known })
            : snap.scanning
              ? tr("First look at the band: the signals show up after the first sweep, then each is recognised in turn.")
              : tr("The radio is ready. Start the scan to see what's on the air.")
        }
      >
        <ThisVisit />
      </PageHead>
      {snap.scanning && <RadiosNow />}
      <ActivityStrip entries={entries} onOpen={() => go("spectrum")} version={snap.version} />

      {!snap.scanning && real.length === 0 && (
        <div className="ready">
          <button className="btn scan big" onClick={() => void store.start()}>
            <Play className="icon" size={18} aria-hidden="true" /> {tr("Scan")}
          </button>
          <p className="note">
            {onlySticks
              ? tr("RTL-SDR retunes step by step: a sweep of its whole range takes over a minute. Then it stops sweeping and recognises the signals it found, one by one.")
              : tr("SDRetriever sweeps the band for about half a minute. Then it stops sweeping and recognises the signals it found, one by one.")}
          </p>
        </div>
      )}

      <div className="home">
        <div className="digests">
          {still && digests.length > 0 && (
            <div className="before">
              <h2>{tr("Heard before")}</h2>
              <p className="note">{tr("From earlier scans in this session. Start the scan to see what's on the air now.")}</p>
            </div>
          )}
          {digests.map(({ sc, d }) => (
            <DigestBlock key={sc.id} id={sc.id} digest={d} still={still} />
          ))}
          {!still && unknown + pending + weak + brief + wide > 0 && (
            <a className="digest-other" href={href("spectrum")} onClick={linkTo("spectrum")}>
              <span>
                {[
                  unknown > 0 && trn(unknown, "{n} unidentified signal", "{n} unidentified signals"),
                  pending > 0 && trn(pending, "{n} not checked yet", "{n} not checked yet"),
                  wide > 0 && trn(wide, "{n} too wide for the radio to record", "{n} too wide for the radio to record"),
                  brief > 0 && trn(brief, "{n} heard only for a moment", "{n} heard only for a moment"),
                  weak > 0 && trn(weak, "{n} too weak to check", "{n} too weak to check"),
                ]
                  .filter(Boolean)
                  .join(", ")}
              </span>
              <span className="go">
                {tr("Spectrum")} <ChevronRight size={16} aria-hidden="true" />
              </span>
            </a>
          )}
          <EarlierVisits />
        </div>
        <Recent />
      </div>
    </>
  );
}

/** The listening session under way, and a way to begin another: after moving somewhere else. One begun a moment
 *  ago on its own (another place, a long break) offers the way back instead. */
function ThisVisit() {
  const snap = useStore();
  const [renaming, setRenaming] = useState(false);
  const visit = store.inventory.visit;
  if (!visit) return null;
  if (renaming) return <RenameVisit visit={visit} onDone={() => setRenaming(false)} />;
  const blank = !store.inventory.heardIn(visit.id) && !snap.scanning;
  const before = blank ? store.inventory.earlierVisits()[0] : undefined;
  return (
    <p className="visit-line">
      <History className="icon" size={15} aria-hidden="true" />
      {blank ? (
        <>
          <span>{tr("New session")}</span>
          {before && (
            <button className="link" onClick={() => store.switchVisit(before.id)}>
              {tr("Go back to: {name}", { name: visitName(before) })}
            </button>
          )}
        </>
      ) : (
        <>
          <span>{tr("Session: {name}", { name: visitName(visit) })}</span>
          <button className="link" onClick={() => setRenaming(true)}>
            {tr("Rename")}
          </button>
          <button className="link" title={tr("Puts the results so far aside and starts afresh, for example in another place.")} onClick={() => store.switchVisit(null)}>
            {tr("Start a new session")}
          </button>
        </>
      )}
    </p>
  );
}

function RenameVisit({ visit, onDone }: { visit: Visit; onDone: () => void }) {
  const [name, setName] = useState(visit.name ?? "");
  return (
    <form
      className="visit-actions"
      onSubmit={(e) => {
        e.preventDefault();
        void store.renameVisit(visit.id, name);
        onDone();
      }}
    >
      <input
        type="text"
        autoFocus
        value={name}
        maxLength={60}
        aria-label={tr("Session name")}
        placeholder={tr("e.g. Home or Office")}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && onDone()}
      />
      <button className="btn" type="submit">
        {tr("Save")}
      </button>
      <button className="btn quiet" type="button" onClick={onDone}>
        {tr("Cancel")}
      </button>
    </form>
  );
}

const VISITS_SHOWN = 5;

/** What earlier sessions heard, each folded under its name: other places, other days. */
function EarlierVisits() {
  const snap = useStore();
  const [all, setAll] = useState(false);
  // the store ticks many times a second; this changes only with the inventory
  const visits = useMemo(
    () => store.inventory.earlierVisits().map((v) => ({ v, known: knownEntries(store.inventory.shelfOf(v.id).emitters, Infinity) })),
    [snap.inventoryVersion],
  );
  if (!visits.length) return null;
  return (
    <section className="visits" aria-labelledby="visits-title">
      <h2 id="visits-title">{tr("Earlier sessions")}</h2>
      <p className="note">{tr("Each place keeps its own results.")}</p>
      {snap.geo.status === "off" && (
        <p className="note visits-geo">
          {tr("With the location on, SDRetriever notices by itself that you are somewhere else.")}{" "}
          <button className="link" onClick={() => store.geo.start()}>
            <MapPin className="icon" size={14} aria-hidden="true" /> {tr("Turn on location")}
          </button>
        </p>
      )}
      {(all ? visits : visits.slice(0, VISITS_SHOWN)).map(({ v, known }) => (
        <EarlierVisit key={v.id} visit={v} known={known} />
      ))}
      {visits.length > VISITS_SHOWN && (
        <button className="more" aria-expanded={all} onClick={() => setAll(!all)}>
          {all ? tr("Show only the latest") : tr("Show all ({n})", { n: visits.length })}
        </button>
      )}
    </section>
  );
}

function EarlierVisit({ visit, known }: { visit: Visit; known: Entry[] }) {
  const [open, setOpen] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const name = visitName(visit);
  const shelf = store.inventory.shelfOf(visit.id);
  const digests = open ? digestsOf(known, { sky: (saved) => saved?.aircraft ?? [], aprs: shelf.aprs.size, devices: [...shelf.devices.values()] }) : [];
  return (
    <details className="all-signals visit" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>
        <span className="visit-name">{name}</span>
        <span className="digest-count">
          {[visit.name && visitName({ ...visit, name: undefined }), trn(known.length, "{n} recognised", "{n} recognised")].filter(Boolean).join(", ")}
        </span>
      </summary>
      {open && (
        <>
          {digests.length ? (
            digests.map(({ sc, d }) => <DigestBlock key={sc.id} id={sc.id} digest={d} still past />)
          ) : (
            <p className="note">{tr("Nothing was recognised in this session.")}</p>
          )}
          {renaming ? (
            <RenameVisit visit={visit} onDone={() => setRenaming(false)} />
          ) : (
            <div className="visit-actions">
              <button className="btn" onClick={() => store.switchVisit(visit.id)}>
                {tr("Continue this session")}
              </button>
              <button className="btn quiet" onClick={() => setRenaming(true)}>
                {tr("Rename")}
              </button>
              <button
                className="btn quiet danger"
                onClick={() => {
                  if (confirm(tr("Delete the session \"{name}\" with everything heard in it? This can't be undone.", { name }))) void store.deleteVisit(visit.id);
                }}
              >
                {tr("Delete")}
              </button>
            </div>
          )}
        </>
      )}
    </details>
  );
}

/** What every radio is doing this moment, with how far along it is. */
function RadiosNow() {
  const snap = useStore();
  const radios = Object.values(snap.radios);
  return (
    <ul className="radios-now" aria-label={tr("What the radios are doing")}>
      {radios.map((r) => {
        const a = activityOf(snap, r);
        return (
          <li key={r.id} data-phase={a.phase}>
            <span className="lamp on" aria-hidden="true" />
            <span className="who">{r.name}</span>
            <span className="what" aria-live="polite">
              {a.text}
            </span>
            {a.progress !== undefined && (
              <span className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(a.progress * 100)} aria-label={a.text}>
                <span style={{ width: `${Math.min(100, a.progress * 100)}%` }} />
              </span>
            )}
          </li>
        );
      })}
    </ul>
  );
}

/** `still`: nothing behind the chips to open; `past`: of an earlier session, so the group's page is not about it. */
function DigestBlock({ id, digest, still, past }: { id: Exclude<ScreenId, "unknown">; digest: Digest; still: boolean; past?: boolean }) {
  const sc = NAV_SCREENS.find((s) => s.id === id)!;
  const Icon = sc.icon;
  const shown = past ? digest.items : digest.items.slice(0, 8);
  const more = digest.items.length - shown.length;
  const head = (
    <>
      <Icon className="icon" size={20} aria-hidden="true" />
      {past ? <h3>{tr(sc.label)}</h3> : <h2>{tr(sc.label)}</h2>}
      <span className="digest-count">{digest.headline}</span>
    </>
  );
  return (
    <section className="digest" data-still={still || undefined} style={{ "--swatch": screenColor(id) } as React.CSSProperties}>
      {past ? (
        <div className="digest-head">{head}</div>
      ) : (
        <a className="digest-head" href={href(id)} onClick={linkTo(id)}>
          {head}
          <ChevronRight className="chev" size={18} aria-hidden="true" />
        </a>
      )}
      <ul className="chips">
        {shown.map((i) => (
          <li key={i.key}>
            {still ? (
              <span className="chip">
                <span className="chip-name">{i.label}</span>
                {i.sub && <span className="chip-sub">{i.sub}</span>}
              </span>
            ) : (
              <button className="chip" onClick={() => (i.entry ? select({ radio: i.entry.radio, freq: i.entry.s.freq }) : go(id))}>
                <span className="chip-name">{i.label}</span>
                {i.sub && <span className="chip-sub">{i.sub}</span>}
              </button>
            )}
          </li>
        ))}
        {more > 0 &&
          (still ? (
            <li>
              <span className="chip more">{tr("+{n} more", { n: more })}</span>
            </li>
          ) : (
            <li>
              <a className="chip more" href={href(id)} onClick={linkTo(id)}>
                {tr("+{n} more", { n: more })}
              </a>
            </li>
          ))}
      </ul>
    </section>
  );
}

/** The groups that have something, with what they have. */
function digestsOf(entries: Entry[], beside: Beside) {
  return NAV_SCREENS.map((sc) => ({ sc, d: digest(sc.id, entries.filter((e) => screenOf(e) === sc.id), beside) })).filter(({ d }) => d.items.length > 0);
}

/** The group's things in a line each: a name first, the frequency or a fact second. */
function digest(id: ScreenId, entries: Entry[], beside: Beside): Digest {
  const items: Item[] = [];
  const one = (e: Entry, label: string, sub?: string) => items.push({ key: e.key, label, sub, entry: e });
  switch (id) {
    case "radio": {
      for (const e of entries.filter((x) => x.identity?.class.startsWith("fm_broadcast")).sort(byStrength))
        one(e, e.emitter?.label || e.rds?.ps.trim() || f(shownFreq(e)), f(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dab)) {
        const n = e.identity!.dab!.services.filter((s) => s.label).length;
        one(e, e.identity!.dab!.ensemble ?? tr("DAB ensemble"), n ? trn(n, "{n} station", "{n} stations") : "DAB+");
      }
      return { headline: trn(items.length, "{n} station", "{n} stations"), items };
    }
    case "tv": {
      for (const e of entries.filter((x) => x.identity).sort((a, b) => shownFreq(a) - shownFreq(b))) {
        const mid = (e.s.freq_lo + e.s.freq_hi) / 2;
        const ch = tvChannel(tvChannelCentre(mid) ?? mid);
        one(e, ch ? tr("Channel {n}", { n: ch }) : tr("Multiplex"), classLabel(e.identity!, e.rds).split(",")[0]);
      }
      return { headline: trn(items.length, "{n} multiplex", "{n} multiplexes"), items };
    }
    case "cellular": {
      const seen = new Set<number>();
      for (const e of entries.filter((x) => x.identity?.lte).sort(byStrength)) {
        const c = e.identity!.lte!;
        const k = Math.round(c.freq_hz / 1e5);
        if (seen.has(k)) continue;
        seen.add(k);
        const p = c.cell?.sib1?.plmns[0];
        one(e, p ? `${brand(p.mcc, p.mnc)} LTE` : "LTE", [c.band, f(c.freq_hz)].filter(Boolean).join(", "));
      }
      for (const e of entries.filter((x) => x.identity?.gsm?.mcc)) {
        const g = e.identity!.gsm!;
        one(e, `${brand(g.mcc!, g.mnc!)} GSM`, f(shownFreq(e)));
      }
      return { headline: trn(items.length, "{n} carrier", "{n} carriers"), items };
    }
    case "wireless": {
      const networks = new Map<string, { n: SeenNetwork; e: Entry }>();
      for (const e of entries)
        for (const n of e.identity?.wifi?.networks ?? []) {
          const had = networks.get(n.bssid);
          if (!had || n.last > had.n.last) networks.set(n.bssid, { n, e });
        }
      const list = [...networks.values()].sort((a, b) => b.n.level_db - a.n.level_db);
      for (const { n, e } of list)
        items.push({ key: n.bssid, label: ssidLabel(n), sub: n.channel !== null ? tr("channel {n}", { n: n.channel }) : undefined, entry: e });
      for (const e of entries.filter((x) => x.identity?.wifi && !x.identity.wifi.networks.length)) {
        const ch = wifiChannel((e.s.freq_lo + e.s.freq_hi) / 2);
        one(e, "Wi-Fi", ch ? tr("channel {n}", { n: ch }) : undefined);
      }
      const ble = entries.filter((x) => x.identity?.ble);
      const devices = ble.reduce((n, x) => n + x.identity!.ble!.devices.length, 0);
      if (ble.length) one(ble[0], "Bluetooth", trn(devices, "{n} device", "{n} devices"));
      return { headline: trn(list.length, "{n} Wi-Fi network", "{n} Wi-Fi networks"), items };
    }
    case "aviation": {
      const adsb = entries.find((x) => x.identity?.class === "adsb");
      const sky = beside.sky(adsb?.identity?.adsb);
      for (const a of sky) items.push({ key: `a${a.icao}`, label: aircraftLabel(a), sub: "ADS-B", entry: adsb });
      for (const e of entries.filter((x) => x.identity?.vor)) {
        const v = e.identity!.vor!;
        one(e, `${v.kind === "ils" ? "ILS" : "VOR"} ${v.ident ?? ""}`.trim(), f(shownFreq(e)));
      }
      for (const e of entries.filter((x) => x.identity?.sonde)) one(e, tr("Radiosonde {serial}", { serial: e.identity!.sonde!.serial }), f(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.class === "am_voice").sort(byStrength)) one(e, f(shownFreq(e)), tr("voice"));
      return {
        headline: sky.length ? trn(sky.length, "{n} aircraft", "{n} aircraft") : trn(items.length, "{n} signal", "{n} signals"),
        items,
      };
    }
    case "voice": {
      for (const e of entries.filter((x) => x.identity?.tetra)) one(e, `TETRA ${e.identity!.tetra!.mcc}/${e.identity!.tetra!.mnc}`, f(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dmr)) one(e, "DMR", f(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dect)) one(e, tr("DECT base"), f(shownFreq(e)));
      const { aprs } = beside;
      if (aprs) items.push({ key: "aprs", label: "APRS", sub: trn(aprs, "{n} station", "{n} stations") });
      for (const e of entries.filter((x) => x.identity && !x.identity.tetra && !x.identity.dmr && !x.identity.dect).sort(byStrength))
        one(e, e.emitter?.label || classLabel(e.identity!, e.rds), f(shownFreq(e)));
      return { headline: trn(items.length, "{n} signal", "{n} signals"), items };
    }
    case "devices": {
      const by = new Map<string, Item>();
      for (const e of entries)
        for (const d of e.identity?.ism?.devices ?? [])
          by.set(d.key, { key: d.key, label: ismModel(d.message), sub: ismFacts(d.message).slice(0, 2).join(", ") || undefined, entry: e });
      // heard by monitoring with no card (the Devices page); a card to open stays
      for (const d of beside.devices)
        by.set(d.key, { key: d.key, label: ismModel(d.message), sub: ismFacts(d.message).slice(0, 2).join(", ") || undefined, entry: by.get(d.key)?.entry });
      items.push(...by.values());
      return { headline: trn(items.length, "{n} device", "{n} devices"), items };
    }
    default:
      return { headline: "", items };
  }
}

/** What happened lately, from the journal. */
function Recent() {
  useStore();
  const events = store.journal.filter((ev) => ev.visit === store.inventory.visit?.id).slice(0, 7);
  if (!events.length) return null;
  return (
    <aside className="recent" aria-labelledby="recent-title">
      <h2 id="recent-title">{tr("Lately")}</h2>
      <ol>
        {events.map((ev) => {
          const Icon = iconOf(ev);
          const family = ev.family && ev.family in FAMILIES ? FAMILIES[ev.family as keyof typeof FAMILIES] : null;
          return (
            <li key={ev.id ?? ev.at}>
              <time dateTime={new Date(ev.at).toISOString()}>{clock(ev.at)}</time>
              <Icon className="icon" size={15} style={{ color: family?.color ?? "var(--ink-3)" }} aria-hidden="true" />
              <span>{journalText(ev)}</span>
            </li>
          );
        })}
      </ol>
      <a className="link" href={href("journal")} onClick={linkTo("journal")}>
        {tr("Whole journal")}
      </a>
    </aside>
  );
}

/** Before any radio: what SDRetriever is, how to start, and the demo for anyone without one (or without WebUSB). */
function Welcome() {
  const snap = useStore();
  return (
    <div className="welcome">
      <h1>{tr("What's on the air around you")}</h1>
      <p className="lede">
        {tr("Plug in a HackRF or an RTL-SDR. SDRetriever sweeps the band and tells you what it hears: radio and TV stations, cell towers, Wi-Fi, aircraft and weather sensors.")}
      </p>
      {snap.usbSupported ? (
        <div className="welcome-actions">
          <button className="btn scan big" onClick={() => void store.connect("hackrf").catch(() => {})}>
            <Usb className="icon" size={18} aria-hidden="true" /> {tr("Connect {radio}", { radio: "HackRF" })}
          </button>
          <button className="btn big" onClick={() => void store.connect("rtlsdr").catch(() => {})}>
            <Usb className="icon" size={18} aria-hidden="true" /> {tr("Connect {radio}", { radio: "RTL-SDR" })}
          </button>
          <button className="btn big" onClick={() => void store.connect().catch(() => {})}>
            <Usb className="icon" size={18} aria-hidden="true" /> {tr("Another radio")}
          </button>
        </div>
      ) : (
        <p className="warn">{tr("This browser can't talk to USB radios. Open SDRetriever in Chrome or Edge on a computer.")}</p>
      )}
      <p className="welcome-demo">
        {tr("No radio at hand?")}{" "}
        <a className="btn" href={`${import.meta.env.BASE_URL}?demo`}>
          {tr("Try the demo")}
        </a>{" "}
        <span className="note">{tr("Synthetic signals, no hardware needed.")}</span>
      </p>
      <ActivityStrip entries={[]} onOpen={() => go("spectrum")} version={snap.version} />
      <p className="note small welcome-foot">{tr("SDRetriever has no server. Signals, names and places stay in this browser.")}</p>
    </div>
  );
}
