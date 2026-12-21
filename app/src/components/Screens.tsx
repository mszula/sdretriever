// A page per group of services: what is there in a form that suits it (stations to play, cells, aircraft,
// devices), above the plain list of the group's signals.
import type { ReactNode } from "react";

import { categoryLabel } from "../ble.ts";
import { nrBand } from "../carriers.ts";
import { classLabel } from "../classes.ts";
import { dabKind } from "../dab.ts";
import { dectMaker } from "../dect.ts";
import { droneFacts, droneName, type HeardDrone } from "../drones.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { inkOfScreen, signatureOfScreen } from "../inks.ts";
import type { SeenNetwork } from "../inventory.ts";
import { ismFacts, ismIdentity, ismModel } from "../ism.ts";
import { dabSettings, guessMode, settingsFor } from "../listen.ts";
import { isLora, mergeMessage } from "../lora.ts";
import { isMeter } from "../meters.ts";
import { toMorse } from "../morse.ts";
import { entryInk, entrySignature, freqText, tvName } from "../names.ts";
import { gsmName, lteWidthMhz, operatorName } from "../plmn.ts";
import type { IsmDevice } from "../radio/protocol.ts";
import { region } from "../region.ts";
import { dabBlock, dabBlockCentre, SCREENS, wifiChannel, type ScreenId } from "../screens.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { skyOf, store, useStore } from "../store.ts";
import { country } from "../tetra.ts";
import { securityLabel, ssidLabel } from "../wifi.ts";
import { sondeName } from "../sonde.ts";
import { sourcesText, voiceCallText } from "../voice.ts";
import { isWpan, WPAN_HZ } from "../zigbee.ts";
import { isZwave } from "../zwave.ts";
import { AcarsSection } from "./Acars.tsx";
import { AircraftMap } from "./AircraftMap.tsx";
import { AisSection } from "./Ais.tsx";
import { AprsSection } from "./Aprs.tsx";
import { openCard, PlayKey, Rows, Tool, type Row } from "./parts.tsx";
import { AircraftTable } from "./SignalDetail.tsx";
import { sondeFacts } from "./Sonde.tsx";
import { Empty, Key, LinkButton, PageHead, Part } from "./ui.tsx";
import { useSmall } from "./Glass.tsx";
import { Vdl2Section } from "./Vdl2.tsx";

export function ScreenHeader({ id }: { id: ScreenId }) {
  const snap = useStore();
  const small = useSmall();
  const screen = SCREENS.find((s) => s.id === id)!;
  const focused = snap.focus === id;
  return (
    <PageHead title={tr(screen.label)} kind={signatureOfScreen(id)} ink={inkOfScreen(id)} size={small ? 40 : 52} sub={tr(screen.about)}>
      {screen.bands && (
        <Key light on={focused} icon="lamp" aria-pressed={focused} onClick={() => store.focusOn(focused ? null : id)}>
          {tr("Scan only these bands")}
        </Key>
      )}
    </PageHead>
  );
}

type Props = { entries: Entry[]; selected?: Entry };

/** "14:05" today, "2 days ago" before. */
const when = (at: number) => (new Date(at).toDateString() === new Date().toDateString() ? clock(at) : ago(at));

/** `drones`: heard on Wi-Fi and Bluetooth, shown with the aircraft. */
export function ScreenSummary({ id, drones, ...props }: Props & { id: ScreenId; drones: HeardDrone[] }) {
  switch (id) {
    case "radio":
      return <RadioSummary {...props} />;
    case "tv":
      return <TvSummary {...props} />;
    case "cellular":
      return <CellularSummary {...props} />;
    case "wireless":
      return <WirelessSummary {...props} />;
    case "aviation":
      return <AviationSummary {...props} drones={drones} />;
    case "voice":
      return <VoiceSummary {...props} />;
    case "devices":
      return <DevicesSummary {...props} />;
    default:
      return null;
  }
}

/** Nothing of this kind yet: what would show up, and whether anything is under way. */
function Nothing({ idle, busy }: { idle: string; busy: string }) {
  const { scanning } = useStore();
  return <Empty title={tr("Nothing here yet")}>{scanning ? busy : idle}</Empty>;
}

/** What a row of a signal has in common on every page. */
const rowOf = (e: Entry) => ({ key: e.key, kind: entrySignature(e), ink: entryInk(e), side: freqText(shownFreq(e)), db: e.s.peak_db, entry: e });
const byFreq = (a: Entry, b: Entry) => shownFreq(a) - shownFreq(b);

/** Why none of these can be played now; said once, over the list, not at every key. */
function CannotPlay({ entries }: { entries: Entry[] }) {
  const why = entries.length && entries.every((e) => store.whyNot("listen", shownFreq(e))) ? store.whyNot("listen", shownFreq(entries[0])) : null;
  return why ? <p className="t-small muted">{why}</p> : null;
}

const plays = (hz: number, e: Entry, tolerance: number) => Math.abs(hz - shownFreq(e)) < tolerance;

/** A station or a voice channel with a key to play it at once. */
function useChannelRow() {
  const { listening } = useStore();
  return (e: Entry, mode: Parameters<typeof settingsFor>[0], name: string): Row => ({
    ...rowOf(e),
    name,
    lead: (
      <PlayKey
        playing={!!listening && listening.settings.mode !== "dab" && plays(listening.freqHz, e, mode === "wfm" ? 150e3 : 5e3)}
        name={name}
        disabled={!store.canListen(shownFreq(e))}
        onPlay={() => store.listen(shownFreq(e), settingsFor(mode), e.emitter?.id)}
        onStop={() => void store.endListening()}
      />
    ),
  });
}

function RadioSummary({ entries, selected }: Props) {
  const channel = useChannelRow();
  const fm = entries.filter((e) => e.identity?.class.startsWith("fm_broadcast")).sort(byFreq);
  const dab = entries.filter((e) => e.identity?.class === "ofdm_dab" || e.identity?.class === "dab").sort(byFreq);
  if (!fm.length && !dab.length) return <Nothing idle={tr("FM and DAB+ stations show up here. Start the scan.")} busy={tr("No station yet. Checking signals one by one.")} />;
  return (
    <>
      {fm.length > 0 && (
        <Part title={tr("FM stations")} note={trn(fm.length, "{n} station", "{n} stations")}>
          <CannotPlay entries={fm} />
          <Rows selected={selected} items={fm.map((e) => ({ ...channel(e, "wfm", e.emitter?.label || e.rds?.ps.trim() || tr("Unnamed station")), sub: e.rds?.rt }))} />
        </Part>
      )}
      {dab.map((e) => (
        <Ensemble key={e.key} e={e} selected={selected} />
      ))}
    </>
  );
}

/** A DAB ensemble and its stations. One plays from the block's centre; another of the same ensemble needs no
 *  retuning. */
function Ensemble({ e, selected }: { e: Entry; selected?: Entry }) {
  const l = useStore().listening;
  const d = e.identity?.dab;
  const block = dabBlock(shownFreq(e));
  const hz = dabBlockCentre(shownFreq(e));
  const here = hz !== null && l?.settings.mode === "dab" && Math.abs(l.freqHz - hz) < 1e3 ? l : null;
  const why = hz === null ? null : store.whyNot("listen", hz);
  const named = d?.services.filter((s) => s.label) ?? [];
  const name = d?.ensemble ?? (block ? tr("DAB ensemble {block}", { block }) : tr("DAB ensemble"));
  if (!named.length) {
    return (
      <Part title={name}>
        <Rows selected={selected} items={[{ ...rowOf(e), name: block ? tr("block {block}", { block }) : tr("DAB ensemble"), sub: d ? tr("too weak for names") : tr("no names yet") }]} />
      </Part>
    );
  }
  return (
    <Part
      title={
        <LinkButton className="as-head" onClick={() => openCard(e)}>
          {name}
        </LinkButton>
      }
      note={[trn(named.length, "{n} station", "{n} stations"), block && tr("block {block}", { block }), freqText(shownFreq(e))].filter(Boolean).join(", ")}
    >
      {why && <p className="t-small muted">{why}</p>}
      <Rows
        items={named.map((s) => {
          const audio = s.kind === "dab+" || s.kind === "dab";
          const playing = !!here && (here.settings.dabSid ?? here.dab?.sid) === s.sid;
          return {
            key: String(s.sid),
            kind: "dab",
            ink: "radio",
            name: s.label,
            // what is on, while it plays
            sub: (playing && here?.dab?.label) || dabKind(s.kind),
            side: s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : undefined,
            lead: audio ? (
              <PlayKey
                playing={playing}
                name={s.label ?? s.sid}
                disabled={hz === null || !!why}
                onPlay={() => (here ? store.tune({ settings: { ...here.settings, dabSid: s.sid } }) : hz !== null && store.listen(hz, dabSettings(s.sid), e.emitter?.id))}
                onStop={() => void store.endListening()}
              />
            ) : undefined,
          };
        })}
      />
    </Part>
  );
}

function TvSummary({ entries, selected }: Props) {
  const tv = entries.filter((e) => e.identity && e.family === "tv").sort(byFreq);
  if (!tv.length) return <Nothing idle={tr("TV multiplexes show up here. Start the scan.")} busy={tr("No multiplex yet.")} />;
  return (
    <Part title={tr("Multiplexes")} note={trn(tv.length, "{n} multiplex", "{n} multiplexes")}>
      <Rows selected={selected} items={tv.map((e) => ({ ...rowOf(e), name: tvName(e), sub: classLabel(e.identity!, e.rds), side: freqText((e.s.freq_lo + e.s.freq_hi) / 2) }))} />
    </Part>
  );
}

function Table({ head, rows }: { head: string[]; rows: { key: string; cells: ReactNode[] }[] }) {
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            {head.map((h, i) => (
              <th key={h} scope="col" className={i === head.length - 1 ? "num" : undefined}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r) => (
            <tr key={r.key}>
              {r.cells.map((c, i) => (
                <td key={i} className={i === r.cells.length - 1 ? "num" : undefined}>
                  {c}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function CellularSummary({ entries }: Props) {
  // carriers in frequency order; of the pieces of one carrier, one that read the cell's SIB1 first
  const lte = entries
    .filter((e) => e.identity?.lte)
    .sort((a, b) => a.identity!.lte!.freq_hz - b.identity!.lte!.freq_hz || Number(!!b.identity!.lte!.cell?.sib1) - Number(!!a.identity!.lte!.cell?.sib1));
  const gsm = entries.filter((e) => e.identity?.gsm?.mcc).sort(byFreq);
  const systems = ["GSM", "GSM-R"].map((name) => ({ name, cells: gsm.filter((e) => gsmName(shownFreq(e)) === name) })).filter((x) => x.cells.length > 0);
  const other = entries.filter((e) => e.identity && !e.identity.lte && !e.identity.nr && !e.identity.gsm);
  const nr = entries
    .filter((e) => e.identity?.nr)
    .sort((a, b) => a.identity!.nr!.freq_hz - b.identity!.nr!.freq_hz || Number(!!b.identity!.nr!.sib1) - Number(!!a.identity!.nr!.sib1));
  if (!lte.length && !nr.length && !gsm.length && !other.length) return <Nothing idle={tr("Base stations show up here. Start the scan.")} busy={tr("No base station yet.")} />;
  // one row per carrier: pieces of one carrier point at the same EARFCN, or the same 5G synchronisation block
  const once = (list: Entry[], hz: (e: Entry) => number) => {
    const seen = new Set<number>();
    return list.filter((e) => {
      const k = Math.round(hz(e) / 1e5);
      if (seen.has(k)) return false;
      seen.add(k);
      return true;
    });
  };
  const carriers = once(lte, (e) => e.identity!.lte!.freq_hz);
  const cells5g = once(nr, (e) => e.identity!.nr!.freq_hz);
  const network = (e: Entry, name: string) => <LinkButton onClick={() => openCard(e)}>{name}</LinkButton>;
  const unread = other.length > 0 && <p className="muted">{trn(other.length, "Plus {n} LTE/5G carrier with no cell read.", "Plus {n} LTE/5G carriers with no cell read.")}</p>;
  return (
    <>
      {carriers.length > 0 && (
        <Part wide title="LTE" note={trn(carriers.length, "{n} carrier", "{n} carriers")}>
          <Table
            head={[tr("Network"), tr("Band"), "TAC", tr("eNodeB-cell"), "PCI", tr("Frequency")]}
            rows={carriers.map((e) => {
              const c = e.identity!.lte!;
              const sib = c.cell?.sib1;
              const mib = c.cell?.mib;
              return {
                key: e.key,
                cells: [
                  network(e, sib?.plmns.length ? sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ") : tr("unknown network")),
                  [c.band ?? "–", mib && `${num(lteWidthMhz(mib.n_rb), lteWidthMhz(mib.n_rb) % 1 ? 1 : 0)} MHz`].filter(Boolean).join(", "),
                  sib?.tac ?? "–",
                  sib ? `${sib.enb_id}-${sib.local_cell}` : "–",
                  c.cells.map((x) => x.pci).join(", ") || "–",
                  freqText(c.freq_hz),
                ],
              };
            })}
          />
          {!cells5g.length && unread}
        </Part>
      )}
      {cells5g.length > 0 && (
        <Part wide title="5G" note={trn(cells5g.length, "{n} carrier", "{n} carriers")}>
          <Table
            head={[tr("Network"), tr("Band"), "TAC", tr("Cell"), "PCI", tr("Frequency")]}
            rows={cells5g.map((e) => {
              const c = e.identity!.nr!;
              const sib = c.sib1;
              const width = sib?.carrier?.width_mhz;
              return {
                key: e.key,
                cells: [
                  network(e, sib?.plmns.length ? sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ") : tr("unknown network")),
                  [nrBand(c) ?? "–", width && `${num(width)} MHz`].filter(Boolean).join(", "),
                  sib?.tac ?? "–",
                  sib?.cell_id ?? "–",
                  [c.pci, ...c.others].join(", "),
                  freqText(sib?.carrier?.center_hz ?? c.freq_hz),
                ],
              };
            })}
          />
          {unread}
        </Part>
      )}
      {systems.map(({ name, cells }) => (
        <Part key={name} wide title={name === "GSM-R" ? tr("GSM-R, the railway's network") : name} note={trn(cells.length, "{n} carrier", "{n} carriers")}>
          <Table
            head={[tr("Network"), "LAC", tr("Cell"), tr("Frequency")]}
            rows={cells.map((e) => {
              const g = e.identity!.gsm!;
              return { key: e.key, cells: [network(e, operatorName(g.mcc!, g.mnc!)), g.lac ?? "–", g.cell_id ?? "–", freqText(shownFreq(e))] };
            })}
          />
        </Part>
      ))}
      {!carriers.length && !cells5g.length && other.length > 0 && <Part title="LTE / 5G">{unread}</Part>}
    </>
  );
}

function WirelessSummary({ entries, selected }: Props) {
  const wifi = entries.filter((e) => e.family === "wifi" && e.identity);
  // every network once, with the signal it was last heard on
  const networks = new Map<string, { n: SeenNetwork; e: Entry }>();
  for (const e of wifi)
    for (const n of e.identity?.wifi?.networks.filter((x) => !x.drone) ?? []) {
      const had = networks.get(n.bssid);
      if (!had || n.last > had.n.last) networks.set(n.bssid, { n, e });
    }
  const named = [...networks.values()].sort((a, b) => (a.n.channel ?? 99) - (b.n.channel ?? 99) || b.n.level_db - a.n.level_db);
  // pieces of a channel whose networks are already named say nothing new
  const namedChannels = new Set(named.map(({ n }) => n.channel));
  const middle = (e: Entry) => (e.s.freq_lo + e.s.freq_hi) / 2;
  const unnamed = wifi.filter((e) => !e.identity?.wifi?.networks.length && !namedChannels.has(wifiChannel(middle(e))));
  const ble = entries.filter((e) => e.identity?.ble);
  const devices = ble.flatMap((e) => e.identity!.ble!.devices);
  const kinds = new Map<string, number>();
  for (const d of devices) kinds.set(d.category, (kinds.get(d.category) ?? 0) + 1);
  if (!wifi.length && !ble.length) return <Nothing idle={tr("Wi-Fi networks and Bluetooth show up here. Start the scan.")} busy={tr("Nothing in 2.4 and 5 GHz yet.")} />;
  return (
    <>
      {(named.length > 0 || unnamed.length > 0) && (
        <Part title={tr("Wi-Fi networks")} note={named.length ? trn(named.length, "{n} Wi-Fi network", "{n} Wi-Fi networks") : undefined}>
          <Rows
            selected={selected}
            items={[
              ...named.map(({ n, e }) => ({
                key: n.bssid,
                kind: "wifi" as const,
                ink: "wifi" as const,
                name: ssidLabel(n),
                dim: n.ssid === null,
                sub: [securityLabel(n.security), n.local && tr("virtual address"), `${num(n.level_db)} dBFS`].filter(Boolean).join(", "),
                side: n.channel !== null ? tr("channel {n}", { n: n.channel }) : undefined,
                entry: e,
              })),
              ...unnamed.map((e) => {
                const ch = wifiChannel(middle(e));
                return {
                  key: e.key,
                  kind: "wifi" as const,
                  ink: "wifi" as const,
                  name: ch ? tr("Wi-Fi, channel {n}", { n: ch }) : "Wi-Fi",
                  dim: true,
                  sub: tr("network name not heard yet"),
                  side: freqText(shownFreq(e)),
                  entry: e,
                };
              }),
            ]}
          />
        </Part>
      )}
      {ble.length > 0 && (
        <Part title="Bluetooth" note={trn(devices.length, "{n} device", "{n} devices")}>
          <Rows
            items={[...kinds]
              .sort((a, b) => b[1] - a[1])
              .map(([k, n]) => ({ key: k, kind: "ble" as const, ink: "wifi" as const, name: categoryLabel(k), side: `×${n}`, entry: ble[0] }))}
          />
        </Part>
      )}
    </>
  );
}

function AviationSummary({ entries, selected, drones }: Props & { drones: HeardDrone[] }) {
  const snap = useStore();
  const channel = useChannelRow();
  const adsb = entries.find((e) => e.identity?.class === "adsb");
  const voice = entries.filter((e) => e.identity?.class === "am_voice").sort(byFreq);
  const navaids = entries.filter((e) => e.identity?.vor).sort(byFreq);
  const sondes = entries.filter((e) => e.identity?.sonde);
  const sky = skyOf(snap, adsb?.identity?.adsb);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const live = snap.sonde?.sondes ?? [];
  const saved = sondes.filter((e) => !live.some((s) => sondeName(s) === sondeName(e.identity!.sonde!)));
  return (
    <>
      <Part title={tr("Aircraft (ADS-B)")}>
        <Tool
          text={
            snap.tracking
              ? trn(sky.length, "{n} aircraft in the last minute.", "{n} aircraft in the last minute.")
              : sky.length
                ? trn(sky.length, "Lately {n} aircraft.", "Lately {n} aircraft.")
                : adsb
                  ? tr("Aircraft transponders are on the air.")
                  : tr("Aircraft transmit on 1090 MHz. With an indoor antenna you usually hear only a few.")
          }
          running={!!snap.tracking}
          start={tr("Track aircraft")}
          end={tr("Stop tracking")}
          blocked={store.whyNot("track", 1090e6)}
          onStart={() => store.track(1090e6, adsb?.emitter?.id)}
          onEnd={() => store.endTracking()}
        />
        {(snap.tracking || sky.some((a) => a.lat !== null)) && <AircraftMap aircraft={sky} home={home} />}
        {sky.length > 0 && <AircraftTable aircraft={sky} home={home} now={snap.tracking?.seconds} />}
      </Part>
      {drones.length > 0 && (
        <Part title={tr("Drones (Remote ID)")} note={trn(drones.length, "{n} drone", "{n} drones")}>
          <Rows
            selected={selected}
            items={drones.map((d) => ({
              key: d.key,
              kind: entrySignature(d.entry),
              ink: "air" as const,
              name: droneName(d.drone),
              sub: droneFacts(d.drone, home).join(", "),
              side: when(d.at),
              entry: d.entry,
            }))}
          />
          <p className="t-small muted">{tr("A drone also says where its operator stands. SDRetriever doesn't show that.")}</p>
        </Part>
      )}
      <Vdl2Section />
      <AcarsSection />
      {navaids.length > 0 && (
        <Part title={tr("Navigation beacons")}>
          <Rows
            selected={selected}
            items={navaids.map((e) => {
              const v = e.identity!.vor!;
              return {
                ...rowOf(e),
                name: `${v.kind === "ils" ? "ILS" : "VOR"} ${v.ident ?? ""}`.trim(),
                sub: [v.kind === "vor" && v.radial_deg !== null && tr("you are on radial {deg}°", { deg: Math.round(v.radial_deg) }), v.ident && toMorse(v.ident)].filter(Boolean).join(", "),
              };
            })}
          />
        </Part>
      )}
      {(live.length > 0 || saved.length > 0) && (
        <Part title={tr("Radiosondes")}>
          <Rows
            selected={selected}
            items={[
              ...live.map((s) => ({
                key: `live-${sondeName(s)}`,
                kind: "sonde" as const,
                ink: "air" as const,
                now: true,
                name: tr("Radiosonde {serial}", { serial: sondeName(s) }),
                sub: tr("tracking, {facts}", { facts: sondeFacts(s, home).join(", ") }),
                side: snap.sonde ? freqText(snap.sonde.freqHz) : undefined,
              })),
              ...saved.map((e) => ({ ...rowOf(e), name: tr("Radiosonde {serial}", { serial: sondeName(e.identity!.sonde!) }), sub: sondeFacts(e.identity!.sonde!, home).join(", ") })),
            ]}
          />
        </Part>
      )}
      {voice.length > 0 && (
        <Part title={tr("Voice channels")}>
          <CannotPlay entries={voice} />
          <Rows selected={selected} items={voice.map((e) => ({ ...channel(e, guessMode(e), e.emitter?.label || freqText(shownFreq(e))), side: e.emitter?.label ? freqText(shownFreq(e)) : undefined }))} />
        </Part>
      )}
    </>
  );
}

function VoiceSummary({ entries, selected }: Props) {
  const tetra = entries.filter((e) => e.identity?.tetra);
  const dect = entries.filter((e) => e.identity?.dect);
  const dmr = entries.filter((e) => e.identity?.dmr);
  const digital = entries.filter((e) => e.identity?.voice && !e.identity.dmr);
  const other = entries.filter((e) => e.identity && !e.identity.tetra && !e.identity.dect && !e.identity.dmr && !e.identity.voice);
  const items: Row[] = [
    ...tetra.map((e) => {
      const t = e.identity!.tetra!;
      return { ...rowOf(e), name: `TETRA ${t.mcc}/${t.mnc}`, sub: `${country(t.mcc)}, ${tr("colour code {cc}", { cc: t.colour })}` };
    }),
    ...dmr.map((e) => {
      const d = e.identity!.dmr!;
      const last = d.calls.at(-1);
      return {
        ...rowOf(e),
        name: e.emitter?.label || "DMR",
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
      };
    }),
    ...digital.map((e) => {
      const v = e.identity!.voice!;
      const last = v.calls.at(-1);
      return { ...rowOf(e), name: e.emitter?.label || v.modes.join(", "), sub: last ? voiceCallText(last) : tr("nobody named yet") };
    }),
    ...dect.map((e) => ({
      ...rowOf(e),
      name: e.emitter?.label || tr("DECT base"),
      sub: e.identity!.dect!.bases.map((b) => `${dectMaker(b.ari_class, b.emc)} ${b.rfpi}`).join(", "),
    })),
    ...other.map((e) => ({ ...rowOf(e), name: e.emitter?.label || classLabel(e.identity!, e.rds) })),
  ];
  return (
    <>
      {items.length > 0 && (
        <Part title={tr("Networks and radios")}>
          <Rows selected={selected} items={items} />
        </Part>
      )}
      <AprsSection />
      <AisSection />
      {items.length === 0 && <Nothing idle={tr("TETRA, DMR, D-STAR, P25, DECT and ships show up here. Start the scan.")} busy={tr("No networks or radios yet.")} />}
    </>
  );
}

function DevicesSummary({ entries, selected }: Props) {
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
  const meters = devices.filter((x) => isMeter(x.d.message));
  const networks = devices.filter((x) => isWpan(x.d.message) || isZwave(x.d.message));
  const sensors = devices.filter((x) => !isLora(x.d.message) && !isMeter(x.d.message) && !isWpan(x.d.message) && !isZwave(x.d.message));
  const r = region();
  // the region's short-range bands: 433 and 868 MHz in Europe, 315 and 915 in North America…; and where its LoRa
  // channels are, when no sensor band's monitor already covers them; Zigbee's 2.4 GHz last
  const mhz = (hz: number) => `${num(hz / 1e6, hz % 1e6 === 0 ? 0 : hz % 1e5 === 0 ? 1 : 2)} MHz`;
  const bands = [
    ...r.ism.map((hz) => ({ hz, name: mhz(hz) })),
    ...(r.ism.some((hz) => Math.abs(hz - r.lora) < 150e3) ? [] : [{ hz: r.lora, name: `LoRa ${mhz(r.lora)}` }]),
    { hz: WPAN_HZ, name: `Zigbee ${num(2.4, 1)} GHz` },
  ].map((b) => ({ ...b, whyNot: store.whyNot("sense", b.hz) }));
  const sensing = snap.sensing;
  // one reason for every key, or the reason of the ones that are off
  const blocked = [...new Set(bands.map((b) => b.whyNot).filter((x) => x !== null))];
  const rows = (list: typeof devices): Row[] =>
    list.map(({ e, d }) => ({
      key: d.key,
      kind: isLora(d.message) ? "lora" : "sensor",
      ink: "data",
      name: [ismModel(d.message), ismIdentity(d.message)].filter(Boolean).join(" "),
      sub: ismFacts(d.message).join(", ") || tr("no readings"),
      side: when(d.last),
      entry: e,
    }));
  return (
    <>
      <Part title={tr("Device monitoring")}>
        <p>
          {sensing
            ? sensing.freqHz === WPAN_HZ
              ? trn(sensing.devices.length, "{n} Zigbee or Thread network heard.", "{n} Zigbee or Thread networks heard.")
              : trn(sensing.devices.length, "{n} device heard on {freq}.", "{n} devices heard on {freq}.", { freq: freqText(sensing.freqHz) })
            : tr("Sensors and LoRa nodes transmit rarely, so it's best to listen longer on one frequency.")}
        </p>
        <div className="line">
          {bands.map(({ hz, name, whyNot }) => {
            const here = !!sensing && Math.abs(sensing.freqHz - hz) < 150e3;
            return (
              <Key key={hz} light on={here} icon={here ? "stop" : "play"} aria-pressed={here} disabled={!!whyNot && !here} onClick={() => (here ? store.endSensing() : store.sense(hz))}>
                {name}
              </Key>
            );
          })}
        </div>
        {!sensing &&
          blocked.map((reason) => (
            <p key={reason} className="t-small muted">
              {reason}
            </p>
          ))}
      </Part>
      {lora.length > 0 && (
        <Part title={tr("LoRa: Meshtastic, MeshCore, LoRaWAN and APRS")} note={trn(lora.length, "{n} device", "{n} devices")}>
          <Rows selected={selected} items={rows(lora)} />
        </Part>
      )}
      {meters.length > 0 && (
        <Part title={tr("Utility meters")} note={trn(meters.length, "{n} meter", "{n} meters")}>
          <Rows selected={selected} items={rows(meters)} />
        </Part>
      )}
      {networks.length > 0 && (
        <Part title={tr("Zigbee, Thread and Z-Wave")} note={trn(networks.length, "{n} network", "{n} networks")}>
          <Rows selected={selected} items={rows(networks)} />
          <p className="t-small muted">{tr("Smart home networks. You see which ones are there and how many devices talk, not what they say.")}</p>
        </Part>
      )}
      {sensors.length > 0 && (
        <Part title={tr("Sensors and remotes")} note={trn(sensors.length, "{n} device", "{n} devices")}>
          <Rows selected={selected} items={rows(sensors)} />
        </Part>
      )}
      {devices.length === 0 && <Nothing idle={tr("Sensors, remotes and LoRa nodes show up here. Start the scan or a monitor above.")} busy={tr("No device yet.")} />}
    </>
  );
}
