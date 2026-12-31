// The card of a signal: what it looks like right now, what it is, what can be done with it, and everything the
// decoders read from it.
import { Fragment, useEffect, useMemo, useRef, useState, type ReactNode } from "react";

import { isAprs } from "../aprs.ts";
import { argosFacts, type ArgosHeard } from "../argos.ts";
import { formatFreq, formatWidth } from "../bands.ts";
import { addressKind, bleFacts, categoryLabel } from "../ble.ts";
import { isBtc } from "../btc.ts";
import { cellMessageKind, cellMessages, radioText, stationName, trafficText, type HeardPage } from "../bulletins.ts";
import { classLabel, confidenceLabel, evidenceText, ptyName, rdsCountry } from "../classes.ts";
import { confirmedAt } from "../confirmed.ts";
import { audioServices, dabKind, warningText } from "../dab.ts";
import { dectMaker } from "../dect.ts";
import type { Segment } from "../dial.ts";
import { droneFacts, droneName, dronesOf, type HeardDrone } from "../drones.ts";
import { isGlider } from "../gliders.ts";
import { ago, clock, locale, num, tr, trn } from "../i18n.ts";
import type { Identity, SeenNetwork, Sighting } from "../inventory.ts";
import { ismFacts, ismIdentity, ismModel } from "../ism.ts";
import { dabSettings, guessMode, hdSettings, MODES, modeInfo, settingsFor } from "../listen.ts";
import { compass, formatDistance, locate, offset, spreadM, type Estimate } from "../locate.ts";
import { isLora, mergeMessage } from "../lora.ts";
import { hasReadings, isMeter, ownMeters, setOwnMeter, SHOW_ALL_READINGS } from "../meters.ts";
import { toMorse } from "../morse.ts";
import { localizerOf, navaidName } from "../navaids.ts";
import { entryInk, entryName, entrySignature, freqText } from "../names.ts";
import { oddCells, oddityText } from "../odd-cells.ts";
import { arfcnOf, gsmName, lteWidthMhz, operatorName, sibInfoLte } from "../plmn.ts";
import { nrBand, nrNames, strongestCell, umtsBand, umtsCellName } from "../carriers.ts";
import { PULSES } from "../pulses.ts";
import { isAt } from "../channels.ts";
import { isDvbs } from "../dvbs.ts";
import { audible, channelNumber, isRadio, multiplexOf, programmeName, programmesOf, videoCodec, watchable, type Multiplex } from "../tv.ts";
import type { Atsc3Report, AtscReport, DtmbReport, DvbsReport, VideoReport, BleReport, DabReport, DectReport, Dvbt2Plp, Dvbt2Report, DvbtReport, IsdbtReport, IsmDevice, IsmEvent, ListenMode, NbiotCell, NrCell, RdsStation, TetraCell, TsSummary, UmtsCell, VorReport } from "../radio/protocol.ts";
import { reaches } from "../radio/spec.ts";
import { useRoute } from "../router.ts";
import { aircraftAlarm, aircraftAttitude, aircraftCategory, aircraftQuality, aircraftSpeeds, codeFacts, recent, selectedAltitude, type AdsbHeard, type SeenAircraft, type SeenCode } from "../aircraft.ts";
import { dscFacts, station, type DscHeard } from "../dsc.ts";
import { cdrElsewhere, cdrFacts, cdrNetwork, programmeName as cdrProgrammeName, type CdrHeard } from "../cdr.ts";
import { hdHz, hdKind, hdPlayable, hdProgramName, hdSong } from "../hdradio.ts";
import { drmFacts, drmPlayable, serviceName, whySilent } from "../drm.ts";
import { packetFacts, type PacketHeard } from "../packet.ts";
import { quoted, textsOf } from "../texts.ts";
import { eotFacts, pagerFacts, pagerName, type EotHeard, type PagerHeard } from "../paging.ts";
import { geosatRange } from "../geosat.ts";
import { gnssName, gnssSystems, lrptRange, type GnssHeard, type IridiumHeard, type OrbcommHeard } from "../satellites.ts";
import { dmeName, pairedMhz, squelchText, type DmeHeard, type FmVoiceHeard } from "../analogue.ts";
import { causeText, messagesText, placedStations, pulsesText, stationsText, turnText, v2xName, type RadarHeard, type V2xHeard } from "../radars.ts";
import { radioError } from "../activity.ts";
import { dabBlock, dabBlockCentre, tvChannel, wifiChannel } from "../screens.ts";
import { kindText, shownFreq, shownWidth, type Entry } from "../signals.ts";
import { DAB_WIDTH_HZ, listenerAt, store, useStore, type Listening, type RadioState, type Sensing, type Tracking } from "../store.ts";
import { trunkFacts, type TrunkHeard } from "../mpt1327.ts";
import { telegramFacts, telegramName, type TransportHeard } from "../r09.ts";
import { country, serviceLabel } from "../tetra.ts";
import { tetrapolCell, type TetrapolHeard } from "../tetrapol.ts";
import { securityLabel, ssidLabel, standardsLabel } from "../wifi.ts";
import { balloonRange, sondeRange } from "../sonde.ts";
import { digitalVoiceRange } from "../voice.ts";
import { isWpan, wpanRange } from "../zigbee.ts";
import { isElrs } from "../elrs.ts";
import { isSigfox } from "../sigfox.ts";
import { isZwave, saysThings } from "../zwave.ts";
import { AcarsBlock } from "./Acars.tsx";
import { AisBlock } from "./Ais.tsx";
import { GalileoCheck } from "./Galileo.tsx";
import { HfdlBlock } from "./Hfdl.tsx";
import { AircraftMap, label } from "./AircraftMap.tsx";
import { AprsCardBlock } from "./Aprs.tsx";
import { ConstellationBlock, EyeBlock } from "./Constellation.tsx";
import { ReachBlock } from "./Reach.tsx";
import { fullView } from "./Dial.tsx";
import { DmrBlock } from "./Dmr.tsx";
import { ESTIMATE, LEVEL_RAMP, type Point } from "./map.ts";
import { PlayKey, Reads, Rows, useDrm } from "./parts.tsx";
import { rhythmFor, SignalHours } from "./Hours.tsx";
import { PlacesMap } from "./PlacesMap.tsx";
import { Signature } from "./Signature.tsx";
import { AnaloguePlayer, usePicture } from "./AnaloguePlayer.tsx";
import { TvPlayer } from "./TvPlayer.tsx";
import { WeatherList } from "./Weather.tsx";
import { GeosatBlock, geosatOn } from "./Geosat.tsx";
import { MeteorBlock } from "./Meteor.tsx";
import { SarsatBlock } from "./Sarsat.tsx";
import { SstvBlock } from "./Sstv.tsx";
import { SondeBlock } from "./Sonde.tsx";
import { Button, Checkbox, Facts, Field, IconButton, JobKey, Key, LinkButton, Meter, More, Note, Notice, Select, SplitKey, Trend, Why } from "./ui.tsx";
import { Waterfall } from "./Waterfall.tsx";

type Props = { entry: Entry; onShow: (e: Entry) => void; onClose: () => void };

/** Decoded services that carry only data: listening stays possible, but is not the card's main action. */
const DATA_ONLY = new Set(["sarsat", "argos", "lte", "ofdm_lte_nr", "ble", "adsb", "tetra", "dect", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ofdm_dab", "dab", "ofdm_dvbt", "dvbt2", "dvbt", "isdbt", "atsc", "atsc3", "dtmb", "dvbs", "dvbs2", "ism_device", "vor", "ils_loc", "ils_gs", "marker", "ndb", "gsm", "dmr", "dstar", "ysf", "p25", "radiosonde", "lora", "wmbus", "nr", "umts", "acars", "hfdl", "ais", "wpan", "zwave", "sigfox", "elrs", "nbiot", "btc", "adsl", "nxdn", "dpmr", "m17", "pocsag", "flex", "eot", "uat", "meteor_lrpt", "geosat", "orbcomm", "dme", "tacan", "iridium", "gps", "beidou", "glonass", "radar_surveillance", "radar_marine", "radar_weather", "ssr", "radar", "v2x", "mpt1327", "tetrapol", "dsc", "packet", "drm", "cdr", "hd_radio", "analog_tv", "fm_video", "sstv"]);

/** Classes whose sound says nothing: wideband digital, or decoded data with nothing to hear. */
const NOT_AUDIO = new Set(["sarsat", "argos", "lte", "ofdm_lte_nr", "wifi", "wifi_dsss", "wifi_beacons", "ofdm_wifi", "ble", "dvbt2", "dvbt", "isdbt", "atsc", "atsc3", "dtmb", "dvbs", "dvbs2", "ofdm_dvbt", "ofdm", "dab", "ofdm_dab", "gsm", "adsb", "vdl2", "lora", "wmbus", "nr", "umts", "acars", "hfdl", "ais", "wpan", "zwave", "sigfox", "elrs", "nbiot", "btc", "adsl", "pocsag", "flex", "eot", "uat", "meteor_lrpt", "geosat", "orbcomm", "dme", "tacan", "iridium", "gps", "beidou", "glonass", "gnss_jammer", "chirp", "radar_surveillance", "radar_marine", "radar_weather", "ssr", "radar", "v2x", "mpt1327", "tetrapol", "dsc", "packet", "drm", "cdr", "hd_radio", "analog_tv", "fm_video"]);

export function SignalDetail({ entry, onShow, onClose }: Props) {
  const snap = useStore();
  const ref = useCardInView(entry.key);
  const { s, emitter, identity } = entry;
  const freq = shownFreq(entry);
  const width = shownWidth(entry);
  // measured around the frequency the capture found, or the sweep's range
  const { freqHz, widthHz } = identity ?? {};
  const [lo, hi] = freqHz !== undefined && widthHz !== undefined ? [freqHz - widthHz / 2, freqHz + widthHz / 2] : [s.freq_lo, s.freq_hi];
  // the TV and device pages show the picture themselves
  const { page } = useRoute();
  const rds = snap.listening && snap.listening.emitterId === emitter?.id ? (snap.listening.station ?? entry.rds) : entry.rds;
  const canRecognize = store.canRecognize(s);
  const trackingHere = snap.tracking && Math.abs(snap.tracking.freqHz - s.freq) < 2e6 ? snap.tracking : null;
  const canTrack = identity?.class === "adsb" && store.canDo("track", s.freq);
  const home = listenerAt(snap);
  const sensingHere = snap.sensing && Math.abs(snap.sensing.freqHz - freq) < 150e3 ? snap.sensing : null;
  // packets narrower than a megahertz may be a sensor, a remote or a meter: worth listening for a while
  const canSense =
    store.canDo("sense", freq) &&
    (["ism_device", "lora", "wmbus", "wpan", "zwave", "sigfox", "elrs", "btc", "adsl"].includes(identity?.class ?? "") ||
      // in 2.4 GHz the monitor knows Zigbee and Bluetooth only: no use on what is already known to be something else
      (!(identity && wpanRange(freq)) && width < 1e6 && s.kind !== "continuous" && !trackingHere && !["sarsat", "argos", "homing", "adsb", "acars", "hfdl", "ais", "vdl2", "nbiot", "pocsag", "flex", "eot", "uat", "meteor_lrpt", "geosat", "orbcomm", "iridium", "dme", "tacan", "fm_voice", "ssb_voice", "radar_surveillance", "radar_marine", "radar_weather", "ssr", "radar", "v2x", "mpt1327", "r09", "tetrapol", "dsc", "packet", "sstv"].includes(identity?.class ?? "")));
  // narrow channels of professional and amateur radio: digital voice is worth listening for (decoded services have their own blocks)
  const canDmr =
    store.canDo("dmr", freq) &&
    width < 300e3 &&
    digitalVoiceRange(freq) &&
    !sondeRange(freq) &&
    !["sarsat", "argos", "homing", "tetra", "ism_device", "wmbus", "zwave", "sigfox", "elrs", "gsm", "nbiot", "adsl", "ais", "pocsag", "flex", "eot", "uat", "vdl2", "meteor_lrpt", "geosat", "orbcomm", "iridium", "dme", "tacan", "ssb_voice", "radar_surveillance", "radar_marine", "radar_weather", "ssr", "radar", "v2x", "mpt1327", "r09", "tetrapol", "dsc", "packet", "sstv", "radiosonde"].includes(identity?.class ?? "") &&
    !isAprs(freq);
  // a radio amateurs' balloon says who it is over seconds, longer than a capture may last: worth waiting for on what stays
  // on, is narrow, and has no name yet
  const maybeBalloon = balloonRange(freq) && s.kind === "continuous" && width < 10e3 && ["fsk_continuous", "fsk_packets", "narrow_constant", "carrier", "unknown"].includes(identity?.class ?? "");
  const canSonde = store.canDo("sonde", freq) && width < 300e3 && (sondeRange(freq) || maybeBalloon || identity?.class === "radiosonde") && identity?.class !== "sarsat";
  // a weather satellite's pictures: one that a capture read, or a signal as wide as its LRPT in the band it sends in
  const canMeteor = store.canDo("meteor", freq) && (identity?.class === "meteor_lrpt" || (lrptRange(freq) && width > 60e3 && width < 250e3));
  // and of one that stays over one place; phones send in a part of that band in the Americas
  const canGeosat = store.canDo("geosat", freq) && (identity?.class === "geosat" || (geosatRange(freq) && width > 90e3 && width < 2.5e6 && s.kind !== "bursts" && (!identity || confirmedAt(identity) === null)));
  const evidence = identity?.evidence.map(evidenceText).filter((t): t is string => !!t) ?? [];
  const named = !!(emitter?.label || emitter?.note);
  const rhythm = emitter && rhythmFor(emitter);
  const drones = dronesOf([entry]);
  const odd = emitter && (identity?.gsm || identity?.lte) ? oddCells([...store.inventory.emitters.values()].map((e) => ({ key: String(e.id), freq: e.identity?.channelHz ?? e.identity?.freqHz ?? e.freq, identity: e.identity }))).get(String(emitter.id)) : undefined;
  // a DAB ensemble plays from its block centre, a station at a time (the generic listening would only hiss)
  const dabHz = identity?.class === "dab" || identity?.class === "ofdm_dab" ? dabBlockCentre(freq) : null;
  const dab = useDab(dabHz, emitter?.id);
  const tv = useTv(multiplexOf(identity), freq, emitter?.id);
  const picture = usePicture(entry);

  return (
    <aside className="card" ref={ref} aria-label={tr("Signal")}>
      <Plate entry={entry} radios={Object.values(snap.radios)} />
      <header className="card-top">
        <Signature kind={entrySignature(entry)} ink={entryInk(entry)} size={40} />
        <div>
          <h2 className="t-title">{entryName(entry) ?? tr("Not identified yet")}</h2>
          <p className="hz">{freqText(freq)}</p>
        </div>
        <IconButton icon="close" label={tr("Close")} onClick={onClose} />
      </header>

      <div className="card-acts">
        {tv?.first != null ? (
          <Why reason={tv.here ? null : tv.whyNot}>
            <JobKey
              light={false}
              running={!!tv.here}
              start={tr("Watch TV")}
              end={tr("Stop watching")}
              disabled={!!tv.whyNot}
              onStart={() => tv.play(tv.first)}
              onEnd={() => store.endWatching()}
            />
          </Why>
        ) : picture ? (
          <Why reason={picture.here ? null : picture.whyNot}>
            <JobKey
              light={false}
              running={!!picture.here}
              start={picture.fm ? tr("Watch the picture") : tr("Watch TV")}
              end={tr("Stop watching")}
              disabled={!!picture.whyNot}
              onStart={picture.play}
              onEnd={() => store.endPicture()}
            />
          </Why>
        ) : dabHz !== null ? (
          <Why reason={dab.here ? null : dab.whyNot}>
            <JobKey
              light={false}
              running={!!dab.here}
              start={tr("Listen (DAB)")}
              end={tr("Stop listening")}
              disabled={!!dab.whyNot}
              onStart={() => dab.play(audioServices(identity?.dab?.services ?? [])[0]?.sid)}
              onEnd={() => void store.endListening()}
            />
          </Why>
        ) : identity?.drm ? (
          <DrmKey entry={entry} />
        ) : (
          <ListenKey entry={entry} />
        )}
        {emitter?.id !== undefined && <Flags emitterId={emitter.id} starred={!!emitter.starred} watched={!!emitter.watched} hidden={!!emitter.hidden} />}
      </div>
      <div className="card-acts">
        <Button onClick={() => onShow(entry)}>{tr("Show on spectrum")}</Button>
        {canRecognize && <Button onClick={() => store.recognizeNow(s)}>{identity ? tr("Check again") : tr("Identify now")}</Button>}
      </div>

      {emitter?.watched && typeof Notification !== "undefined" && Notification.permission === "denied" && (
        <p className="muted">{tr("Notifications are blocked. The journal still logs it.")}</p>
      )}
      {entry.comb ? (
        <p className="muted">{tr("Not a transmitter. A power supply in the radio or near it makes this every {step}.", { step: formatFreq(entry.comb.hz) })}</p>
      ) : (
        entry.spur && <p className="muted">{tr("Probably the radio's own interference, not a transmitter.")}</p>
      )}
      {!identity && !snap.recognition.enabled && <p className="muted">{tr("Recognition is turned off in Settings.")}</p>}

      {rds && <RdsBlock rds={rds} named={!!emitter?.label} />}
      {odd && (
        <p>
          {tr("Unlike the rest of its network: {what}. False base stations, such as those that send scam texts, look like this, and so do cells set up badly.", { what: odd.map(oddityText).join(", ") })}
        </p>
      )}
      {identity?.lte && <LteBlock lte={identity.lte} trend={trendOf(identity, "lte")} />}
      {identity?.nr && <NrBlock cell={identity.nr} trend={trendOf(identity, "nr")} />}
      {identity?.umts && <UmtsBlock cell={identity.umts} trend={trendOf(identity, "umts")} />}
      {identity?.nbiot && <NbiotBlock cell={identity.nbiot} trend={trendOf(identity, "nbiot")} />}
      {identity?.ble && <BleBlock ble={identity.ble} />}
      {drones.length > 0 && <DroneBlock drones={drones} home={home} />}
      {identity?.wifi?.networks.some((n) => !n.drone) && <WifiBlock wifi={{ ...identity.wifi, networks: identity.wifi.networks.filter((n) => !n.drone) }} />}
      {identity?.drm && <DrmBlock entry={entry} />}
      {identity?.cdr && <CdrBlock cdr={identity.cdr} freq={freq} />}
      {identity?.hd && <HdBlock entry={entry} />}
      {identity?.dab && <DabBlock dab={identity.dab} freq={freq} listening={dab.here} whyNot={dab.whyNot} onListen={dab.play} />}
      {identity?.dvbt2 && <Dvbt2Block t2={identity.dvbt2} freq={freq} tv={tv} />}
      {identity?.dvbt && <DvbtBlock r={identity.dvbt} freq={freq} tv={tv} />}
      {identity?.isdbt && <IsdbtBlock r={identity.isdbt} freq={freq} />}
      {identity?.atsc && <AtscBlock r={identity.atsc} freq={freq} tv={tv} />}
      {identity?.atsc3 && <Atsc3Block r={identity.atsc3} freq={freq} />}
      {identity?.dtmb && <DtmbBlock r={identity.dtmb} freq={freq} tv={tv} />}
      {identity?.dvbs && <DvbsBlock r={identity.dvbs} tv={tv} />}
      {identity?.video && <VideoBlock v={identity.video} freq={freq} />}
      {picture?.here && page !== (picture.fm ? "devices" : "tv") && <AnaloguePlayer p={picture.here} />}
      {identity?.vor && <VorBlock vor={identity.vor} hz={shownFreq(entry)} />}
      {identity?.class === "acars" && <AcarsBlock freq={freq} />}
      {identity?.class === "hfdl" && <HfdlBlock />}
      {identity?.class === "ais" && <AisBlock />}
      {identity?.gsm && <GsmBlock gsm={identity.gsm} freq={freq} trend={trendOf(identity, "gsm")} />}
      {(identity?.sonde || canSonde || (snap.sonde && Math.abs(snap.sonde.freqHz - freq) < 10e3)) && (
        <SondeBlock freq={freq} emitterId={emitter?.id} saved={identity?.sonde ?? null} canFollow={canSonde} />
      )}
      {(identity?.dmr || identity?.voice || canDmr || (snap.dmr && Math.abs(snap.dmr.freqHz - freq) < 6.25e3)) && (
        <DmrBlock freq={freq} emitterId={emitter?.id} saved={identity?.dmr ?? null} savedVoice={identity?.voice ?? null} canListen={canDmr} />
      )}
      {identity?.tetra && <TetraBlock cell={identity.tetra} />}
      {identity?.pager && <PagerBlock pager={identity.pager} />}
      {identity?.eot && <EotBlock eot={identity.eot} />}
      {identity?.mpt1327 && <TrunkBlock trunk={identity.mpt1327} />}
      {identity?.r09 && <TransportBlock heard={identity.r09} />}
      {identity?.tetrapol && <TetrapolBlock heard={identity.tetrapol} />}
      {identity?.dsc && <DscBlock dsc={identity.dsc} home={home} />}
      {identity?.packet && <PacketBlock packet={identity.packet} />}
      {identity?.adsb?.mode_ac?.length && !trackingHere ? <ModeAcBlock codes={identity.adsb.mode_ac} /> : null}
      {identity?.uat && <UatBlock uat={identity.uat} home={home} />}
      {identity?.fmVoice && <FmVoiceBlock heard={identity.fmVoice} />}
      {identity?.class === "sstv" && <SstvBlock freq={freq} />}
      {identity?.class === "sarsat" && <SarsatBlock freq={freq} />}
      {identity?.argos && <ArgosBlock argos={identity.argos} />}
      {identity?.dme && <DmeBlock dme={identity.dme} />}
      {identity?.radar && <RadarBlock radar={identity.radar} title={classLabel(identity, null)} />}
      {identity?.v2x && <V2xBlock v2x={identity.v2x} home={home} />}
      {(identity?.meteor || identity?.lrpt || canMeteor || (snap.meteor && Math.abs(snap.meteor.freqHz - freq) < 50e3)) && (
        <MeteorBlock freq={freq} emitterId={emitter?.id} heard={identity?.meteor} saved={identity?.lrpt} canFollow={canMeteor} />
      )}
      {(identity?.geosat || canGeosat || geosatOn(snap.geosat, freq)) && <GeosatBlock freq={freq} emitterId={emitter?.id} heard={identity?.geosat} canFollow={canGeosat} />}
      {(identity?.orbcomm || identity?.iridium) && <SatelliteBlock orbcomm={identity.orbcomm} iridium={identity.iridium} />}
      {identity?.gnss && <GnssBlock gnss={identity.gnss} onGalileo={identity.class === "gps"} />}
      {identity?.dect && <DectBlock report={identity.dect} />}
      {(sensingHere || canSense || identity?.ism) && (
        <IsmBlock home={home} sensing={sensingHere} saved={identity?.ism ?? null} canSense={canSense} emitterId={emitter?.id} freq={freq} />
      )}
      {isAprs(freq) && store.canDo("aprs", freq) && <AprsCardBlock />}
      {(trackingHere || canTrack) && <AdsbBlock tracking={trackingHere} snapshot={identity?.adsb ?? null} home={home} emitterId={emitter?.id} freq={s.freq} />}
      {identity?.constellation && !(identity.eye && identity.eye.at > identity.constellation.at) && <ConstellationBlock c={identity.constellation} ink={entryInk(entry)} />}
      {identity?.eye && !(identity.constellation && identity.constellation.at >= identity.eye.at) && <EyeBlock e={identity.eye} ink={entryInk(entry)} />}

      {rhythm && !rhythm.steady && (
        <Reads title={tr("Hour by hour")}>
          <div data-fam={entryInk(entry)}>
            <SignalHours shares={rhythm.shares} />
          </div>
        </Reads>
      )}

      <Reads title={tr("Details")}>
        <Facts
          rows={[
            identity?.freqHz !== undefined && [tr("Frequency"), <Measured key="f" identity={identity} freqHz={identity.freqHz} />],
            [
              tr("Width"),
              <span key="w" title={tr("{from} to {to}", { from: formatFreq(lo), to: formatFreq(hi) })}>
                {formatWidth(width)}
              </span>,
            ],
            [
              tr("Strength"),
              <span key="s" className="inline" title={tr("average +{db} dB", { db: num(s.mean_db, 1) })}>
                <Meter db={s.peak_db} /> +{num(s.peak_db)} dB
              </span>,
            ],
            [tr("Transmits"), rhythm?.steady ? joined(kindText(s), tr("every hour")) : kindText(s)],
            entry.hint && [
              tr("Band plan"),
              <span key="b" title={tr("The band plan is only a hint. Identification relies on the signal itself.")}>
                {entry.hint.label}
              </span>,
            ],
            !snap.playback && [tr("Radio"), snap.radios[entry.radio]?.name ?? entry.radio],
            emitter && [tr("First seen"), new Date(emitter.firstSeen).toLocaleString(locale(), { dateStyle: "medium", timeStyle: "short" })],
            emitter && [tr("Last seen"), ago(emitter.lastSeen)],
            emitter && !snap.playback && [
              tr("Places"),
              emitter.places.length ? (
                trn(emitter.places.length, "{n} place", "{n} places")
              ) : snap.geo.status === "off" ? (
                <LinkButton onClick={() => store.geo.start()}>{tr("Turn on location")}</LinkButton>
              ) : (
                tr("no position")
              ),
            ],
          ]}
        />
      </Reads>

      {emitter && emitter.places.length > 1 && <PlacesBlock places={emitter.places} home={home} />}

      <div>
        {identity && (
          <More title={tr("How it was identified ({confidence})", { confidence: confidenceLabel(identity.confidence) })}>
            <ul className="evidence">
              {evidence.map((t) => (
                <li key={t}>{t}</li>
              ))}
            </ul>
            <p className="t-small muted">{tr("Checked {ago}.", { ago: ago(identity.at) })}</p>
          </More>
        )}
        {store.canRecord(entry) && (
          <More title={tr("Record IQ")}>
            <RecordBlock entry={entry} />
          </More>
        )}
        {emitter && (
          <More title={tr("Name and note")} open={named} key={emitter.id}>
            <NameForm emitterId={emitter.id!} />
          </More>
        )}
      </div>
    </aside>
  );
}

/** On a phone the card stands above the list: opening one brings it into view, closing it brings back the place
 *  on the page it was opened from. */
function useCardInView(key: string) {
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    const y = window.scrollY;
    return () => {
      if (matchMedia("(max-width: 860px)").matches) requestAnimationFrame(() => window.scrollTo({ top: y }));
    };
  }, []);
  useEffect(() => {
    const el = ref.current!;
    el.scrollTop = 0;
    const top = el.getBoundingClientRect().top;
    if (matchMedia("(max-width: 860px)").matches && (top < 0 || top > window.innerHeight * 0.6)) el.scrollIntoView({ block: "start" });
  }, [key]);
  return ref;
}

/** The last seconds around the signal, as the radio hears them. Nothing to show without a radio that reaches it. */
function Plate({ entry, radios }: { entry: Entry; radios: RadioState[] }) {
  const { freq_lo, freq_hi } = entry.s;
  const mid = shownFreq(entry);
  const half = Math.max(1e6, (freq_hi - freq_lo) * 2.5);
  const live = radios.some((r) => r.grid && r.lines.length > 0 && reaches(r, mid));
  if (!live) return null;
  const full = fullView();
  const segments: Segment[] = [{ lo: Math.max(full.lo, mid - half), hi: Math.min(full.hi, mid + half) }];
  return (
    <div>
      <Waterfall segments={segments} rows={44} />
      <div className="plate-axis t-print">
        <span>−{formatWidth(half)}</span>
        <span>{freqText(mid)}</span>
        <span>+{formatWidth(half)}</span>
      </div>
    </div>
  );
}

/** The key that plays the signal: the likeliest mode on the key, the others behind it, since the guess can be wrong
 *  and an unknown signal is worth trying every way. */
function ListenKey({ entry }: { entry: Entry }) {
  const snap = useStore();
  const { emitter, identity } = entry;
  const freq = shownFreq(entry);
  const width = shownWidth(entry);
  const l = snap.listening;
  const here = l && l.settings.mode !== "air" && Math.abs(l.freqHz - freq) <= Math.max(width / 2, 10e3) ? l : null;
  // wide digital signals (LTE, Wi-Fi, DVB-T2…) sound like noise through any demodulator: no point offering it;
  // a signal nobody has named yet can always be listened to, it may say what it is
  const unknown = !identity || identity.family === "unknown";
  const audible = !NOT_AUDIO.has(identity?.class ?? "") && (width < 400e3 || !!identity?.class.startsWith("fm_broadcast") || unknown);
  if (!audible && !here) return null;
  const mode = here?.settings.mode ?? guessMode(entry);
  const why = here ? null : store.whyNot("listen", freq);
  // a signal that plays already changes its mode without tuning again
  const listen = (m: ListenMode) => (here ? store.tune({ settings: settingsFor(m, here.settings) }) : store.listen(freq, settingsFor(m, l?.settings), emitter?.id));
  const start = tr("Listen ({mode})", { mode: modeInfo(mode).short });
  return (
    <Why reason={why}>
      <SplitKey
        on={!!here}
        icon={here ? "stop" : "play"}
        other={here ? start : tr("Stop listening")}
        light={DATA_ONLY.has(identity?.class ?? "")}
        disabled={!!why}
        title={modeInfo(mode).label}
        pickLabel={tr("Listen in another mode")}
        options={MODES.map((m) => [m.mode, `${m.short}: ${m.label}`])}
        value={mode}
        onPick={(m) => listen(m as ListenMode)}
        onClick={() => (here ? void store.endListening() : listen(mode))}
      >
        {here ? tr("Stop listening") : start}
      </SplitKey>
    </Why>
  );
}

/** Plays a DRM station: the first of its services that has something to hear. */
function DrmKey({ entry }: { entry: Entry }) {
  const { here, services, whyNot, play } = useDrm(entry);
  const audio = services.filter((s) => s.audio);
  if (!here && services.length > 0 && !audio.length) return null;
  const silent = audio.length > 0 && !drmPlayable(audio).length ? whySilent(audio[0]) : null;
  const why = here ? null : (whyNot ?? silent);
  return (
    <Why reason={why}>
      <JobKey
        light={false}
        running={!!here}
        start={tr("Listen ({mode})", { mode: "DRM" })}
        end={tr("Stop listening")}
        disabled={!!why}
        onStart={() => play()}
        onEnd={() => void store.endListening()}
      />
    </Why>
  );
}

/** Watching a multiplex from its card: tuned to its channel's centre, the first programme with a picture to
 *  begin with, and the session if it is this multiplex's. */
function useTv(mux: Multiplex | null, freq: number, emitterId?: number) {
  const w = useStore().watching;
  if (!mux) return null;
  const { system, widthHz } = mux;
  const hz = isDvbs(system) ? freq : store.tvCentre(freq);
  return {
    here: w && isAt({ hz, widthHz }, w.freqHz) ? w : null,
    whyNot: store.whyNotWatch(system, hz, widthHz),
    first: (mux.ts?.services ?? []).find(watchable)?.id ?? null,
    play: (service: number | null) => store.watch(system, hz, widthHz, service, emitterId),
  };
}

type TvWatch = ReturnType<typeof useTv>;

/** Playing a DAB ensemble centred on `hz`: whether it plays now, why it can't, and how to start a station. */
function useDab(hz: number | null, emitterId?: number) {
  const l = useStore().listening;
  const here = hz !== null && l?.settings.mode === "dab" && Math.abs(l.freqHz - hz) < 1e3 ? l : null;
  return {
    here,
    whyNot: hz !== null ? store.whyNot("listen", hz, DAB_WIDTH_HZ) : null,
    // another station of the ensemble already playing: no retuning, the receiver keeps what it knows
    play: (sid?: string) => {
      if (here) store.tune({ settings: { ...here.settings, dabSid: sid } });
      else if (hz !== null) store.listen(hz, dabSettings(sid), emitterId);
    },
  };
}

function Measured({ identity, freqHz }: { identity: NonNullable<Entry["identity"]>; freqHz: number }) {
  const channel = identity.channelHz;
  const text =
    channel === undefined
      ? formatFreq(freqHz, 4)
      : identity.class === "wifi"
        ? tr("channel {ch}, {freq}", { ch: wifiChannel(channel) ?? "?", freq: formatFreq(channel, 3) })
        : tr("{freq}, offset {offset} kHz", { freq: formatFreq(channel, 3), offset: num((freqHz - channel) / 1e3, 1) });
  return <span title={tr("measured {freq}", { freq: formatFreq(freqHz, 4) })}>{text}</span>;
}

/** Facts in one line, those that are there. */
const joined = (...parts: (string | false | null | undefined)[]) => parts.filter(Boolean).join(", ");

/** RDS: the station's own name (only when the card's title is the user's name for it), radiotext, the rest. */
function RdsBlock({ rds, named }: { rds: RdsStation; named: boolean }) {
  // programme type 0 is "none": not worth showing
  const pty = rds.pty ? ptyName(rds.pty, false) : null;
  return (
    <Reads title={(named && stationName(rds)) || "RDS"}>
      {rds.alarm && <p className="big">{tr("Public warning")}</p>}
      {radioText(rds) && <p className="big">{radioText(rds)}</p>}
      <Facts
        rows={[
          rds.artist || rds.title ? [tr("Song"), [rds.artist, rds.title].filter(Boolean).join(" – ")] : null,
          rds.traffic?.length ? [tr("On the roads"), trafficText(rds.traffic)] : null,
          rds.others?.length ? [tr("Other programmes"), rds.others.map((o) => o.ps).join(", ")] : null,
        ]}
      />
      <p className="muted">
        {joined(
          pty,
          rds.pty_name?.trim() ? `“${rds.pty_name.trim()}”` : null,
          rdsCountry(rds.pi, rds.ecc),
          rds.tp && tr("traffic announcements"),
          rds.tmc && tr("traffic info (TMC)"),
          rds.af_mhz.length > 0 && tr("also on {freqs} MHz", { freqs: rds.af_mhz.map((f) => num(f, 1)).join(" / ") }),
          `PI ${rds.pi.toString(16).toUpperCase().padStart(4, "0")}`,
        )}
      </p>
    </Reads>
  );
}

/** The cell quality line goes with the block whose reading it follows (`cellQuality`'s order). */
function trendOf(i: Identity, kind: "lte" | "nr" | "umts" | "nbiot" | "gsm"): number[] | undefined {
  const lte = i.lte && strongestCell(i.lte)?.sinr_db != null;
  const source = lte ? "lte" : i.nr ? "nr" : i.umts ? "umts" : i.nbiot ? "nbiot" : i.gsm ? "gsm" : null;
  return source === kind ? i.quality?.map((q) => q.db) : undefined;
}

/** A cell's measurements, and how the main one changed over the checks. */
const signal = (text: string, trend?: number[]) => (
  <>
    {text}
    {trend && <Trend values={trend} />}
  </>
);

/** What a cell writes to everybody. */
function CellMessages({ pages }: { pages?: HeardPage[] }) {
  return cellMessages(pages).map((m) => (
    <Fragment key={m.key}>
      <p className="big">{quoted(m.text)}</p>
      <p className="t-small muted">{joined(cellMessageKind(m.kind), ago(m.at))}</p>
    </Fragment>
  ));
}

function LteBlock({ lte, trend }: { lte: NonNullable<Identity["lte"]>; trend?: number[] }) {
  const cell = lte.cell ?? null;
  const main = strongestCell(lte);
  const db = (v: number) => `${num(v, 0)} dB`;
  const mib = cell?.mib ?? null;
  const sib = cell?.sib1 ?? null;
  const width = mib ? lteWidthMhz(mib.n_rb) : 0;
  return (
    <Reads title={sib?.plmns.length ? `${sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ")}, LTE` : "LTE"}>
      <CellMessages pages={lte.broadcasts} />
      <Facts
        rows={[
          [
            tr("Band"),
            joined(
              lte.band ?? tr("unlisted band"),
              lte.tdd && "TDD",
              mib && `${num(width, Number.isInteger(width) ? 0 : 1)} MHz`,
              mib && trn(mib.ports, "{n} antenna", "{n} antennas"),
            ),
          ],
          lte.earfcn !== null && ["EARFCN", lte.earfcn],
          sib?.tdd && ["TDD", joined(sib.tdd.frame, tr("configuration {n}", { n: sib.tdd.subframe_assignment }))],
          sib && ["TAC", sib.tac],
          sib && [tr("eNodeB-cell"), joined(`${sib.enb_id}-${sib.local_cell}`, sib.barred && tr("barred"))],
          sib && ["ECI", sib.cell_id],
          lte.cells.length > 0
            ? ["PCI", [...lte.cells].sort((a, b) => (b.rsrp_db ?? -99) - (a.rsrp_db ?? -99)).map((c) => (c.rsrp_db ? `${c.pci} (${db(c.rsrp_db)})` : String(c.pci))).join(", ")]
            : cell && ["PCI", cell.pci],
          main?.rsrq_db != null && main.sinr_db != null && [tr("Signal"), signal(`RSRQ ${db(main.rsrq_db)}, SINR ${db(main.sinr_db)}`, trend)],
        ]}
      />
      <p className="t-small muted">
        {sib
          ? joined(
              sib.q_rx_lev_min_dbm !== null && tr("threshold {dbm} dBm", { dbm: num(sib.q_rx_lev_min_dbm) }),
              sib.p_max_dbm !== null && tr("phone up to {dbm} dBm", { dbm: num(sib.p_max_dbm) }),
              sib.sibs.length > 0 && tr("broadcasts {what}", { what: sibInfoLte(sib.sibs).join(", ") }),
            )
          : mib
            ? tr("No operator yet, waiting for SIB1. MIB in {ok} of {frames} frames.", { ok: cell!.mib_ok, frames: cell!.frames })
            : tr("Operator and cell ID will come with SIB1.")}
      </p>
    </Reads>
  );
}

function NrBlock({ cell, trend }: { cell: NrCell; trend?: number[] }) {
  const { mib, sib1: sib } = cell;
  const carrier = sib?.carrier ?? null;
  return (
    <Reads title={sib?.plmns.length ? `${sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ")}, 5G` : "5G"}>
      <Facts
        rows={[
          [tr("Band"), joined(nrBand(cell) ?? tr("unlisted band"), !!carrier?.width_mhz && `${num(carrier.width_mhz)} MHz`)],
          carrier && [tr("Middle of the carrier"), freqText(carrier.center_hz)],
          [tr("Sync block"), joined(freqText(cell.freq_hz), `NR-ARFCN ${cell.arfcn}`, `GSCN ${cell.gscn}`, cell.beam !== null && tr("beam {n}", { n: cell.beam }))],
          sib?.tac != null && ["TAC", sib.tac],
          sib && ["NCI", joined(String(sib.cell_id), mib?.barred && tr("barred"))],
          ["PCI", [cell.pci, ...cell.others].join(", ")],
          [tr("Signal"), signal(`SINR ${num(cell.snr_db)} dB`, trend)],
        ]}
      />
      <p className="t-small muted">
        {sib
          ? joined(sib.q_rx_lev_min_dbm !== null && tr("threshold {dbm} dBm", { dbm: num(sib.q_rx_lev_min_dbm) }), sib.sibs.length > 0 && `SIB ${sib.sibs.join(", ")}`)
          : !nrNames(cell)
            ? tr("This carrier works only together with LTE, so it doesn't say whose it is.")
            : tr("Operator and cell ID will come with SIB1.")}
      </p>
    </Reads>
  );
}

function UmtsBlock({ cell, trend }: { cell: UmtsCell; trend?: number[] }) {
  return (
    <Reads title={cell.plmn ? `${operatorName(cell.plmn.mcc, cell.plmn.mnc)}, 3G` : "3G"}>
      <Facts
        rows={[
          [tr("Band"), umtsBand(cell)],
          cell.lac !== null && ["LAC", cell.rac !== null ? `${cell.lac}, RAC ${cell.rac}` : cell.lac],
          cell.cell_id !== null && [tr("RNC-cell"), umtsCellName(cell)!],
          ["PSC", [cell.code, ...cell.others].join(", ")],
          [tr("Signal"), signal(`Ec/Io ${num(cell.ec_io_db)} dB`, trend)],
        ]}
      />
    </Reads>
  );
}

function PagerBlock({ pager }: { pager: PagerHeard }) {
  return (
    <Reads title={pagerName(pager)}>
      <Facts
        rows={[
          [tr("Last capture"), pagerFacts(pager).join(", ")],
          pager.total > pager.pages && [tr("Pages heard here"), num(pager.total)],
          [tr("Last heard"), clock(pager.at)],
        ]}
      />
      <p className="t-small muted">{tr("SDRetriever counts the pages and shows neither whom they are for nor what they say.")}</p>
    </Reads>
  );
}

function EotBlock({ eot }: { eot: EotHeard }) {
  return (
    <Reads title={tr("End of train")}>
      <Facts rows={eot.units.slice(0, 8).map((u): [string, string] => [String(u.unit), [...eotFacts(u), ago(u.seen)].join(", ")])} />
      <p className="t-small muted">{tr("The box on the last car of a freight train. It tells the locomotive the brake pressure.")}</p>
    </Reads>
  );
}

function ArgosBlock({ argos }: { argos: ArgosHeard }) {
  return (
    <Reads title="Argos">
      <Facts rows={argos.platforms.slice(0, 8).map((p): [string, string] => [p.id, [...argosFacts(p), formatFreq(p.hz, 4), ago(p.seen)].join(", ")])} />
      <p className="t-small muted">{tr("Buoys, weather stations and tagged animals report to satellites this way. Only their owners know what the data mean.")}</p>
    </Reads>
  );
}

function DrmBlock({ entry }: { entry: Entry }) {
  const drm = entry.identity!.drm!;
  const { here, services, whyNot, play } = useDrm(entry);
  return (
    <Reads title="DRM">
      <Rows
        items={services.map((s) => {
          const now = here?.settings.drmId === s.id;
          const silent = whySilent(s);
          return {
            key: String(s.id),
            kind: "dab",
            ink: "radio",
            name: serviceName(s),
            // what is on, while it plays
            sub: (now && here?.drm?.text) || joined(...drmFacts(s), !s.scrambled && silent),
            lead: s.audio ? (
              <PlayKey playing={now} name={serviceName(s)} disabled={!!whyNot || !!silent} onPlay={() => play(s.id)} onStop={() => void store.endListening()} />
            ) : undefined,
          };
        })}
      />
      <p className="t-small muted">{joined(tr("mode {mode}", { mode: drm.mode }), formatWidth(drm.bandwidth_hz), drm.msc)}</p>
    </Reads>
  );
}

function CdrBlock({ cdr, freq }: { cdr: CdrHeard; freq: number }) {
  const elsewhere = cdrElsewhere(cdr, freq);
  return (
    <Reads title="CDR">
      <Facts
        rows={[
          [tr("Network"), cdrNetwork(cdr)],
          ...cdr.programmes.map((p): [string, string] => [cdrProgrammeName(p), joined(...cdrFacts(p)) || tr("too weak to read yet")]),
        ]}
      />
      <p className="t-small muted">
        {joined(
          tr("mode {mode}", { mode: cdr.mode }),
          formatWidth(cdr.bandwidth_hz),
          `${cdr.modulation} ${cdr.code_rate}`,
          elsewhere.length > 0 && tr("also on {freqs} MHz", { freqs: elsewhere.map((f) => num(f / 1e6, 1)).join(" / ") }),
        )}
      </p>
    </Reads>
  );
}

function TrunkBlock({ trunk }: { trunk: TrunkHeard }) {
  return (
    <Reads title={tr("System {n}", { n: trunk.system })}>
      <p>{joined(trunkFacts(trunk), ago(trunk.at))}</p>
      <p className="t-small muted">{tr("Radios wait here, and the network sends each call to a channel of its own.")}</p>
    </Reads>
  );
}

/** The telegrams shown at once, the rest on request. */
const TELEGRAMS = 6;

function TransportBlock({ heard }: { heard: TransportHeard }) {
  const list = (all: TransportHeard["telegrams"]) => (
    <ul className="rows">
      {all.map((t, i) => (
        <Item key={i} name={telegramName(t)} facts={[...telegramFacts(t), clock(t.at)].join(", ")} />
      ))}
    </ul>
  );
  const more = heard.telegrams.slice(TELEGRAMS);
  return (
    <Reads title={tr("Buses and trams (R09)")}>
      {list(heard.telegrams.slice(0, TELEGRAMS))}
      {more.length > 0 && <More title={trn(more.length, "{n} earlier", "{n} earlier")}>{list(more)}</More>}
      <p className="t-small muted">{tr("They tell the traffic lights ahead that they are coming. The numbers are the town's own.")}</p>
    </Reads>
  );
}

function TetrapolBlock({ heard: { system, speech } }: { heard: TetrapolHeard }) {
  return (
    <Reads title="TETRAPOL">
      {!system && <p>{speech ? tr("a call") : tr("The cell has not said yet which network it is.")}</p>}
      {system && (
        <Facts
          rows={[
            system.country !== null && [tr("Country code"), system.country],
            system.network !== null && [tr("Network"), system.network],
            system.area !== null && [tr("Area"), system.area],
            [tr("Cell"), tetrapolCell(system)],
          ]}
        />
      )}
      {system?.cut_off && <p className="t-small muted">{tr("The cell has lost its connection to the network.")}</p>}
    </Reads>
  );
}

/** HD Radio: each programme with what it plays, to listen to on the FM station that it belongs to. */
function HdBlock({ entry }: { entry: Entry }) {
  const l = useStore().listening;
  const hd = entry.identity!.hd!;
  const hz = hdHz(entry);
  const here = l?.settings.mode === "wfm" && Math.abs(l.freqHz - hz) <= 100e3 ? l : null;
  const whyNot = here ? null : store.whyNot("listen", hz);
  const playable = hdPlayable(hd);
  const play = (n: number) => (here ? store.tune({ settings: hdSettings(n, here.settings) }) : store.listen(hz, hdSettings(n, l?.settings), entry.emitter?.id));
  return (
    <Reads title={joined("HD Radio", hd.name)}>
      {hd.alert && <p className="big">{hd.alert}</p>}
      <Rows
        items={hd.programs.map((p) => ({
          key: String(p.number),
          kind: "dab",
          ink: "radio",
          name: hdProgramName(p),
          sub: joined(hdSong(p), p.album, hdKind(p)) || tr("no title yet"),
          lead: playable.includes(p) ? (
            <PlayKey playing={here?.settings.hdProgram === p.number} name={hdProgramName(p)} disabled={!!whyNot} onPlay={() => play(p.number)} onStop={() => void store.endListening()} />
          ) : undefined,
        }))}
      />
      {/* an FM station says it under its own key */}
      {whyNot && entry.identity!.class === "hd_radio" && playable.length > 0 && <p className="muted">{whyNot}</p>}
      {hd.message && <Facts rows={[[tr("Message"), hd.message]]} />}
      <p className="t-small muted">{joined(hd.slogan, tr("mode {mode}", { mode: `MP${hd.mode}` }))}</p>
    </Reads>
  );
}

function DscBlock({ dsc, home }: { dsc: DscHeard; home: Point | null }) {
  return (
    <Reads title={tr("Calls on channel 70")}>
      <Facts rows={dsc.calls.slice(0, 10).map((c): [string, string] => [station(c.from), joined(...dscFacts(c, home), ago(c.seen))])} />
      <p className="t-small muted">{tr("Ships and coast stations call each other here before they talk on another channel.")}</p>
    </Reads>
  );
}

function PacketBlock({ packet }: { packet: PacketHeard }) {
  return (
    <Reads title={tr("Stations")}>
      <Facts rows={packet.stations.slice(0, 10).map((p): [string, string] => [p.call, joined(...packetFacts(p), ago(p.seen))])} />
    </Reads>
  );
}

function ModeAcBlock({ codes }: { codes: SeenCode[] }) {
  return (
    <Reads title={tr("Transponder codes")}>
      <Facts rows={codes.slice(0, 10).map((m): [string, string] => [m.code, joined(...codeFacts(m), ago(m.seen))])} />
      <p className="t-small muted">{tr("Replies to the radar from transponders without Mode S: the squawk set by the pilot, or the altitude.")}</p>
    </Reads>
  );
}

function UatBlock({ uat, home }: { uat: NonNullable<Identity["uat"]>; home: Point | null }) {
  const onMap = recent(uat).filter((a) => a.lat !== null);
  return (
    <Reads title={tr("Aircraft on 978 MHz (UAT)")}>
      <p className="muted">{trn(uat.aircraft.length, "{n} aircraft heard here, the last at {time}.", "{n} aircraft heard here, the last at {time}.", { time: clock(uat.at) })}</p>
      {onMap.length > 0 && <AircraftMap aircraft={onMap} home={home} />}
      {uat.aircraft.length > 0 && <AircraftTable aircraft={uat.aircraft} home={home} />}
      <ReachBlock aircraft={uat.aircraft} home={home} />
      {uat.uplinks > 0 && <p className="t-small muted">{trn(uat.stations, "Weather and traffic from {n} ground station.", "Weather and traffic from {n} ground stations.")}</p>}
      <WeatherList weather={uat.weather} />
    </Reads>
  );
}

function FmVoiceBlock({ heard }: { heard: FmVoiceHeard }) {
  return (
    <Reads title={tr("Analogue FM")}>
      <Facts
        rows={[
          [tr("Tone or code"), squelchText(heard) ?? tr("none")],
          heard.selcall && [tr("Selective calls"), tr("{system}, {ms} ms a tone", { system: heard.selcall.system, ms: num(Math.round(heard.selcall.tone_ms)) })],
          [tr("Deviation"), `${num(heard.deviation_khz, 1)} kHz`],
          heard.speech && [tr("Speech"), tr("heard")],
          [tr("Last heard"), clock(heard.at)],
        ]}
      />
    </Reads>
  );
}

function DmeBlock({ dme }: { dme: DmeHeard }) {
  const paired = pairedMhz(dme);
  return (
    <Reads title={dmeName(dme)}>
      <Facts
        rows={[
          paired !== null && [tr("Paired with"), `${paired} MHz`],
          [tr("Pulse pairs"), joined(tr("{rate} pulse pairs/s", { rate: Math.round(dme.rate) }), `${num(dme.spacing_us)} µs`)],
          [tr("Heard"), dme.reply ? tr("beacon replies") : tr("aircraft asking")],
          [tr("Last heard"), clock(dme.at)],
        ]}
      />
      <p className="t-small muted">{dme.tacan ? tr("A military beacon: aircraft measure their distance and bearing to it.") : tr("Aircraft measure their distance to it.")}</p>
    </Reads>
  );
}

function RadarBlock({ radar, title }: { radar: RadarHeard; title: string }) {
  return (
    <Reads title={title}>
      <Facts
        rows={[
          radar.modes.length > 0 && [tr("Modes"), radar.modes.join(", ")],
          [tr("Pulses"), joined(pulsesText(radar), `${num(radar.width_us, 1)} µs`)],
          turnText(radar) !== null && [tr("Antenna"), turnText(radar)!],
          [tr("Last heard"), clock(radar.at)],
        ]}
      />
      <p className="t-small muted">{tr("Nothing in a radar's pulses names it: the kind comes from how fast they repeat and how its antenna turns.")}</p>
    </Reads>
  );
}

function V2xBlock({ v2x, home }: { v2x: V2xHeard; home: Point | null }) {
  const placed = placedStations(v2x.stations, home);
  return (
    <Reads title={v2xName(v2x)}>
      <Facts
        rows={[
          [tr("Stations"), stationsText(v2x.stations)],
          v2x.messages.length > 0 && [tr("Messages"), messagesText(v2x.messages)],
          v2x.warnings.length > 0 && [tr("Warnings"), [...new Set(v2x.warnings.map((w) => causeText(w.cause)))].join(", ")],
          [tr("Last heard"), clock(v2x.at)],
        ]}
      />
      {placed.length > 0 && (
        <ul className="rows">
          {placed.map((p, i) => (
            <Item key={i} name={p.name} facts={p.facts} />
          ))}
        </ul>
      )}
      <p className="t-small muted">{tr("Cars, buses and traffic lights tell each other where they are and warn each other. They change their names every few minutes.")}</p>
    </Reads>
  );
}

function SatelliteBlock({ orbcomm, iridium }: { orbcomm?: OrbcommHeard; iridium?: IridiumHeard }) {
  if (iridium && !orbcomm)
    return (
      <Reads title="Iridium">
        <Facts
          rows={[
            ...iridium.satellites.slice(0, 8).map((s): [string, string] => [
              tr("Satellite {n}", { n: s.id }),
              joined(trn(s.beams.length, "{n} beam", "{n} beams"), s.altitude_km !== null && tr("altitude {km} km", { km: Math.round(s.altitude_km) })),
            ]),
            [tr("Last heard"), clock(iridium.at)],
          ]}
        />
        <p className="t-small muted">{tr("The satellite phone network. Ring alerts tell phones about calls; SDRetriever does not show whom they are for.")}</p>
      </Reads>
    );
  return (
    <Reads title="Orbcomm">
      {orbcomm && (
        <Facts
          rows={[
            orbcomm.satellites.length > 0 && [tr("Satellites"), orbcomm.satellites.join(", ")],
            [tr("Last heard"), clock(orbcomm.at)],
          ]}
        />
      )}
      <p className="t-small muted">{tr("Satellites carrying short messages from trackers on ships, trucks and machines.")}</p>
    </Reads>
  );
}

/** `onGalileo`: the band that Galileo's signed messages are on. */
function GnssBlock({ gnss, onGalileo }: { gnss: GnssHeard; onGalileo: boolean }) {
  return (
    <Reads title={gnssSystems(gnss.satellites)}>
      <Facts rows={[...gnss.satellites.map((s): [string, string] => [gnssName(s), `${num(s.cn0_db)} dB-Hz`]), [tr("Last heard"), clock(gnss.at)]]} />
      <p className="t-small muted">{tr("Navigation satellites, heard under the noise. SDRetriever does not work out where you are.")}</p>
      {onGalileo && <GalileoCheck />}
    </Reads>
  );
}

function NbiotBlock({ cell, trend }: { cell: NbiotCell; trend?: number[] }) {
  const named = cell.plmns.length > 0;
  return (
    <Reads title={named ? `${cell.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ")}, NB-IoT` : "NB-IoT"}>
      <Facts
        rows={[
          [tr("Middle of the carrier"), freqText(cell.freq_hz)],
          cell.tac !== null && ["TAC", cell.tac],
          cell.enb_id !== null && cell.cell_id !== null && [tr("eNodeB-cell"), joined(`${cell.enb_id}-${cell.cell_id % 256}`, cell.barred === true && tr("barred"))],
          ["PCI", [cell.pci, ...cell.others].join(", ")],
          cell.mode && [tr("Placement"), nbiotPlace(cell.mode)],
          [tr("Signal"), signal(`SNR ${num(cell.snr_db)} dB`, trend)],
        ]}
      />
      <p className="t-small muted">
        {tr("A narrow channel of the cellular network for meters, trackers and sensors that send little and run on a battery for years.")}{" "}
        {!named && tr("Operator and cell ID will come with SIB1.")}
      </p>
    </Reads>
  );
}

function nbiotPlace(mode: NonNullable<NbiotCell["mode"]>): string {
  switch (mode) {
    case "standalone":
      return tr("on a channel of its own");
    case "guard":
      return tr("at the edge of an LTE carrier");
    case "inband":
      return tr("inside an LTE carrier");
  }
}

/** One thing a decoder found: its name, a line of facts and a quieter one. */
function Item({ name, facts, small }: { name: ReactNode; facts?: ReactNode; small?: ReactNode }) {
  return (
    <li className="entry">
      <div>
        <span className="t-name">{name}</span>
        {facts && <p>{facts}</p>}
        {small && <p className="t-small muted">{small}</p>}
      </div>
    </li>
  );
}

function BleBlock({ ble }: { ble: BleReport & { at: number } }) {
  const time = clock(ble.at);
  const packets = trn(ble.packets, "{n} packet", "{n} packets");
  const from = trn(ble.devices.length, "from {n} address", "from {n} addresses");
  return (
    <Reads title={ble.channels.length ? tr("Bluetooth LE, channel {ch}", { ch: ble.channels.join(", ") }) : "Bluetooth LE"}>
      <p>
        {ble.radios < ble.devices.length
          ? tr("{packets} {from}, {radios}, at {time}.", { packets, from, radios: trn(ble.radios, "about {n} transmitter", "about {n} transmitters"), time })
          : tr("{packets} {from}, at {time}.", { packets, from, time })}
      </p>
      <p className="t-small muted">{tr("Phones change their address every 10–20 minutes, so one phone may appear here several times.")}</p>
      <ul className="rows">
        {ble.devices.map((d) => (
          <Item
            key={d.address || `${d.category} ${d.broadcast?.id} ${d.drone?.id}`}
            name={categoryLabel(d.category)}
            facts={bleFacts(d).join("; ")}
            small={joined(d.address, addressKind(d.address_kind), trn(d.packets, "{n} packet", "{n} packets"), `${num(d.level_db)} dBFS`)}
          />
        ))}
      </ul>
    </Reads>
  );
}

/** The programmes of a multiplex, or that it named none yet; each with a picture gets a key that shows it, over them. */
function TvServices({ ts, tv }: { ts: TsSummary | undefined; tv: TvWatch }) {
  // the TV page shows the picture itself, over its channels
  const elsewhere = useRoute().page !== "tv";
  const list = programmesOf(ts);
  const on = ts?.services.find((s) => s.id === tv?.here?.service);
  const player = tv?.here && elsewhere && <TvPlayer w={tv.here} radio={on && isRadio(on)} />;
  if (!list.length) {
    return (
      <>
        {player}
        <p className="muted">{tr("No programme names yet.")}</p>
      </>
    );
  }
  const playing = tv?.here?.service ?? null;
  const rows = (
    <Rows
      items={list.map((s) => {
        const radio = isRadio(s);
        return {
          key: String(s.id),
          kind: radio ? "fm" : "tv",
          ink: radio ? "radio" : "tv",
          name: programmeName(s),
          sub: joined(channelNumber(s), s.now, s.scrambled && tr("scrambled")) || s.provider || undefined,
          side: videoCodec(s) ?? undefined,
          now: playing === s.id || undefined,
          lead:
            tv && (watchable(s) || audible(s)) ? (
              <PlayKey watch={!radio} playing={playing === s.id} name={programmeName(s)} disabled={!!tv.whyNot && !tv.here} onPlay={() => tv.play(s.id)} onStop={() => store.endWatching()} />
            ) : undefined,
        };
      })}
    />
  );
  return (
    <>
      {player}
      {rows}
    </>
  );
}

/** What every digital TV block ends with: the channel's width and the frames checked; `names` where the decoder reads
 *  programme names, which then say for themselves whether they came. */
function TvFooter({ bw, frames, names }: { bw: number; frames: string | null; names?: boolean }) {
  return (
    <p className="t-small muted">
      {joined(tr("{bw} MHz channel", { bw }), frames)}.{!names && ` ${tr("Programme names aren't decoded yet.")}`}
    </p>
  );
}

function DvbtBlock({ r, freq, tv }: { r: DvbtReport; freq: number; tv: TvWatch }) {
  const ch = tvChannel(freq);
  // hierarchical modulation is not decoded past the TPS
  const decoded = r.alpha === null && r.mode !== "4K";
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system: "DVB-T", ch }) : "DVB-T"}>
      {decoded && <TvServices ts={r.data?.ts} tv={tv} />}
      <Facts
        rows={[
          [tr("Network"), r.data?.ts.network_name],
          [tr("Modulation"), joined(r.mode, r.constellation, r.alpha !== null && `α = ${r.alpha}`)],
          [tr("Code rate"), r.code_rate_lp ? `HP ${r.code_rate}, LP ${r.code_rate_lp}` : r.code_rate],
          [tr("Guard interval"), r.guard],
          r.bitrate_mbps !== null && [tr("Bit rate"), `${num(r.bitrate_mbps, 1)} Mbit/s`],
          r.cell_id !== null && [tr("Cell ID"), r.cell_id],
        ]}
      />
      <TvFooter bw={r.bandwidth_mhz} frames={r.frames ? trn(r.frames, "{n} TPS frame", "{n} TPS frames") : null} names={decoded} />
    </Reads>
  );
}

function IsdbtBlock({ r, freq }: { r: IsdbtReport; freq: number }) {
  const ch = tvChannel(freq);
  const system = r.sound ? "ISDB-TSB" : "ISDB-T";
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system, ch }) : system}>
      <p>{joined(`FFT ${["2K", "4K", "8K"][r.mode - 1]}`, tr("guard interval {guards}", { guards: r.guard }), r.partial_reception && "one-seg")}</p>
      {r.emergency && <p>{tr("Emergency warning broadcast on.")}</p>}
      <Facts
        rows={r.layers.map((l) => [
          tr("Layer {name}", { name: l.name }),
          joined(trn(l.segments, "{n} segment", "{n} segments"), l.modulation, l.code_rate, `${num(l.bitrate_mbps, 1)} Mbit/s`),
        ])}
      />
      <TvFooter bw={r.bandwidth_mhz} frames={trn(r.frames, "{n} TMCC frame", "{n} TMCC frames")} />
    </Reads>
  );
}

function AtscBlock({ r, freq, tv }: { r: AtscReport; freq: number; tv: TvWatch }) {
  const ch = tvChannel(freq);
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system: "ATSC 1.0", ch }) : "ATSC 1.0"}>
      {r.data && <TvServices ts={r.data.ts} tv={tv} />}
      <p>{joined("8VSB", tr("pilot {db} dB above the signal", { db: num(r.pilot_db) }))}</p>
      <TvFooter bw={6} frames={trn(r.fields, "{n} field sync, 24.2 ms apart", "{n} field syncs, 24.2 ms apart")} names={!!r.data} />
    </Reads>
  );
}

/** ATSC 3.0: the frame's make-up. Its programmes travel as files over IP, which nothing here reads. */
function Atsc3Block({ r, freq }: { r: Atsc3Report; freq: number }) {
  const ch = tvChannel(freq);
  const { l1 } = r;
  const symbol = l1 ?? r.preamble;
  const frame = l1?.frame_ms ?? r.frame_ms;
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system: "ATSC 3.0", ch }) : "ATSC 3.0"}>
      {r.wake_up > 0 && <p>{tr("Wakes receivers up for an emergency message.")}</p>}
      <Facts
        rows={[
          symbol && ["FFT", `${symbol.fft / 1024}K`],
          symbol && [tr("Guard interval"), `${num((symbol.guard / r.sample_rate) * 1e6)} µs`],
          l1 && [tr("Pilots"), `SP${l1.pilots[0]}_${l1.pilots[1]}`],
          frame !== null && [tr("Frame"), joined(`${num(frame)} ms`, l1 && l1.subframes > 1 && trn(l1.subframes, "{n} subframe", "{n} subframes"))],
          ["SNR", `${num(r.snr_db)} dB`],
        ]}
      />
      <TvFooter bw={r.width_mhz ?? 6} frames={trn(r.frames, "{n} bootstrap", "{n} bootstraps")} />
    </Reads>
  );
}

function DtmbBlock({ r, freq, tv }: { r: DtmbReport; freq: number; tv: TvWatch }) {
  const ch = tvChannel(freq);
  const d = r.data;
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system: "DTMB", ch }) : "DTMB"}>
      {d && <TvServices ts={d.ts} tv={tv} />}
      {d && (
        <Facts
          rows={[
            [tr("Network"), d.ts.network_name],
            [tr("Modulation"), joined(`C=${d.carriers}`, d.constellation)],
            [tr("Code rate"), d.code_rate],
            [tr("Bit rate"), `${num(d.bitrate_mbps, 1)} Mbit/s`],
          ]}
        />
      )}
      <TvFooter bw={r.bandwidth_mhz} frames={joined(trn(r.frames, "{n} frame header", "{n} frame headers"), `PN${r.header}`)} names={!!d} />
    </Reads>
  );
}

/** DVB-S and DVB-S2: amateurs' television, or what a satellite dish's converter puts out. */
function DvbsBlock({ r, tv }: { r: DvbsReport; tv: TvWatch }) {
  return (
    <Reads title={r.system}>
      {r.generic ? <p className="muted">{tr("It carries other data than television.")}</p> : <TvServices ts={r.ts} tv={tv} />}
      <Facts
        rows={[
          [tr("Network"), r.ts?.network_name],
          [tr("Modulation"), r.modulation],
          [tr("Code rate"), r.code_rate],
          [tr("Symbol rate"), r.symbol_rate < 1e6 ? `${num(r.symbol_rate / 1e3, 0)} kBd` : `${num(r.symbol_rate / 1e6, 3)} MBd`],
          [tr("Roll-off"), r.roll_off !== undefined && num(r.roll_off, 2)],
          r.bitrate_mbps !== undefined && [tr("Bit rate"), `${num(r.bitrate_mbps, 1)} Mbit/s`],
        ]}
      />
    </Reads>
  );
}

/** Analogue video: its standard. The picture comes only when the user asks for it (AnaloguePlayer). */
function VideoBlock({ v, freq }: { v: VideoReport & { at: number }; freq: number }) {
  const name = v.modulation === "am" ? tr("Analogue TV") : tr("Analogue video (FM)");
  const ch = v.modulation === "am" ? tvChannel(freq) : null;
  return (
    <Reads title={ch ? tr("{system}, channel {ch}", { system: name, ch }) : name}>
      <Facts
        rows={[
          [tr("Picture"), joined(trn(v.lines, "{n} line", "{n} lines"), `${num(v.field_hz, 2)} Hz`, v.colour ?? tr("black and white"))],
          v.console ? [tr("System"), tr("game console or home computer")] : v.system !== null && [tr("System"), v.system],
          v.sound_mhz !== null && [tr("Sound"), `${num(v.sound_mhz, 1)} MHz`],
          [tr("Last heard"), clock(v.at)],
        ]}
      />
    </Reads>
  );
}

function Dvbt2Block({ t2, freq, tv }: { t2: Dvbt2Report; freq: number; tv: TvWatch }) {
  const ch = tvChannel(freq);
  const title = ch ? tr("DVB-T2, channel {ch}", { ch }) : "DVB-T2";
  const l1 = t2.l1;
  if (l1) {
    // one PLP is the whole multiplex; several get a line each
    const one = l1.plps.length === 1 ? l1.plps[0] : null;
    const rate = (p: Dvbt2Plp) => (p.bitrate_mbps !== null ? `${num(p.bitrate_mbps, 1)} Mbit/s` : null);
    const ts = t2.data?.ts;
    return (
      <Reads title={title}>
        <TvServices ts={ts} tv={tv} />
        <Facts
          rows={[
            [tr("Network"), ts?.network_name],
            one ? [tr("Modulation"), joined(t2.fft, one.modulation)] : ["FFT", t2.fft],
            one && [tr("Code rate"), one.code_rate],
            [tr("Guard interval"), l1.guard],
            one && [tr("Bit rate"), rate(one)],
            ...(one ? [] : l1.plps.map((p): [string, string] => [`PLP ${p.id}`, joined(p.modulation, p.code_rate, rate(p))])),
            [tr("Cell ID"), l1.cell_id],
            [tr("Network ID"), l1.network_id],
          ]}
        />
        <TvFooter bw={t2.bandwidth_mhz} frames={tr("T2 frame every {ms} ms", { ms: num(l1.frame_ms, 1) })} names />
      </Reads>
    );
  }
  const quality = t2.p1.length ? t2.p1.reduce((s, p) => s + p.quality, 0) / t2.p1.length : 0;
  return (
    <Reads title={title}>
      {t2.preamble && <p>{joined(t2.preamble, t2.preamble.includes("MISO") ? tr("two transmitters (MISO)") : tr("one transmitter (SISO)"), t2.preamble.includes("Lite") && "T2-Lite")}</p>}
      {t2.fft && <p>{joined(`FFT ${t2.fft}`, tr("guard interval {guards}", { guards: t2.guards ?? "" }))}</p>}
      <p>
        {joined(
          tr("{bw} MHz channel", { bw: t2.bandwidth_mhz }),
          t2.frame_ms ? tr("T2 frame every {ms} ms", { ms: num(t2.frame_ms, 1) }) : tr("one frame in the capture"),
          t2.mixed && tr("mixed preambles"),
        )}
      </p>
      <p className="t-small muted">
        {trn(t2.p1.length, "{n} P1 symbol, {pct}% match.", "{n} P1 symbols, {pct}% match.", { pct: Math.round(quality * 100) })} {tr("No programme names yet.")}
      </p>
    </Reads>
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
  const { warnings } = live ?? dab;
  const home = listenerAt(useStore());
  return (
    <Reads title={dab.ensemble ?? tr("DAB multiplex")}>
      <p className="muted">
        {dab.ensemble_id ? tr("Block {block}, EId {eid}, at {time}.", { block, eid: dab.ensemble_id, time }) : tr("Block {block}, at {time}.", { block, time })}
        {named.length === 0 && ` ${tr("No station names yet.")}`}
      </p>
      {(warnings?.length || dab.ews) && (
        <Facts rows={[[tr("Public warnings"), warnings?.length ? warnings.map((w) => warningText(w, dab.services, home)).join("; ") : tr("none at the moment, this multiplex passes them on (EWS)")]]} />
      )}
      {dab.tii && dab.tii.length > 0 && (
        <Facts rows={[[tr("Transmitters"), `TII ${dab.tii.map((t) => (Math.round(t.db) ? `${t.main}-${t.sub} (${num(t.db, 0)} dB)` : `${t.main}-${t.sub}`)).join(", ")}`]]} />
      )}
      {named.length > 0 && (
        <Rows
          items={named.map((s) => {
            const now = playing === s.sid;
            return {
              key: s.sid,
              kind: "dab",
              ink: "radio",
              name: s.label,
              sub: (now && listening?.dab?.label) || joined(dabKind(s.kind), `SId ${s.sid}`),
              side: s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : undefined,
              lead:
                s.kind === "dab+" || s.kind === "dab" ? (
                  <PlayKey playing={now} name={s.label ?? s.sid} disabled={!!whyNot} onPlay={() => onListen(s.sid)} onStop={() => void store.endListening()} />
                ) : undefined,
            };
          })}
        />
      )}
      <p className="t-small muted">
        {trn(dab.frames, "{n} frame, FIC {ok}/{total}, offset {offset} kHz", "{n} frames, FIC {ok}/{total}, offset {offset} kHz", {
          ok: dab.fibs_ok,
          total: dab.fibs,
          offset: num(dab.freq_offset_hz / 1e3, 1),
        })}
      </p>
    </Reads>
  );
}

function WifiBlock({ wifi }: { wifi: { networks: SeenNetwork[]; at: number } }) {
  const time = clock(wifi.at);
  const channels = [...new Set(wifi.networks.map((n) => n.channel).filter((c): c is number => c !== null))].sort((a, b) => a - b);
  return (
    <Reads title={channels.length ? trn(channels.length, "Wi-Fi, channel {ch}", "Wi-Fi, channels {ch}", { ch: channels.join(", ") }) : tr("Wi-Fi")}>
      <p className="muted">{trn(wifi.networks.length, "{n} network, at {time}.", "{n} networks, at {time}.", { time })}</p>
      <ul className="rows">
        {wifi.networks.map((n) => (
          <Item
            key={n.bssid}
            name={n.ssid === null ? <span className="soft">{ssidLabel(n)}</span> : ssidLabel(n)}
            facts={joined(securityLabel(n.security), standardsLabel(n.standards), n.channel !== null && tr("channel {ch}", { ch: n.channel }), n.width_mhz > 20 && `${n.width_mhz} MHz`)}
            small={joined(
              n.local ? `${n.bssid} ${tr("(virtual address: guest network, mesh or phone hotspot)")}` : n.bssid,
              trn(n.beacons, "{n} beacon", "{n} beacons"),
              `${num(n.level_db)} dBFS`,
              n.country,
            )}
          />
        ))}
      </ul>
    </Reads>
  );
}

function DroneBlock({ drones, home }: { drones: HeardDrone[]; home: Point | null }) {
  return (
    <Reads title={tr("Drones (Remote ID)")}>
      <ul className="rows">
        {drones.map((d) => (
          <Item key={d.key} name={droneName(d.drone)} facts={droneFacts(d.drone, home).join("; ")} small={ago(d.at)} />
        ))}
      </ul>
    </Reads>
  );
}

/** Where it was heard, once there is more than one spot, and from that roughly where it transmits from. */
function PlacesBlock({ places, home }: { places: Sighting[]; home: Point | null }) {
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
    <Reads title={tr("Where it can be heard")}>
      <PlacesMap places={list} estimate={estimate.ok ? estimate.at : null} home={home} spread={spread} />
      <div className="inline t-small">
        <span className="inline">
          {tr("signal strength {db}", { db: signedDb(Math.min(...dbs)) })}
          <span className="ramp" style={{ background: LEVEL_RAMP }} aria-hidden="true" />
          {signedDb(Math.max(...dbs))}
        </span>
        {estimate.ok && !estimate.at.outside && (
          <span className="inline">
            <span dangerouslySetInnerHTML={{ __html: ESTIMATE }} /> {tr("transmitter (estimate)")}
          </span>
        )}
      </div>
      <p>{estimateText(estimate, home ?? last, home !== null)}</p>
      <p className="t-small muted">
        {trn(list.length, "{n} reading over {dist}.", "{n} readings over {dist}.", { dist: formatDistance(spread) })}{" "}
        {tr("Walls and reflections shift the strength by a few dB, so this is only an estimate.")}
      </p>
    </Reads>
  );
}

const signedDb = (db: number) => `${db >= 0 ? "+" : "−"}${num(Math.abs(db))} dB`;

function estimateText(e: Estimate, from: Point, fromYou: boolean): string {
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
    return fromYou ? tr("The transmitter is near you, within about {r}.", { r }) : tr("The transmitter is near the last spot, within about {r}.", { r });
  }
  const d = formatDistance(o.m);
  const dir = compass(o.deg);
  return fromYou
    ? tr("The transmitter is about {d} {dir} of you, ±{r}.", { d, dir, r })
    : tr("The transmitter is about {d} {dir} of the last spot, ±{r}.", { d, dir, r });
}

function GsmBlock({ gsm, freq, trend }: { gsm: NonNullable<Identity["gsm"]>; freq: number; trend?: number[] }) {
  const ch = arfcnOf(freq);
  const neighbours = gsm.neighbours.filter((n) => n !== ch);
  return (
    <Reads title={joined(gsm.mcc && gsm.mnc && operatorName(gsm.mcc, gsm.mnc), gsmName(freq))}>
      <CellMessages pages={gsm.broadcasts} />
      {gsmName(freq) === "GSM-R" && <p>{tr("The railway's own network: train drivers and dispatchers talk on it, and it carries train control data.")}</p>}
      <Facts
        rows={[
          gsm.lac !== null && ["LAC", gsm.lac],
          gsm.cell_id !== null && [tr("Cell"), gsm.cell_id],
          ch !== null && ["ARFCN", ch],
          gsm.ncc !== null && gsm.bcc !== null && ["BSIC", `${gsm.ncc}${gsm.bcc}`],
          [tr("Signal"), signal(`SNR ${num(gsm.snr_db)} dB`, trend)],
        ]}
      />
      <p>{neighbours.length ? tr("Neighbour cells on channels {list}.", { list: neighbours.join(", ") }) : tr("No neighbour list.")}</p>
      <p className="t-small muted">{tr("LAC is the area where the network looks for a phone. The cell ID points to an antenna on the mast.")}</p>
      <p className="t-small muted">
        {joined(`SCH ${gsm.sch_ok}`, `BCCH ${gsm.bcch_ok}/${gsm.bcch_tried}`, `SI ${gsm.system_info.join(", ")}`, ago(gsm.at))}
      </p>
    </Reads>
  );
}

function VorBlock({ vor, hz }: { vor: VorReport & { at: number }; hz: number }) {
  const localizer = vor.kind === "gs" ? localizerOf(hz) : null;
  const pct = (v: number) => `${Math.round(v * 100)}%`;
  const spread = vor.radial_spread_deg !== null && vor.radial_spread_deg >= 1 ? ` (±${Math.round(vor.radial_spread_deg)}°)` : "";
  return (
    <Reads title={navaidName(vor)}>
      {vor.ident ? (
        <p className="morse" role="img" aria-label={tr("ident {ident} in Morse code", { ident: vor.ident })}>
          {toMorse(vor.ident)}
        </p>
      ) : (
        (vor.kind === "vor" || vor.kind === "ils") && <p className="muted">{tr("No Morse ident yet.")}</p>
      )}
      {localizer && <p>{tr("Belongs to the localizer on {freq}.", { freq: freqText(localizer) })}</p>}
      {vor.kind === "vor" && vor.radial_deg !== null && (
        <p className="big" title={tr("Magnetic bearing from the beacon to you")}>
          {tr("You're on radial {deg}{spread}.", { deg: `${Math.round(vor.radial_deg)}°`, spread })}
        </p>
      )}
      {vor.kind === "ils" && vor.ddm !== null && (
        <p className="big" title={tr("As seen from an approaching aircraft")}>
          {Math.abs(vor.ddm) < 0.005
            ? tr("You're on the runway centreline.")
            : vor.ddm > 0
              ? tr("You're left of the runway centreline.")
              : tr("You're right of the runway centreline.")}
        </p>
      )}
      <p className="t-small muted">
        {joined(
          tr("carrier {db} dB", { db: Math.round(vor.cnr_db) }),
          vor.kind === "vor"
            ? tr("30 Hz {var}, 9960 Hz {sub} ({dev} Hz deviation)", { var: pct(vor.var_depth), sub: pct(vor.sub_depth), dev: Math.round(vor.ref_deviation_hz) })
            : (vor.kind === "ils" || vor.kind === "gs") && `90 Hz ${pct(vor.loc90)}, 150 Hz ${pct(vor.loc150)}`,
          ago(vor.at),
        )}
      </p>
    </Reads>
  );
}

function Flags({ emitterId, starred, watched, hidden }: { emitterId: number; starred: boolean; watched: boolean; hidden: boolean }) {
  return (
    <span className="flags" role="group" aria-label={tr("Flags")}>
      <IconButton icon="star" label={tr("Interesting")} pressed={starred} onClick={() => void store.setFlag(emitterId, "star", !starred)} />
      <IconButton
        icon="bell"
        label={watched ? tr("Watching") : tr("Watch")}
        title={tr("Notifies you when it goes quiet or comes back")}
        pressed={watched}
        onClick={() => void store.setFlag(emitterId, "watch", !watched)}
      />
      <IconButton icon="hide" label={hidden ? tr("Hidden") : tr("Hide from list")} pressed={hidden} onClick={() => void store.setFlag(emitterId, "hide", !hidden)} />
    </span>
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

/** Where the devices on the card come from. */
function sourceOf(messages: IsmEvent[]): string {
  if (messages.every(isLora)) return tr("Read from LoRa packets.");
  if (messages.every(isMeter)) return tr("Read from Wireless M-Bus telegrams. A meter's reading shows only when you mark it as your own.");
  if (messages.every(isWpan)) return tr("Read from the headers of IEEE 802.15.4 frames. What the devices say is encrypted.");
  if (messages.every(isZwave)) return tr("Read from the headers of Z-Wave frames. SDRetriever leaves out what the devices say.");
  if (messages.every(isSigfox)) return tr("Read from the frames of Sigfox devices. Only their owners know what the bytes mean.");
  if (messages.every(isElrs)) return tr("Packets between a remote control and what it steers. SDRetriever leaves out the positions of the sticks and the number that pairs the two.");
  if (messages.every(isBtc)) return tr("Read from the codes and headers that begin Bluetooth packets. What they carry stays unread.");
  if (messages.every(isGlider)) return tr("Aircraft send this about themselves, so that others nearby can see them.");
  if (messages.every((m) => m.model === PULSES)) return tr("No rtl_433 decoder knows it. Its pulse analysis shows how it transmits.");
  return messages.some((m) => isLora(m) || isMeter(m) || isWpan(m) || isZwave(m) || isSigfox(m) || isElrs(m) || isBtc(m) || isGlider(m)) ? tr("Decoded by SDRetriever and rtl_433.") : tr("Decoded by rtl_433.");
}

type IsmProps = { home: Point | null; sensing: Sensing | null; saved: { devices: IsmDevice[]; at: number } | null; canSense: boolean; emitterId?: number; freq: number };

function IsmBlock({ home, sensing, saved, canSense, emitterId, freq }: IsmProps) {
  // listening again does not blank what the card already had: this session's devices go on top of it
  const devices = sensing ? withSaved(saved?.devices ?? [], sensing.devices) : (saved?.devices ?? []);
  // marking a meter as one's own changes what its readings show; re-render when it does
  const [, forceOwn] = useState(0);
  return (
    <Reads title={sensing ? tr("Listening for devices") : tr("Devices")}>
      <p className="muted">
        {sensing
          ? sensing.live
            ? `${tr("{devices}, {messages} in {s} s.", {
                devices: trn(sensing.devices.length, "{n} device", "{n} devices"),
                messages: trn(sensing.messages, "{n} message", "{n} messages"),
                s: Math.round(sensing.seconds),
              })} ${tr("Scan paused.")}`
            : tr("Tuning…")
          : devices.length
            ? sourceOf(devices.map((d) => d.message))
            : tr("Sensors transmit every minute or so, so only listening for a while will catch them.")}
      </p>
      {devices.length > 0 && (
        <ul className="rows">
          {devices.map((d) => (
            <Fragment key={d.key}>
              <Item
                name={
                  <>
                    {ismModel(d.message)} {ismIdentity(d.message) && <span className="soft">{ismIdentity(d.message)}</span>}
                  </>
                }
                facts={ismFacts(d.message, home).join("; ") || tr("no readings")}
                small={trn(d.count, "{n} message, last at {time}", "{n} messages, last at {time}", { time: clock(d.last) })}
              />
              {textsOf(d.message).length > 1 && (
                <li>
                  <p className="t-small muted">{textsOf(d.message).slice(0, -1).reverse().map(quoted).join(" ")}</p>
                </li>
              )}
              {d.model === PULSES && d.message.flex && (
                <li>
                  <p className="t-small muted">{tr("A flex decoder for rtl_433 to start from")}</p>
                  <code className="code">rtl_433 -X '{String(d.message.flex)}'</code>
                </li>
              )}
              {((isMeter(d.message) && hasReadings(d.message)) || (isZwave(d.message) && saysThings(d.message)) || isSigfox(d.message)) && (
                <li>
                  <Checkbox
                    checked={ownMeters().has(String(d.message.id))}
                    onChange={(e) => {
                      setOwnMeter(String(d.message.id), e.currentTarget.checked);
                      forceOwn((n) => n + 1);
                    }}
                    hint={SHOW_ALL_READINGS ? tr("The local build shows every reading in any case.") : undefined}
                  >
                    {isMeter(d.message)
                      ? tr("This is my meter — show its reading")
                      : isSigfox(d.message)
                        ? tr("This is my device, show what it sends")
                        : tr("This is my network, show what its devices say")}
                  </Checkbox>
                </li>
              )}
            </Fragment>
          ))}
        </ul>
      )}
      {(sensing || canSense) && (
        <JobKey running={!!sensing} start={tr("Listen for devices")} end={tr("Stop listening for devices")} onStart={() => store.sense(freq, emitterId)} onEnd={() => store.endSensing()} />
      )}
    </Reads>
  );
}

function DectBlock({ report }: { report: DectReport }) {
  return (
    <Reads title={tr("DECT base")}>
      {report.bases.map((b) => (
        <p key={b.rfpi}>
          {dectMaker(b.ari_class, b.emc)}, RFPI {b.rfpi}
        </p>
      ))}
      <p className="t-small muted">{tr("Base ID only, no calls.")}</p>
    </Reads>
  );
}

function TetraBlock({ cell }: { cell: TetraCell }) {
  const si = cell.sysinfo;
  const mhz = (v: number) => num(v, 4);
  const encrypted = si?.services.includes("air_encryption");
  return (
    <Reads title={`TETRA ${cell.mcc}/${cell.mnc}`}>
      <p>{joined(country(cell.mcc), tr("colour code {cc}", { cc: cell.colour }), si && tr("area {area}", { area: si.location_area }))}</p>
      <p>
        {si
          ? si.uplink_mhz !== null
            ? tr("Carrier {down} MHz, handhelds on {up} MHz.", { down: mhz(si.downlink_mhz), up: mhz(si.uplink_mhz) })
            : tr("Carrier {down} MHz.", { down: mhz(si.downlink_mhz) })
          : tr("No SYSINFO in this capture.")}
        {encrypted ? ` ${tr("Calls may be encrypted.")}` : ""}
      </p>
      {si && si.services.length > 0 && <p className="t-small muted">{si.services.map(serviceLabel).join(", ")}</p>}
    </Reads>
  );
}

const nf = (v: number) => num(v, 0, true);

/** `now`: seconds into the live session; without it, saved aircraft say when they were last heard. */
export function AircraftTable({ aircraft, home, now }: { aircraft: SeenAircraft[]; home: Point | null; now?: number }) {
  const seen = now !== undefined || aircraft.some((a) => a.seen !== undefined);
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th scope="col">{tr("Flight")}</th>
            <th scope="col" className="num">{tr("Altitude")}</th>
            <th scope="col" className="num">{tr("Speed")}</th>
            <th scope="col" className="num">{tr("Track")}</th>
            {home && <th scope="col" className="num">{tr("Distance")}</th>}
            {seen && <th scope="col" className="num">{tr("Last seen")}</th>}
          </tr>
        </thead>
        <tbody>
          {aircraft.map((a) => {
            const alt = a.altitude_ft ?? a.gnss_altitude_ft;
            return (
              <tr key={a.icao}>
                <th scope="row" title={[tr("ICAO address {icao}", { icao: a.icao }), ...aircraftQuality(a), selectedAltitude(a)].filter(Boolean).join(" · ")}>
                  {label(a)} {a.callsign && <span className="soft">{a.icao}</span>}
                  {aircraftCategory(a) && <span className="soft"> · {aircraftCategory(a)}</span>}
                  {a.squawk && <span className="soft"> · {tr("squawk {code}", { code: a.squawk })}</span>}
                  {aircraftAlarm(a) && <strong> · {aircraftAlarm(a)}</strong>}
                </th>
                <td className="num" title={alt !== null ? `${nf(alt)} ft` : undefined}>
                  {alt !== null ? `${nf(alt * 0.3048)} m` : "–"}
                  {a.vertical_rate_fpm !== null && Math.abs(a.vertical_rate_fpm) >= 256 && (
                    <span title={a.vertical_rate_fpm > 0 ? tr("climbing") : tr("descending")}>{a.vertical_rate_fpm > 0 ? " ↑" : " ↓"}</span>
                  )}
                </td>
                <td className="num" title={aircraftSpeeds(a).join(" · ") || undefined}>
                  {a.speed_kt !== null ? `${nf(a.speed_kt * 1.852)} km/h` : "–"}
                </td>
                <td className="num" title={aircraftAttitude(a).join(" · ") || undefined}>
                  {a.track_deg !== null ? `${nf(a.track_deg)}°` : "–"}
                </td>
                {home && <td className="num">{a.lat !== null && a.lon !== null ? formatDistance(offset(home, { lat: a.lat, lon: a.lon }).m) : "–"}</td>}
                {seen && <td className="num">{now !== undefined ? `${nf(Math.max(0, now - a.last_s))} s` : a.seen !== undefined ? ago(a.seen) : "–"}</td>}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

type AdsbProps = { tracking: Tracking | null; snapshot: AdsbHeard | null; home: Point | null; emitterId?: number; freq: number };

function AdsbBlock({ tracking, snapshot, home, emitterId, freq }: AdsbProps) {
  const aircraft = tracking ? tracking.aircraft : (snapshot?.aircraft ?? []);
  // the map shows where they flew lately; the list, all that were heard here
  const onMap = tracking ? tracking.aircraft : snapshot ? recent(snapshot) : [];
  const placed = onMap.filter((a) => a.lat !== null);
  return (
    <Reads title={tracking ? tr("Live aircraft") : tr("Aircraft")}>
      <p className="muted">
        {tracking
          ? tracking.live
            ? `${trn(aircraft.length, "{n} aircraft in the last minute.", "{n} aircraft in the last minute.")} ${tr("Scan paused.")}`
            : tr("Tuning to 1090 MHz…")
          : snapshot && trn(snapshot.aircraft.length, "{n} aircraft heard here, the last at {time}.", "{n} aircraft heard here, the last at {time}.", { time: clock(snapshot.at) })}
      </p>
      {(tracking || placed.length > 0) && <AircraftMap aircraft={onMap} home={home} />}
      {aircraft.length > 0 && <AircraftTable aircraft={aircraft} home={home} now={tracking?.seconds} />}
      {/* all heard here, the live ones too */}
      <ReachBlock aircraft={[...(snapshot?.aircraft ?? []), ...(tracking?.aircraft ?? [])]} home={home} />
      <JobKey running={!!tracking} start={tr("Track aircraft")} end={tr("Stop tracking")} onStart={() => store.track(1090e6, emitterId)} onEnd={() => store.endTracking()} />
      {!tracking && (
        <p className="t-small muted">{tr("The scan stops and the radio stays on {freq}.", { freq: formatFreq(Math.abs(freq - 1090e6) < 3e6 ? 1090e6 : freq, 3) })}</p>
      )}
    </Reads>
  );
}

const DURATIONS = [1, 5, 10, 30];

/** Records IQ around the signal as a SigMF archive; the link appears when it is ready (nothing downloads by
 *  itself). */
function RecordBlock({ entry }: { entry: Entry }) {
  const snap = useStore();
  const [seconds, setSeconds] = useState(5);
  const { sampleRate, maxSeconds } = store.recording(entry);
  const rec = snap.recording?.key === entry.key ? snap.recording : null;
  const busy = snap.recording?.state === "recording";
  const why = busy ? null : store.whyNotRecord(entry);
  const size = (s: number) => `${Math.round((2 * sampleRate * Math.min(s, maxSeconds)) / 1e6)} MB`;
  return (
    <div className="stack">
      <p className="t-small muted">{tr("SigMF file, {rate} MS/s. The scan stops while recording.", { rate: (sampleRate / 1e6).toLocaleString(locale()) })}</p>
      <div className="line">
        <Select
          label={tr("Recording length")}
          hideLabel
          width={150}
          value={seconds}
          onChange={(e) => setSeconds(Number(e.target.value))}
          options={DURATIONS.filter((d) => d <= maxSeconds || d === DURATIONS[0]).map((d) => [d, `${d} s (${size(d)})`])}
        />
        <Why reason={why}>
          <Key light on={!!(busy && rec)} icon="record" other={busy && rec ? tr("Record IQ") : tr("Recording…")} disabled={(busy && !rec) || !!why} onClick={() => !busy && !why && store.recordIq(entry, seconds)}>
            {busy && rec ? tr("Recording…") : tr("Record IQ")}
          </Key>
        </Why>
      </div>
      {rec?.state === "ready" && rec.url && (
        <>
          <a className="btn" href={rec.url} download={rec.file}>
            {tr("Download recording")}
          </a>
          <p className="t-small muted">{joined(rec.file, `${Math.round((rec.bytes ?? 0) / 1e6)} MB`, `${rec.seconds} s`)}</p>
        </>
      )}
      {rec?.state === "failed" && <Notice fault title={tr("Recording failed: {error}", { error: radioError(rec.error) })} />}
    </div>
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
      className="form"
      onSubmit={(ev) => {
        ev.preventDefault();
        void store.inventory.update({ ...e, label: label.trim() || undefined, note: note.trim() || undefined }).then(() => setSaved(true));
      }}
    >
      <Field label={tr("Your name for it")} value={label} placeholder={tr("e.g. the neighbour's weather station")} onChange={(x) => setLabel(x.target.value)} />
      <Note label={tr("Note")} value={note} onChange={(x) => setNote(x.target.value)} />
      <div className="inline">
        <Button type="submit" disabled={!dirty}>
          {tr("Save")}
        </Button>
        {saved && <span role="status">{tr("Saved")}</span>}
      </div>
    </form>
  );
}
