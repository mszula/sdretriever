import { Bell, BellRing, CircleDot, Download, EyeOff, Headphones, Plane, Radar, ScanSearch, Square, Star, ZoomIn } from "lucide-react";
import { useEffect, useMemo, useState } from "react";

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

type Props = { entry: Entry | undefined; onShow: (e: Entry) => void };

/** Decoded services that carry only data: listening stays possible, but is not the card's main action. */
const DATA_ONLY = new Set(["lte", "ofdm_lte_nr", "ble", "adsb", "tetra", "dect", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ofdm_dab", "dab", "ofdm_dvbt", "dvbt2", "ism_device", "vor", "ils_loc", "gsm", "dmr", "radiosonde"]);

export function SignalDetail({ entry, onShow }: Props) {
  const snap = useStore();
  if (!entry) {
    return (
      <aside className="detail">
        <p className="note">
          Wybierz sygnał z listy albo kliknij go na mapie. Zobaczysz, co to jest i po czym to poznać, jak nadaje i od
          kiedy go słychać, i możesz go nazwać po swojemu.
        </p>
      </aside>
    );
  }
  const { s, emitter, identity } = entry;
  const rds = snap.listening && snap.listening.emitterId === emitter?.id ? (snap.listening.station ?? entry.rds) : entry.rds;
  const last = emitter?.places.at(-1);
  const hackrf = snap.radios.hackrf;
  const listenMode = guessMode(entry);
  const canListen = hackrf.status !== "absent" && entry.radio === "hackrf";
  const listeningHere =
    snap.listening && Math.abs(snap.listening.freqHz - shownFreq(entry)) <= Math.max((s.freq_hi - s.freq_lo) / 2, 10e3);
  const canRecognize =
    snap.scanning && snap.recognition.enabled && !snap.listening && !snap.tracking && hackrf.status === "scanning";
  const trackingHere = snap.tracking && Math.abs(snap.tracking.freqHz - s.freq) < 2e6 ? snap.tracking : null;
  const canTrack = identity?.class === "adsb" && hackrf.status !== "absent" && entry.radio === "hackrf";
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  const sensingHere = snap.sensing && Math.abs(snap.sensing.freqHz - shownFreq(entry)) < 150e3 ? snap.sensing : null;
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
    dmrRange(shownFreq(entry)) &&
    !sondeRange(shownFreq(entry)) &&
    !["tetra", "ism_device", "gsm"].includes(identity?.class ?? "") &&
    !isAprs(shownFreq(entry));
  const canSonde = hackrf.status !== "absent" && entry.radio === "hackrf" && s.freq_hi - s.freq_lo < 300e3 && sondeRange(shownFreq(entry));
  const evidence = identity?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];

  return (
    <aside className="detail" aria-live="polite">
      <div className="band">
        <span className="swatch" style={{ background: entry.color }} />
        {FAMILIES[entry.family].label}
      </div>
      <div className="big">{formatFreq(shownFreq(entry), shownFreq(entry) >= 1e9 ? 4 : 3)}</div>
      <p className="title">
        {emitter?.label || (identity ? classLabel(identity, rds) : "Jeszcze nie wiadomo, co to jest")}
      </p>

      {emitter?.id !== undefined && <Flags emitterId={emitter.id} starred={!!emitter.starred} watched={!!emitter.watched} hidden={!!emitter.hidden} />}

      {rds && <RdsBlock rds={rds} />}
      {identity?.lte && <LteBlock lte={identity.lte} />}
      {identity?.ble && <BleBlock ble={identity.ble} />}
      {identity?.wifi && <WifiBlock wifi={identity.wifi} />}
      {identity?.dab && <DabBlock dab={identity.dab} freq={shownFreq(entry)} />}
      {identity?.dvbt2 && <Dvbt2Block t2={identity.dvbt2} freq={shownFreq(entry)} />}
      {identity?.vor && <VorBlock vor={identity.vor} />}
      {identity?.gsm && <GsmBlock gsm={identity.gsm} freq={shownFreq(entry)} />}
      {(identity?.sonde || canSonde || (snap.sonde && Math.abs(snap.sonde.freqHz - shownFreq(entry)) < 10e3)) && (
        <SondeBlock freq={shownFreq(entry)} emitterId={emitter?.id} saved={identity?.sonde ?? null} canFollow={canSonde} />
      )}
      {(identity?.dmr || canDmr || (snap.dmr && Math.abs(snap.dmr.freqHz - shownFreq(entry)) < 6.25e3)) && (
        <DmrBlock freq={shownFreq(entry)} emitterId={emitter?.id} saved={identity?.dmr ?? null} canListen={canDmr} />
      )}
      {identity?.tetra && <TetraBlock cell={identity.tetra} />}
      {identity?.dect && <DectBlock report={identity.dect} />}
      {(sensingHere || canSense || identity?.ism) && (
        <IsmBlock sensing={sensingHere} saved={identity?.ism ?? null} canSense={canSense} emitterId={emitter?.id} freq={shownFreq(entry)} />
      )}
      {isAprs(shownFreq(entry)) && entry.radio === "hackrf" && <AprsCardBlock />}
      {(trackingHere || canTrack) && (
        <AdsbBlock tracking={trackingHere} snapshot={identity?.adsb ?? null} home={home} emitterId={emitter?.id} freq={s.freq} />
      )}

      {(canListen || listeningHere) && (
        <div className="listen">
          {listeningHere ? (
            <>
              <span className="note">
                {snap.listening!.live ? "Słuchasz, skan czeka. Tryb i strojenie zmienisz w odbiorniku pod mapą." : "Stroję radio…"}
              </span>
              <button className="btn primary" onClick={() => void store.endListening()}>
                <Square className="icon" size={15} aria-hidden="true" /> Przestań słuchać
              </button>
            </>
          ) : (
            <button
              className={`btn${DATA_ONLY.has(identity?.class ?? "") ? "" : " primary"}`}
              title={modeInfo(listenMode).label}
              onClick={() => store.listen(shownFreq(entry), settingsFor(listenMode, snap.listening?.settings), emitter?.id)}
            >
              <Headphones className="icon" size={16} aria-hidden="true" /> Słuchaj ({modeInfo(listenMode).short})
            </button>
          )}
        </div>
      )}

      {identity ? (
        <section className="why">
          <h4>
            Po czym to poznać <span className="conf">({confidenceLabel(identity.confidence)})</span>
          </h4>
          <ul>
            {evidence.map((t) => (
              <li key={t}>{t}</li>
            ))}
          </ul>
          <p className="note small">Sprawdzone {ago(identity.at)} na nagraniu IQ.</p>
        </section>
      ) : (
        <p className="note">
          {snap.recognition.enabled
            ? "eter nagra krótki wycinek IQ i sprawdzi, jak ten sygnał wygląda: szerokość, obwiednię, OFDM, pilot FM."
            : "Automatyczne rozpoznawanie jest wyłączone w Ustawieniach."}
        </p>
      )}

      {entry.spur && (
        <p className="warn">
          Wąska, stała kreska przy wielokrotności 10 MHz: najpewniej harmoniczna zegara samego HackRF, a nie
          nadajnik. Bywa jednak prawdziwą stacją, np. radiem FM na 90,0 MHz.
        </p>
      )}

      <dl>
        {identity?.freqHz !== undefined && (
          <>
            <dt>Częstotliwość</dt>
            <dd>
              {identity.class === "wifi" && identity.channelHz !== undefined
                ? `kanał ${wifiChannel(identity.channelHz)} (${formatFreq(identity.channelHz, 3)}), jak ogłasza beacon`
                : identity.channelHz !== undefined
                ? `kanał ${formatFreq(identity.channelHz, 3)}, zmierzone ${formatFreq(identity.freqHz, 4)} (odchyłka ${((identity.freqHz - identity.channelHz) / 1e3).toFixed(1).replace(".", ",")} kHz)`
                : `zmierzone ${formatFreq(identity.freqHz, 4)}`}
              ; przemiatanie widzi tylko binem {formatFreq(s.freq)}
            </dd>
          </>
        )}
        <dt>Szerokość</dt>
        <dd>
          {formatWidth(s.freq_hi - s.freq_lo)} ({formatFreq(s.freq_lo)} do {formatFreq(s.freq_hi)})
        </dd>
        <dt>Nad tłem</dt>
        <dd>
          szczyt +{s.peak_db.toFixed(1)} dB, średnio +{s.mean_db.toFixed(1)} dB
        </dd>
        <dt>Charakter</dt>
        <dd>{kindText(s)}</dd>
        {entry.hint && (
          <>
            <dt>Plan pasm (Polska)</dt>
            <dd>{entry.hint.label}, tylko podpowiedź</dd>
          </>
        )}
        <dt>Radio</dt>
        <dd>{entry.radio === "hackrf" ? hackrf.name : snap.radios.rtlsdr.name}</dd>
        {emitter && (
          <>
            <dt>Pierwszy raz</dt>
            <dd>{new Date(emitter.firstSeen).toLocaleString("pl")}</dd>
            <dt>Ostatnio</dt>
            <dd>{ago(emitter.lastSeen)}</dd>
            <dt>Miejsca</dt>
            <dd>
              {last
                ? `${emitter.places.length}, ostatnio ${last.lat.toFixed(5)}, ${last.lon.toFixed(5)} (±${Math.round(last.accuracy)} m)`
                : "brak, włącz lokalizację"}
            </dd>
          </>
        )}
      </dl>

      {emitter && emitter.places.length > 1 && <PlacesBlock places={emitter.places} home={home} />}

      {entry.radio === "hackrf" && hackrf.status !== "absent" && <RecordBlock entry={entry} />}

      {emitter && <NameForm key={emitter.id} emitterId={emitter.id!} />}
      <div className="actions">
        <button className="btn" onClick={() => onShow(entry)}>
          <ZoomIn className="icon" size={16} aria-hidden="true" /> Przybliż na mapie
        </button>
        {canRecognize && (
          <button className="btn" onClick={() => store.recognizeNow(s)}>
            <ScanSearch className="icon" size={16} aria-hidden="true" /> {identity ? "Sprawdź jeszcze raz" : "Rozpoznaj teraz"}
          </button>
        )}
      </div>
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
        {rds.af_mhz.length > 0 && `, też na ${rds.af_mhz.map((f) => f.toFixed(1).replace(".", ",")).join("; ")} MHz`}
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
          TAC {sib.tac}, eNodeB {sib.enb_id}, komórka {sib.local_cell} (ECI {sib.cell_id}), PCI {cell!.pci}
          {sib.barred && ", zablokowana dla telefonów"}
        </div>
      )}
      <div className="meta">
        {lte.cells.length
          ? `Komórki (PCI): ${lte.cells.map((c) => `${c.pci} (+${c.above_db.toFixed(0)} dB)`).join(", ")}. `
          : "Bez pewnych numerów komórek. "}
        {sib
          ? `Z SIB1 komórki ${cell!.pci}: ${[
              sib.q_rx_lev_min_dbm !== null && `telefon może z niej korzystać od ${sib.q_rx_lev_min_dbm} dBm`,
              sib.p_max_dbm !== null && `nadaje do niej najwyżej z ${sib.p_max_dbm} dBm`,
              sib.sibs.length > 0 && `rozgłasza też SIB ${sib.sibs.join(", ")}`,
            ]
              .filter(Boolean)
              .join(", ")}.`
          : mib
            ? `MIB odczytany w ${cell!.mib_ok} z ${cell!.frames} ramek; SIB1 (operator, numer komórki) jeszcze nie, aplikacja spróbuje przechwytu wycentrowanego na nośnej.`
            : "PCI to numer komórki z sygnałów synchronizacji. Operatora i numer komórki poda SIB1, gdy przechwyt obejmie całą nośną."}
      </div>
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
        O {time}, w {ble.seconds.toFixed(1).replace(".", ",")} s nagrania:{" "}
        {count(ble.packets, "pakiet", "pakiety", "pakietów")} od{" "}
        {count(ble.devices.length, "adresu", "adresów", "adresów")}
        {ble.radios < ble.devices.length && `, prawdopodobnie ${count(ble.radios, "fizyczny nadajnik", "fizyczne nadajniki", "fizycznych nadajników")}`}.
        Telefony zmieniają adres co kilkanaście minut, więc ten sam sprzęt bywa widoczny pod kilkoma.
      </div>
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
        Z {count(t2.p1.length, "symbolu P1", "symboli P1", "symboli P1")} w {t2.seconds.toFixed(1).replace(".", ",")} s
        nagrania, zgodność wzorców {Math.round(quality * 100)}%.
      </div>
      <ul className="devices">
        {t2.preamble && (
          <li>
            <div className="what">{t2.preamble}</div>
            <div className="meta">
              {t2.preamble.includes("MISO") ? "dwa nadajniki nadają ten sam sygnał inaczej zakodowany (MISO)" : "jedna antena nadawcza na sygnał (SISO)"}
              {t2.preamble.includes("Lite") ? "; profil T2-Lite dla odbiorników przenośnych" : ""}
            </div>
          </li>
        )}
        {t2.fft && (
          <li>
            <div className="what">FFT {t2.fft}</div>
            <div className="meta">odstęp ochronny: {t2.guards}</div>
          </li>
        )}
        <li>
          <div className="what">Kanał {t2.bandwidth_mhz} MHz</div>
          <div className="meta">
            {t2.frame_ms ? `ramka T2 co ${t2.frame_ms.toFixed(1).replace(".", ",")} ms` : "jedna ramka w nagraniu"}
            {t2.mixed ? "; w superramce są też inne rodzaje preambuły" : ""}
          </div>
        </li>
      </ul>
      <p className="note small">Nazw programów eter jeszcze nie odczytuje (są w strumieniu MPEG-TS za dekoderem LDPC).</p>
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
        {dab.ensemble_id && `, EId ${dab.ensemble_id}`}. Ostatnio o {time}:{" "}
        {count(dab.frames, "ramka", "ramki", "ramek")}, {dab.fibs_ok} z {dab.fibs} bloków FIC z poprawną sumą kontrolną,
        odchyłka strojenia {(dab.freq_offset_hz / 1e3).toFixed(1).replace(".", ",")} kHz.
        {named.length === 0 && " Nazwy stacji jeszcze nie przyszły."}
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
      <p className="note small">Dźwięku DAB+ eter jeszcze nie odtwarza (AAC w podkanałach MSC); na razie nazwy i lista stacji.</p>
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
        {count(wifi.networks.length, "sieć", "sieci", "sieci")} z beaconów, ostatnio o {time}.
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
              {n.local && " (adres wirtualny: sieć gościnna, mesh albo hotspot telefonu)"},{" "}
              {count(n.beacons, "beacon", "beacony", "beaconów")}, {n.level_db.toFixed(0)} dBFS
              {n.country && `, kraj ${n.country}`}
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
        {count(list.length, "pomiar", "pomiary", "pomiarów")} na odcinku do {formatDistance(spread)}. Siła odbioru to słaba
        miarka (antena, ściany i odbicia zmieniają ją o kilka dB), więc położenie nadajnika jest tylko szacunkiem.
      </p>
    </section>
  );
}

const signedDb = (db: number) => `${db >= 0 ? "+" : "−"}${Math.abs(db).toFixed(0)} dB`;

function estimateText(e: Estimate, from: { lat: number; lon: number }, fromYou: boolean): string {
  if (!e.ok) {
    if (e.reason === "few" || e.reason === "close")
      return "Do oszacowania, skąd nadaje, potrzeba co najmniej 3 miejsc oddalonych od siebie o ponad 150 m.";
    if (e.reason === "flat")
      return "Siła odbioru prawie się nie zmienia między tymi miejscami, więc nie widać, skąd nadaje. Nadajnik jest pewnie daleko.";
    return "Siła odbioru nie wskazuje ani miejsca, ani kierunku nadajnika.";
  }
  const at = e.at;
  if (at.outside)
    return `Nadajnik jest raczej na ${compass(at.bearingDeg)}, dalej niż miejsca, w których go słychać. Pomiary z tamtej strony zawężą szacunek.`;
  const o = offset(from, at);
  const who = fromYou ? "Ciebie" : "ostatniego miejsca";
  if (o.m < at.radiusM) return `Nadajnik jest prawdopodobnie blisko ${who}, w promieniu ok. ${formatDistance(at.radiusM)}.`;
  return `Nadajnik jest prawdopodobnie ok. ${formatDistance(o.m)} na ${compass(o.deg)} od ${who}, ±${formatDistance(at.radiusM)}.`;
}

function GsmBlock({ gsm, freq }: { gsm: GsmReport & { at: number }; freq: number }) {
  const ch = arfcnOf(freq);
  const neighbours = gsm.neighbours.filter((n) => n !== ch);
  return (
    <div className="rds gsm">
      <div className="ps">{gsm.mcc && gsm.mnc ? operatorName(gsm.mcc, gsm.mnc) : "GSM"}</div>
      <div className="rt">
        {gsm.lac !== null && `LAC ${gsm.lac}`}
        {gsm.cell_id !== null && `, komórka ${gsm.cell_id}`}
        {ch !== null && `, kanał ${ch}`}
        {gsm.ncc !== null && gsm.bcc !== null && `, BSIC ${gsm.ncc}${gsm.bcc}`}
      </div>
      <div className="meta">
        {neighbours.length
          ? `Sąsiednie komórki nadają na kanałach ${neighbours.join(", ")}.`
          : "Listy sąsiadów nie odczytano (w paśmie 1800 MHz bywa zapisana zakresami)."}{" "}
        LAC to obszar, w którym sieć szuka telefonu, numer komórki wskazuje antenę na maszcie.
      </div>
      <div className="facts">
        {gsm.sch_ok} burstów synchronizacji, {gsm.bcch_ok} z {gsm.bcch_tried} bloków BCCH, informacje systemowe{" "}
        {gsm.system_info.join(", ")}, {Math.round(gsm.snr_db)} dB, {ago(gsm.at)}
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
          <>
            Jesteś na radialu <strong>{Math.round(vor.radial_deg)}°</strong>: to kierunek magnetyczny od radiolatarni do
            Ciebie
            {vor.radial_spread_deg === null ? "" : vor.radial_spread_deg < 1 ? ", stały przez całe nagranie" : `, wahał się o ±${Math.round(vor.radial_spread_deg)}°`}.
          </>
        )}
        {vor.kind === "ils" &&
          vor.ddm !== null &&
          `Localizer wyznacza oś podejścia do pasa. Tony 90 i 150 Hz różnią się o ${(Math.abs(vor.ddm) * 100).toFixed(1).replace(".", ",")}% głębokości: ${Math.abs(vor.ddm) < 0.005 ? "jesteś na przedłużeniu osi" : vor.ddm > 0 ? "jesteś na lewo od osi (patrząc od podchodzącego samolotu)" : "jesteś na prawo od osi (patrząc od podchodzącego samolotu)"}.`}
        {!vor.ident && " Znak w Morse'ie nie doszedł w całości, spróbuje następnym razem."}
      </div>
      <div className="facts">
        nośna {Math.round(vor.cnr_db)} dB nad szumem,{" "}
        {vor.kind === "vor"
          ? `modulacja 30 Hz ${pct(vor.var_depth)}, podnośna 9960 Hz ${pct(vor.sub_depth)} z dewiacją ${Math.round(vor.ref_deviation_hz)} Hz`
          : `90 Hz ${pct(vor.loc90)}, 150 Hz ${pct(vor.loc150)}`}
        , {Math.round(vor.seconds)} s nagrania, {ago(vor.at)}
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
        title="Wpis w dzienniku i powiadomienie, gdy ucichnie albo pojawi się znowu"
        onClick={() => void store.setFlag(emitterId, "watch", !watched)}
      >
        {watched ? <BellRing className="icon" size={14} aria-hidden="true" /> : <Bell className="icon" size={14} aria-hidden="true" />}{" "}
        {watched ? "Obserwujesz" : "Obserwuj"}
      </button>
      <button className="flag" aria-pressed={hidden} onClick={() => void store.setFlag(emitterId, "hide", !hidden)}>
        <EyeOff className="icon" size={14} aria-hidden="true" /> {hidden ? "Ukryty" : "Ukryj z listy"}
      </button>
      {denied && <span className="note small">Powiadomienia są zablokowane w przeglądarce; zostaje dziennik.</span>}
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
            ? `${count(devices.length, "urządzenie", "urządzenia", "urządzeń")}, ${count(sensing.messages, "wiadomość", "wiadomości", "wiadomości")} w ${Math.round(sensing.seconds)} s. Czujniki nadają co kilkanaście sekund do minuty. Skan jest wstrzymany.`
            : "Stroję radio…"
          : devices.length
            ? "Dekodowane przez rtl_433 (ponad 200 protokołów czujników, pilotów i liczników)."
            : "Czujniki pogody, piloty i liczniki nadają krótko i rzadko, więc krótkie nagranie z rozpoznawania łatwo je minie. Nasłuch zostaje na tej częstotliwości i przepuszcza wszystko przez rtl_433."}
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
          {dectMaker(b.ari_class, b.emc)}, numer bazy RFPI {b.rfpi}
        </div>
      ))}
      <div className="meta">
        Stacja telefonu bezprzewodowego przedstawia się co 10 ms. Odczytujemy tylko jej identyfikator, nie rozmowy.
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
      <div className="ps">TETRA, sieć {cell.mcc}/{cell.mnc}</div>
      <div className="rt">
        {country(cell.mcc)}, kod sieci {cell.mnc}, kod koloru komórki {cell.colour}
        {si && `, obszar ${si.location_area}`}
      </div>
      <div className="meta">
        {si ? (
          <>
            Nośna główna {mhz(si.downlink_mhz)} MHz
            {si.uplink_mhz !== null && `, radiotelefony nadają na ${mhz(si.uplink_mhz)} MHz`}. Usługi:{" "}
            {si.services.map(serviceLabel).join(", ") || "brak"}.{" "}
            {encrypted ? "Komórka ogłasza szyfrowanie, więc rozmowy mogą być szyfrowane. " : ""}
          </>
        ) : (
          "Bez SYSINFO w tym nagraniu. "
        )}
        Odczytujemy tylko to, jak stacja przedstawia się radiotelefonom, nie rozmowy.
      </div>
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
            ? `${count(aircraft.length, "samolot", "samoloty", "samolotów")} w ostatniej minucie, ${count(tracking.frames, "ramka", "ramki", "ramek")} w ${nf(tracking.seconds)} s. Skan jest wstrzymany.`
            : "Stroję radio na 1090 MHz…"
          : snapshot
            ? `O ${time}, w ${snapshot.seconds.toFixed(1).replace(".", ",")} s nagrania: ${count(snapshot.frames, "ramka", "ramki", "ramek")} od ${count(snapshot.aircraft.length, "samolotu", "samolotów", "samolotów")}.`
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
              HackRF przestanie skanować i zostanie na {formatFreq(Math.abs(freq - 1090e6) < 3e6 ? 1090e6 : freq, 3)}.
              Pozycje przychodzą parami co kilka sekund.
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
      <h4>Nagranie IQ</h4>
      <p className="note small">
        Surowe próbki wokół sygnału ({(sampleRate / 1e6).toLocaleString("pl-PL")} MS/s) w formacie SigMF: otworzysz je w
        inspectrum, SDRangel, GNU Radio albo Pythonie. Skan na ten czas staje.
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
