// A screen per group: what is there in a form that suits it (stations to play, cells, aircraft, devices), above
// the plain list of the group's signals.
import { Headphones, Plane, Radar, Scan, ScanLine, Square } from "lucide-react";

import { formatFreq } from "../bands.ts";
import { categoryLabel } from "../ble.ts";
import { classLabel, FAMILIES } from "../classes.ts";
import { dectMaker } from "../dect.ts";
import { ismFacts, ismIdentity, ismModel } from "../ism.ts";
import { isLora, mergeMessage } from "../lora.ts";
import { dabSettings, guessMode, settingsFor } from "../listen.ts";
import { AircraftMap } from "./AircraftMap.tsx";
import { PageHead } from "./PageHead.tsx";
import { ToolPanel } from "./ToolPanel.tsx";
import { region } from "../region.ts";
import { AprsSection } from "./Aprs.tsx";
import { sourcesText } from "./Dmr.tsx";
import { sondeFacts } from "./Sonde.tsx";
import { Vdl2Section } from "./Vdl2.tsx";
import { toMorse } from "../morse.ts";
import { lteWidthMhz, operatorName } from "../plmn.ts";
import { AircraftTable } from "./SignalDetail.tsx";
import type { SeenNetwork } from "../inventory.ts";
import { securityLabel, ssidLabel } from "../wifi.ts";
import { dabKind } from "../dab.ts";
import type { IsmDevice } from "../radio/protocol.ts";
import { dabBlock, dabBlockCentre, SCREENS, tvChannel, tvChannelCentre, wifiChannel, type ScreenId } from "../screens.ts";
import { shownFreq, type Entry, type Selection } from "../signals.ts";
import { skyOf, store, useStore } from "../store.ts";
import { country } from "../tetra.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import type { ReactNode } from "react";

type Props = { id: ScreenId; entries: Entry[]; onSelect: (s: Selection) => void };

const f = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);

export function ScreenHeader({ id }: { id: ScreenId; entries: Entry[] }) {
  const snap = useStore();
  const screen = SCREENS.find((s) => s.id === id)!;
  const focused = snap.focus === id;
  return (
    <PageHead title={tr(screen.label)} icon={screen.icon} color={screenColor(id)} sub={tr(screen.about)}>
      {screen.bands && (
        <div className="focus">
          <button className="btn" aria-pressed={focused} onClick={() => store.focusOn(focused ? null : id)}>
            {focused ? <ScanLine className="icon" size={16} aria-hidden="true" /> : <Scan className="icon" size={16} aria-hidden="true" />}
            {focused ? tr("Scan the whole band") : tr("Scan only these bands")}
          </button>
          <span className="note small">
            {focused
              ? tr("Scanning only {bands} MHz", { bands: screen.bands.map(([a, b]) => `${a}–${b}`).join(", ") })
              : `${screen.bands.map(([a, b]) => `${a}–${b}`).join(", ")} MHz`}
          </span>
        </div>
      )}
    </PageHead>
  )
}

export function ScreenSummary({ id, entries, onSelect }: Props) {
  switch (id) {
    case "radio":
      return <RadioSummary entries={entries} onSelect={onSelect} />;
    case "tv":
      return <TvSummary entries={entries} onSelect={onSelect} />;
    case "cellular":
      return <CellularSummary entries={entries} onSelect={onSelect} />;
    case "wireless":
      return <WirelessSummary entries={entries} onSelect={onSelect} />;
    case "aviation":
      return <AviationSummary entries={entries} onSelect={onSelect} />;
    case "voice":
      return <VoiceSummary entries={entries} onSelect={onSelect} />;
    case "devices":
      return <DevicesSummary entries={entries} onSelect={onSelect} />;
    default:
      return null;
  }
}

type SProps = { entries: Entry[]; onSelect: (s: Selection) => void };

const pick = (e: Entry, onSelect: SProps["onSelect"]) => () => onSelect({ radio: e.radio, freq: e.s.freq });

function Strength({ db }: { db: number }) {
  return (
    <span className="meter" title={tr("{db} dB above the noise", { db: num(db) })}>
      <span style={{ width: `${Math.max(4, Math.min(100, (db / 50) * 100))}%` }} />
    </span>
  );
}

/** A box on a group's page: a title with how many, then what is in it. */
function Section({ title, count, children }: { title: ReactNode; count?: number; children: ReactNode }) {
  return (
    <section className="summary">
      <h3 className="summary-title">
        {title}
        {count !== undefined && <span className="n">{count}</span>}
      </h3>
      {children}
    </section>
  );
}

type Thing = {
  key: string;
  name: ReactNode;
  /** One line of facts under the name. */
  sub?: ReactNode;
  /** On the right: the frequency, a level, a count. */
  aside?: ReactNode;
  /** On the left: a button (listen). */
  lead?: ReactNode;
  /** Opens the signal's card. */
  open?: () => void;
  playing?: boolean;
  hiddenName?: boolean;
};

/** The one way a group's page lists its things: name first, facts under it, the frequency on the right. */
function Things({ items }: { items: Thing[] }) {
  return (
    <ul className="things">
      {items.map((t) => (
        <li key={t.key} className={`${t.lead ? "has-lead" : ""}${t.playing ? " playing" : ""}`}>
          {t.lead}
          <div className="thing-main">
            {t.open ? (
              <button className={`link thing-name${t.hiddenName ? " hidden-ssid" : ""}`} onClick={t.open}>
                {t.name}
              </button>
            ) : (
              <span className="thing-name">{t.name}</span>
            )}
            {t.sub && <div className="thing-sub">{t.sub}</div>}
          </div>
          {t.aside && <div className="thing-aside">{t.aside}</div>}
        </li>
      ))}
    </ul>
  );
}

/** Listen with one click, for stations and voice channels. */
function ListenButton({ e, mode, name }: { e: Entry; mode: Parameters<typeof settingsFor>[0]; name: string }) {
  const snap = useStore();
  const playing = !!snap.listening && Math.abs(snap.listening.freqHz - shownFreq(e)) < (mode === "wfm" ? 150e3 : 5e3);
  return (
    <button
      className="icon-btn"
      disabled={!playing && !store.canListen(shownFreq(e))}
      title={playing ? undefined : (store.whyNot("listen", shownFreq(e)) ?? undefined)}
      aria-label={playing ? tr("Stop listening") : tr("Listen to {name}", { name })}
      aria-pressed={playing}
      onClick={() => (playing ? void store.endListening() : store.listen(shownFreq(e), settingsFor(mode), e.emitter?.id))}
    >
      <Headphones size={16} aria-hidden="true" />
    </button>
  );
}

/** A DAB station played with one click: the ensemble from its block centre, or only the station when another of
 *  the same ensemble already plays. */
function DabStationButton({ e, sid, name }: { e: Entry; sid: string; name: string }) {
  const snap = useStore();
  const hz = dabBlockCentre(shownFreq(e));
  const l = snap.listening;
  const here = hz !== null && l?.settings.mode === "dab" && Math.abs(l.freqHz - hz) < 1e3 ? l : null;
  const playing = !!here && (here.settings.dabSid ?? here.dab?.sid) === sid;
  const why = hz === null ? null : store.whyNot("listen", hz);
  return (
    <button
      className="icon-btn"
      disabled={!playing && (hz === null || !!why)}
      title={playing ? undefined : (why ?? undefined)}
      aria-label={playing ? tr("Stop listening") : tr("Listen to {name}", { name })}
      aria-pressed={playing}
      onClick={() => {
        if (playing) void store.endListening();
        else if (here) store.tune({ settings: { ...here.settings, dabSid: sid } });
        else if (hz !== null) store.listen(hz, dabSettings(sid), e.emitter?.id);
      }}
    >
      <Headphones size={16} aria-hidden="true" />
    </button>
  );
}

function RadioSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  const fm = entries.filter((e) => e.identity?.class.startsWith("fm_broadcast")).sort((a, b) => shownFreq(a) - shownFreq(b));
  const dab = entries
    .filter((e) => e.identity?.class === "ofdm_dab" || e.identity?.class === "dab")
    .sort((a, b) => shownFreq(a) - shownFreq(b));
  if (!fm.length && !dab.length) return <Empty idle={tr("FM and DAB+ stations show up here. Start the scan.")} busy={tr("No station yet. Checking signals one by one.")} />;
  return (
    <>
      {fm.length > 0 && (
        <Section title={tr("FM stations")} count={fm.length}>
          <Things
            items={fm.map((e) => {
              const name = e.emitter?.label || e.rds?.ps.trim() || tr("Unnamed station");
              return {
                key: e.key,
                name,
                sub: e.rds?.rt || undefined,
                lead: <ListenButton e={e} mode="wfm" name={name} />,
                playing: !!snap.listening && Math.abs(snap.listening.freqHz - shownFreq(e)) < 150e3,
                aside: (
                  <>
                    {f(shownFreq(e))}
                    <Strength db={e.s.peak_db} />
                  </>
                ),
                open: pick(e, onSelect),
              };
            })}
          />
        </Section>
      )}
      {dab.map((e) => {
        const d = e.identity?.dab;
        const block = dabBlock(shownFreq(e));
        const named = d?.services.filter((s) => s.label) ?? [];
        const where = [block && tr("block {block}", { block }), f(shownFreq(e))].filter(Boolean).join(", ");
        return (
          <Section
            key={e.key}
            title={
              <button className="link" onClick={pick(e, onSelect)}>
                {d?.ensemble ?? (block ? tr("DAB ensemble {block}", { block }) : tr("DAB ensemble"))}
              </button>
            }
            count={named.length || undefined}
          >
            <p className="note small summary-meta">
              {where}
              {!named.length && `. ${d ? tr("too weak for names") : tr("no names yet")}`}
            </p>
            {named.length > 0 && (
              <Things
                items={named.map((s) => {
                  const audio = s.kind === "dab+" || s.kind === "dab";
                  const l = snap.listening;
                  const playing = l?.settings.mode === "dab" && Math.abs(l.freqHz - (dabBlockCentre(shownFreq(e)) ?? 0)) < 1e3 && (l.settings.dabSid ?? l.dab?.sid) === s.sid;
                  return {
                    key: String(s.sid),
                    name: s.label,
                    // what is on, while it plays
                    sub: (playing && l?.dab?.label) || dabKind(s.kind),
                    lead: audio ? <DabStationButton e={e} sid={s.sid} name={s.label ?? s.sid} /> : undefined,
                    playing,
                    aside: s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : undefined,
                  };
                })}
              />
            )}
          </Section>
        );
      })}
    </>
  );
}

function TvSummary({ entries, onSelect }: SProps) {
  const tv = entries.filter((e) => e.identity && e.family === "tv").sort((a, b) => shownFreq(a) - shownFreq(b));
  if (!tv.length) return <Empty idle={tr("TV multiplexes show up here. Start the scan.")} busy={tr("No multiplex yet.")} />;
  return (
    <Section title={tr("Multiplexes")} count={tv.length}>
      <Things
        items={tv.map((e) => {
          const mid = (e.s.freq_lo + e.s.freq_hi) / 2;
          const ch = tvChannel(tvChannelCentre(mid) ?? mid);
          return {
            key: e.key,
            name: ch ? tr("Channel {n}", { n: ch }) : tr("Multiplex"),
            sub: classLabel(e.identity!, e.rds),
            aside: f(mid),
            open: pick(e, onSelect),
          };
        })}
      />
    </Section>
  );
}

function CellularSummary({ entries, onSelect }: SProps) {
  // carriers in frequency order; of the pieces of one carrier, one that read the cell's SIB1 first
  const lte = entries
    .filter((e) => e.identity?.lte)
    .sort((a, b) => a.identity!.lte!.freq_hz - b.identity!.lte!.freq_hz || Number(!!b.identity!.lte!.cell?.sib1) - Number(!!a.identity!.lte!.cell?.sib1));
  const gsm = entries.filter((e) => e.identity?.gsm?.mcc).sort((a, b) => shownFreq(a) - shownFreq(b));
  const other = entries.filter((e) => e.identity && !e.identity.lte && !e.identity.gsm);
  if (!lte.length && !gsm.length && !other.length) return <Empty idle={tr("Base stations show up here. Start the scan.")} busy={tr("No base station yet.")} />;
  // one row per carrier: pieces of one carrier point at the same EARFCN
  const seen = new Set<number>();
  const carriers = lte.filter((e) => {
    const k = Math.round(e.identity!.lte!.freq_hz / 1e5);
    if (seen.has(k)) return false;
    seen.add(k);
    return true;
  });
  return (
    <>
      {carriers.length > 0 && (
        <Section title="LTE" count={carriers.length}>
          <table className="cells">
            <thead>
              <tr>
                <th scope="col">{tr("Network")}</th>
                <th scope="col">{tr("Band")}</th>
                <th scope="col">TAC</th>
                <th scope="col">{tr("eNodeB-cell")}</th>
                <th scope="col">PCI</th>
                <th scope="col" className="num">
                  {tr("Frequency")}
                </th>
              </tr>
            </thead>
            <tbody>
              {carriers.map((e) => {
                const c = e.identity!.lte!;
                const sib = c.cell?.sib1;
                const mib = c.cell?.mib;
                return (
                  <tr key={e.key}>
                    <th scope="row">
                      <button className="link" onClick={pick(e, onSelect)}>
                        {sib?.plmns.length ? sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ") : tr("unknown network")}
                      </button>
                    </th>
                    <td>
                      {c.band ?? "–"}
                      {mib && `, ${num(lteWidthMhz(mib.n_rb), lteWidthMhz(mib.n_rb) % 1 ? 1 : 0)} MHz`}
                    </td>
                    <td className="num">{sib?.tac ?? "–"}</td>
                    <td className="num">{sib ? `${sib.enb_id}-${sib.local_cell}` : "–"}</td>
                    <td>{c.cells.map((x) => x.pci).join(", ") || "–"}</td>
                    <td className="num">{f(c.freq_hz)}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
          {other.length > 0 && (
            <p className="note small summary-meta">
              {trn(other.length, "Plus {n} LTE/5G carrier with no cell read.", "Plus {n} LTE/5G carriers with no cell read.")}
            </p>
          )}
        </Section>
      )}
      {gsm.length > 0 && (
        <Section title="GSM" count={gsm.length}>
          <table className="cells">
            <thead>
              <tr>
                <th scope="col">{tr("Network")}</th>
                <th scope="col">LAC</th>
                <th scope="col">{tr("Cell")}</th>
                <th scope="col" className="num">
                  {tr("Frequency")}
                </th>
              </tr>
            </thead>
            <tbody>
              {gsm.map((e) => {
                const g = e.identity!.gsm!;
                return (
                  <tr key={e.key}>
                    <th scope="row">
                      <button className="link" onClick={pick(e, onSelect)}>
                        {operatorName(g.mcc!, g.mnc!)}
                      </button>
                    </th>
                    <td className="num">{g.lac ?? "–"}</td>
                    <td className="num">{g.cell_id ?? "–"}</td>
                    <td className="num">{f(shownFreq(e))}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </Section>
      )}
      {!carriers.length && other.length > 0 && (
        <Section title="LTE / 5G" count={other.length}>
          <p className="note small summary-meta">
            {trn(other.length, "Plus {n} LTE/5G carrier with no cell read.", "Plus {n} LTE/5G carriers with no cell read.")}
          </p>
        </Section>
      )}
    </>
  );
}

function WirelessSummary({ entries, onSelect }: SProps) {
  const wifi = entries.filter((e) => e.family === "wifi" && e.identity);
  // every network once, with the signal it was last heard on
  const networks = new Map<string, { n: SeenNetwork; e: Entry }>();
  for (const e of wifi)
    for (const n of e.identity?.wifi?.networks ?? []) {
      const had = networks.get(n.bssid);
      if (!had || n.last > had.n.last) networks.set(n.bssid, { n, e });
    }
  const named = [...networks.values()].sort((a, b) => (a.n.channel ?? 99) - (b.n.channel ?? 99) || b.n.level_db - a.n.level_db);
  // pieces of a channel whose networks are already named say nothing new
  const namedChannels = new Set(named.map(({ n }) => n.channel));
  const unnamed = wifi.filter(
    (e) => !e.identity?.wifi?.networks.length && !namedChannels.has(wifiChannel((e.s.freq_lo + e.s.freq_hi) / 2)),
  );
  const ble = entries.filter((e) => e.identity?.ble);
  const devices = ble.flatMap((e) => e.identity!.ble!.devices);
  const kinds = new Map<string, number>();
  for (const d of devices) kinds.set(d.category, (kinds.get(d.category) ?? 0) + 1);
  if (!wifi.length && !ble.length) return <Empty idle={tr("Wi-Fi networks and Bluetooth show up here. Start the scan.")} busy={tr("Nothing in 2.4 and 5 GHz yet.")} />;
  return (
    <>
      {(named.length > 0 || unnamed.length > 0) && (
        <Section title={tr("Wi-Fi networks")} count={named.length || undefined}>
          <Things
            items={[
              ...named.map(({ n, e }) => ({
                key: n.bssid,
                name: ssidLabel(n),
                hiddenName: n.ssid === null,
                sub: [securityLabel(n.security), n.local && tr("virtual address")].filter(Boolean).join(", "),
                aside: [n.channel !== null && tr("channel {n}", { n: n.channel }), `${num(n.level_db)} dBFS`].filter(Boolean).join(", "),
                open: pick(e, onSelect),
              })),
              ...unnamed.map((e) => {
                const ch = wifiChannel((e.s.freq_lo + e.s.freq_hi) / 2);
                return {
                  key: e.key,
                  name: ch ? tr("Wi-Fi, channel {n}", { n: ch }) : "Wi-Fi",
                  sub: tr("network name not heard yet"),
                  aside: f(shownFreq(e)),
                  open: pick(e, onSelect),
                };
              }),
            ]}
          />
        </Section>
      )}
      {ble.length > 0 && (
        <Section title="Bluetooth" count={devices.length}>
          <Things
            items={[...kinds]
              .sort((a, b) => b[1] - a[1])
              .map(([k, n]) => ({ key: k, name: categoryLabel(k), aside: `×${n}`, open: pick(ble[0], onSelect) }))}
          />
        </Section>
      )}
    </>
  );
}

function AviationSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  const adsb = entries.find((e) => e.identity?.class === "adsb");
  const voice = entries.filter((e) => e.identity?.class === "am_voice").sort((a, b) => shownFreq(a) - shownFreq(b));
  const navaids = entries.filter((e) => e.identity?.vor).sort((a, b) => shownFreq(a) - shownFreq(b));
  const sondes = entries.filter((e) => e.identity?.sonde);
  const sky = skyOf(snap, adsb?.identity?.adsb);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const planes = sky.length;
  const liveSondes = snap.sonde?.sondes ?? [];
  const savedSondes = sondes.filter((e) => !liveSondes.some((s) => s.serial === e.identity!.sonde!.serial));
  return (
    <>
      <ToolPanel
        icon={Plane}
        title={tr("Aircraft (ADS-B)")}
        about={
          planes
            ? trn(planes, "Lately {n} aircraft.", "Lately {n} aircraft.")
            : adsb
              ? tr("Aircraft transponders are on the air.")
              : tr("Aircraft transmit on 1090 MHz. With an indoor antenna you usually hear only a few.")
        }
        status={trn(planes, "{n} aircraft in the last minute.", "{n} aircraft in the last minute.")}
        active={!!snap.tracking}
        blocked={store.whyNot("track", 1090e6)}
        actions={
          <button
            className={`btn${snap.tracking ? "" : " primary"}`}
            onClick={() => (snap.tracking ? store.endTracking() : store.track(1090e6, adsb?.emitter?.id))}
            disabled={!snap.tracking && !store.canDo("track", 1090e6)}
          >
            <Plane className="icon" size={16} aria-hidden="true" /> {snap.tracking ? tr("Stop tracking") : tr("Track aircraft")}
          </button>
        }
      />
      {(snap.tracking || sky.length > 0) && (
        <Section title={tr("Aircraft")} count={planes}>
          {(snap.tracking || sky.some((a) => a.lat !== null)) && <AircraftMap aircraft={sky} home={home} />}
          {sky.length > 0 && <AircraftTable aircraft={sky} home={home} now={snap.tracking?.seconds} />}
        </Section>
      )}
      <Vdl2Section />
      {navaids.length > 0 && (
        <Section title={tr("Navigation beacons")} count={navaids.length}>
          <Things
            items={navaids.map((e) => {
              const v = e.identity!.vor!;
              return {
                key: e.key,
                name: `${v.kind === "ils" ? "ILS" : "VOR"} ${v.ident ?? "?"}`,
                sub: [
                  v.kind === "vor" && v.radial_deg !== null && tr("you are on radial {deg}°", { deg: Math.round(v.radial_deg) }),
                  v.ident && toMorse(v.ident),
                ]
                  .filter(Boolean)
                  .join(", "),
                aside: f(shownFreq(e)),
                open: pick(e, onSelect),
              };
            })}
          />
        </Section>
      )}
      {(liveSondes.length > 0 || savedSondes.length > 0) && (
        <Section title={tr("Radiosondes")} count={liveSondes.length + savedSondes.length}>
          <Things
            items={[
              ...liveSondes.map((s) => ({
                key: `live-${s.serial}`,
                name: tr("Radiosonde {serial}", { serial: s.serial }),
                sub: tr("tracking, {facts}", { facts: sondeFacts(s, home).join(", ") }),
                aside: snap.sonde ? f(snap.sonde.freqHz) : undefined,
              })),
              ...savedSondes.map((e) => ({
                key: e.key,
                name: tr("Radiosonde {serial}", { serial: e.identity!.sonde!.serial }),
                sub: sondeFacts(e.identity!.sonde!, home).join(", "),
                aside: f(shownFreq(e)),
                open: pick(e, onSelect),
              })),
            ]}
          />
        </Section>
      )}
      {voice.length > 0 && (
        <Section title={tr("Voice channels")} count={voice.length}>
          <Things
            items={voice.map((e) => {
              const name = e.emitter?.label || f(shownFreq(e));
              return {
                key: e.key,
                name,
                sub: e.emitter?.label ? f(shownFreq(e)) : undefined,
                lead: <ListenButton e={e} mode={guessMode(e)} name={name} />,
                playing: !!snap.listening && Math.abs(snap.listening.freqHz - shownFreq(e)) < 5e3,
                aside: <Strength db={e.s.peak_db} />,
                open: pick(e, onSelect),
              };
            })}
          />
        </Section>
      )}
    </>
  );
}

function VoiceSummary({ entries, onSelect }: SProps) {
  const tetra = entries.filter((e) => e.identity?.tetra);
  const dect = entries.filter((e) => e.identity?.dect);
  const dmr = entries.filter((e) => e.identity?.dmr);
  const other = entries.filter((e) => e.identity && !e.identity.tetra && !e.identity.dect && !e.identity.dmr);
  const items: Thing[] = [
    ...tetra.map((e) => {
      const t = e.identity!.tetra!;
      return {
        key: e.key,
        name: `TETRA ${t.mcc}/${t.mnc}`,
        sub: `${country(t.mcc)}, ${tr("colour code {cc}", { cc: t.colour })}`,
        aside: f(shownFreq(e)),
        open: pick(e, onSelect),
      };
    }),
    ...dmr.map((e) => {
      const d = e.identity!.dmr!;
      const last = d.calls.at(-1);
      return {
        key: e.key,
        name: "DMR",
        sub: [
          sourcesText(d.sources),
          d.colour_codes.length > 0 && tr("colour code {cc}", { cc: d.colour_codes.join(", ") }),
          last &&
            (last.group
              ? tr("last group {target} ← {source}", { target: last.target, source: last.source })
              : tr("last radio {target} ← {source}", { target: last.target, source: last.source })),
        ]
          .filter(Boolean)
          .join(", "),
        aside: f(shownFreq(e)),
        open: pick(e, onSelect),
      };
    }),
    ...dect.map((e) => ({
      key: e.key,
      name: tr("DECT base"),
      sub: e.identity!.dect!.bases.map((b) => `${dectMaker(b.ari_class, b.emc)} ${b.rfpi}`).join(", "),
      aside: f(shownFreq(e)),
      open: pick(e, onSelect),
    })),
    ...other.map((e) => ({
      key: e.key,
      name: e.emitter?.label || classLabel(e.identity!, e.rds),
      aside: f(shownFreq(e)),
      open: pick(e, onSelect),
    })),
  ];
  return (
    <>
      <AprsSection />
      {items.length === 0 ? (
        <Empty idle={tr("TETRA, DMR and DECT show up here. Start the scan.")} busy={tr("Nothing besides APRS yet.")} />
      ) : (
        <Section title={tr("Networks and radios")} count={items.length}>
          <Things items={items} />
        </Section>
      )}
    </>
  );
}

function DevicesSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  // on signals' cards, saved from earlier monitoring (also the ones started here, with no card), heard right now
  const all: { e?: Entry; d: IsmDevice }[] = [
    ...entries.flatMap((e) => (e.identity?.ism?.devices ?? []).map((d) => ({ e, d }))),
    ...[...store.inventory.devices.values()].map((d) => ({ d })),
    ...(snap.sensing?.devices ?? []).map((d) => ({ d })),
  ];
  const by = new Map<string, { e?: Entry; d: IsmDevice }>();
  for (const x of all) {
    const o = by.get(x.d.key);
    // a node's name may be in an older message than its latest reading; a card to open comes from either
    if (!o) by.set(x.d.key, x);
    else if (o.d.last < x.d.last) by.set(x.d.key, { e: x.e ?? o.e, d: { ...x.d, message: mergeMessage(o.d.message, x.d.message) } });
    else by.set(x.d.key, { e: o.e ?? x.e, d: { ...o.d, message: mergeMessage(x.d.message, o.d.message) } });
  }
  const devices = [...by.values()].sort((a, b) => b.d.last - a.d.last);
  const lora = devices.filter((x) => isLora(x.d.message));
  const sensors = devices.filter((x) => !isLora(x.d.message));
  const canSense = Object.keys(snap.radios).length > 0 && region().ism.some((hz) => store.canDo("sense", hz));
  // the region's short-range bands: 433 and 868 MHz in Europe, 315 and 915 in North America…; and where its LoRa
  // channels are, when no sensor band's monitor already covers them
  const r = region();
  const bands = [...r.ism.map((hz) => ({ hz, lora: false })), ...(r.ism.some((hz) => Math.abs(hz - r.lora) < 150e3) ? [] : [{ hz: r.lora, lora: true }])];
  const sensing = snap.sensing;
  const mhz = (hz: number) => `${num(hz / 1e6, hz % 1e6 === 0 ? 0 : hz % 1e5 === 0 ? 1 : 2)} MHz`;
  const things = (list: { e?: Entry; d: IsmDevice }[]) =>
    list.map(({ e, d }) => ({
      key: d.key,
      name: (
        <>
          {ismModel(d.message)}
          {ismIdentity(d.message) && <span className="icao">{ismIdentity(d.message)}</span>}
        </>
      ),
      sub: ismFacts(d.message).join(", ") || tr("no readings"),
      aside: new Date(d.last).toDateString() === new Date().toDateString() ? clock(d.last) : ago(d.last),
      open: e ? pick(e, onSelect) : undefined,
    }));
  return (
    <>
      <ToolPanel
        icon={Radar}
        title={tr("Device monitoring")}
        about={tr("Sensors and LoRa nodes transmit rarely, so it's best to listen longer on one frequency.")}
        status={
          sensing &&
          trn(sensing.devices.length, "{n} device heard on {freq}.", "{n} devices heard on {freq}.", { freq: f(sensing.freqHz) })
        }
        active={!!sensing}
        blocked={canSense ? null : store.whyNot("sense", region().ism[0])}
        actions={bands.map(({ hz, lora: forLora }) => {
          const here = sensing && Math.abs(sensing.freqHz - hz) < 150e3;
          return (
            <button key={hz} className={`btn${here ? " primary" : ""}`} disabled={!canSense} onClick={() => (here ? store.endSensing() : store.sense(hz))}>
              {here ? <Square className="icon" size={15} aria-hidden="true" /> : <Radar className="icon" size={16} aria-hidden="true" />}{" "}
              {here ? tr("End monitoring") : forLora ? `LoRa ${mhz(hz)}` : mhz(hz)}
            </button>
          );
        })}
      />
      {lora.length > 0 && (
        <Section title={tr("LoRa: Meshtastic and LoRaWAN")} count={lora.length}>
          <Things items={things(lora)} />
        </Section>
      )}
      {sensors.length > 0 && (
        <Section title={tr("Sensors and remotes")} count={sensors.length}>
          <Things items={things(sensors)} />
        </Section>
      )}
      {devices.length === 0 && <Empty idle={tr("Sensors, remotes and LoRa nodes show up here. Start the scan or a monitor above.")} busy={tr("No device yet.")} />}
    </>
  );
}

function Empty({ idle, busy }: { idle: string; busy: string }) {
  const { scanning } = useStore();
  return <p className="note summary empty">{scanning ? busy : idle}</p>;
}

export function screenColor(id: ScreenId): string {
  const family = { radio: "broadcast", tv: "tv", cellular: "cellular", wireless: "wifi", aviation: "aviation", voice: "voice", devices: "data", unknown: "unknown" }[id];
  return FAMILIES[family as keyof typeof FAMILIES].color;
}

