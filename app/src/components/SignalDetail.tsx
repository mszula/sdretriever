import { Bell, BellRing, CircleDot, Download, EyeOff, Headphones, Plane, Radar, ScanSearch, Square, Star, X, ZoomIn } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

import "./detail.css";
import { formatFreq, formatWidth } from "../bands.ts";
import { FAMILIES, classLabel, confidenceLabel, evidenceText, ptyName } from "../classes.ts";
import { addressKind, bleFacts, categoryLabel } from "../ble.ts";
import type { AdsbReport, Aircraft, BleReport, GsmReport, VorReport, DabReport, Dvbt2Report, DectReport, IsmDevice, LteCarrier, RdsStation, TetraCell } from "../radio/protocol.ts";
import { dectMaker } from "../dect.ts";
import { country, serviceLabel } from "../tetra.ts";
import { ismFacts, ismIdentity } from "../ism.ts";
import type { SeenNetwork, Sighting } from "../inventory.ts";
import { compass, formatDistance, locate, offset, spreadM, type Estimate } from "../locate.ts";
import { securityLabel, ssidLabel, standardsLabel } from "../wifi.ts";
import { dabBlock, tvChannel, wifiChannel } from "../screens.ts";
import { dabKind } from "../dab.ts";
import { guessMode, modeInfo, settingsFor } from "../listen.ts";
import { count } from "../words.ts";
import { toMorse } from "../morse.ts";
import { arfcnHz, lteWidthMhz, operatorName } from "../plmn.ts";
import { ago, kindText, shownFreq, type Entry } from "../signals.ts";
import { recordingPlan, store, useStore, type Sensing, type Tracking } from "../store.ts";
import { AircraftMap, label } from "./AircraftMap.tsx";
import { PlacesMap, STRENGTH, TX_MARK } from "./PlacesMap.tsx";
import { AprsCardBlock } from "./Aprs.tsx";
import { DmrBlock, dmrRange } from "./Dmr.tsx";
import { SondeBlock, sondeRange } from "./Sonde.tsx";
import { isAprs } from "../aprs.ts";

type Props = { entry: Entry | undefined; onShow: (e: Entry) => void; onClose: () => void };

/** Decoded services that carry only data: listening stays possible, but is not the card's main action. */
const DATA_ONLY = new Set(["lte", "ofdm_lte_nr", "ble", "adsb", "tetra", "dect", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ofdm_dab", "dab", "ofdm_dvbt", "dvbt2", "ism_device", "vor", "ils_loc", "gsm", "dmr", "radiosonde"]);

const fmt = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);

export function SignalDetail({ entry, onShow, onClose }: Props) {
  const snap = useStore();
  if (!entry) return null;
  const { s, emitter, identity } = entry;
  const freq = shownFreq(entry);
  const rds = snap.listening && snap.listening.emitterId === emitter?.id ? (snap.listening.station ?? entry.rds) : entry.rds;
  const hackrf = snap.radios.hackrf;
  const listenMode = guessMode(entry);
  const canListen = hackrf.status !== "absent" && entry.radio === "hackrf";
  const listeningHere = snap.listening && Math.abs(snap.listening.freqHz - freq) <= Math.max((s.freq_hi - s.freq_lo) / 2, 10e3);
  const canRecognize =
    snap.scanning && snap.recognition.enabled && !snap.listening && !snap.tracking && hackrf.status === "scanning";
  const trackingHere = snap.tracking && Math.abs(snap.tracking.freqHz - s.freq) < 2e6 ? snap.tracking : null;
  const canTrack = identity?.class === "adsb" && hackrf.status !== "absent" && entry.radio === "hackrf";
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const sensingHere = snap.sensing && Math.abs(snap.sensing.freqHz - freq) < 150e3 ? snap.sensing : null;
  // packets narrower than a megahertz may be a sensor, a remote or a meter: worth listening for a while
  const canSense =
    hackrf.status !== "absent" &&
    entry.radio === "hackrf" &&
    (identity?.class === "ism_device" || (s.freq_hi - s.freq_lo < 1e6 && s.kind !== "continuous" && !trackingHere && identity?.class !== "adsb"));
  // narrow professional-radio channels: DMR is worth listening for (decoded services have their own blocks)
  const canDmr =
    hackrf.status !== "absent" &&
    entry.radio === "hackrf" &&
    s.freq_hi - s.freq_lo < 300e3 &&
    dmrRange(freq) &&
    !sondeRange(freq) &&
    !["tetra", "ism_device", "gsm"].includes(identity?.class ?? "") &&
    !isAprs(freq);
  const canSonde = hackrf.status !== "absent" && entry.radio === "hackrf" && s.freq_hi - s.freq_lo < 300e3 && sondeRange(freq);
  const evidence = identity?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];
  const named = !!(emitter?.label || emitter?.note);

  return (
    <aside className="detail" aria-label="Sygnał">
      <header className="detail-head">
        <div className="band">
          <span className="swatch" style={{ background: entry.color }} />
          {FAMILIES[entry.family].label}
        </div>
        <div className="big">{fmt(freq)}</div>
        <p className="title">{emitter?.label || (identity ? classLabel(identity, rds) : "Jeszcze nie wiadomo")}</p>
        <button className="detail-close" aria-label="Zamknij" title="Zamknij" onClick={onClose}>
          <X size={18} aria-hidden="true" />
        </button>
      </header>

      <div className="detail-actions">
        {listeningHere ? (
          <button className="btn primary" onClick={() => void store.endListening()}>
            <Square className="icon" size={15} aria-hidden="true" /> Przestań słuchać
          </button>
        ) : (
          canListen && (
            <button
              className={`btn${DATA_ONLY.has(identity?.class ?? "") ? "" : " primary"}`}
              title={modeInfo(listenMode).label}
              onClick={() => store.listen(freq, settingsFor(listenMode, snap.listening?.settings), emitter?.id)}
            >
              <Headphones className="icon" size={16} aria-hidden="true" /> Słuchaj ({modeInfo(listenMode).short})
            </button>
          )
        )}
        <button className="btn" onClick={() => onShow(entry)}>
          <ZoomIn className="icon" size={16} aria-hidden="true" /> Pokaż na widmie
        </button>
        {canRecognize && (
          <button className="btn" onClick={() => store.recognizeNow(s)}>
            <ScanSearch className="icon" size={16} aria-hidden="true" /> {identity ? "Sprawdź jeszcze raz" : "Rozpoznaj teraz"}
          </button>
        )}
      </div>
      {listeningHere && (
        <p className="note small detail-hint">{snap.listening!.live ? "Tryb i strojenie zmienisz w odbiorniku." : "Stroję…"}</p>
      )}

      {emitter?.id !== undefined && <Flags emitterId={emitter.id} starred={!!emitter.starred} watched={!!emitter.watched} hidden={!!emitter.hidden} />}

      {entry.spur && <p className="warn">Pewnie zakłócenie z zegara HackRF, nie nadajnik.</p>}

      {rds && <RdsBlock rds={rds} />}
      {identity?.lte && <LteBlock lte={identity.lte} />}
      {identity?.ble && <BleBlock ble={identity.ble} />}
      {identity?.wifi && <WifiBlock wifi={identity.wifi} />}
      {identity?.dab && <DabBlock dab={identity.dab} freq={freq} />}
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
      {isAprs(freq) && entry.radio === "hackrf" && <AprsCardBlock />}
      {(trackingHere || canTrack) && (
        <AdsbBlock tracking={trackingHere} snapshot={identity?.adsb ?? null} home={home} emitterId={emitter?.id} freq={s.freq} />
      )}

      {identity ? (
        <section className="why">
          <h4>
            Po czym poznany <span className="conf">({confidenceLabel(identity.confidence)})</span>
          </h4>
          <ul>
            {evidence.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
          <p className="note small">Sprawdzony {ago(identity.at)}.</p>
        </section>
      ) : (
        !snap.recognition.enabled && <p className="note">Rozpoznawanie jest wyłączone w Ustawieniach.</p>
      )}

      <dl>
        {identity?.freqHz !== undefined && (
          <>
            <dt>Częstotliwość</dt>
            <dd title={`zmierzona ${formatFreq(identity.freqHz, 4)}`}>
              {identity.class === "wifi" && identity.channelHz !== undefined
                ? `kanał ${wifiChannel(identity.channelHz)}, ${formatFreq(identity.channelHz, 3)}`
                : identity.channelHz !== undefined
                  ? `${formatFreq(identity.channelHz, 3)}, odchyłka ${((identity.freqHz - identity.channelHz) / 1e3).toFixed(1).replace(".", ",")} kHz`
                  : formatFreq(identity.freqHz, 4)}
            </dd>
          </>
        )}
        <dt>Szerokość</dt>
        <dd title={`${formatFreq(s.freq_lo)} do ${formatFreq(s.freq_hi)}`}>{formatWidth(s.freq_hi - s.freq_lo)}</dd>
        <dt>Siła</dt>
        <dd title={`średnio +${s.mean_db.toFixed(1)} dB`}>+{s.peak_db.toFixed(0)} dB nad tłem</dd>
        <dt>Nadaje</dt>
        <dd>{kindText(s)}</dd>
        {entry.hint && (
          <>
            <dt>Plan pasm</dt>
            <dd title="Plan pasm to tylko podpowiedź, rozpoznanie opiera się na samym sygnale">{entry.hint.label}</dd>
          </>
        )}
        <dt>Radio</dt>
        <dd>{entry.radio === "hackrf" ? hackrf.name : snap.radios.rtlsdr.name}</dd>
        {emitter && (
          <>
            <dt>Pierwszy raz</dt>
            <dd>{new Date(emitter.firstSeen).toLocaleString("pl", { dateStyle: "medium", timeStyle: "short" })}</dd>
            <dt>Ostatnio</dt>
            <dd>{ago(emitter.lastSeen)}</dd>
            <dt>Miejsca</dt>
            <dd>{emitter.places.length ? count(emitter.places.length, "miejsce", "miejsca", "miejsc") : "brak, włącz lokalizację"}</dd>
          </>
        )}
      </dl>

      {emitter && emitter.places.length > 1 && <PlacesBlock places={emitter.places} home={home} />}

      {entry.radio === "hackrf" && hackrf.status !== "absent" && (
        <details className="detail-more">
          <summary>Nagraj IQ</summary>
          <RecordBlock entry={entry} />
        </details>
      )}

      {emitter && (
        <details className="detail-more" key={emitter.id} open={named}>
          <summary>Nazwa i notatka</summary>
          <NameForm key={emitter.id} emitterId={emitter.id!} />
        </details>
      )}
    </aside>
  );
}

function RdsBlock({ rds }: { rds: RdsStation }) {
  const pty = ptyName(rds.pty, false);
  return (
    <div className="rds">
      <div className="ps">{rds.ps.trim() || "…"}</div>
      {rds.rt && <div className="rt">{rds.rt}</div>}
      <div className="meta">
        PI {rds.pi.toString(16).toUpperCase().padStart(4, "0")}
        {pty && pty !== "brak" && `, ${pty}`}
        {rds.tp && ", komunikaty drogowe"}
        {rds.af_mhz.length > 0 && `, też na ${rds.af_mhz.map((f) => f.toFixed(1).replace(".", ",")).join(" / ")} MHz`}
      </div>
    </div>
  );
}

function LteBlock({ lte }: { lte: LteCarrier }) {
  const cell = lte.cell ?? null;
  const mib = cell?.mib ?? null;
  const sib = cell?.sib1 ?? null;
  const mhz = (lte.freq_hz / 1e6).toFixed(1).replace(".", ",");
  return (
    <div className="rds">
      <div className="ps">
        {sib?.plmns.length ? `${sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ")}, LTE ${mhz} MHz` : `LTE ${mhz} MHz`}
      </div>
      <div className="rt">
        {lte.band ? `pasmo ${lte.band}` : "pasmo spoza tabeli"}
        {lte.earfcn !== null && `, EARFCN ${lte.earfcn}`}
        {mib && `, ${String(lteWidthMhz(mib.n_rb)).replace(".", ",")} MHz, ${count(mib.ports, "antena", "anteny", "anten")}`}
      </div>
      {sib && (
        <div className="rt">
          TAC {sib.tac}, eNodeB {sib.enb_id}, komórka {sib.local_cell}, PCI {cell!.pci}
          {sib.barred && ", zablokowana"}
        </div>
      )}
      <div className="meta">
        {sib
          ? [
              `ECI ${sib.cell_id}`,
              sib.q_rx_lev_min_dbm !== null && `próg ${sib.q_rx_lev_min_dbm} dBm`,
              sib.p_max_dbm !== null && `telefon do ${sib.p_max_dbm} dBm`,
              sib.sibs.length > 0 && `SIB ${sib.sibs.join(", ")}`,
            ]
              .filter(Boolean)
              .join(", ")
          : mib
            ? `Operatora jeszcze nie ma, czekam na SIB1. MIB w ${cell!.mib_ok} z ${cell!.frames} ramek.`
            : "Operator i numer komórki przyjdą z SIB1."}
      </div>
      {(lte.cells.length > 1 || (!sib && lte.cells.length > 0)) && (
        <div className="facts">PCI {lte.cells.map((c) => `${c.pci} (+${c.above_db.toFixed(0)} dB)`).join(", ")}</div>
      )}
    </div>
  );
}

function BleBlock({ ble }: { ble: BleReport & { at: number } }) {
  const time = new Date(ble.at).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  return (
    <div className="rds ble">
      <div className="ps">
        Bluetooth LE{ble.channels.length ? `, kanał ${ble.channels.join(", ")}` : ""}
      </div>
      <div className="meta">
        {count(ble.packets, "pakiet", "pakiety", "pakietów")} od {count(ble.devices.length, "adresu", "adresów", "adresów")}
        {ble.radios < ble.devices.length && `, ok. ${count(ble.radios, "nadajnik", "nadajniki", "nadajników")}`}, o {time}.
      </div>
      <p className="note small">Telefony co kilkanaście minut zmieniają adres, więc jeden może tu być kilka razy.</p>
      <ul className="devices">
        {ble.devices.map((d) => {
          const facts = bleFacts(d);
          return (
            <li key={d.address}>
              <div className="what">{categoryLabel(d.category)}</div>
              <div className="meta">
                {d.address}, {addressKind(d.address_kind)}, {count(d.packets, "pakiet", "pakiety", "pakietów")},{" "}
                {d.level_db.toFixed(0)} dBFS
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
      <div className="ps">DVB-T2{ch ? `, kanał ${ch}` : ""}</div>
      <div className="meta">
        {count(t2.p1.length, "symbol P1", "symbole P1", "symboli P1")}, zgodność {Math.round(quality * 100)}%.
      </div>
      <ul className="devices">
        {t2.preamble && (
          <li>
            <div className="what">{t2.preamble}</div>
            <div className="meta">
              {t2.preamble.includes("MISO") ? "dwa nadajniki (MISO)" : "jeden nadajnik (SISO)"}
              {t2.preamble.includes("Lite") ? ", T2-Lite" : ""}
            </div>
          </li>
        )}
        {t2.fft && (
          <li>
            <div className="what">FFT {t2.fft}</div>
            <div className="meta">odstęp ochronny {t2.guards}</div>
          </li>
        )}
        <li>
          <div className="what">Kanał {t2.bandwidth_mhz} MHz</div>
          <div className="meta">
            {t2.frame_ms ? `ramka T2 co ${t2.frame_ms.toFixed(1).replace(".", ",")} ms` : "jedna ramka w nagraniu"}
            {t2.mixed ? ", różne preambuły" : ""}
          </div>
        </li>
      </ul>
      <p className="note small">Nazw programów jeszcze nie odczytuję.</p>
    </div>
  );
}

function DabBlock({ dab, freq }: { dab: DabReport & { at: number }; freq: number }) {
  const time = new Date(dab.at).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  const block = dabBlock(freq);
  const named = dab.services.filter((s) => s.label);
  return (
    <div className="rds dab">
      <div className="ps">{dab.ensemble ?? "Multipleks DAB"}</div>
      <div className="meta">
        Blok {block ?? "?"}
        {dab.ensemble_id && `, EId ${dab.ensemble_id}`}, o {time}.{named.length === 0 && " Nazw stacji jeszcze nie ma."}
      </div>
      <div className="facts">
        {count(dab.frames, "ramka", "ramki", "ramek")}, FIC {dab.fibs_ok}/{dab.fibs}, odchyłka {(dab.freq_offset_hz / 1e3).toFixed(1).replace(".", ",")} kHz
      </div>
      {named.length > 0 && (
        <ul className="devices">
          {named.map((s) => (
            <li key={s.sid}>
              <div className="what">{s.label}</div>
              <div className="meta">
                {[dabKind(s.kind), s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : null, `SId ${s.sid}`].filter(Boolean).join(", ")}
              </div>
            </li>
          ))}
        </ul>
      )}
      <p className="note small">Dźwięku DAB+ jeszcze nie odtworzysz.</p>
    </div>
  );
}

function WifiBlock({ wifi }: { wifi: { networks: SeenNetwork[]; at: number } }) {
  const time = new Date(wifi.at).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  const channels = [...new Set(wifi.networks.map((n) => n.channel).filter((c): c is number => c !== null))].sort((a, b) => a - b);
  return (
    <div className="rds wifi">
      <div className="ps">
        Wi-Fi{channels.length ? `, ${channels.length > 1 ? "kanały" : "kanał"} ${channels.join(", ")}` : ""}
      </div>
      <div className="meta">
        {count(wifi.networks.length, "sieć", "sieci", "sieci")}, o {time}.
      </div>
      <ul className="devices">
        {wifi.networks.map((n) => (
          <li key={n.bssid}>
            <div className={`what${n.ssid === null ? " hidden-ssid" : ""}`}>{ssidLabel(n)}</div>
            <div className="meta">
              {securityLabel(n.security)}, {standardsLabel(n.standards)}
              {n.channel !== null && `, kanał ${n.channel}`}
              {n.width_mhz > 20 && `, ${n.width_mhz} MHz`}
            </div>
            <div className="facts">
              {n.bssid}
              {n.local && (
                <span title="Sieć gościnna, mesh albo hotspot telefonu"> (adres wirtualny)</span>
              )}
              , {count(n.beacons, "beacon", "beacony", "beaconów")}, {n.level_db.toFixed(0)} dBFS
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
      <h4>Gdzie go słychać</h4>
      <PlacesMap places={list} estimate={estimate.ok ? estimate.at : null} home={home} spread={spread} />
      <div className="places-legend">
        <span>siła odbioru {signedDb(Math.min(...dbs))}</span>
        <span className="ramp" style={{ background: `linear-gradient(to right, ${STRENGTH.join(", ")})` }} aria-hidden="true" />
        <span>{signedDb(Math.max(...dbs))}</span>
        {estimate.ok && !estimate.at.outside && (
          <span className="tx-key">
            <span dangerouslySetInnerHTML={{ __html: TX_MARK }} /> nadajnik (szacunek)
          </span>
        )}
      </div>
      <p className="note">{estimateText(estimate, home ?? last, home !== null)}</p>
      <p className="note small">
        {count(list.length, "pomiar", "pomiary", "pomiarów")} na odcinku {formatDistance(spread)}. Ściany i odbicia zmieniają siłę o kilka dB,
        więc to tylko szacunek.
      </p>
    </section>
  );
}

const signedDb = (db: number) => `${db >= 0 ? "+" : "−"}${Math.abs(db).toFixed(0)} dB`;

function estimateText(e: Estimate, from: { lat: number; lon: number }, fromYou: boolean): string {
  if (!e.ok) {
    if (e.reason === "few" || e.reason === "close") return "Zmierz z 3 miejsc oddalonych o ponad 150 m, żeby zobaczyć, skąd nadaje.";
    if (e.reason === "flat") return "Siła prawie się nie zmienia, więc nadajnik jest pewnie daleko.";
    return "Z tych pomiarów nie widać, skąd nadaje.";
  }
  const at = e.at;
  if (at.outside) return `Nadajnik jest raczej na ${compass(at.bearingDeg)}, dalej niż te miejsca.`;
  const o = offset(from, at);
  const who = fromYou ? "Ciebie" : "ostatniego miejsca";
  if (o.m < at.radiusM) return `Nadajnik jest blisko ${who}, w promieniu ok. ${formatDistance(at.radiusM)}.`;
  return `Nadajnik jest ok. ${formatDistance(o.m)} na ${compass(o.deg)} od ${who}, ±${formatDistance(at.radiusM)}.`;
}

function GsmBlock({ gsm, freq }: { gsm: GsmReport & { at: number }; freq: number }) {
  const ch = arfcnOf(freq);
  const neighbours = gsm.neighbours.filter((n) => n !== ch);
  return (
    <div className="rds gsm">
      <div className="ps">{gsm.mcc && gsm.mnc ? operatorName(gsm.mcc, gsm.mnc) : "GSM"}</div>
      <div className="rt" title="LAC to obszar, w którym sieć szuka telefonu. Numer komórki wskazuje antenę na maszcie.">
        {[
          gsm.lac !== null && `LAC ${gsm.lac}`,
          gsm.cell_id !== null && `komórka ${gsm.cell_id}`,
          ch !== null && `kanał ${ch}`,
          gsm.ncc !== null && gsm.bcc !== null && `BSIC ${gsm.ncc}${gsm.bcc}`,
        ]
          .filter(Boolean)
          .join(", ")}
      </div>
      <div className="meta">{neighbours.length ? `Sąsiednie komórki na kanałach ${neighbours.join(", ")}.` : "Bez listy sąsiadów."}</div>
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
        <div className="meta morse" aria-label={`znak ${vor.ident} w alfabecie Morse'a`}>
          {toMorse(vor.ident)}
        </div>
      )}
      <div className="meta">
        {vor.kind === "vor" && vor.radial_deg !== null && (
          <span title="Kierunek magnetyczny od radiolatarni do Ciebie">
            Jesteś na radialu <strong>{Math.round(vor.radial_deg)}°</strong>
            {vor.radial_spread_deg !== null && vor.radial_spread_deg >= 1 && ` (±${Math.round(vor.radial_spread_deg)}°)`}.
          </span>
        )}
        {vor.kind === "ils" && vor.ddm !== null && (
          <span title="Patrząc od podchodzącego samolotu">
            {Math.abs(vor.ddm) < 0.005 ? "Jesteś na osi pasa." : vor.ddm > 0 ? "Jesteś na lewo od osi pasa." : "Jesteś na prawo od osi pasa."}
          </span>
        )}
        {!vor.ident && " Znaku w Morse'ie jeszcze nie ma."}
      </div>
      <div className="facts">
        nośna {Math.round(vor.cnr_db)} dB,{" "}
        {vor.kind === "vor"
          ? `30 Hz ${pct(vor.var_depth)}, 9960 Hz ${pct(vor.sub_depth)} (dewiacja ${Math.round(vor.ref_deviation_hz)} Hz)`
          : `90 Hz ${pct(vor.loc90)}, 150 Hz ${pct(vor.loc150)}`}
        , {ago(vor.at)}
      </div>
    </div>
  );
}

function Flags({ emitterId, starred, watched, hidden }: { emitterId: number; starred: boolean; watched: boolean; hidden: boolean }) {
  const denied = watched && typeof Notification !== "undefined" && Notification.permission === "denied";
  return (
    <div className="flags" role="group" aria-label="Oznaczenia">
      <button className="flag" aria-pressed={starred} onClick={() => void store.setFlag(emitterId, "star", !starred)}>
        <Star className="icon" size={14} fill={starred ? "currentColor" : "none"} aria-hidden="true" /> Ciekawy
      </button>
      <button
        className="flag"
        aria-pressed={watched}
        title="Powiadomię Cię, gdy ucichnie albo wróci"
        onClick={() => void store.setFlag(emitterId, "watch", !watched)}
      >
        {watched ? <BellRing className="icon" size={14} aria-hidden="true" /> : <Bell className="icon" size={14} aria-hidden="true" />}{" "}
        {watched ? "Obserwujesz" : "Obserwuj"}
      </button>
      <button className="flag" aria-pressed={hidden} onClick={() => void store.setFlag(emitterId, "hide", !hidden)}>
        <EyeOff className="icon" size={14} aria-hidden="true" /> {hidden ? "Ukryty" : "Ukryj z listy"}
      </button>
      {denied && <span className="note small">Powiadomienia zablokowane, zostaje dziennik.</span>}
    </div>
  );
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
  const devices = sensing ? sensing.devices : (saved?.devices ?? []);
  const clock = (t: number) => new Date(t).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  return (
    <div className="rds ism" aria-live="off">
      <div className="ps">{sensing ? "Nasłuch urządzeń" : "Urządzenia"}</div>
      <div className="meta">
        {sensing
          ? sensing.live
            ? `${count(devices.length, "urządzenie", "urządzenia", "urządzeń")}, ${count(sensing.messages, "wiadomość", "wiadomości", "wiadomości")} w ${Math.round(sensing.seconds)} s. Skan wstrzymany.`
            : "Stroję…"
          : devices.length
            ? "Odczytane przez rtl_433."
            : "Czujniki nadają raz na kilkadziesiąt sekund, więc złapie je dopiero nasłuch."}
      </div>
      {devices.length > 0 && (
        <ul className="devices">
          {devices.map((d) => (
            <li key={d.key}>
              <div className="what">
                {d.model}
                {ismIdentity(d.message) && <span className="icao">{ismIdentity(d.message)}</span>}
              </div>
              <div className="facts">{ismFacts(d.message).join("; ") || "bez odczytów"}</div>
              <div className="meta">
                {count(d.count, "wiadomość", "wiadomości", "wiadomości")}, ostatnia o {clock(d.last)}
              </div>
            </li>
          ))}
        </ul>
      )}
      {(sensing || canSense) && (
        <div className="listen">
          {sensing ? (
            <button className="btn primary" onClick={() => store.endSensing()}>
              <Square className="icon" size={15} aria-hidden="true" /> Przestań nasłuchiwać
            </button>
          ) : (
            <button className="btn primary" onClick={() => store.sense(freq, emitterId)}>
              <Radar className="icon" size={16} aria-hidden="true" /> Nasłuchuj urządzeń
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
      <div className="ps">Baza DECT</div>
      {report.bases.map((b) => (
        <div className="rt" key={b.rfpi}>
          {dectMaker(b.ari_class, b.emc)}, RFPI {b.rfpi}
        </div>
      ))}
      <div className="meta">
        Tylko identyfikator bazy, bez rozmów.
      </div>
    </div>
  );
}

function TetraBlock({ cell }: { cell: TetraCell }) {
  const si = cell.sysinfo;
  const mhz = (v: number) => v.toFixed(4).replace(".", ",");
  const encrypted = si?.services.includes("air_encryption");
  return (
    <div className="rds">
      <div className="ps">
        TETRA {cell.mcc}/{cell.mnc}
      </div>
      <div className="rt">
        {country(cell.mcc)}, kod koloru {cell.colour}
        {si && `, obszar ${si.location_area}`}
      </div>
      <div className="meta">
        {si ? (
          <>
            Nośna {mhz(si.downlink_mhz)} MHz
            {si.uplink_mhz !== null && `, radiotelefony na ${mhz(si.uplink_mhz)} MHz`}.{encrypted ? " Rozmowy mogą być szyfrowane." : ""}
          </>
        ) : (
          "Bez SYSINFO w tym nagraniu."
        )}
      </div>
      {si && si.services.length > 0 && <div className="facts">{si.services.map(serviceLabel).join(", ")}</div>}
    </div>
  );
}

const nf = (v: number) => Math.round(v).toLocaleString("pl-PL");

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
          <th scope="col">Lot</th>
          <th scope="col">Wysokość</th>
          <th scope="col">Prędkość</th>
          <th scope="col">Kurs</th>
          {home && <th scope="col">Od Ciebie</th>}
          {now !== undefined && <th scope="col">Ostatnio</th>}
        </tr>
      </thead>
      <tbody>
        {aircraft.map((a) => {
          const alt = a.altitude_ft ?? a.gnss_altitude_ft;
          return (
            <tr key={a.icao}>
              <th scope="row" title={`adres ICAO ${a.icao}`}>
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
  const time = snapshot && new Date(snapshot.at).toLocaleTimeString("pl-PL", { hour: "2-digit", minute: "2-digit" });
  return (
    <div className="rds adsb" aria-live="off">
      <div className="ps">{tracking ? "Samoloty na żywo" : "Samoloty"}</div>
      <div className="meta">
        {tracking
          ? tracking.live
            ? `${count(aircraft.length, "samolot", "samoloty", "samolotów")} w ostatniej minucie. Skan wstrzymany.`
            : "Stroję na 1090 MHz…"
          : snapshot
            ? `${count(snapshot.aircraft.length, "samolot", "samoloty", "samolotów")}, o ${time}.`
            : null}
      </div>
      {(tracking || placed.length > 0) && <AircraftMap aircraft={aircraft} home={home} />}
      {aircraft.length > 0 && <AircraftTable aircraft={aircraft} home={home} now={tracking?.seconds} />}
      <div className="listen">
        {tracking ? (
          <button className="btn primary" onClick={() => store.endTracking()}>
            <Square className="icon" size={15} aria-hidden="true" /> Przestań śledzić
          </button>
        ) : (
          <>
            <button className="btn primary" onClick={() => store.track(1090e6, emitterId)}>
              <Plane className="icon" size={16} aria-hidden="true" /> Śledź samoloty
            </button>
            <span className="note small">
              Skan stanie, HackRF zostanie na {formatFreq(Math.abs(freq - 1090e6) < 3e6 ? 1090e6 : freq, 3)}.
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
    <section className="record" aria-label="Nagranie IQ">
      <p className="note small">
        Plik SigMF, {(sampleRate / 1e6).toLocaleString("pl-PL")} MS/s. Na czas nagrania skan staje.
      </p>
      <div className="record-row">
        <select className="btn" value={seconds} onChange={(e) => setSeconds(Number(e.target.value))} aria-label="Długość nagrania">
          {DURATIONS.map((d) => (
            <option key={d} value={d} disabled={d > maxSeconds && d !== DURATIONS[0]}>
              {d} s ({size(d)})
            </option>
          ))}
        </select>
        <button className="btn" disabled={busy} onClick={() => store.recordIq(entry, seconds)}>
          <CircleDot className="icon" size={15} aria-hidden="true" /> {busy && rec ? "Nagrywam…" : "Nagraj IQ"}
        </button>
      </div>
      {rec?.state === "ready" && rec.url && (
        <p className="record-ready">
          <a className="btn primary" href={rec.url} download={rec.file}>
            <Download className="icon" size={15} aria-hidden="true" /> Pobierz nagranie
          </a>
          <span className="note small">
            {rec.file}, {Math.round((rec.bytes ?? 0) / 1e6)} MB, {rec.seconds} s
          </span>
        </p>
      )}
      {rec?.state === "failed" && <p className="warn">Nie udało się nagrać: {rec.error}</p>}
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
        Twoja nazwa
        <input type="text" value={label} placeholder="np. stacja pogodowa sąsiada" onChange={(x) => setLabel(x.target.value)} />
      </label>
      <label>
        Notatka
        <textarea value={note} onChange={(x) => setNote(x.target.value)} />
      </label>
      <div className="actions">
        <button className="btn primary" type="submit" disabled={!dirty}>
          Zapisz
        </button>
        {saved && <span className="note">Zapisane</span>}
      </div>
    </form>
  );
}
