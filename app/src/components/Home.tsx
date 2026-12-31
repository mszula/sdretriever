// "Around you", the first page of the app: what is on the air, by group,
// in names (stations, networks, aircraft, sensors) rather than frequencies, and what changed lately. The spectrum with
// every raw signal is a page of its own.
import { useMemo, useState } from "react";

import { dmeName } from "../analogue.ts";
import { cdrStations, cdrTitle } from "../cdr.ts";
import { hdStations } from "../hdradio.ts";
import { drmName } from "../drm.ts";
import { auracastIdentity, isAuracast } from "../auracast.ts";
import { isBtc } from "../btc.ts";
import { stationName } from "../bulletins.ts";
import { nrBand, umtsBand } from "../carriers.ts";
import { classLabel } from "../classes.ts";
import { droneName, dronesOf, type HeardDrone } from "../drones.ts";
import { gliderFacts, isGlider } from "../gliders.ts";
import { tr, trn } from "../i18n.ts";
import { inkOfScreen, signatureOfScreen } from "../inks.ts";
import type { Identity, SeenNetwork } from "../inventory.ts";
import { hasOwnPage, heardDevices, ismFacts, ismModel, type HeardDevice } from "../ism.ts";
import { brand, entryName, freqText, tvName } from "../names.ts";
import { navaidName } from "../navaids.ts";
import { compare } from "../compare.ts";
import { gsmName } from "../plmn.ts";
import type { Aircraft, IsmDevice } from "../radio/protocol.ts";
import { go, href, linkTo } from "../router.ts";
import { dabBlockCentre, NAV_SCREENS, screenOf, wifiChannel, type ScreenId } from "../screens.ts";
import { knownEntries, shownFreq, type Entry } from "../signals.ts";
import { sondeTitle } from "../sonde.ts";
import { skyOf, store, useStore } from "../store.ts";
import { recent } from "../aircraft.ts";
import { geosatName } from "../geosat.ts";
import { gnssSystems } from "../satellites.ts";
import { kindOf } from "../teletype.ts";
import { modesHeard } from "../voice.ts";
import { echoesIn } from "../trails.ts";
import { visitName, type Visit } from "../visits.ts";
import { ssidLabel } from "../wifi.ts";
import { label as aircraftLabel } from "./AircraftMap.tsx";
import { JournalLine } from "./Journal.tsx";
import { NoUsb } from "./NoUsb.tsx";
import { openCard } from "./parts.tsx";
import { Signature } from "./Signature.tsx";
import { Button, Field, LinkButton, More, PageHead, Part } from "./ui.tsx";

type Item = { key: string; label: string; sub?: string; entry?: Entry };
type Digest = { headline: string; items: Item[] };
/** What a visit heard besides signals. */
type Beside = { sky: (saved: Identity["adsb"]) => Aircraft[]; aprs: number; acars: number; hfdl: number; aero: number; timecode: string[]; navtex: number; safetynet: number; teletype: string[]; charts: number; passes: number; hams: number; sstv: number; dsc: number; sarsat: number; meteors: number; ships: number; monitored: IsmDevice[] };
/** The same, with what the signals' cards have of it, by the page it belongs to. */
type Heard = Beside & { drones: HeardDrone[]; gliders: HeardDevice[]; links: number; broadcasts: HeardDevice[]; devices: HeardDevice[] };

const byStrength = (a: Entry, b: Entry) => b.s.peak_db - a.s.peak_db;

export function Home({ entries }: { entries: Entry[] }) {
  const snap = useStore();
  const radios = Object.values(snap.radios);

  const real = entries.filter((e) => !e.spur && !e.emitter?.hidden);
  // with a name: a signal checked and found unidentified counts among those below, not here
  const known = real.filter((e) => e.identity && screenOf(e) !== "unknown").length;
  // before the first sweeps of a session: what earlier scans recognised, as a reminder (not clickable: there is no
  // live signal behind it to open)
  const still = !real.length;
  const source = still ? knownEntries() : real;
  // the monitors may have heard somebody without any scan
  const digests = digestsOf(source, {
    sky: (saved) => skyOf(snap, saved),
    aprs: store.inventory.aprs.size,
    acars: store.inventory.visit?.acars?.aircraft.length ?? 0,
    hfdl: store.inventory.visit?.hfdl?.aircraft.length ?? 0,
    aero: store.inventory.visit?.aero?.aircraft.length ?? 0,
    timecode: (store.inventory.visit?.timecode ?? []).map((s) => s.id),
    navtex: store.navtexHeard().length,
    safetynet: store.safetynetHeard().length,
    teletype: (store.inventory.visit?.teletype ?? []).map(kindOf),
    charts: store.inventory.pictures.filter((p) => p.kind === "fax").length,
    passes: store.inventory.pictures.filter((p) => p.kind === "lrpt").length,
    hams: store.hamsHeard().length,
    sstv: store.sstvHeard().length,
    dsc: store.dscHeard().length,
    sarsat: store.beaconsHeard().length,
    meteors: echoesIn(store.meteorsHeard()),
    ships: store.shipsHeard()?.ships.length ?? 0,
    monitored: store.devicesBeside(),
  });
  // the sentence for them names the RTL-SDR and its minute-long sweep: another radio needs another sentence
  const onlySticks = radios.every((r) => r.kind === "rtlsdr");
  const noUsb = !snap.usbSupported && !snap.playback && !radios.length;

  return (
    <>
      <PageHead
        title={snap.playback?.name ?? tr("Around you")}
        sub={
          <>
            {(!noUsb || real.length > 0) && (
              <p>
                {real.length
                  ? trn(real.length, "{n} signal, {known} recognised", "{n} signals, {known} recognised", { known })
                  : snap.scanning
                    ? tr("First look at the band: the signals show up after the first sweep, then each is recognised in turn.")
                    : snap.playback
                      ? tr("Play the recording and the signals in it show up here.")
                    : !radios.length
                      ? tr("Connect a HackRF or an RTL-SDR to start.")
                    : onlySticks
                      ? tr("The radio is ready. RTL-SDR retunes step by step, so a sweep of its whole range takes over a minute. Then it recognises the signals it found, one by one.")
                      : tr("The radio is ready. It sweeps the band for about half a minute, then recognises the signals it found, one by one.")}
              </p>
            )}
            {noUsb && <NoUsb />}
            {!snap.playback && <ThisVisit />}
          </>
        }
      />
      <div className="two">
        <div>
          {still && digests.length > 0 && (
            <div className="before">
              <h2 className="t-heading">{tr("Heard before")}</h2>
              {!snap.playback && <p className="muted">{tr("From earlier scans in this session. Start the scan to see what's on the air now.")}</p>}
            </div>
          )}
          {digests.map(({ sc, d }) => (
            <Group key={sc.id} id={sc.id} digest={d} still={still} />
          ))}
          {!still && <Rest entries={real} />}
          <EarlierVisits />
        </div>
        <Recent />
      </div>
    </>
  );
}

/** The signals with no name, and why: only what recognition will get to is "not checked yet". */
function Rest({ entries }: { entries: Entry[] }) {
  const unknown = entries.filter((e) => e.identity && screenOf(e) === "unknown").length;
  const count = (w: string) => entries.filter((e) => !e.identity && store.uncheckedWhy(e.s, e.radio) === w).length;
  const [pending, weak, brief, wide] = ["queued", "weak", "brief", "wide"].map(count);
  if (!(unknown + pending + weak + brief + wide)) return null;
  return (
    <p className="rest">
      {[
        unknown > 0 && trn(unknown, "{n} unidentified signal", "{n} unidentified signals"),
        pending > 0 && trn(pending, "{n} not checked yet", "{n} not checked yet"),
        wide > 0 && trn(wide, "{n} too wide for the radio to record", "{n} too wide for the radio to record"),
        brief > 0 && trn(brief, "{n} heard only for a moment", "{n} heard only for a moment"),
        weak > 0 && trn(weak, "{n} too weak to check", "{n} too weak to check"),
      ]
        .filter(Boolean)
        .join(", ")}
      {". "}
      <a className="link" href={href("spectrum")} onClick={linkTo("spectrum")}>
        {tr("All on the spectrum")}
      </a>
    </p>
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
  const before = blank ? store.inventory.earlierVisits().find((v) => v.recording === undefined) : undefined;
  if (blank) {
    return (
      <p className="acts">
        <span>{tr("New session")}</span>
        {before && <LinkButton onClick={() => void store.switchVisit(before.id)}>{tr("Go back to: {name}", { name: visitName(before) })}</LinkButton>}
      </p>
    );
  }
  return (
    <p className="acts">
      <span>{tr("Session: {name}", { name: visitName(visit) })}</span>
      <LinkButton onClick={() => setRenaming(true)}>{tr("Rename")}</LinkButton>
      <LinkButton title={tr("Puts the results so far aside and starts afresh, for example in another place.")} onClick={() => void store.switchVisit(null)}>
        {tr("Start a new session")}
      </LinkButton>
    </p>
  );
}

function RenameVisit({ visit, onDone }: { visit: Visit; onDone: () => void }) {
  const [name, setName] = useState(visit.name ?? "");
  return (
    <form
      className="line rename"
      onSubmit={(e) => {
        e.preventDefault();
        void store.renameVisit(visit.id, name);
        onDone();
      }}
    >
      <Field
        label={tr("Session name")}
        width={280}
        autoFocus
        value={name}
        maxLength={60}
        placeholder={tr("e.g. Home or Office")}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === "Escape" && onDone()}
      />
      <Button type="submit">{tr("Save")}</Button>
      <Button onClick={onDone}>{tr("Cancel")}</Button>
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
    <Part title={tr("Earlier sessions")} note={tr("Each place keeps its own results.")}>
      {snap.geo.status === "off" && (
        <p className="muted">
          {tr("With the location on, SDRetriever notices by itself that you are somewhere else.")} <LinkButton onClick={() => store.geo.start()}>{tr("Turn on location")}</LinkButton>
        </p>
      )}
      <div>
        {(all ? visits : visits.slice(0, VISITS_SHOWN)).map(({ v, known }) => (
          <EarlierVisit key={v.id} visit={v} known={known} />
        ))}
      </div>
      {visits.length > VISITS_SHOWN && (
        <p>
          <LinkButton aria-expanded={all} onClick={() => setAll(!all)}>
            {all ? tr("Show only the latest") : tr("Show all ({n})", { n: visits.length })}
          </LinkButton>
        </p>
      )}
    </Part>
  );
}

function EarlierVisit({ visit, known }: { visit: Visit; known: Entry[] }) {
  const name = visitName(visit);
  return (
    <More
      title={
        <span>
          {name} <span className="soft">{[visit.name && visitName({ ...visit, name: undefined }), trn(known.length, "{n} recognised", "{n} recognised")].filter(Boolean).join(", ")}</span>
        </span>
      }
    >
      <VisitResults visit={visit} known={known} name={name} />
    </More>
  );
}

function VisitResults({ visit, known, name }: { visit: Visit; known: Entry[]; name: string }) {
  const [renaming, setRenaming] = useState(false);
  const [comparing, setComparing] = useState(false);
  const shelf = store.inventory.shelfOf(visit.id);
  const digests = digestsOf(known, { sky: (saved) => (saved ? recent(saved) : []), aprs: shelf.aprs.size, acars: visit.acars?.aircraft.length ?? 0, hfdl: visit.hfdl?.aircraft.length ?? 0, aero: visit.aero?.aircraft.length ?? 0, timecode: (visit.timecode ?? []).map((s) => s.id), navtex: visit.navtex?.length ?? 0, safetynet: visit.safetynet?.length ?? 0, teletype: (visit.teletype ?? []).map(kindOf), charts: [...shelf.pictures.values()].filter((p) => p.kind === "fax").length, passes: [...shelf.pictures.values()].filter((p) => p.kind === "lrpt").length, hams: visit.hams?.length ?? 0, sstv: visit.sstv?.length ?? 0, dsc: visit.dsc?.length ?? 0, sarsat: visit.sarsat?.length ?? 0, meteors: echoesIn(visit.trails), ships: visit.ais?.ships.length ?? 0, monitored: [...shelf.devices.values()] });
  return (
    <>
      {digests.length ? digests.map(({ sc, d }) => <Group key={sc.id} id={sc.id} digest={d} still past />) : <p className="muted">{tr("Nothing was recognised in this session.")}</p>}
      {comparing && <Compared visit={visit} known={known} />}
      {renaming ? (
        <RenameVisit visit={visit} onDone={() => setRenaming(false)} />
      ) : (
        <div className="line">
          {visit.recording === undefined && known.length > 0 && (
            <Button aria-expanded={comparing} onClick={() => setComparing(!comparing)}>
              {comparing ? tr("Hide the comparison") : tr("Compare with now")}
            </Button>
          )}
          {/* a recording's goes on when the recording is opened again */}
          {visit.recording === undefined && <Button onClick={() => void store.switchVisit(visit.id)}>{tr("Continue this session")}</Button>}
          <Button onClick={() => setRenaming(true)}>{tr("Rename")}</Button>
          <Button
            onClick={() => {
              if (confirm(tr("Delete the session \"{name}\" with everything heard in it? This can't be undone.", { name }))) void store.deleteVisit(visit.id);
            }}
          >
            {tr("Delete")}
          </Button>
        </div>
      )}
    </>
  );
}

/** What a visit heard that the current one doesn't, and the other way round. */
function Compared({ visit, known }: { visit: Visit; known: Entry[] }) {
  const { inventoryVersion } = useStore();
  const found = useMemo(() => {
    const { visit: now, emitters } = store.inventory;
    return compare({ known, all: [...store.inventory.shelfOf(visit.id).emitters.values()], looks: visit.looks }, { known: knownEntries(emitters, Infinity), all: [...emitters.values()], looks: now?.looks });
  }, [inventoryVersion, visit, known]);
  if (!found) return <p>{tr("There is nothing to compare yet. Scan the same range first.")}</p>;
  const { gone, fresh, both } = found;
  const list = (title: string, entries: Entry[]) =>
    entries.length > 0 && (
      <section className="group">
        <div className="group-head plain">
          <h3>{title}</h3>
          <span className="muted">{trn(entries.length, "{n} signal", "{n} signals")}</span>
        </div>
        <ul className="things">
          {entries.map((e) => (
            <li key={e.key}>
              <span className="thing">
                <b>{entryName(e)}</b>
                <small>{freqText(shownFreq(e))}</small>
              </span>
            </li>
          ))}
        </ul>
      </section>
    );
  return (
    <>
      {list(tr("Only then"), gone)}
      {list(tr("Only now"), fresh)}
      <p className="both">{gone.length || fresh.length ? trn(both, "{n} signal is in both.", "{n} signals are in both.") : tr("The same signals as now.")}</p>
    </>
  );
}

/** A service and its things. `still`: nothing behind them to open; `past`: of an earlier session, so the
 *  service's page is not about it. */
function Group({ id, digest, still, past }: { id: Exclude<ScreenId, "unknown">; digest: Digest; still: boolean; past?: boolean }) {
  const { listening } = useStore();
  const sc = NAV_SCREENS.find((s) => s.id === id)!;
  const shown = past ? digest.items : digest.items.slice(0, 8);
  const more = digest.items.length - shown.length;
  const Title = past ? "h3" : "h2";
  const head = (
    <>
      <Signature kind={signatureOfScreen(id)} ink={inkOfScreen(id)} size={36} />
      <Title>{tr(sc.label)}</Title>
      <span className="muted">{digest.headline}</span>
    </>
  );
  // a station that plays now stands on the light, wherever it is on the page
  const plays = (e?: Entry) => {
    if (!e || !listening) return false;
    const hz = listening.settings.mode === "dab" ? dabBlockCentre(shownFreq(e)) : shownFreq(e);
    const now = listening.settings.mode === "air" ? listening.air : listening.freqHz;
    return hz !== null && !!now && Math.abs(now - hz) < (e.identity?.class.startsWith("fm_broadcast") ? 150e3 : 5e3);
  };
  return (
    <section className="group">
      {past ? (
        <div className="group-head">{head}</div>
      ) : (
        <a className="group-head" href={href(id)} onClick={linkTo(id)}>
          {head}
        </a>
      )}
      <ul className="things">
        {shown.map((i) => {
          const body = (
            <>
              <b>{i.label}</b>
              {i.sub && <small>{i.sub}</small>}
            </>
          );
          return (
            <li key={i.key}>
              {still ? (
                <span className="thing">{body}</span>
              ) : (
                <button type="button" className="thing" data-on={plays(i.entry) || undefined} onClick={() => (i.entry ? openCard(i.entry) : go(id))}>
                  {body}
                </button>
              )}
            </li>
          );
        })}
        {more > 0 && (
          <li>
            {still ? (
              <span className="muted">{tr("+{n} more", { n: more })}</span>
            ) : (
              <a className="link" href={href(id)} onClick={linkTo(id)}>
                {tr("+{n} more", { n: more })}
              </a>
            )}
          </li>
        )}
      </ul>
    </section>
  );
}

/** The groups that have something, with what they have. */
function digestsOf(entries: Entry[], beside: Beside) {
  // heard on Wi-Fi, Bluetooth and by the device monitors, but what flies belongs with the aircraft
  const heard = heardDevices(entries, beside.monitored);
  const all: Heard = {
    ...beside,
    drones: dronesOf(entries, heard.map((x) => x.d)),
    gliders: heard.filter((x) => isGlider(x.d.message)),
    links: heard.filter((x) => isBtc(x.d.message)).length,
    broadcasts: heard.filter((x) => isAuracast(x.d.message)),
    devices: heard.filter((x) => !hasOwnPage(x.d.message)),
  };
  return NAV_SCREENS.map((sc) => ({ sc, d: digest(sc.id, entries.filter((e) => screenOf(e) === sc.id), all) })).filter(({ d }) => d.items.length > 0);
}

/** The group's things in a line each: a name first, the frequency or a fact second. */
function digest(id: ScreenId, entries: Entry[], beside: Heard): Digest {
  const items: Item[] = [];
  const one = (e: Entry, label: string, sub?: string) => items.push({ key: e.key, label, sub, entry: e });
  switch (id) {
    case "radio": {
      for (const e of entries.filter((x) => x.identity?.class.startsWith("fm_broadcast")).sort(byStrength))
        one(e, e.emitter?.label || stationName(e.rds) || e.identity!.hd?.name || freqText(shownFreq(e)), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dab)) {
        const n = e.identity!.dab!.services.filter((s) => s.label).length;
        one(e, e.identity!.dab!.ensemble ?? tr("DAB ensemble"), n ? trn(n, "{n} station", "{n} stations") : "DAB+");
      }
      for (const e of entries.filter((x) => x.identity?.drm)) one(e, e.emitter?.label || drmName(e.identity!.drm!) || freqText(shownFreq(e)), "DRM");
      // often the same signal as an FM station above, so a key of its own
      for (const e of cdrStations(entries)) items.push({ key: `cdr${e.key}`, label: cdrTitle(e) ?? freqText(shownFreq(e)), sub: "CDR", entry: e });
      // the sidebands of an FM station that was not found itself
      for (const e of hdStations(entries).filter((x) => x.identity!.class === "hd_radio")) one(e, e.emitter?.label || e.identity!.hd!.name || freqText(shownFreq(e)), "HD Radio");
      for (const e of entries.filter((x) => x.identity?.class === "am_broadcast").sort(byStrength)) one(e, e.emitter?.label || freqText(shownFreq(e)), "AM");
      for (const id of new Set(beside.timecode)) items.push({ key: `t${id}`, label: id, sub: tr("time signal") });
      return { headline: trn(items.length, "{n} station", "{n} stations"), items };
    }
    case "tv": {
      for (const e of entries.filter((x) => x.identity).sort((a, b) => shownFreq(a) - shownFreq(b))) one(e, tvName(e), classLabel(e.identity!, e.rds).split(",")[0]);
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
        one(e, p ? `${brand(p.mcc, p.mnc)} LTE` : "LTE", [c.band, freqText(c.freq_hz)].filter(Boolean).join(", "));
      }
      const blocks = new Set<number>();
      for (const e of entries.filter((x) => x.identity?.nr).sort(byStrength)) {
        const c = e.identity!.nr!;
        const k = Math.round(c.freq_hz / 1e5);
        if (blocks.has(k)) continue;
        blocks.add(k);
        const p = c.sib1?.plmns[0];
        one(e, p ? `${brand(p.mcc, p.mnc)} 5G` : "5G", [nrBand(c), freqText(c.sib1?.carrier?.center_hz ?? c.freq_hz)].filter(Boolean).join(", "));
      }
      const third = new Set<number>();
      for (const e of entries.filter((x) => x.identity?.umts).sort(byStrength)) {
        const c = e.identity!.umts!;
        if (third.has(c.freq_hz)) continue;
        third.add(c.freq_hz);
        one(e, c.plmn ? `${brand(c.plmn.mcc, c.plmn.mnc)} 3G` : "3G", [umtsBand(c), freqText(c.freq_hz)].join(", "));
      }
      const iot = new Set<number>();
      for (const e of entries.filter((x) => x.identity?.nbiot).sort(byStrength)) {
        const c = e.identity!.nbiot!;
        const k = Math.round(c.freq_hz / 1e5);
        if (iot.has(k)) continue;
        iot.add(k);
        const p = c.plmns[0];
        one(e, p ? `${brand(p.mcc, p.mnc)} NB-IoT` : "NB-IoT", freqText(c.freq_hz));
      }
      for (const e of entries.filter((x) => x.identity?.gsm?.mcc)) {
        const g = e.identity!.gsm!;
        one(e, `${brand(g.mcc!, g.mnc!)} ${gsmName(shownFreq(e))}`, freqText(shownFreq(e)));
      }
      return { headline: trn(items.length, "{n} carrier", "{n} carriers"), items };
    }
    case "wireless": {
      const networks = new Map<string, { n: SeenNetwork; e: Entry }>();
      for (const e of entries)
        for (const n of e.identity?.wifi?.networks.filter((x) => !x.drone) ?? []) {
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
      if (ble.length) one(ble[0], beside.links ? "Bluetooth LE" : "Bluetooth", trn(devices, "{n} device", "{n} devices"));
      if (beside.links) items.push({ key: "btc", label: "Bluetooth Classic", sub: trn(beside.links, "{n} connection", "{n} connections") });
      for (const { entry, d } of beside.broadcasts) items.push({ key: d.key, label: auracastIdentity(d.message), sub: "Auracast", entry });
      return { headline: trn(list.length, "{n} Wi-Fi network", "{n} Wi-Fi networks"), items };
    }
    case "aviation": {
      const adsb = entries.find((x) => x.identity?.class === "adsb");
      const sky = beside.sky(adsb?.identity?.adsb);
      for (const a of sky) items.push({ key: `a${a.icao}`, label: aircraftLabel(a), sub: "ADS-B", entry: adsb });
      const uat = entries.find((x) => x.identity?.uat?.aircraft.length);
      const uatSky = uat ? recent(uat.identity!.uat!) : [];
      for (const a of uatSky) items.push({ key: `u${a.icao}`, label: aircraftLabel(a), sub: "UAT", entry: uat });
      // aircraft that hide their address are named by saying so
      for (const { entry, d } of beside.gliders) items.push({ key: `g${d.key}`, label: String(d.message.name ?? d.message.id ?? gliderFacts(d.message)[0]), sub: ismModel(d.message), entry });
      for (const d of beside.drones) items.push({ key: `d${d.key}`, label: droneName(d.drone), sub: "Remote ID", entry: d.entry });
      if (beside.acars) items.push({ key: "acars", label: "ACARS", sub: trn(beside.acars, "{n} aircraft", "{n} aircraft") });
      if (beside.passes) items.push({ key: "passes", label: "Meteor-M", sub: trn(beside.passes, "{n} picture", "{n} pictures") });
      if (beside.meteors) items.push({ key: "meteors", label: tr("Meteors"), sub: trn(beside.meteors, "{n} echo", "{n} echoes") });
      if (beside.hfdl) items.push({ key: "hfdl", label: "HFDL", sub: trn(beside.hfdl, "{n} aircraft", "{n} aircraft") });
      if (beside.aero) items.push({ key: "aero", label: "Inmarsat Aero", sub: trn(beside.aero, "{n} aircraft", "{n} aircraft") });
      for (const e of entries.filter((x) => x.identity?.vor)) {
        const v = e.identity!.vor!;
        one(e, navaidName(v), freqText(shownFreq(e)));
      }
      for (const e of entries.filter((x) => x.identity?.dme)) one(e, dmeName(e.identity!.dme!), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.radar)) one(e, classLabel(e.identity!, e.rds), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.sonde)) one(e, sondeTitle(e.identity!.sonde!), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.meteor || x.identity?.lrpt || x.identity?.geosat || x.identity?.orbcomm || x.identity?.iridium || x.identity?.gnss)) one(e, e.identity!.gnss ? gnssSystems(e.identity!.gnss.satellites) : e.identity!.geosat ? geosatName(e.identity!.geosat) : classLabel(e.identity!, e.rds), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.class === "am_voice").sort(byStrength)) one(e, freqText(shownFreq(e)), tr("voice"));
      return {
        headline: sky.length + uatSky.length ? trn(sky.length + uatSky.length, "{n} aircraft", "{n} aircraft") : trn(items.length, "{n} signal", "{n} signals"),
        items,
      };
    }
    case "voice": {
      for (const e of entries.filter((x) => x.identity?.tetra)) one(e, `TETRA ${e.identity!.tetra!.mcc}/${e.identity!.tetra!.mnc}`, freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dmr || x.identity?.voice)) one(e, modesHeard(e.identity!.dmr, e.identity!.voice).join(", "), freqText(shownFreq(e)));
      for (const e of entries.filter((x) => x.identity?.dect)) one(e, tr("DECT base"), freqText(shownFreq(e)));
      const { aprs, ships, navtex, safetynet, teletype, charts, hams, sstv, dsc, sarsat } = beside;
      if (sarsat) items.push({ key: "sarsat", label: tr("Distress beacons"), sub: trn(sarsat, "{n} station", "{n} stations") });
      if (aprs) items.push({ key: "aprs", label: "APRS", sub: trn(aprs, "{n} station", "{n} stations") });
      if (ships) items.push({ key: "ais", label: "AIS", sub: trn(ships, "{n} station", "{n} stations") });
      if (dsc) items.push({ key: "dsc", label: "DSC", sub: trn(dsc, "{n} call", "{n} calls") });
      if (navtex) items.push({ key: "navtex", label: "NAVTEX", sub: trn(navtex, "{n} message", "{n} messages") });
      if (safetynet) items.push({ key: "safetynet", label: "SafetyNET", sub: trn(safetynet, "{n} message", "{n} messages") });
      if (teletype.length) items.push({ key: "teletype", label: [...new Set(teletype)].sort().join(", "), sub: trn(teletype.length, "{n} message", "{n} messages") });
      if (charts) items.push({ key: "charts", label: tr("Weather charts"), sub: trn(charts, "{n} chart", "{n} charts") });
      if (hams) items.push({ key: "hams", label: "FT8, FT4, JS8, WSPR", sub: trn(hams, "{n} station", "{n} stations") });
      if (sstv) items.push({ key: "sstv", label: "SSTV", sub: trn(sstv, "{n} picture", "{n} pictures") });
      for (const e of entries.filter((x) => x.identity && !x.identity.tetra && !x.identity.dmr && !x.identity.voice && !x.identity.dect && x.identity.class !== "ais").sort(byStrength))
        one(e, e.emitter?.label || classLabel(e.identity!, e.rds), freqText(shownFreq(e)));
      return { headline: trn(items.length, "{n} signal", "{n} signals"), items };
    }
    case "devices": {
      for (const { entry, d } of beside.devices) items.push({ key: d.key, label: ismModel(d.message), sub: ismFacts(d.message).slice(0, 2).join(", ") || undefined, entry });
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
    <aside className="lately" aria-labelledby="recent-title">
      <h2 className="t-heading" id="recent-title">
        {tr("Lately")}
      </h2>
      <ol className="journal">
        {events.map((ev) => (
          <JournalLine key={ev.id ?? ev.at} ev={ev} />
        ))}
      </ol>
      <a className="link" href={href("journal")} onClick={linkTo("journal")}>
        {tr("Whole journal")}
      </a>
    </aside>
  );
}

