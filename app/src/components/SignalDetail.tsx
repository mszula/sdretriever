import { Bell, BellRing, CircleDot, Download, EyeOff, Headphones, Plane, Radar, ScanSearch, Square, Star, X, ZoomIn } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import "./detail.css";
import { formatFreq, formatWidth } from "../bands.ts";
import { FAMILIES, classLabel, confidenceLabel, evidenceText, ptyName } from "../classes.ts";
import { addressKind, bleFacts, categoryLabel } from "../ble.ts";
import type { AdsbReport, Aircraft, BleReport, GsmReport, VorReport, DabReport, Dvbt2Report, DectReport, IsmDevice, LteCarrier, RdsStation, TetraCell } from "../radio/protocol.ts";
import { dectMaker } from "../dect.ts";
import { country, serviceLabel } from "../tetra.ts";
import { ismFacts, ismIdentity, ismModel } from "../ism.ts";
import { PULSES } from "../pulses.ts";
import type { SeenNetwork, Sighting } from "../inventory.ts";
import { compass, formatDistance, locate, offset, spreadM, type Estimate } from "../locate.ts";
import { securityLabel, ssidLabel, standardsLabel } from "../wifi.ts";
import { dabBlock, dabBlockCentre, tvChannel, wifiChannel } from "../screens.ts";
import { audioServices, dabKind } from "../dab.ts";
import { dabSettings, guessMode, MODES, modeInfo, settingsFor } from "../listen.ts";
import { ago, clock, locale, num, tr, trn } from "../i18n.ts";
import { toMorse } from "../morse.ts";
import { arfcnHz, lteWidthMhz, operatorName } from "../plmn.ts";
import { kindText, shownFreq, type Entry } from "../signals.ts";
import { recordingPlan, store, useStore, type Listening, type Sensing, type Tracking } from "../store.ts";
import { AircraftMap, label } from "./AircraftMap.tsx";
import { PlacesMap, STRENGTH, TX_MARK } from "./PlacesMap.tsx";
import { AprsCardBlock } from "./Aprs.tsx";
import { DmrBlock, dmrRange } from "./Dmr.tsx";
import { SondeBlock, sondeRange } from "./Sonde.tsx";
import { isLora, mergeMessage } from "../lora.ts";
import { isAprs } from "../aprs.ts";

type Props = { entry: Entry | undefined; onShow: (e: Entry) => void; onClose: () => void };

/** Decoded services that carry only data: listening stays possible, but is not the card's main action. */
const DATA_ONLY = new Set(["lte", "ofdm_lte_nr", "ble", "adsb", "tetra", "dect", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ofdm_dab", "dab", "ofdm_dvbt", "dvbt2", "ism_device", "vor", "ils_loc", "gsm", "dmr", "radiosonde", "lora"]);

/** Classes whose sound says nothing: wideband digital, or decoded data with nothing to hear. */
const NOT_AUDIO = new Set(["lte", "ofdm_lte_nr", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ble", "dvbt2", "ofdm_dvbt", "ofdm", "dab", "ofdm_dab", "gsm", "adsb", "vdl2", "lora"]);

const fmt = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);

export function SignalDetail({ entry, onShow, onClose }: Props) {
  const snap = useStore();
  if (!entry) return null;
  const { s, emitter, identity } = entry;
  const freq = shownFreq(entry);
  const rds = snap.listening && snap.listening.emitterId === emitter?.id ? (snap.listening.station ?? entry.rds) : entry.rds;
  const listenMode = guessMode(entry);
  // wide digital signals (LTE, Wi-Fi, DVB-T2…) sound like noise through any demodulator: no point offering it;
  // a signal nobody has named yet can always be listened to, it may say what it is
  const unknown = !identity || identity.family === "unknown";
  const audible =
    !NOT_AUDIO.has(identity?.class ?? "") && (s.freq_hi - s.freq_lo < 400e3 || !!identity?.class.startsWith("fm_broadcast") || unknown);
  // any connected radio that reaches the frequency: listening no longer waits for a particular one
  const canListen = audible && store.canListen(freq);
  const listeningHere = snap.listening && Math.abs(snap.listening.freqHz - freq) <= Math.max((s.freq_hi - s.freq_lo) / 2, 10e3);
  // a DAB ensemble plays from its block centre, a station at a time (the generic listening would only hiss)
  const dabHz = identity?.class === "dab" || identity?.class === "ofdm_dab" ? dabBlockCentre(freq) : null;
  const dabListening = dabHz !== null && snap.listening?.settings.mode === "dab" && Math.abs(snap.listening.freqHz - dabHz) < 1e3 ? snap.listening : null;
  const dabWhyNot = dabHz !== null ? store.whyNot("listen", dabHz) : null;
  // another station of the ensemble already playing: no retuning, the receiver keeps what it knows
  const listenDab = (sid?: string) =>
    dabListening ? store.tune({ settings: { ...dabListening.settings, dabSid: sid } }) : dabHz !== null && store.listen(dabHz, dabSettings(sid), emitter?.id);
  const listen = (mode: typeof listenMode) => store.listen(freq, settingsFor(mode, snap.listening?.settings), emitter?.id);
  const canRecognize = store.canRecognize(s);
  const trackingHere = snap.tracking && Math.abs(snap.tracking.freqHz - s.freq) < 2e6 ? snap.tracking : null;
  const canTrack = identity?.class === "adsb" && store.canDo("track", s.freq);
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const sensingHere = snap.sensing && Math.abs(snap.sensing.freqHz - freq) < 150e3 ? snap.sensing : null;
  // packets narrower than a megahertz may be a sensor, a remote or a meter: worth listening for a while
  const canSense =
    store.canDo("sense", freq) &&
    (identity?.class === "ism_device" || identity?.class === "lora" || (s.freq_hi - s.freq_lo < 1e6 && s.kind !== "continuous" && !trackingHere && identity?.class !== "adsb"));
  // narrow professional-radio channels: DMR is worth listening for (decoded services have their own blocks)
  const canDmr =
    store.canDo("dmr", freq) &&
    s.freq_hi - s.freq_lo < 300e3 &&
    dmrRange(freq) &&
    !sondeRange(freq) &&
    !["tetra", "ism_device", "gsm"].includes(identity?.class ?? "") &&
    !isAprs(freq);
  const canSonde = store.canDo("sonde", freq) && s.freq_hi - s.freq_lo < 300e3 && sondeRange(freq);
  const evidence = identity?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];
  const named = !!(emitter?.label || emitter?.note);

  return (
    <aside className="detail" aria-label={tr("Signal")}>
      <header className="detail-head">
        <div className="band">
          <span className="swatch" style={{ background: entry.color }} />
          {FAMILIES[entry.family].label}
        </div>
        <h2 className="title">{emitter?.label || (identity ? classLabel(identity, rds) : tr("Not identified yet"))}</h2>
        <div className="freq">{fmt(freq)}</div>
        <div className="head-tools">
          {emitter?.id !== undefined && <Flags emitterId={emitter.id} starred={!!emitter.starred} watched={!!emitter.watched} hidden={!!emitter.hidden} />}
          <button className="detail-close" aria-label={tr("Close")} title={tr("Close")} onClick={onClose}>
            <X size={18} aria-hidden="true" />
          </button>
        </div>
      </header>

      <div className="detail-actions">
        {listeningHere || dabListening ? (
          <button className="btn primary" onClick={() => void store.endListening()}>
            <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop listening")}
          </button>
        ) : dabHz !== null ? (
          <button
            className="btn primary"
            disabled={!!dabWhyNot}
            title={dabWhyNot ?? tr("Plays the first station; switch stations in the receiver.")}
            onClick={() => listenDab(audioServices(identity?.dab?.services ?? [])[0]?.sid)}
          >
            <Headphones className="icon" size={16} aria-hidden="true" /> {tr("Listen (DAB)")}
          </button>
        ) : (
          canListen && (
            <span className="listen-split">
              <button
                className={`btn${DATA_ONLY.has(identity?.class ?? "") ? "" : " primary"}`}
                title={modeInfo(listenMode).label}
                onClick={() => listen(listenMode)}
              >
                <Headphones className="icon" size={16} aria-hidden="true" /> {tr("Listen ({mode})", { mode: modeInfo(listenMode).short })}
              </button>
              {/* the guess can be wrong, and an unknown signal is worth trying every way */}
              <select
                className="btn mode-pick"
                aria-label={tr("Listen in another mode")}
                title={tr("Listen in another mode")}
                value=""
                onChange={(e) => e.target.value && listen(e.target.value as typeof listenMode)}
              >
                <option value="">{tr("Other mode")}</option>
                {MODES.filter((m) => m.mode !== listenMode).map((m) => (
                  <option key={m.mode} value={m.mode}>
                    {m.short}: {m.label}
                  </option>
                ))}
              </select>
            </span>
          )
        )}
        <button className="btn" onClick={() => onShow(entry)}>
          <ZoomIn className="icon" size={16} aria-hidden="true" /> {tr("Show on spectrum")}
        </button>
        {canRecognize && (
          <button className="btn" onClick={() => store.recognizeNow(s)}>
            <ScanSearch className="icon" size={16} aria-hidden="true" /> {identity ? tr("Check again") : tr("Identify now")}
          </button>
        )}
      </div>
      {listeningHere && !dabListening && (
        <p className="note small detail-hint">{snap.listening!.live ? tr("Change mode and tuning in the receiver.") : tr("Tuning…")}</p>
      )}

      {emitter?.watched && typeof Notification !== "undefined" && Notification.permission === "denied" && (
        <p className="note small">{tr("Notifications are blocked. The journal still logs it.")}</p>
      )}

      {entry.spur && <p className="warn">{tr("Probably HackRF clock interference, not a transmitter.")}</p>}

      {rds && <RdsBlock rds={rds} named={!!emitter?.label} />}
      {identity?.lte && <LteBlock lte={identity.lte} />}
      {identity?.ble && <BleBlock ble={identity.ble} />}
      {identity?.wifi && <WifiBlock wifi={identity.wifi} />}
      {identity?.dab && <DabBlock dab={identity.dab} freq={freq} listening={dabListening} whyNot={dabWhyNot} onListen={listenDab} />}
      {identity?.dvbt2 && <Dvbt2Block t2={identity.dvbt2} freq={freq} />}
      {identity?.vor && <VorBlock vor={identity.vor} />}
      {identity?.gsm && <GsmBlock gsm={identity.gsm} freq={freq} />}
      {(identity?.sonde || canSonde || (snap.sonde && Math.abs(snap.sonde.freqHz - freq) < 10e3)) && (
        <SondeBlock freq={freq} emitterId={emitter?.id} saved={identity?.sonde ?? null} canFollow={canSonde} />
      )}
      {(identity?.dmr || canDmr || (snap.dmr && Math.abs(snap.dmr.freqHz - freq) < 6.25e3)) && (
        <DmrBlock freq={freq} emitterId={emitter?.id} saved={identity?.dmr ?? null} canListen={canDmr} />
      )}
      {identity?.tetra && <TetraBlock cell={identity.tetra} />}
      {identity?.dect && <DectBlock report={identity.dect} />}
      {(sensingHere || canSense || identity?.ism) && (
        <IsmBlock sensing={sensingHere} saved={identity?.ism ?? null} canSense={canSense} emitterId={emitter?.id} freq={freq} />
      )}
      {isAprs(freq) && store.canDo("aprs", freq) && <AprsCardBlock />}
      {(trackingHere || canTrack) && (
        <AdsbBlock tracking={trackingHere} snapshot={identity?.adsb ?? null} home={home} emitterId={emitter?.id} freq={s.freq} />
      )}

      {!identity && !snap.recognition.enabled && <p className="note">{tr("Recognition is turned off in Settings.")}</p>}

      <h3 className="detail-section">{tr("Details")}</h3>
      <dl>
        {identity?.freqHz !== undefined && (
          <>
            <dt>{tr("Frequency")}</dt>
            <dd title={tr("measured {freq}", { freq: formatFreq(identity.freqHz, 4) })}>
              {identity.class === "wifi" && identity.channelHz !== undefined
                ? tr("channel {ch}, {freq}", { ch: wifiChannel(identity.channelHz) ?? "?", freq: formatFreq(identity.channelHz, 3) })
                : identity.channelHz !== undefined
                  ? tr("{freq}, offset {offset} kHz", {
                      freq: formatFreq(identity.channelHz, 3),
                      offset: num((identity.freqHz - identity.channelHz) / 1e3, 1),
                    })
                  : formatFreq(identity.freqHz, 4)}
            </dd>
          </>
        )}
        <dt>{tr("Width")}</dt>
        <dd title={tr("{from} to {to}", { from: formatFreq(s.freq_lo), to: formatFreq(s.freq_hi) })}>{formatWidth(s.freq_hi - s.freq_lo)}</dd>
        <dt>{tr("Strength")}</dt>
        <dd title={tr("average +{db} dB", { db: num(s.mean_db, 1) })}>{tr("+{db} dB above the noise floor", { db: num(s.peak_db) })}</dd>
        <dt>{tr("Transmits")}</dt>
        <dd>{kindText(s)}</dd>
        {entry.hint && (
          <>
            <dt>{tr("Band plan")}</dt>
            <dd title={tr("The band plan is only a hint. Identification relies on the signal itself.")}>{entry.hint.label}</dd>
          </>
        )}
        <dt>{tr("Radio")}</dt>
        <dd>{snap.radios[entry.radio]?.name ?? entry.radio}</dd>
        {emitter && (
          <>
            <dt>{tr("First seen")}</dt>
            <dd>{new Date(emitter.firstSeen).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })}</dd>
            <dt>{tr("Last seen")}</dt>
            <dd>{ago(emitter.lastSeen)}</dd>
            <dt>{tr("Places")}</dt>
            <dd>{emitter.places.length ? trn(emitter.places.length, "{n} place", "{n} places") : tr("none, turn on location")}</dd>
          </>
        )}
      </dl>

      {emitter && emitter.places.length > 1 && <PlacesBlock places={emitter.places} home={home} />}

      {identity && (
        <details className="detail-more why">
          <summary>
            {tr("How it was identified")} <span className="conf">({confidenceLabel(identity.confidence)})</span>
          </summary>
          <ul>
            {evidence.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
          <p className="note small">{tr("Checked {ago}.", { ago: ago(identity.at) })}</p>
        </details>
      )}

      {store.canRecord(entry) && (
        <details className="detail-more">
          <summary>{tr("Record IQ")}</summary>
          <RecordBlock entry={entry} />
        </details>
      )}

      {emitter && (
        <details className="detail-more" key={emitter.id} open={named}>
          <summary>{tr("Name and note")}</summary>
          <NameForm key={emitter.id} emitterId={emitter.id!} />
        </details>
      )}
    </aside>
  );
}

/** RDS: the station's own name (only when the card's title is the user's name for it), radiotext, the rest. */
function RdsBlock({ rds, named }: { rds: RdsStation; named: boolean }) {
  // programme type 0 is "none": not worth showing
  const pty = rds.pty ? ptyName(rds.pty, false) : null;
  return (
    <div className="rds">
      {named && <div className="ps">{rds.ps.trim() || "…"}</div>}
      {rds.rt && <div className="rt">{rds.rt}</div>}
      <div className="meta">
        {[
          `PI ${rds.pi.toString(16).toUpperCase().padStart(4, "0")}`,
          pty,
          rds.tp && tr("traffic announcements"),
          rds.af_mhz.length > 0 && tr("also on {freqs} MHz", { freqs: rds.af_mhz.map((f) => num(f, 1)).join(" / ") }),
        ]
          .filter(Boolean)
          .join(", ")}
      </div>
    </div>
  );
}

function LteBlock({ lte }: { lte: LteCarrier }) {
  const cell = lte.cell ?? null;
  const mib = cell?.mib ?? null;
  const sib = cell?.sib1 ?? null;
  const mhz = num(lte.freq_hz / 1e6, 1);
  const width = mib ? lteWidthMhz(mib.n_rb) : 0;
  return (
    <div className="rds">
      <div className="ps">
        {sib?.plmns.length ? `${sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ")}, LTE ${mhz} MHz` : `LTE ${mhz} MHz`}
      </div>
      <div className="rt">
        {[
          lte.band ? tr("band {band}", { band: lte.band }) : tr("unlisted band"),
          lte.earfcn !== null && `EARFCN ${lte.earfcn}`,
          mib && `${num(width, Number.isInteger(width) ? 0 : 1)} MHz`,
          mib && trn(mib.ports, "{n} antenna", "{n} antennas"),
        ]
          .filter(Boolean)
          .join(", ")}
      </div>
      {sib && (
        <div className="rt">
          {tr("TAC {tac}, eNodeB {enb}, cell {cell}, PCI {pci}", { tac: sib.tac, enb: sib.enb_id, cell: sib.local_cell, pci: cell!.pci })}
          {sib.barred && `, ${tr("barred")}`}
        </div>
      )}
      <div className="meta">
        {sib
          ? [
              `ECI ${sib.cell_id}`,
              sib.q_rx_lev_min_dbm !== null && tr("threshold {dbm} dBm", { dbm: sib.q_rx_lev_min_dbm }),
              sib.p_max_dbm !== null && tr("phone up to {dbm} dBm", { dbm: sib.p_max_dbm }),
              sib.sibs.length > 0 && `SIB ${sib.sibs.join(", ")}`,
            ]
              .filter(Boolean)
              .join(", ")
          : mib
            ? tr("No operator yet, waiting for SIB1. MIB in {ok} of {frames} frames.", { ok: cell!.mib_ok, frames: cell!.frames })
            : tr("Operator and cell ID will come with SIB1.")}
      </div>
      {(lte.cells.length > 1 || (!sib && lte.cells.length > 0)) && (
        <div className="facts">PCI {lte.cells.map((c) => `${c.pci} (+${num(c.above_db)} dB)`).join(", ")}</div>
      )}
    </div>
  );
}

function BleBlock({ ble }: { ble: BleReport & { at: number } }) {
  const time = clock(ble.at);
  const packets = trn(ble.packets, "{n} packet", "{n} packets");
  const from = trn(ble.devices.length, "from {n} address", "from {n} addresses");
  return (
    <div className="rds ble">
      <div className="ps">
        {ble.channels.length ? tr("Bluetooth LE, channel {ch}", { ch: ble.channels.join(", ") }) : "Bluetooth LE"}
      </div>
      <div className="meta">
        {ble.radios < ble.devices.length
          ? tr("{packets} {from}, {radios}, at {time}.", {
              packets,
              from,
              radios: trn(ble.radios, "about {n} transmitter", "about {n} transmitters"),
              time,
            })
          : tr("{packets} {from}, at {time}.", { packets, from, time })}
      </div>
      <p className="note small">{tr("Phones change their address every 10–20 minutes, so one phone may appear here several times.")}</p>
      <ul className="devices">
        {ble.devices.map((d) => {
          const facts = bleFacts(d);
          return (
            <li key={d.address}>
              <div className="what">{categoryLabel(d.category)}</div>
              <div className="meta">
                {d.address}, {addressKind(d.address_kind)}, {trn(d.packets, "{n} packet", "{n} packets")}, {num(d.level_db)} dBFS
              </div>
              {facts.length > 0 && <div className="facts">{facts.join("; ")}</div>}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

function Dvbt2Block({ t2, freq }: { t2: Dvbt2Report; freq: number }) {
  const ch = tvChannel(freq);
  const quality = t2.p1.length ? t2.p1.reduce((s, p) => s + p.quality, 0) / t2.p1.length : 0;
  return (
    <div className="rds dvbt2">
      <div className="ps">{ch ? tr("DVB-T2, channel {ch}", { ch }) : "DVB-T2"}</div>
      <div className="meta">
        {trn(t2.p1.length, "{n} P1 symbol, {pct}% match.", "{n} P1 symbols, {pct}% match.", { pct: Math.round(quality * 100) })}
      </div>
      <ul className="devices">
        {t2.preamble && (
          <li>
            <div className="what">{t2.preamble}</div>
            <div className="meta">
              {t2.preamble.includes("MISO") ? tr("two transmitters (MISO)") : tr("one transmitter (SISO)")}
              {t2.preamble.includes("Lite") ? ", T2-Lite" : ""}
            </div>
          </li>
        )}
        {t2.fft && (
          <li>
            <div className="what">FFT {t2.fft}</div>
            <div className="meta">{tr("guard interval {guards}", { guards: t2.guards ?? "" })}</div>
          </li>
        )}
        <li>
          <div className="what">{tr("{bw} MHz channel", { bw: t2.bandwidth_mhz })}</div>
          <div className="meta">
            {t2.frame_ms ? tr("T2 frame every {ms} ms", { ms: num(t2.frame_ms, 1) }) : tr("one frame in the capture")}
            {t2.mixed ? `, ${tr("mixed preambles")}` : ""}
          </div>
        </li>
      </ul>
      <p className="note small">{tr("Programme names aren't decoded yet.")}</p>
    </div>
  );
}

type DabProps = {
  dab: DabReport & { at: number };
  freq: number;
  /** Listening to this ensemble now: its live station list and what is on. */
  listening: Listening | null;
  whyNot: string | null;
  onListen: (sid: string) => void;
};

function DabBlock({ dab, freq, listening, whyNot, onListen }: DabProps) {
  const time = clock(dab.at);
  const block = dabBlock(freq) ?? "?";
  const live = listening?.dab?.services.length ? listening.dab : null;
  const named = (live?.services ?? dab.services).filter((s) => s.label);
  const playing = listening ? (listening.settings.dabSid ?? listening.dab?.sid ?? null) : null;
  return (
    <div className="rds dab">
      <div className="ps">{dab.ensemble ?? tr("DAB multiplex")}</div>
      <div className="meta">
        {dab.ensemble_id
          ? tr("Block {block}, EId {eid}, at {time}.", { block, eid: dab.ensemble_id, time })
          : tr("Block {block}, at {time}.", { block, time })}
        {named.length === 0 && ` ${tr("No station names yet.")}`}
      </div>
      <div className="facts">
        {trn(dab.frames, "{n} frame, FIC {ok}/{total}, offset {offset} kHz", "{n} frames, FIC {ok}/{total}, offset {offset} kHz", {
          ok: dab.fibs_ok,
          total: dab.fibs,
          offset: num(dab.freq_offset_hz / 1e3, 1),
        })}
      </div>
      {named.length > 0 && (
        <ul className="devices">
          {named.map((s) => {
            const audio = s.kind === "dab+" || s.kind === "dab";
            const now = playing === s.sid;
            return (
              <li key={s.sid} className="dab-station">
                <div>
                  <div className="what">{s.label}</div>
                  <div className="meta">
                    {[dabKind(s.kind), s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : null, `SId ${s.sid}`].filter(Boolean).join(", ")}
                  </div>
                  {now && listening?.dab?.label && <div className="facts">{listening.dab.label}</div>}
                </div>
                {audio &&
                  (now ? (
                    <button className="btn" onClick={() => void store.endListening()}>
                      <Square className="icon" size={14} aria-hidden="true" /> {tr("Stop")}
                    </button>
                  ) : (
                    <button
                      className="btn"
                      disabled={!!whyNot}
                      title={whyNot ?? tr("Listen to {station}", { station: s.label ?? s.sid })}
                      onClick={() => onListen(s.sid)}
                    >
                      <Headphones className="icon" size={15} aria-hidden="true" /> {tr("Listen")}
                    </button>
                  ))}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

function WifiBlock({ wifi }: { wifi: { networks: SeenNetwork[]; at: number } }) {
  const time = clock(wifi.at);
  const channels = [...new Set(wifi.networks.map((n) => n.channel).filter((c): c is number => c !== null))].sort((a, b) => a - b);
  return (
    <div className="rds wifi">
      <div className="ps">
        {channels.length ? trn(channels.length, "Wi-Fi, channel {ch}", "Wi-Fi, channels {ch}", { ch: channels.join(", ") }) : "Wi-Fi"}
      </div>
      <div className="meta">
        {trn(wifi.networks.length, "{n} network, at {time}.", "{n} networks, at {time}.", { time })}
      </div>
      <ul className="devices">
        {wifi.networks.map((n) => (
          <li key={n.bssid}>
            <div className={`what${n.ssid === null ? " hidden-ssid" : ""}`}>{ssidLabel(n)}</div>
            <div className="meta">
              {securityLabel(n.security)}, {standardsLabel(n.standards)}
              {n.channel !== null && `, ${tr("channel {ch}", { ch: n.channel })}`}
              {n.width_mhz > 20 && `, ${n.width_mhz} MHz`}
            </div>
            <div className="facts">
              {n.bssid}
              {n.local && <span title={tr("Guest network, mesh or phone hotspot")}> {tr("(virtual address)")}</span>}
              , {trn(n.beacons, "{n} beacon", "{n} beacons")}, {num(n.level_db)} dBFS
              {n.country && `, ${n.country}`}
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Where it was heard, once there is more than one spot, and from that roughly where it transmits from. */
function PlacesBlock({ places, home }: { places: Sighting[]; home: { lat: number; lon: number } | null }) {
  const last = places.at(-1)!;
  // the inventory grows the array in place: a new reading shows as a new length or a stronger last place
  const { list, spread, estimate } = useMemo(() => {
    const list = places.slice();
    return { list, spread: spreadM(list), estimate: locate(list) };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [places, places.length, last.time, last.peakDb]);
  if (spread < 100) return null;
  const dbs = list.map((p) => p.peakDb);
  return (
    <section className="places">
      <h4>{tr("Where it can be heard")}</h4>
      <PlacesMap places={list} estimate={estimate.ok ? estimate.at : null} home={home} spread={spread} />
      <div className="places-legend">
        <span>{tr("signal strength {db}", { db: signedDb(Math.min(...dbs)) })}</span>
        <span className="ramp" style={{ background: `linear-gradient(to right, ${STRENGTH.join(", ")})` }} aria-hidden="true" />
        <span>{signedDb(Math.max(...dbs))}</span>
        {estimate.ok && !estimate.at.outside && (
          <span className="tx-key">
            <span dangerouslySetInnerHTML={{ __html: TX_MARK }} /> {tr("transmitter (estimate)")}
          </span>
        )}
      </div>
      <p className="note">{estimateText(estimate, home ?? last, home !== null)}</p>
      <p className="note small">
        {trn(list.length, "{n} reading over {dist}.", "{n} readings over {dist}.", { dist: formatDistance(spread) })}{" "}
        {tr("Walls and reflections shift the strength by a few dB, so this is only an estimate.")}
      </p>
    </section>
  );
}

const signedDb = (db: number) => `${db >= 0 ? "+" : "−"}${num(Math.abs(db))} dB`;

function estimateText(e: Estimate, from: { lat: number; lon: number }, fromYou: boolean): string {
  if (!e.ok) {
    if (e.reason === "few" || e.reason === "close") return tr("Measure from 3 spots more than 150 m apart to see where it transmits from.");
    if (e.reason === "flat") return tr("The strength barely changes, so the transmitter is probably far away.");
    return tr("These readings don't show where it transmits from.");
  }
  const at = e.at;
  if (at.outside) return tr("The transmitter is probably to the {dir}, beyond these spots.", { dir: compass(at.bearingDeg) });
  const o = offset(from, at);
  const r = formatDistance(at.radiusM);
  if (o.m < at.radiusM) {
    return fromYou
      ? tr("The transmitter is near you, within about {r}.", { r })
      : tr("The transmitter is near the last spot, within about {r}.", { r });
  }
  const d = formatDistance(o.m);
  const dir = compass(o.deg);
  return fromYou
    ? tr("The transmitter is about {d} {dir} of you, ±{r}.", { d, dir, r })
    : tr("The transmitter is about {d} {dir} of the last spot, ±{r}.", { d, dir, r });
}

function GsmBlock({ gsm, freq }: { gsm: GsmReport & { at: number }; freq: number }) {
  const ch = arfcnOf(freq);
  const neighbours = gsm.neighbours.filter((n) => n !== ch);
  return (
    <div className="rds gsm">
      <div className="ps">{gsm.mcc && gsm.mnc ? operatorName(gsm.mcc, gsm.mnc) : "GSM"}</div>
      <div className="rt" title={tr("LAC is the area where the network looks for a phone. The cell ID points to an antenna on the mast.")}>
        {[
          gsm.lac !== null && `LAC ${gsm.lac}`,
          gsm.cell_id !== null && tr("cell {id}", { id: gsm.cell_id }),
          ch !== null && tr("channel {ch}", { ch }),
          gsm.ncc !== null && gsm.bcc !== null && `BSIC ${gsm.ncc}${gsm.bcc}`,
        ]
          .filter(Boolean)
          .join(", ")}
      </div>
      <div className="meta">
        {neighbours.length ? tr("Neighbour cells on channels {list}.", { list: neighbours.join(", ") }) : tr("No neighbour list.")}
      </div>
      <div className="facts">
        SCH {gsm.sch_ok}, BCCH {gsm.bcch_ok}/{gsm.bcch_tried}, SI {gsm.system_info.join(", ")}, {Math.round(gsm.snr_db)} dB, {ago(gsm.at)}
      </div>
    </div>
  );
}

/** The GSM channel of a frequency on the 200 kHz raster (900 and 1800 MHz). */
function arfcnOf(hz: number): number | null {
  for (const n of [...Array(125).keys(), ...Array.from({ length: 49 }, (_, i) => 975 + i), ...Array.from({ length: 374 }, (_, i) => 512 + i)]) {
    const f = arfcnHz(n);
    if (f !== null && Math.abs(f - hz) < 60e3) return n;
  }
  return null;
}

function VorBlock({ vor }: { vor: VorReport & { at: number } }) {
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  return (
    <div className="rds vor">
      <div className="ps">
        {vor.kind === "ils" ? "ILS" : "VOR"} {vor.ident ?? ""}
      </div>
      {vor.ident && (
        <div className="meta morse" aria-label={tr("ident {ident} in Morse code", { ident: vor.ident })}>
          {toMorse(vor.ident)}
        </div>
      )}
      <div className="meta">
        {vor.kind === "vor" && vor.radial_deg !== null && (
          <span title={tr("Magnetic bearing from the beacon to you")}>
            <Radial deg={vor.radial_deg} spread={vor.radial_spread_deg} />
          </span>
        )}
        {vor.kind === "ils" && vor.ddm !== null && (
          <span title={tr("As seen from an approaching aircraft")}>
            {Math.abs(vor.ddm) < 0.005
              ? tr("You're on the runway centreline.")
              : vor.ddm > 0
                ? tr("You're left of the runway centreline.")
                : tr("You're right of the runway centreline.")}
          </span>
        )}
        {!vor.ident && ` ${tr("No Morse ident yet.")}`}
      </div>
      <div className="facts">
        {tr("carrier {db} dB", { db: Math.round(vor.cnr_db) })},{" "}
        {vor.kind === "vor"
          ? tr("30 Hz {var}, 9960 Hz {sub} ({dev} Hz deviation)", {
              var: pct(vor.var_depth),
              sub: pct(vor.sub_depth),
              dev: Math.round(vor.ref_deviation_hz),
            })
          : `90 Hz ${pct(vor.loc90)}, 150 Hz ${pct(vor.loc150)}`}
        , {ago(vor.at)}
      </div>
    </div>
  );
}

/** "You're on radial 123° (±4°)." with the radial in bold, wherever the language puts it. */
function Radial({ deg, spread }: { deg: number; spread: number | null }) {
  // {deg} stays unfilled to mark where the bold number goes
  const text = tr("You're on radial {deg}{spread}.", { spread: spread !== null && spread >= 1 ? ` (±${Math.round(spread)}°)` : "" });
  const [before, after] = text.split("{deg}");
  return (
    <>
      {before}
      <strong>{Math.round(deg)}°</strong>
      {after}
    </>
  );
}

function Flags({ emitterId, starred, watched, hidden }: { emitterId: number; starred: boolean; watched: boolean; hidden: boolean }) {
  return (
    <div className="flags" role="group" aria-label={tr("Flags")}>
      <button
        className="flag"
        aria-pressed={starred}
        aria-label={tr("Interesting")}
        title={tr("Interesting")}
        onClick={() => void store.setFlag(emitterId, "star", !starred)}
      >
        <Star size={17} fill={starred ? "currentColor" : "none"} aria-hidden="true" />
      </button>
      <button
        className="flag"
        aria-pressed={watched}
        aria-label={watched ? tr("Watching") : tr("Watch")}
        title={tr("Notifies you when it goes quiet or comes back")}
        onClick={() => void store.setFlag(emitterId, "watch", !watched)}
      >
        {watched ? <BellRing size={17} aria-hidden="true" /> : <Bell size={17} aria-hidden="true" />}
      </button>
      <button
        className="flag"
        aria-pressed={hidden}
        aria-label={hidden ? tr("Hidden") : tr("Hide from list")}
        title={hidden ? tr("Hidden") : tr("Hide from list")}
        onClick={() => void store.setFlag(emitterId, "hide", !hidden)}
      >
        <EyeOff size={17} aria-hidden="true" />
      </button>
    </div>
  );
}

/** Saved devices with a listening session's on top: counts add up, the newest message fills in. */
function withSaved(saved: IsmDevice[], live: IsmDevice[]): IsmDevice[] {
  const by = new Map(saved.map((d) => [d.key, d]));
  for (const d of live) {
    const o = by.get(d.key);
    by.set(d.key, o ? { ...d, count: o.count + d.count, first: Math.min(o.first, d.first), message: mergeMessage(o.message, d.message) } : d);
  }
  return [...by.values()].sort((a, b) => b.last - a.last);
}

function IsmBlock({
  sensing,
  saved,
  canSense,
  emitterId,
  freq,
}: {
  sensing: Sensing | null;
  saved: { devices: IsmDevice[]; at: number } | null;
  canSense: boolean;
  emitterId?: number;
  freq: number;
}) {
  // listening again does not blank what the card already had: this session's devices go on top of it
  const devices = sensing ? withSaved(saved?.devices ?? [], sensing.devices) : (saved?.devices ?? []);
  return (
    <div className="rds ism" aria-live="off">
      <div className="ps">{sensing ? tr("Listening for devices") : tr("Devices")}</div>
      <div className="meta">
        {sensing
          ? sensing.live
            ? `${tr("{devices}, {messages} in {s} s.", {
                devices: trn(sensing.devices.length, "{n} device", "{n} devices"),
                messages: trn(sensing.messages, "{n} message", "{n} messages"),
                s: Math.round(sensing.seconds),
              })} ${tr("Scan paused.")}`
            : tr("Tuning…")
          : devices.length
            ? devices.every((d) => isLora(d.message))
              ? tr("Read from LoRa packets.")
              : devices.every((d) => d.model === PULSES)
                ? tr("No rtl_433 decoder knows it. Its pulse analysis shows how it transmits.")
                : devices.some((d) => isLora(d.message))
                  ? tr("Decoded by rtl_433 and from LoRa packets.")
                  : tr("Decoded by rtl_433.")
            : tr("Sensors transmit every minute or so, so only listening for a while will catch them.")}
      </div>
      {devices.length > 0 && (
        <ul className="devices">
          {devices.map((d) => (
            <li key={d.key}>
              <div className="what">
                {ismModel(d.message)}
                {ismIdentity(d.message) && <span className="icao">{ismIdentity(d.message)}</span>}
              </div>
              <div className="facts">{ismFacts(d.message).join("; ") || tr("no readings")}</div>
              {d.model === PULSES && d.message.flex && (
                <div className="flex" title={tr("A flex decoder for rtl_433 to start from")}>
                  <code>rtl_433 -X '{String(d.message.flex)}'</code>
                </div>
              )}
              <div className="meta">{trn(d.count, "{n} message, last at {time}", "{n} messages, last at {time}", { time: clock(d.last) })}</div>
            </li>
          ))}
        </ul>
      )}
      {(sensing || canSense) && (
        <div className="listen">
          {sensing ? (
            <button className="btn primary" onClick={() => store.endSensing()}>
              <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop listening for devices")}
            </button>
          ) : (
            <button className="btn primary" onClick={() => store.sense(freq, emitterId)}>
              <Radar className="icon" size={16} aria-hidden="true" /> {tr("Listen for devices")}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

function DectBlock({ report }: { report: DectReport }) {
  return (
    <div className="rds">
      <div className="ps">{tr("DECT base")}</div>
      {report.bases.map((b) => (
        <div className="rt" key={b.rfpi}>
          {dectMaker(b.ari_class, b.emc)}, RFPI {b.rfpi}
        </div>
      ))}
      <div className="meta">{tr("Base ID only, no calls.")}</div>
    </div>
  );
}

function TetraBlock({ cell }: { cell: TetraCell }) {
  const si = cell.sysinfo;
  const mhz = (v: number) => num(v, 4);
  const encrypted = si?.services.includes("air_encryption");
  return (
    <div className="rds">
      <div className="ps">
        TETRA {cell.mcc}/{cell.mnc}
      </div>
      <div className="rt">
        {[country(cell.mcc), tr("colour code {cc}", { cc: cell.colour }), si && tr("area {area}", { area: si.location_area })]
          .filter(Boolean)
          .join(", ")}
      </div>
      <div className="meta">
        {si ? (
          <>
            {si.uplink_mhz !== null
              ? tr("Carrier {down} MHz, handhelds on {up} MHz.", { down: mhz(si.downlink_mhz), up: mhz(si.uplink_mhz) })
              : tr("Carrier {down} MHz.", { down: mhz(si.downlink_mhz) })}
            {encrypted ? ` ${tr("Calls may be encrypted.")}` : ""}
          </>
        ) : (
          tr("No SYSINFO in this capture.")
        )}
      </div>
      {si && si.services.length > 0 && <div className="facts">{si.services.map(serviceLabel).join(", ")}</div>}
    </div>
  );
}

const nf = (v: number) => num(v, 0, true);

function distanceKm(a: { lat: number; lon: number }, lat: number, lon: number): number {
  const r = Math.PI / 180;
  const h = Math.sin(((lat - a.lat) * r) / 2) ** 2 + Math.cos(a.lat * r) * Math.cos(lat * r) * Math.sin(((lon - a.lon) * r) / 2) ** 2;
  return 12742 * Math.asin(Math.sqrt(h));
}

export function AircraftTable({ aircraft, home, now }: { aircraft: Aircraft[]; home: { lat: number; lon: number } | null; now?: number }) {
  return (
    <table className="aircraft">
      <thead>
        <tr>
          <th scope="col">{tr("Flight")}</th>
          <th scope="col">{tr("Altitude")}</th>
          <th scope="col">{tr("Speed")}</th>
          <th scope="col">{tr("Track")}</th>
          {home && <th scope="col">{tr("Distance")}</th>}
          {now !== undefined && <th scope="col">{tr("Last seen")}</th>}
        </tr>
      </thead>
      <tbody>
        {aircraft.map((a) => {
          const alt = a.altitude_ft ?? a.gnss_altitude_ft;
          return (
            <tr key={a.icao}>
              <th scope="row" title={tr("ICAO address {icao}", { icao: a.icao })}>
                {label(a)}
                {a.callsign && <span className="icao">{a.icao}</span>}
              </th>
              <td title={alt !== null ? `${nf(alt)} ft` : undefined}>
                {alt !== null ? `${nf(alt * 0.3048)} m` : "–"}
                {a.vertical_rate_fpm !== null && Math.abs(a.vertical_rate_fpm) >= 256 && (
                  <span className="climb">{a.vertical_rate_fpm > 0 ? " ↑" : " ↓"}</span>
                )}
              </td>
              <td title={a.speed_kt !== null ? `${nf(a.speed_kt)} kt ${a.speed_kind}` : undefined}>
                {a.speed_kt !== null ? `${nf(a.speed_kt * 1.852)} km/h` : "–"}
              </td>
              <td>{a.track_deg !== null ? `${nf(a.track_deg)}°` : "–"}</td>
              {home && <td>{a.lat !== null && a.lon !== null ? `${nf(distanceKm(home, a.lat, a.lon))} km` : "–"}</td>}
              {now !== undefined && <td>{nf(Math.max(0, now - a.last_s))} s</td>}
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

function AdsbBlock({
  tracking,
  snapshot,
  home,
  emitterId,
  freq,
}: {
  tracking: Tracking | null;
  snapshot: (AdsbReport & { at: number }) | null;
  home: { lat: number; lon: number } | null;
  emitterId?: number;
  freq: number;
}) {
  const aircraft = tracking ? tracking.aircraft : (snapshot?.aircraft ?? []);
  const placed = aircraft.filter((a) => a.lat !== null);
  return (
    <div className="rds adsb" aria-live="off">
      <div className="ps">{tracking ? tr("Live aircraft") : tr("Aircraft")}</div>
      <div className="meta">
        {tracking
          ? tracking.live
            ? `${trn(aircraft.length, "{n} aircraft in the last minute.", "{n} aircraft in the last minute.")} ${tr("Scan paused.")}`
            : tr("Tuning to 1090 MHz…")
          : snapshot
            ? trn(snapshot.aircraft.length, "{n} aircraft, at {time}.", "{n} aircraft, at {time}.", { time: clock(snapshot.at) })
            : null}
      </div>
      {(tracking || placed.length > 0) && <AircraftMap aircraft={aircraft} home={home} />}
      {aircraft.length > 0 && <AircraftTable aircraft={aircraft} home={home} now={tracking?.seconds} />}
      <div className="listen">
        {tracking ? (
          <button className="btn primary" onClick={() => store.endTracking()}>
            <Square className="icon" size={15} aria-hidden="true" /> {tr("Stop tracking")}
          </button>
        ) : (
          <>
            <button className="btn primary" onClick={() => store.track(1090e6, emitterId)}>
              <Plane className="icon" size={16} aria-hidden="true" /> {tr("Track aircraft")}
            </button>
            <span className="note small">
              {tr("The scan stops and HackRF stays on {freq}.", { freq: formatFreq(Math.abs(freq - 1090e6) < 3e6 ? 1090e6 : freq, 3) })}
            </span>
          </>
        )}
      </div>
    </div>
  );
}

const DURATIONS = [1, 5, 10, 30];

/** Records IQ around the signal as a SigMF archive; the link appears when it is ready (nothing downloads by
 *  itself). */
function RecordBlock({ entry }: { entry: Entry }) {
  const snap = useStore();
  const [seconds, setSeconds] = useState(5);
  const { sampleRate, maxSeconds } = recordingPlan(entry);
  const rec = snap.recording?.key === entry.key ? snap.recording : null;
  const busy = snap.recording?.state === "recording";
  const size = (s: number) => `${Math.round((2 * sampleRate * Math.min(s, maxSeconds)) / 1e6)} MB`;
  return (
    <section className="record" aria-label={tr("IQ recording")}>
      <p className="note small">
        {tr("SigMF file, {rate} MS/s. The scan stops while recording.", { rate: (sampleRate / 1e6).toLocaleString(locale()) })}
      </p>
      <div className="record-row">
        <select className="btn" value={seconds} onChange={(e) => setSeconds(Number(e.target.value))} aria-label={tr("Recording length")}>
          {DURATIONS.map((d) => (
            <option key={d} value={d} disabled={d > maxSeconds && d !== DURATIONS[0]}>
              {d} s ({size(d)})
            </option>
          ))}
        </select>
        <button className="btn" disabled={busy} onClick={() => store.recordIq(entry, seconds)}>
          <CircleDot className="icon" size={15} aria-hidden="true" /> {busy && rec ? tr("Recording…") : tr("Record IQ")}
        </button>
      </div>
      {rec?.state === "ready" && rec.url && (
        <p className="record-ready">
          <a className="btn primary" href={rec.url} download={rec.file}>
            <Download className="icon" size={15} aria-hidden="true" /> {tr("Download recording")}
          </a>
          <span className="note small">
            {rec.file}, {Math.round((rec.bytes ?? 0) / 1e6)} MB, {rec.seconds} s
          </span>
        </p>
      )}
      {rec?.state === "failed" && <p className="warn">{tr("Recording failed: {error}", { error: rec.error ?? "" })}</p>}
    </section>
  );
}

function NameForm({ emitterId }: { emitterId: number }) {
  const e = store.inventory.emitters.get(emitterId);
  const [label, setLabel] = useState(e?.label ?? "");
  const [note, setNote] = useState(e?.note ?? "");
  const [saved, setSaved] = useState(false);
  useEffect(() => setSaved(false), [label, note]);
  if (!e) return null;
  const dirty = label !== (e.label ?? "") || note !== (e.note ?? "");
  return (
    <form
      onSubmit={(ev) => {
        ev.preventDefault();
        void store.inventory.update({ ...e, label: label.trim() || undefined, note: note.trim() || undefined }).then(() => setSaved(true));
      }}
    >
      <label>
        {tr("Your name for it")}
        <input type="text" value={label} placeholder={tr("e.g. the neighbour's weather station")} onChange={(x) => setLabel(x.target.value)} />
      </label>
      <label>
        {tr("Note")}
        <textarea value={note} onChange={(x) => setNote(x.target.value)} />
      </label>
      <div className="actions">
        <button className="btn primary" type="submit" disabled={!dirty}>
          {tr("Save")}
        </button>
        {saved && <span className="note">{tr("Saved")}</span>}
      </div>
    </form>
  );
}
