// A page per group of services: what is there in a form that suits it (stations to play, cells, aircraft,
// devices), above the plain list of the group's signals.
import { useState, type KeyboardEvent, type ReactNode } from "react";

import { categoryLabel } from "../ble.ts";
import { cellMessageKind, cellMessages, radioText, stationName } from "../bulletins.ts";
import { nrBand, umtsBand, umtsCellName } from "../carriers.ts";
import { channelNumber, programmeName } from "../tv.ts";
import { channelAt, channelsOf, isAt, stepChannel, type Channel } from "../channels.ts";
import { classLabel } from "../classes.ts";
import { dabKind } from "../dab.ts";
import { cdrStations, cdrTitle, programmeName as cdrProgrammeName } from "../cdr.ts";
import { hdPrograms, hdStations } from "../hdradio.ts";
import { drmName, drmPlayable, serviceName } from "../drm.ts";
import { dectMaker } from "../dect.ts";
import { auracastFacts, auracastIdentity, isAuracast } from "../auracast.ts";
import { guideOf, guideTime, onNow } from "../epg.ts";
import { btcFacts, btcIdentity, isBtc } from "../btc.ts";
import { droneFacts, droneMark, droneName, type HeardDrone } from "../drones.ts";
import { gliderFacts, gliderHz, gliderIdentity, gliderMark, isGlider } from "../gliders.ts";
import { ago, clock, num, tr, trn } from "../i18n.ts";
import { inkOfScreen, signatureOfScreen } from "../inks.ts";
import type { SeenNetwork } from "../inventory.ts";
import { hasOwnPage, ismFacts, ismIdentity, ismModel, type HeardDevice } from "../ism.ts";
import { dabSettings, drmSettings, guessMode, settingsFor } from "../listen.ts";
import { isLora, isPlaced } from "../lora.ts";
import { isMeter } from "../meters.ts";
import { toMorse } from "../morse.ts";
import { localizerOf, navaidName } from "../navaids.ts";
import { entryFacts, entryInk, entryName, entrySignature, freqText, tvName, tvPlace } from "../names.ts";
import { oddCells, oddityText } from "../odd-cells.ts";
import { gsmName, lteWidthMhz, operatorName } from "../plmn.ts";
import type { Aircraft } from "../radio/protocol.ts";
import { region } from "../region.ts";
import { dabBlock, dabBlockCentre, SCREENS, wifiChannel, type ScreenId } from "../screens.ts";
import { shownFreq, type Entry } from "../signals.ts";
import { DAB_WIDTH_HZ, listenerAt, skyOf, store, useStore, type Picturing, type Watching } from "../store.ts";
import { trunkFacts } from "../mpt1327.ts";
import { argosFacts } from "../argos.ts";
import { tetrapolFacts } from "../tetrapol.ts";
import { country } from "../tetra.ts";
import { securityLabel, ssidLabel } from "../wifi.ts";
import { sondeName, sondeTitle } from "../sonde.ts";
import { eotFacts, pagerFacts, pagerName } from "../paging.ts";
import { dmeFacts, dmeName, fmVoiceFacts, pairedMhz, videoFacts } from "../analogue.ts";
import { transportFacts } from "../r09.ts";
import { radarFacts, v2xFacts, v2xName } from "../radars.ts";
import { recent } from "../aircraft.ts";
import { geosatName } from "../geosat.ts";
import { gnssSystems } from "../satellites.ts";
import { dmrLast, modesHeard, sourcesText, voiceCallText } from "../voice.ts";
import { isWpan, WPAN_HZ } from "../zigbee.ts";
import { isZwave } from "../zwave.ts";
import { AcarsSection } from "./Acars.tsx";
import { AeroSection } from "./Aero.tsx";
import { AirbandSection } from "./Airband.tsx";
import { HamsSection } from "./Hams.tsx";
import { DscSection } from "./Dsc.tsx";
import { SarsatSection } from "./Sarsat.tsx";
import { SstvSection } from "./Sstv.tsx";
import { HfdlSection } from "./Hfdl.tsx";
import { FaxSection } from "./Fax.tsx";
import { NavtexSection } from "./Navtex.tsx";
import { SafetyNetSection } from "./SafetyNet.tsx";
import { SynopSection } from "./Synop.tsx";
import { TeletypeSection } from "./Teletype.tsx";
import { TimecodeSection } from "./Timecode.tsx";
import { MeteorsSection } from "./Trails.tsx";
import { GalileoSection } from "./Galileo.tsx";
import { HydrogenSection } from "./Hydrogen.tsx";
import { GeosatSection } from "./Geosat.tsx";
import { PassesSection } from "./Passes.tsx";
import { AircraftMap } from "./AircraftMap.tsx";
import { LoraMap } from "./LoraMap.tsx";
import { AisSection } from "./Ais.tsx";
import { AprsSection } from "./Aprs.tsx";
import { openCard, PageLink, PlayKey, type Row, Rows, Tool } from "./parts.tsx";
import { ReachBlock } from "./Reach.tsx";
import { AircraftTable } from "./SignalDetail.tsx";
import { BalloonPictures, sondeFacts } from "./Sonde.tsx";
import { AnaloguePlayer, pictureOf } from "./AnaloguePlayer.tsx";
import { TvGuideDays } from "./TvGuide.tsx";
import { TvPlayer } from "./TvPlayer.tsx";
import { Empty, Icon, IconButton, Key, LinkButton, PageHead, Part } from "./ui.tsx";
import { useSmall } from "./Glass.tsx";
import { Vdl2Section } from "./Vdl2.tsx";
import { WeatherList } from "./Weather.tsx";

export function ScreenHeader({ id }: { id: ScreenId }) {
  const snap = useStore();
  const small = useSmall();
  const screen = SCREENS.find((s) => s.id === id)!;
  const focused = snap.focus === id;
  return (
    <PageHead title={tr(screen.label)} kind={signatureOfScreen(id)} ink={inkOfScreen(id)} size={small ? 40 : 52} sub={tr(screen.about)}>
      {screen.bands && !snap.playback && (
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

/** `drones`: heard on Wi-Fi and Bluetooth, shown with the aircraft. `devices`: everything the device monitors heard,
 *  which goes to three pages: aircraft on FANET and ADS-L, Bluetooth connections, and the rest. */
export function ScreenSummary({ id, drones, devices, ...props }: Props & { id: ScreenId; drones: HeardDrone[]; devices: HeardDevice[] }) {
  switch (id) {
    case "radio":
      return <RadioSummary {...props} />;
    case "tv":
      return <TvSummary {...props} />;
    case "cellular":
      return <CellularSummary {...props} />;
    case "wireless":
      return <WirelessSummary {...props} links={devices.filter((x) => isBtc(x.d.message))} broadcasts={devices.filter((x) => isAuracast(x.d.message))} />;
    case "aviation":
      return <AviationSummary {...props} drones={drones} gliders={devices.filter((x) => isGlider(x.d.message))} />;
    case "voice":
      return <VoiceSummary {...props} />;
    case "devices":
      return <DevicesSummary {...props} all={devices} />;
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
        playing={!!listening && !["dab", "drm", "air"].includes(listening.settings.mode) && plays(listening.freqHz, e, mode === "wfm" ? 150e3 : 5e3)}
        name={name}
        disabled={!store.canListen(shownFreq(e))}
        onPlay={() => store.listen(shownFreq(e), settingsFor(mode), e.emitter?.id)}
        onStop={() => void store.endListening()}
      />
    ),
  });
}

/** A DRM station with a key that plays its first service, or stops whichever plays. */
function useDrmRow() {
  const { listening: l } = useStore();
  return (e: Entry): Row => {
    const d = e.identity!.drm!;
    const hz = shownFreq(e);
    const name = e.emitter?.label || drmName(d) || freqText(hz);
    const here = l?.settings.mode === "drm" && plays(l.freqHz, e, 1e3) ? l : null;
    const [first] = drmPlayable(d.services);
    return {
      ...rowOf(e),
      name,
      sub: here?.drm?.text || d.services.map(serviceName).filter((n) => n !== name).join(", ") || undefined,
      lead: first && (
        <PlayKey
          playing={!!here}
          name={name}
          disabled={!store.canListen(hz)}
          onPlay={() => store.listen(hz, drmSettings(d.bandwidth_hz, first.id), e.emitter?.id)}
          onStop={() => void store.endListening()}
        />
      ),
    };
  };
}

function RadioSummary({ entries, selected }: Props) {
  const channel = useChannelRow();
  const drmRow = useDrmRow();
  const fm = entries.filter((e) => e.identity?.class.startsWith("fm_broadcast")).sort(byFreq);
  const dab = entries.filter((e) => e.identity?.class === "ofdm_dab" || e.identity?.class === "dab").sort(byFreq);
  const am = entries.filter((e) => e.identity?.class === "am_broadcast").sort(byFreq);
  const drm = entries.filter((e) => e.identity?.drm).sort(byFreq);
  const cdr = cdrStations(entries).sort(byFreq);
  const hd = hdStations(entries).sort(byFreq);
  const none = !fm.length && !dab.length && !am.length && !drm.length && !cdr.length && !hd.length;
  return (
    <>
      {none && <Nothing idle={tr("FM and DAB+ stations show up here. Start the scan.")} busy={tr("No station yet. Checking signals one by one.")} />}
      {fm.length > 0 && (
        <Part title={tr("FM stations")} note={trn(fm.length, "{n} station", "{n} stations")}>
          <CannotPlay entries={fm} />
          <Rows selected={selected} items={fm.map((e) => ({ ...channel(e, "wfm", e.emitter?.label || stationName(e.rds) || e.identity!.hd?.name || tr("Unnamed station")), sub: radioText(e.rds) || undefined }))} />
        </Part>
      )}
      {hd.length > 0 && (
        <Part title="HD Radio" note={trn(hd.length, "{n} station", "{n} stations")}>
          <Rows
            selected={selected}
            items={hd.map((e) => ({ ...rowOf(e), name: e.emitter?.label || e.identity!.hd!.name || freqText(shownFreq(e)), sub: hdPrograms(e.identity!.hd!) || undefined }))}
          />
        </Part>
      )}
      {dab.map((e) => (
        <Ensemble key={e.key} e={e} selected={selected} />
      ))}
      {am.length > 0 && (
        <Part title={tr("AM stations")} note={trn(am.length, "{n} station", "{n} stations")}>
          <Rows selected={selected} items={am.map((e) => ({ ...channel(e, "am", e.emitter?.label || freqText(shownFreq(e))), side: e.emitter?.label ? freqText(shownFreq(e)) : undefined }))} />
        </Part>
      )}
      {drm.length > 0 && (
        <Part title="DRM" note={trn(drm.length, "{n} station", "{n} stations")}>
          <CannotPlay entries={drm} />
          <Rows selected={selected} items={drm.map(drmRow)} />
        </Part>
      )}
      {cdr.length > 0 && (
        <Part title="CDR" note={trn(cdr.length, "{n} station", "{n} stations")}>
          <Rows
            selected={selected}
            items={cdr.map((e) => {
              const name = cdrTitle(e) ?? freqText(shownFreq(e));
              return { ...rowOf(e), name, sub: e.identity!.cdr!.programmes.map(cdrProgrammeName).join(", ") || undefined };
            })}
          />
        </Part>
      )}
      <TimecodeSection />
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
  const why = hz === null ? null : store.whyNot("listen", hz, DAB_WIDTH_HZ);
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
  const { watching, picturing } = useStore();
  const tv = entries.filter((e) => e.identity && e.family === "tv").sort(byFreq);
  const analogue = tv.filter((e) => e.identity!.class === "analog_tv");
  const multiplexes = tv.filter((e) => e.identity!.class !== "analog_tv");
  const channels = channelsOf(tv, (hz) => store.tvCentre(hz));
  const showing = picturing && !picturing.fm ? picturing : null;
  if (!tv.length && !watching && !showing) return <Nothing idle={tr("TV multiplexes show up here. Start the scan.")} busy={tr("No multiplex yet.")} />;
  return (
    <>
      {watching && <OnTv w={watching} channels={channels} />}
      {showing && <OnScreen p={showing} name={nameOnScreen(showing, analogue)} />}
      <Channels title={tr("Channels")} note={(n) => trn(n, "{n} channel", "{n} channels")} channels={channels.filter((c) => !c.radio)} watching={watching} />
      <Channels title={tr("Radio stations")} note={(n) => trn(n, "{n} station", "{n} stations")} channels={channels.filter((c) => c.radio)} watching={watching} />
      {analogue.length > 0 && (
        <Part title={tr("Analogue TV")} note={trn(analogue.length, "{n} channel", "{n} channels")}>
          <AnalogueRows entries={analogue} selected={selected} name={tvName} />
        </Part>
      )}
      {multiplexes.length > 0 && (
        <Part title={tr("Multiplexes")} note={trn(multiplexes.length, "{n} multiplex", "{n} multiplexes")}>
          <Rows selected={selected} items={multiplexes.map((e) => ({ ...rowOf(e), name: tvName(e), sub: classLabel(e.identity!, e.rds), side: e.identity!.dvbs ? tvPlace(e) : freqText((e.s.freq_lo + e.s.freq_hi) / 2) }))} />
        </Part>
      )}
    </>
  );
}

/** The analogue picture being shown, with the key that ends it. */
function OnScreen({ p, name }: { p: Picturing; name: string }) {
  return (
    <Part title={name} note={freqText(p.freqHz)}>
      <div className="tv-watch">
        <AnaloguePlayer p={p} />
        <div className="tv-keys">
          <Key light on icon="stop" onClick={() => store.endPicture()}>
            {tr("Stop watching")}
          </Key>
        </div>
      </div>
    </Part>
  );
}

const nameOnScreen = (p: Picturing, entries: Entry[]) => {
  const e = entries.find((x) => pictureOf(x, p)?.here);
  return e ? tvName(e) : tr("Analogue TV");
};

/** Analogue TV channels or cameras, each with a key to its picture. */
function AnalogueRows({ entries, selected, name }: { entries: Entry[]; selected: Props["selected"]; name: (e: Entry) => string }) {
  const { picturing } = useStore();
  const list = entries.map((e) => ({ e, pic: pictureOf(e, picturing) }));
  // said once over the list, not at every key
  const why = [...new Set(list.map(({ pic }) => (picturing ? null : pic?.whyNot)).filter((x) => x != null))];
  return (
    <>
      {why.map((reason) => (
        <p key={reason} className="t-small muted">
          {reason}
        </p>
      ))}
      <Rows
        selected={selected}
        items={list.map(({ e, pic }) => {
          const v = e.identity!.video;
          return {
            ...rowOf(e),
            name: name(e),
            sub: v && videoFacts(v).join(", "),
            side: v ? when(v.at) : undefined,
            now: !!pic?.here || undefined,
            lead: pic ? <PlayKey watch playing={!!pic.here} name={name(e)} disabled={!!pic.whyNot} onPlay={pic.play} onStop={() => store.endPicture()} /> : undefined,
          };
        })}
      />
    </>
  );
}

const watches = (w: Watching | null, c: Channel) => !!w && w.service === c.service.id && isAt(c, w.freqHz);
const watch = (c: Channel) => store.watch(c.system, c.hz, c.widthHz, c.service.id, c.entry.emitter?.id);

/** The programme being watched, and keys to the channel before and after it, as on a set: over the whole list,
 *  from one multiplex to the next. The arrow and page keys do the same while the picture has the focus. */
function OnTv({ w, channels }: { w: Watching; channels: Channel[] }) {
  const ch = channelAt(channels, w.freqHz, w.service);
  // what the stream says now, over what recognition saved
  const live = w.status?.services.find((s) => s.id === w.service);
  const step = (n: number) => {
    const c = stepChannel(channels, w.freqHz, w.service, n);
    if (c) watch(c);
  };
  const radio = ch?.radio;
  const more = channels.filter((c) => c.live && c.radio === !!radio).length > 1;
  const keys = (e: KeyboardEvent) => {
    const n = e.key === "ArrowUp" || e.key === "PageUp" ? -1 : e.key === "ArrowDown" || e.key === "PageDown" ? 1 : 0;
    if (!n || !more) return;
    e.preventDefault();
    step(n);
  };
  const service = live?.name ? live : (ch?.service ?? live);
  const name = service ? programmeName(service) : tr("TV");
  return (
    <Part title={name} note={[live?.now ?? ch?.service.now, ch ? tvPlace(ch.entry) : freqText(w.freqHz)].filter(Boolean).join(", ")}>
      <div className="tv-watch" tabIndex={0} role="group" aria-label={name} onKeyDown={keys}>
        <TvPlayer w={w} radio={radio} />
        <div className="tv-keys">
          {more && <IconButton icon="up" label={tr("Previous channel")} onClick={() => step(-1)} />}
          {more && <IconButton icon="down" label={tr("Next channel")} onClick={() => step(1)} />}
          <Key light on icon="stop" onClick={() => store.endWatching()}>
            {radio ? tr("Stop listening") : tr("Stop watching")}
          </Key>
        </div>
      </div>
    </Part>
  );
}

/** The programmes heard, or the radio stations, each with a key to play it; another one switches, retuning if it is on
 *  another multiplex. One that can't be played (scrambled) is listed without a key. A channel whose guide is known shows
 *  its days under the row. */
function Channels({ title, note, channels, watching }: { title: string; note: (n: number) => string; channels: Channel[]; watching: Watching | null }) {
  const [open, setOpen] = useState<string | null>(null);
  if (!channels.length) return null;
  const { visit } = store.inventory;
  const now = guideTime(visit);
  const live = channels.filter((c) => c.live);
  const blocked = new Map(live.map((c) => [c.key, watching ? null : store.whyNotWatch(c.system, c.hz, c.widthHz)]));
  // said once over the list when it holds for all of them, else at those it holds for
  const why = live.length && live.every((c) => blocked.get(c.key)) ? blocked.get(live[0].key) : null;
  return (
    <Part title={title} note={note(channels.length)}>
      {why && <p className="t-small muted">{why}</p>}
      <Rows
        items={channels.map((c) => {
          const playing = watches(watching, c);
          const name = programmeName(c.service);
          const events = guideOf(visit?.guide, c, now);
          return {
            key: c.key,
            kind: c.radio ? "fm" : "tv",
            ink: c.radio ? "radio" : "tv",
            name,
            sub: [channelNumber(c.service), onNow(events, now)?.title ?? c.service.now, c.service.scrambled && tr("scrambled"), !why && blocked.get(c.key)].filter(Boolean).join(", ") || undefined,
            side: events.length ? (
              <>
                <Icon name="right" />
                {tvPlace(c.entry)}
              </>
            ) : (
              tvPlace(c.entry)
            ),
            below: events.length ? { open: open === c.key, toggle: () => setOpen(open === c.key ? null : c.key), content: <TvGuideDays events={events} now={now} /> } : undefined,
            now: playing || undefined,
            dim: !c.live || undefined,
            lead: c.live ? <PlayKey watch={!c.radio} playing={playing} name={name} disabled={!!blocked.get(c.key)} onPlay={() => watch(c)} onStop={() => store.endWatching()} /> : undefined,
          };
        })}
      />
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
  // every cell of a network sends the same ones
  const said = [
    ...lte.map((e) => ({ e, net: e.identity!.lte!.cell?.sib1?.plmns[0], pages: e.identity!.lte!.broadcasts })),
    ...gsm.map((e) => ({ e, net: { mcc: e.identity!.gsm!.mcc!, mnc: e.identity!.gsm!.mnc! }, pages: e.identity!.gsm!.broadcasts })),
  ];
  const broadcasts = [...new Map(said.flatMap(({ e, net, pages }) => cellMessages(pages).map((m) => [`${net?.mnc} ${m.text}`, { e, net, m }] as const))).values()];
  const nbiot = entries.filter((e) => e.identity?.nbiot).sort((a, b) => a.identity!.nbiot!.freq_hz - b.identity!.nbiot!.freq_hz || Number(!!b.identity!.nbiot!.plmns.length) - Number(!!a.identity!.nbiot!.plmns.length));
  const other = entries.filter((e) => e.identity && !e.identity.lte && !e.identity.nr && !e.identity.nbiot && !e.identity.umts && !e.identity.gsm);
  const umts = entries.filter((e) => e.identity?.umts).sort((a, b) => a.identity!.umts!.freq_hz - b.identity!.umts!.freq_hz || Number(!!b.identity!.umts!.plmn) - Number(!!a.identity!.umts!.plmn));
  const nr = entries
    .filter((e) => e.identity?.nr)
    .sort((a, b) => a.identity!.nr!.freq_hz - b.identity!.nr!.freq_hz || Number(!!b.identity!.nr!.sib1) - Number(!!a.identity!.nr!.sib1));
  if (!lte.length && !nr.length && !nbiot.length && !umts.length && !gsm.length && !other.length) return <Nothing idle={tr("Base stations show up here. Start the scan.")} busy={tr("No base station yet.")} />;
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
  const cells3g = once(umts, (e) => e.identity!.umts!.freq_hz);
  const cellsIot = once(nbiot, (e) => e.identity!.nbiot!.freq_hz);
  const network = (e: Entry, name: string) => <LinkButton onClick={() => openCard(e)}>{name}</LinkButton>;
  const odd = oddCells(entries.map((e) => ({ key: e.key, freq: shownFreq(e), identity: e.identity })));
  const strange = [...carriers, ...gsm].filter((e) => odd.has(e.key));
  const unread = other.length > 0 && <p className="muted">{trn(other.length, "Plus {n} LTE/5G carrier with no cell read.", "Plus {n} LTE/5G carriers with no cell read.")}</p>;
  return (
    <>
      {strange.length > 0 && (
        <Part title={tr("Unlike the rest of their network")}>
          <Rows items={strange.map((e) => ({ key: e.key, name: entryName(e), sub: odd.get(e.key)!.map(oddityText).join(", "), side: freqText(shownFreq(e)), entry: e }))} />
          <p className="t-small muted">{tr("False base stations, such as those that send scam texts, look like this, and so do cells set up badly.")}</p>
        </Part>
      )}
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
      {cells3g.length > 0 && (
        <Part wide title="3G" note={trn(cells3g.length, "{n} carrier", "{n} carriers")}>
          <Table
            head={[tr("Network"), tr("Band"), "LAC", tr("RNC-cell"), "PSC", tr("Frequency")]}
            rows={cells3g.map((e) => {
              const c = e.identity!.umts!;
              return {
                key: e.key,
                cells: [network(e, c.plmn ? operatorName(c.plmn.mcc, c.plmn.mnc) : tr("unknown network")), umtsBand(c), c.lac ?? "–", umtsCellName(c) ?? "–", [c.code, ...c.others].join(", "), freqText(c.freq_hz)],
              };
            })}
          />
        </Part>
      )}
      {cellsIot.length > 0 && (
        <Part wide title={tr("NB-IoT, for meters and trackers")} note={trn(cellsIot.length, "{n} carrier", "{n} carriers")}>
          <Table
            head={[tr("Network"), "TAC", tr("eNodeB-cell"), "PCI", tr("Frequency")]}
            rows={cellsIot.map((e) => {
              const c = e.identity!.nbiot!;
              return {
                key: e.key,
                cells: [
                  network(e, c.plmns.length ? c.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ") : tr("unknown network")),
                  c.tac ?? "–",
                  c.enb_id !== null && c.cell_id !== null ? `${c.enb_id}-${c.cell_id % 256}` : "–",
                  [c.pci, ...c.others].join(", "),
                  freqText(c.freq_hz),
                ],
              };
            })}
          />
        </Part>
      )}
      {broadcasts.length > 0 && (
        <Part title={tr("Messages to everybody")}>
          <Rows items={broadcasts.map(({ e, net, m }) => ({ key: `${e.key} ${m.key}`, name: m.text, sub: [cellMessageKind(m.kind), net && operatorName(net.mcc, net.mnc)].filter(Boolean).join(", "), side: when(m.at), entry: e }))} />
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

/** `links`: Bluetooth Classic connections, `broadcasts`: Auracast's, heard in captures or by monitoring. */
function WirelessSummary({ entries, selected, links, broadcasts }: Props & { links: HeardDevice[]; broadcasts: HeardDevice[] }) {
  const { sensing } = useStore();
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
  const monitoring = sensing?.freqHz === WPAN_HZ;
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
        <Part title="Bluetooth LE" note={trn(devices.length, "{n} device", "{n} devices")}>
          <Rows
            items={[...kinds]
              .sort((a, b) => b[1] - a[1])
              .map(([k, n]) => ({ key: k, kind: "ble" as const, ink: "wifi" as const, name: categoryLabel(k), side: `×${n}`, entry: ble[0] }))}
          />
        </Part>
      )}
      {broadcasts.length > 0 && (
        <Part title={tr("Audio for everybody (Auracast)")} note={trn(broadcasts.length, "{n} broadcast", "{n} broadcasts")}>
          <Rows
            selected={selected}
            items={broadcasts.map(({ entry, d }) => ({
              key: d.key,
              kind: "ble" as const,
              ink: "wifi" as const,
              name: auracastIdentity(d.message),
              sub: auracastFacts(d.message).join(", "),
              side: when(d.last),
              entry,
            }))}
          />
        </Part>
      )}
      <Part title="Bluetooth Classic" note={links.length ? trn(links.length, "{n} connection", "{n} connections") : undefined}>
        <Tool
          text={
            monitoring && !links.length
              ? tr("Nothing yet. A connection is heard only while something uses it.")
              : tr("Headphones, cars, keyboards and what they are connected to. They hop over the whole band, so listening for a while finds more.")
          }
          running={monitoring}
          start={tr("Monitor {band}", { band: `${num(2.4, 1)} GHz` })}
          end={tr("End monitoring")}
          blocked={store.whyNot("sense", WPAN_HZ)}
          onStart={() => store.sense(WPAN_HZ)}
          onEnd={() => store.endSensing()}
        />
        {links.length > 0 && (
          <Rows
            selected={selected}
            items={links.map(({ entry, d }) => ({
              key: d.key,
              kind: "ble" as const,
              ink: "wifi" as const,
              name: btcIdentity(d.message),
              sub: btcFacts(d.message).join(", "),
              side: when(d.last),
              entry,
            }))}
          />
        )}
      </Part>
      {!wifi.length && !ble.length && !links.length && !broadcasts.length && <Nothing idle={tr("Wi-Fi networks and Bluetooth show up here. Start the scan.")} busy={tr("Nothing in 2.4 and 5 GHz yet.")} />}
    </>
  );
}

function AviationSummary({ entries, selected, drones, gliders }: Props & { drones: HeardDrone[]; gliders: HeardDevice[] }) {
  const snap = useStore();
  const channel = useChannelRow();
  const adsb = entries.find((e) => e.identity?.class === "adsb");
  const voice = entries.filter((e) => e.identity?.class === "am_voice").sort(byFreq);
  const navaids = entries.filter((e) => e.identity?.vor || e.identity?.dme).sort(byFreq);
  const sondes = entries.filter((e) => e.identity?.sonde);
  const satellites = entries.filter((e) => e.identity?.meteor || e.identity?.lrpt || e.identity?.geosat || e.identity?.orbcomm || e.identity?.iridium || e.identity?.gnss).sort(byFreq);
  const uat = entries.find((e) => e.identity?.uat?.aircraft.length || e.identity?.uat?.weather?.length);
  const radars = entries.filter((e) => e.identity?.radar).sort(byFreq);
  const sky = skyOf(snap, adsb?.identity?.adsb);
  const uatSky = uat ? recent(uat.identity!.uat!) : [];
  const home = listenerAt(snap);
  // on the same map: what flies low and slow says where it is on 868 MHz, and drones in 2.4 GHz
  const marks = [...gliders.map(gliderMark), ...drones.map(droneMark)].filter((a): a is Aircraft => !!a);
  const live = snap.sonde?.sondes ?? [];
  const saved = sondes.filter((e) => !live.some((s) => sondeName(s) === sondeName(e.identity!.sonde!)));
  const shots = store.balloonPictures();
  const balloonShots = shots.coming.length + shots.saved.length;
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
        {(snap.tracking || marks.length > 0 || sky.some((a) => a.lat !== null)) && <AircraftMap aircraft={[...sky, ...marks]} home={home} />}
        {sky.length > 0 && <AircraftTable aircraft={sky} home={home} now={snap.tracking?.seconds} />}
        <ReachBlock aircraft={[...(adsb?.identity?.adsb?.aircraft ?? []), ...sky]} home={home} />
      </Part>
      {uat && (
        <Part title={tr("Aircraft on 978 MHz (UAT)")} note={trn(uat.identity!.uat!.aircraft.length, "{n} aircraft", "{n} aircraft")}>
          {uatSky.some((a) => a.lat !== null) && <AircraftMap aircraft={uatSky} home={home} />}
          <AircraftTable aircraft={uat.identity!.uat!.aircraft} home={home} />
          <ReachBlock aircraft={uat.identity!.uat!.aircraft} home={home} />
          {uat.identity!.uat!.uplinks > 0 && (
            <p className="t-small muted">{trn(uat.identity!.uat!.stations, "Weather and traffic from {n} ground station.", "Weather and traffic from {n} ground stations.")}</p>
          )}
          <WeatherList weather={uat.identity!.uat!.weather} />
        </Part>
      )}
      <Part title={tr("Gliders and paragliders (FANET, ADS-L)")} note={gliders.length ? trn(gliders.length, "{n} device", "{n} devices") : undefined}>
        <Tool
          text={tr("They say where they are on {freq}, a few times a minute or more. Weather stations at launch sites use it too.", { freq: freqText(gliderHz()) })}
          running={!!snap.sensing && Math.abs(snap.sensing.freqHz - gliderHz()) < 150e3}
          start={tr("Monitor {band}", { band: freqText(gliderHz()) })}
          end={tr("End monitoring")}
          blocked={store.whyNot("sense", gliderHz())}
          onStart={() => store.sense(gliderHz())}
          onEnd={() => store.endSensing()}
        />
        {gliders.length > 0 && (
          <Rows
            selected={selected}
            items={gliders.map(({ entry, d }) => ({
              key: d.key,
              kind: "adsb" as const,
              ink: "air" as const,
              name: `${ismModel(d.message)} ${gliderIdentity(d.message)}`,
              sub: gliderFacts(d.message, home).join(", ") || tr("no readings"),
              side: when(d.last),
              entry,
            }))}
          />
        )}
      </Part>
      {drones.length > 0 && (
        <Part title={tr("Drones (Remote ID)")} note={trn(drones.length, "{n} drone", "{n} drones")}>
          <Rows
            selected={selected}
            items={drones.map((d) => ({
              key: d.key,
              kind: d.entry ? entrySignature(d.entry) : ("ble" as const),
              ink: "air" as const,
              name: droneName(d.drone),
              sub: droneFacts(d.drone, home).join(", "),
              side: when(d.at),
              entry: d.entry,
            }))}
          />
        </Part>
      )}
      <AirbandSection voice={voice} selected={selected} row={(e) => ({ ...channel(e, guessMode(e), e.emitter?.label || freqText(shownFreq(e))), side: e.emitter?.label ? freqText(shownFreq(e)) : undefined })} />
      <Vdl2Section />
      <AcarsSection />
      <HfdlSection />
      <AeroSection />
      {navaids.length > 0 && (
        <Part title={tr("Navigation beacons")}>
          <Rows
            selected={selected}
            items={navaids.map((e) => {
              const d = e.identity!.dme;
              if (d) {
                // the VOR or ILS it stands beside, when that one was heard and named
                const paired = d.paired_hz === null ? undefined : navaids.find((n) => n.identity?.vor?.ident && Math.abs(shownFreq(n) - d.paired_hz!) < 10e3);
                const ident = paired?.identity!.vor!.ident;
                return { ...rowOf(e), name: dmeName(d), sub: ident ? [tr("with {navaid}", { navaid: navaidName(paired!.identity!.vor!) }), pairedMhz(d) && `${pairedMhz(d)} MHz`].filter(Boolean).join(", ") : dmeFacts(d).join(", ") };
              }
              const v = e.identity!.vor!;
              const localizer = v.kind === "gs" ? localizerOf(shownFreq(e)) : null;
              const ils = localizer && navaids.find((n) => n.identity?.vor?.kind === "ils" && Math.abs(shownFreq(n) - localizer) < 10e3);
              return {
                ...rowOf(e),
                name: navaidName(v),
                sub: [ils && tr("with {navaid}", { navaid: navaidName(ils.identity!.vor!) }), v.kind === "vor" && v.radial_deg !== null && tr("you are on radial {deg}°", { deg: Math.round(v.radial_deg) }), v.ident && toMorse(v.ident)].filter(Boolean).join(", "),
              };
            })}
          />
        </Part>
      )}
      {radars.length > 0 && (
        <Part title={tr("Radars")} note={trn(radars.length, "{n} radar", "{n} radars")}>
          <Rows selected={selected} items={radars.map((e) => ({ ...rowOf(e), name: e.emitter?.label || classLabel(e.identity!, e.rds), sub: radarFacts(e.identity!.radar!).join(", ") }))} />
        </Part>
      )}
      {satellites.length > 0 && (
        <Part title={tr("Satellites")}>
          <Rows
            selected={selected}
            items={satellites.map((e) => {
              const { meteor, lrpt, geosat, orbcomm, iridium, gnss } = e.identity!;
              if (geosat) return { ...rowOf(e), name: geosatName(geosat), sub: `${trn(geosat.files.length, "{n} kind of file", "{n} kinds of files")}, ${when(geosat.at)}` };
              if (gnss) return { ...rowOf(e), name: gnssSystems(gnss.satellites), sub: `${trn(gnss.satellites.length, "{n} satellite", "{n} satellites")}, ${when(gnss.at)}` };
              if (iridium) {
                const alt = iridium.satellites.find((s) => s.altitude_km !== null)?.altitude_km;
                return {
                  ...rowOf(e),
                  name: iridium.satellites.length ? `Iridium ${iridium.satellites.map((s) => s.id).join(", ")}` : "Iridium",
                  sub: [alt && tr("altitude {km} km", { km: Math.round(alt) }), when(iridium.at)].filter(Boolean).join(", "),
                };
              }
              return {
                ...rowOf(e),
                name: !orbcomm ? "Meteor-M LRPT" : orbcomm.satellites.length ? `Orbcomm ${orbcomm.satellites.join(", ")}` : "Orbcomm",
                sub: meteor
                  ? `${trn(meteor.apids.length, "{n} instrument channel", "{n} instrument channels")}, ${when(meteor.at)}`
                  : orbcomm
                    ? `${trn(orbcomm.packets, "{n} packet", "{n} packets")}, ${when(orbcomm.at)}`
                    : `${trn(lrpt!.lines, "{n} line of a picture", "{n} lines of a picture")}, ${when(lrpt!.at)}`,
              };
            })}
          />
        </Part>
      )}
      <GalileoSection />
      {(live.length > 0 || saved.length > 0 || balloonShots > 0) && (
        <Part title={tr("Radiosondes")}>
          <Rows
            selected={selected}
            items={[
              ...live.map((s) => ({
                key: `live-${sondeName(s)}`,
                kind: "sonde" as const,
                ink: "air" as const,
                now: true,
                name: sondeTitle(s),
                sub: tr("tracking, {facts}", { facts: sondeFacts(s, home).join(", ") }),
                side: snap.sonde ? freqText(snap.sonde.freqHz) : undefined,
              })),
              ...saved.map((e) => ({ ...rowOf(e), name: sondeTitle(e.identity!.sonde!), sub: sondeFacts(e.identity!.sonde!, home).join(", ") })),
            ]}
          />
          <BalloonPictures />
        </Part>
      )}
      <GeosatSection entries={entries} />
      <PassesSection />
      <MeteorsSection />
      <HydrogenSection />
    </>
  );
}

function VoiceSummary({ entries, selected }: Props) {
  const tetra = entries.filter((e) => e.identity?.tetra);
  const trunked = entries.filter((e) => e.identity?.mpt1327);
  const tetrapol = entries.filter((e) => e.identity?.tetrapol);
  const dect = entries.filter((e) => e.identity?.dect);
  // a channel goes under the mode heard there last, with the others after it
  const dmr = entries.filter((e) => dmrLast(e.identity?.dmr, e.identity?.voice));
  const digital = entries.filter((e) => e.identity?.voice && !dmrLast(e.identity.dmr, e.identity.voice));
  const pagers = entries.filter((e) => e.identity?.pager);
  const trains = entries.filter((e) => e.identity?.eot);
  const argos = entries.filter((e) => e.identity?.argos);
  const inSsb = (e: Entry) => e.identity?.class === "ssb_voice";
  const analogue = entries.filter((e) => inSsb(e) || (e.identity?.fmVoice && !e.identity.dmr && !e.identity.voice && !e.identity.r09)).sort(byFreq);
  const vehicles = entries.filter((e) => e.identity?.v2x).sort(byFreq);
  const transport = entries.filter((e) => e.identity?.r09).sort(byFreq);
  // what the monitors below heard is something, too
  const monitored = store.inventory.aprs.size > 0 || !!store.shipsHeard()?.ships.length || store.navtexHeard().length > 0 || store.safetynetHeard().length > 0 || !!store.inventory.visit?.teletype || store.charts().saved.length > 0 || store.hamsHeard().length > 0 || store.sstvHeard().length > 0 || store.dscHeard().length > 0 || store.beaconsHeard().length > 0;
  const other = entries.filter(
    (e) => e.identity && !e.identity.tetra && !e.identity.mpt1327 && !e.identity.tetrapol && !e.identity.dect && !e.identity.dmr && !e.identity.voice && !e.identity.pager && !e.identity.eot && !e.identity.argos && !e.identity.fmVoice && !e.identity.v2x && !e.identity.r09,
  );
  const channel = useChannelRow();
  const items: Row[] = [
    ...tetra.map((e) => {
      const t = e.identity!.tetra!;
      return { ...rowOf(e), name: `TETRA ${t.mcc}/${t.mnc}`, sub: `${country(t.mcc)}, ${tr("colour code {cc}", { cc: t.colour })}` };
    }),
    ...trunked.map((e) => ({ ...rowOf(e), name: e.emitter?.label || `MPT 1327, ${tr("system {n}", { n: e.identity!.mpt1327!.system })}`, sub: trunkFacts(e.identity!.mpt1327!) })),
    ...tetrapol.map((e) => ({ ...rowOf(e), name: e.emitter?.label || "TETRAPOL", sub: tetrapolFacts(e.identity!.tetrapol!) })),
    ...dmr.map((e) => {
      const d = e.identity!.dmr!;
      const last = d.calls.at(-1);
      return {
        ...rowOf(e),
        name: e.emitter?.label || modesHeard(d, e.identity!.voice).join(", "),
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
      return { ...rowOf(e), name: e.emitter?.label || modesHeard(e.identity!.dmr, v).join(", "), sub: last ? voiceCallText(last) : tr("nobody named yet") };
    }),
    ...dect.map((e) => ({
      ...rowOf(e),
      name: e.emitter?.label || tr("DECT base"),
      sub: e.identity!.dect!.bases.map((b) => `${dectMaker(b.ari_class, b.emc)} ${b.rfpi}`).join(", "),
    })),
    ...pagers.map((e) => ({ ...rowOf(e), name: e.emitter?.label || pagerName(e.identity!.pager!), sub: pagerFacts(e.identity!.pager!).join(", ") })),
    ...trains.flatMap((e) =>
      e.identity!.eot!.units.map((u) => ({ ...rowOf(e), key: `${rowOf(e).key}-${u.unit}`, name: tr("End of train {unit}", { unit: u.unit }), sub: [...eotFacts(u), when(u.seen)].join(", ") })),
    ),
    ...argos.flatMap((e) => e.identity!.argos!.platforms.map((p) => ({ ...rowOf(e), key: `${rowOf(e).key}-${p.id}`, name: `Argos ${p.id}`, sub: [...argosFacts(p), when(p.seen)].join(", ") }))),
    ...other.map((e) => ({ ...rowOf(e), name: e.emitter?.label || classLabel(e.identity!, e.rds), sub: ["sstv", "sarsat"].includes(e.identity!.class) ? entryFacts(e) : undefined })),
  ];
  return (
    <>
      {items.length > 0 && (
        <Part title={tr("Networks and radios")}>
          <Rows selected={selected} items={items} />
        </Part>
      )}
      {analogue.length > 0 && (
        <Part title={tr("Voice channels")}>
          <CannotPlay entries={analogue} />
          <Rows
            selected={selected}
            items={analogue.map((e) => ({
              ...channel(e, inSsb(e) ? guessMode(e) : "nfm", e.emitter?.label || freqText(shownFreq(e))),
              sub: inSsb(e) ? tr("SSB voice") : fmVoiceFacts(e.identity!.fmVoice!).join(", ") || tr("FM voice"),
              side: e.emitter?.label ? freqText(shownFreq(e)) : undefined,
            }))}
          />
        </Part>
      )}
      {vehicles.length > 0 && (
        <Part title={tr("Vehicles (V2X)")}>
          <Rows selected={selected} items={vehicles.map((e) => ({ ...rowOf(e), name: e.emitter?.label || v2xName(e.identity!.v2x!), sub: v2xFacts(e.identity!.v2x!).join(", ") }))} />
        </Part>
      )}
      {transport.length > 0 && (
        <Part title={tr("Buses and trams (R09)")}>
          <Rows
            selected={selected}
            items={transport.map((e) => ({
              ...channel(e, "nfm", e.emitter?.label || freqText(shownFreq(e))),
              sub: transportFacts(e.identity!.r09!),
              side: e.emitter?.label ? freqText(shownFreq(e)) : undefined,
            }))}
          />
        </Part>
      )}
      <AprsSection />
      <HamsSection />
      <SstvSection />
      <AisSection />
      <DscSection />
      <NavtexSection />
      <SafetyNetSection />
      <SarsatSection />
      <FaxSection />
      <TeletypeSection />
      <SynopSection />
      {items.length === 0 && analogue.length === 0 && vehicles.length === 0 && !monitored && <Nothing idle={tr("TETRA, DMR, D-STAR, P25, DECT, pagers and ships show up here. Start the scan.")} busy={tr("No networks or radios yet.")} />}
    </>
  );
}

function DevicesSummary({ entries, selected, all }: Props & { all: HeardDevice[] }) {
  const snap = useStore();
  // cameras and drones sending their picture in FM
  const video = entries.filter((e) => e.identity?.class === "fm_video").sort(byFreq);
  // the same monitors hear aircraft, drones and Bluetooth, which have their own pages
  const devices = all.filter((x) => !hasOwnPage(x.d.message));
  const sensing = snap.sensing;
  const home = listenerAt(snap);
  const placed = devices.filter((x) => isLora(x.d.message) && isPlaced(x.d.message));
  const map = placed.length > 0 && <LoraMap devices={placed} home={home} />;
  // what the monitor hears is listed right under its keys, not somewhere among the older devices, which go by kind
  const hearing = new Set(sensing?.devices.map((d) => d.key));
  const here = devices.filter((x) => hearing.has(x.d.key));
  const older = devices.filter((x) => !hearing.has(x.d.key));
  const lora = older.filter((x) => isLora(x.d.message));
  const meters = older.filter((x) => isMeter(x.d.message));
  const networks = older.filter((x) => isWpan(x.d.message) || isZwave(x.d.message));
  const sensors = older.filter((x) => !isLora(x.d.message) && !isMeter(x.d.message) && !isWpan(x.d.message) && !isZwave(x.d.message));
  const r = region();
  // the region's short-range bands: 433 and 868 MHz in Europe, 315 and 915 in North America…; and where its LoRa
  // channels are, when no sensor band's monitor already covers them; Zigbee's 2.4 GHz last
  const mhz = (hz: number) => `${num(hz / 1e6, hz % 1e6 === 0 ? 0 : hz % 1e5 === 0 ? 1 : 2)} MHz`;
  const bands = [
    ...r.ism.map((hz) => ({ hz, name: mhz(hz) })),
    ...(r.ism.some((hz) => Math.abs(hz - r.lora) < 150e3) ? [] : [{ hz: r.lora, name: `LoRa ${mhz(r.lora)}` }]),
    { hz: WPAN_HZ, name: `Zigbee ${num(2.4, 1)} GHz` },
  ].map((b) => ({ ...b, whyNot: store.whyNot("sense", b.hz) }));
  const links = sensing?.devices.filter((d) => isBtc(d.message)).length ?? 0;
  const flying = sensing?.devices.filter((d) => isGlider(d.message)).length ?? 0;
  // one reason for every key, or the reason of the ones that are off
  const blocked = [...new Set(bands.map((b) => b.whyNot).filter((x) => x !== null))];
  const rows = (list: typeof devices): Row[] =>
    list.map(({ entry, d }) => ({
      key: d.key,
      kind: isLora(d.message) ? "lora" : "sensor",
      ink: "data",
      name: [ismModel(d.message), ismIdentity(d.message)].filter(Boolean).join(" "),
      sub: ismFacts(d.message, home).join(", ") || tr("no readings"),
      side: when(d.last),
      entry,
    }));
  return (
    <>
      {snap.picturing?.fm && <OnScreen p={snap.picturing} name={tr("Analogue video")} />}
      <Part title={tr("Device monitoring")}>
        <p>
          {sensing
            ? sensing.freqHz === WPAN_HZ
              ? trn(here.length, "{n} Zigbee or Thread network heard.", "{n} Zigbee or Thread networks heard.")
              : trn(here.length, "{n} device heard on {freq}.", "{n} devices heard on {freq}.", { freq: freqText(sensing.freqHz) })
            : tr("Sensors and LoRa nodes transmit rarely, so it's best to listen longer on one frequency.")}
        </p>
        {links > 0 && (
          <p>
            {trn(links, "And {n} Bluetooth connection:", "And {n} Bluetooth connections:")} <PageLink id="wireless" />
          </p>
        )}
        {flying > 0 && (
          <p>
            {tr("And {n} on FANET or ADS-L:", { n: flying })} <PageLink id="aviation" />
          </p>
        )}
        <div className="line">
          {bands.map(({ hz, name, whyNot }) => {
            const on = !!sensing && Math.abs(sensing.freqHz - hz) < 150e3;
            return (
              <Key key={hz} light on={on} icon={on ? "stop" : "play"} aria-pressed={on} disabled={!!whyNot && !on} onClick={() => (on ? store.endSensing() : store.sense(hz))}>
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
        {here.length > 0 && <Rows selected={selected} items={rows(here)} />}
        {lora.length === 0 && map}
      </Part>
      {lora.length > 0 && (
        <Part title={tr("LoRa: Meshtastic, MeshCore, LoRaWAN and APRS")} note={trn(lora.length, "{n} device", "{n} devices")}>
          {map}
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
          <p className="t-small muted">{tr("Smart home networks. Zigbee and Thread encrypt what their devices say, Z-Wave not always.")}</p>
        </Part>
      )}
      {video.length > 0 && (
        <Part title={tr("Analogue video")} note={trn(video.length, "{n} transmitter", "{n} transmitters")}>
          <AnalogueRows entries={video} selected={selected} name={(e) => freqText(shownFreq(e))} />
          <p className="t-small muted">{tr("FPV drones and wireless cameras.")}</p>
        </Part>
      )}
      {sensors.length > 0 && (
        <Part title={tr("Sensors and remotes")} note={trn(sensors.length, "{n} device", "{n} devices")}>
          <Rows selected={selected} items={rows(sensors)} />
        </Part>
      )}
      {devices.length === 0 && video.length === 0 && <Nothing idle={tr("Sensors, remotes and LoRa nodes show up here. Start the scan or a monitor above.")} busy={tr("No device yet.")} />}
    </>
  );
}
