// A screen per group: what is there in a form that suits it (stations to play, cells, aircraft, devices), above
// the plain list of the group's signals.
import { Headphones, Plane, Radar, Scan, ScanLine } from "lucide-react";

import { formatFreq } from "../bands.ts";
import { categoryLabel } from "../ble.ts";
import { classLabel, FAMILIES } from "../classes.ts";
import { dectMaker } from "../dect.ts";
import { ismFacts, ismIdentity } from "../ism.ts";
import { guessMode, settingsFor } from "../listen.ts";
import { AircraftMap } from "./AircraftMap.tsx";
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
import { dabBlock, SCREENS, tvChannel, wifiChannel, type ScreenId } from "../screens.ts";
import { shownFreq, type Entry, type Selection } from "../signals.ts";
import { store, useStore } from "../store.ts";
import { country } from "../tetra.ts";
import { count } from "../words.ts";

type Props = { id: ScreenId; entries: Entry[]; onSelect: (s: Selection) => void };

const f = (hz: number) => formatFreq(hz, hz >= 1e9 ? 4 : 3);

export function ScreenHeader({ id, entries }: { id: ScreenId; entries: Entry[] }) {
  const snap = useStore();
  const screen = SCREENS.find((s) => s.id === id)!;
  const focused = snap.focus === id;
  const Icon = screen.icon;
  return (
    <div className="screen-head">
      <div className="title">
        <Icon className="icon" size={22} aria-hidden="true" />
        <h2>{screen.label}</h2>
        <span className="count">{count(entries.length, "sygnał", "sygnały", "sygnałów")}</span>
      </div>
      <p className="note">{screen.about}</p>
      {screen.bands && (
        <div className="focus">
          {focused ? (
            <button className="btn" onClick={() => store.focusOn(null)}>
              <ScanLine className="icon" size={16} aria-hidden="true" /> Skanuj całe pasmo
            </button>
          ) : (
            <button className="btn" onClick={() => store.focusOn(id)}>
              <Scan className="icon" size={16} aria-hidden="true" /> Skanuj tylko to pasmo
            </button>
          )}
          <span className="note small">
            {screen.bands.map(([a, b]) => `${a}–${b} MHz`).join(", ")}
            {focused && ". Reszta pasma czeka, aż wrócisz do całości."}
          </span>
        </div>
      )}
    </div>
  );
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
    <span className="meter" title={`${db.toFixed(0)} dB nad tłem`}>
      <span style={{ width: `${Math.max(4, Math.min(100, (db / 50) * 100))}%` }} />
    </span>
  );
}

function RadioSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  const fm = entries.filter((e) => e.identity?.class.startsWith("fm_broadcast")).sort((a, b) => shownFreq(a) - shownFreq(b));
  const dab = entries
    .filter((e) => e.identity?.class === "ofdm_dab" || e.identity?.class === "dab")
    .sort((a, b) => shownFreq(a) - shownFreq(b));
  if (!fm.length && !dab.length) return <Empty text="Jeszcze żadnej rozpoznanej stacji. Rozpoznawanie sprawdza sygnały po kolei." />;
  return (
    <div className="summary">
      {fm.length > 0 && (
        <table className="stations">
          <caption>Stacje FM</caption>
          <tbody>
            {fm.map((e) => {
              const playing = snap.listening && Math.abs(snap.listening.freqHz - shownFreq(e)) < 150e3;
              return (
                <tr key={e.key} className={playing ? "playing" : undefined}>
                  <td>
                    <button
                      className="icon-btn"
                      aria-label={playing ? "Przestań słuchać" : `Słuchaj ${e.rds?.ps.trim() || f(shownFreq(e))}`}
                      aria-pressed={!!playing}
                      onClick={() => (playing ? void store.endListening() : store.listen(shownFreq(e), settingsFor("wfm"), e.emitter?.id))}
                    >
                      <Headphones size={16} aria-hidden="true" />
                    </button>
                  </td>
                  <th scope="row">
                    <button className="link" onClick={pick(e, onSelect)}>
                      {e.emitter?.label || e.rds?.ps.trim() || "Stacja bez nazwy"}
                    </button>
                    {e.rds?.rt && <span className="sub">{e.rds.rt}</span>}
                  </th>
                  <td className="num">{f(shownFreq(e))}</td>
                  <td>
                    <Strength db={e.s.peak_db} />
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      {dab.map((e) => {
        const d = e.identity?.dab;
        const block = dabBlock(shownFreq(e));
        const named = d?.services.filter((s) => s.label) ?? [];
        return named.length > 0 ? (
          <table className="stations dab" key={e.key}>
            <caption>
              <button className="link" onClick={pick(e, onSelect)}>
                {d?.ensemble ?? "Multipleks DAB"}
              </button>{" "}
              <span className="sub">
                blok {block ?? "?"}, {f(shownFreq(e))}, {count(named.length, "stacja", "stacje", "stacji")}
              </span>
            </caption>
            <tbody>
              {named.map((s) => (
                <tr key={s.sid}>
                  <th scope="row">{s.label}</th>
                  <td>{dabKind(s.kind)}</td>
                  <td className="num">{s.bitrate_kbps ? `${s.bitrate_kbps} kb/s` : ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : (
          <ul className="plain" key={e.key}>
            <li>
              <button className="link" onClick={pick(e, onSelect)}>
                Multipleks DAB{block ? ` ${block}` : ""}
              </button>{" "}
              <span className="sub">
                {f(shownFreq(e))};{" "}
                {d ? "ramki DAB widać, ale żaden blok FIC nie przeszedł sumy kontrolnej: sygnał za słaby na nazwy" : "nazwy przyjdą z nagrania całych ramek"}
              </span>
            </li>
          </ul>
        );
      })}
    </div>
  );
}

function TvSummary({ entries, onSelect }: SProps) {
  const tv = entries.filter((e) => e.identity && e.family === "tv").sort((a, b) => shownFreq(a) - shownFreq(b));
  if (!tv.length) return <Empty text="Jeszcze żadnego rozpoznanego multipleksu." />;
  return (
    <ul className="plain summary">
      {tv.map((e) => {
        const mid = (e.s.freq_lo + e.s.freq_hi) / 2;
        const ch = tvChannel(mid);
        return (
          <li key={e.key}>
            <button className="link" onClick={pick(e, onSelect)}>
              {ch ? `Kanał ${ch}` : "Multipleks"}
            </button>{" "}
            <span className="sub">
              {f(mid)}, {classLabel(e.identity!, e.rds)}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

function CellularSummary({ entries, onSelect }: SProps) {
  // carriers in frequency order; of the pieces of one carrier, one that read the cell's SIB1 first
  const lte = entries
    .filter((e) => e.identity?.lte)
    .sort((a, b) => a.identity!.lte!.freq_hz - b.identity!.lte!.freq_hz || Number(!!b.identity!.lte!.cell?.sib1) - Number(!!a.identity!.lte!.cell?.sib1));
  const gsm = entries.filter((e) => e.identity?.gsm?.mcc).sort((a, b) => shownFreq(a) - shownFreq(b));
  const other = entries.filter((e) => e.identity && !e.identity.lte && !e.identity.gsm);
  if (!lte.length && !gsm.length && !other.length) return <Empty text="Jeszcze żadnej rozpoznanej nośnej." />;
  // one row per carrier: pieces of one carrier point at the same EARFCN
  const seen = new Set<number>();
  return (
    <div className="summary">
      {lte.length > 0 && (
        <table className="cells">
          <thead>
            <tr>
              <th scope="col">LTE</th>
              <th scope="col">Sieć</th>
              <th scope="col">Pasmo</th>
              <th scope="col">TAC</th>
              <th scope="col">eNodeB-komórka</th>
              <th scope="col">PCI</th>
            </tr>
          </thead>
          <tbody>
            {lte
              .filter((e) => {
                const k = Math.round(e.identity!.lte!.freq_hz / 1e5);
                if (seen.has(k)) return false;
                seen.add(k);
                return true;
              })
              .map((e) => {
                const c = e.identity!.lte!;
                const sib = c.cell?.sib1;
                const mib = c.cell?.mib;
                return (
                  <tr key={e.key}>
                    <th scope="row">
                      <button className="link" onClick={pick(e, onSelect)}>
                        {f(c.freq_hz)}
                      </button>
                    </th>
                    <td>{sib?.plmns.length ? sib.plmns.map((p) => operatorName(p.mcc, p.mnc)).join(", ") : "–"}</td>
                    <td>
                      {c.band ?? "–"}
                      {mib && `, ${String(lteWidthMhz(mib.n_rb)).replace(".", ",")} MHz`}
                    </td>
                    <td className="num">{sib?.tac ?? "–"}</td>
                    <td className="num">{sib ? `${sib.enb_id}-${sib.local_cell}` : "–"}</td>
                    <td>{c.cells.map((x) => x.pci).join(", ") || "–"}</td>
                  </tr>
                );
              })}
          </tbody>
        </table>
      )}
      {gsm.length > 0 && (
        <table className="cells">
          <thead>
            <tr>
              <th scope="col">GSM</th>
              <th scope="col">Sieć</th>
              <th scope="col">LAC</th>
              <th scope="col">Komórka</th>
            </tr>
          </thead>
          <tbody>
            {gsm.map((e) => {
              const g = e.identity!.gsm!;
              return (
                <tr key={e.key}>
                  <th scope="row">
                    <button className="link" onClick={pick(e, onSelect)}>
                      {f(shownFreq(e))}
                    </button>
                  </th>
                  <td>{operatorName(g.mcc!, g.mnc!)}</td>
                  <td className="num">{g.lac ?? "–"}</td>
                  <td className="num">{g.cell_id ?? "–"}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
      {other.length > 0 && (
        <p className="note small">
          {count(other.length, "nośna", "nośne", "nośnych")} z symbolem LTE/5G bez potwierdzenia sygnałami synchronizacji.
        </p>
      )}
    </div>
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
  if (!wifi.length && !ble.length) return <Empty text="Jeszcze nic rozpoznanego w 2,4 i 5 GHz." />;
  return (
    <div className="summary">
      {named.length > 0 && (
        <table className="stations networks">
          <caption>Sieci Wi-Fi</caption>
          <tbody>
            {named.map(({ n, e }) => (
              <tr key={n.bssid}>
                <th scope="row">
                  <button className={`link${n.ssid === null ? " hidden-ssid" : ""}`} onClick={pick(e, onSelect)}>
                    {ssidLabel(n)}
                  </button>
                  <span className="sub">
                    {securityLabel(n.security)}
                    {n.local ? "; adres wirtualny" : ""}
                  </span>
                </th>
                <td className="num">{n.channel !== null ? `kanał ${n.channel}` : ""}</td>
                <td className="num">{n.level_db.toFixed(0)} dBFS</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {unnamed.length > 0 && (
        <ul className="plain">
          {unnamed.map((e) => {
            const ch = wifiChannel((e.s.freq_lo + e.s.freq_hi) / 2);
            return (
              <li key={e.key}>
                <button className="link" onClick={pick(e, onSelect)}>
                  Wi-Fi{ch ? `, kanał ${ch}` : ""}
                </button>{" "}
                <span className="sub">
                  {classLabel(e.identity!, e.rds)}
                  ; nazwy sieci przyjdą, gdy złapię beacon
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {ble.length > 0 && (
        <p>
          Bluetooth LE: {count(devices.length, "adres", "adresy", "adresów")} na {count(ble.length, "kanale", "kanałach", "kanałach")} reklamowych
          {kinds.size > 0 &&
            `: ${[...kinds]
              .sort((a, b) => b[1] - a[1])
              .map(([k, n]) => `${categoryLabel(k).toLowerCase()}${n > 1 ? ` ×${n}` : ""}`)
              .join(", ")}`}
          .
        </p>
      )}
    </div>
  );
}

function AviationSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  const adsb = entries.find((e) => e.identity?.class === "adsb");
  const voice = entries.filter((e) => e.identity?.class === "am_voice").sort((a, b) => shownFreq(a) - shownFreq(b));
  const navaids = entries.filter((e) => e.identity?.vor).sort((a, b) => shownFreq(a) - shownFreq(b));
  const sondes = entries.filter((e) => e.identity?.sonde);
  const sky = snap.tracking?.aircraft ?? adsb?.identity?.adsb?.aircraft ?? [];
  const home = snap.geo.status === "ok" ? { lat: snap.geo.position.lat, lon: snap.geo.position.lon } : null;
  return (
    <div className="summary">
      <p>
        {snap.tracking
          ? `Śledzisz samoloty: ${count(sky.length, "samolot", "samoloty", "samolotów")} w ostatniej minucie.`
          : adsb
            ? `ADS-B słychać na 1090 MHz${sky.length ? `, ostatnio ${count(sky.length, "samolot", "samoloty", "samolotów")}` : ""}.`
            : "Transpondery samolotów nadają na 1090 MHz; antena w budynku zwykle ich nie łapie."}{" "}
        <button
          className="btn"
          onClick={() => (snap.tracking ? store.endTracking() : store.track(1090e6, adsb?.emitter?.id))}
          disabled={snap.radios.hackrf.status === "absent"}
        >
          <Plane className="icon" size={16} aria-hidden="true" /> {snap.tracking ? "Przestań śledzić" : "Śledź samoloty"}
        </button>
      </p>
      {(snap.tracking || sky.some((a) => a.lat !== null)) && <AircraftMap aircraft={sky} home={home} />}
      {sky.length > 0 && <AircraftTable aircraft={sky} home={home} now={snap.tracking?.seconds} />}
      <Vdl2Section />
      {(sondes.length > 0 || snap.sonde?.sondes.length) && (
        <ul className="plain">
          {snap.sonde?.sondes.map((s) => (
            <li key={`live-${s.serial}`}>
              Radiosonda {s.serial} <span className="sub">(śledzona) {sondeFacts(s, home).join(", ")}</span>
            </li>
          ))}
          {sondes
            .filter((e) => !snap.sonde?.sondes.some((s) => s.serial === e.identity!.sonde!.serial))
            .map((e) => (
              <li key={e.key}>
                <button className="link" onClick={pick(e, onSelect)}>
                  Radiosonda {e.identity!.sonde!.serial}
                </button>{" "}
                <span className="sub">
                  {f(shownFreq(e))}, {sondeFacts(e.identity!.sonde!, home).join(", ")}
                </span>
              </li>
            ))}
        </ul>
      )}
      {navaids.length > 0 && (
        <ul className="plain">
          {navaids.map((e) => {
            const v = e.identity!.vor!;
            return (
              <li key={e.key}>
                <button className="link" onClick={pick(e, onSelect)}>
                  {v.kind === "ils" ? "ILS" : "VOR"} {v.ident ?? "?"}
                </button>{" "}
                <span className="sub">
                  {f(shownFreq(e))}
                  {v.kind === "vor" && v.radial_deg !== null && `, jesteś na radialu ${Math.round(v.radial_deg)}°`}
                  {v.ident && `, ${toMorse(v.ident)}`}
                </span>
              </li>
            );
          })}
        </ul>
      )}
      {voice.length > 0 && (
        <table className="stations">
          <caption>Kanały głosowe</caption>
          <tbody>
            {voice.map((e) => {
              const playing = snap.listening && Math.abs(snap.listening.freqHz - shownFreq(e)) < 5e3;
              return (
              <tr key={e.key} className={playing ? "playing" : undefined}>
                <td>
                  <button
                    className="icon-btn"
                    aria-label={playing ? "Przestań słuchać" : `Słuchaj ${f(shownFreq(e))}`}
                    aria-pressed={!!playing}
                    onClick={() => (playing ? void store.endListening() : store.listen(shownFreq(e), settingsFor(guessMode(e)), e.emitter?.id))}
                  >
                    <Headphones size={16} aria-hidden="true" />
                  </button>
                </td>
                <th scope="row">
                  <button className="link" onClick={pick(e, onSelect)}>
                    {e.emitter?.label || f(shownFreq(e))}
                  </button>
                </th>
                <td>
                  <Strength db={e.s.peak_db} />
                </td>
              </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}

function VoiceSummary({ entries, onSelect }: SProps) {
  const tetra = entries.filter((e) => e.identity?.tetra);
  const dect = entries.filter((e) => e.identity?.dect);
  const dmr = entries.filter((e) => e.identity?.dmr);
  const other = entries.filter((e) => e.identity && !e.identity.tetra && !e.identity.dect && !e.identity.dmr);
  return (
    <div className="summary">
      <AprsSection />
      {tetra.length + dect.length + dmr.length + other.length === 0 ? (
        <Empty text="Poza APRS jeszcze nic rozpoznanego." />
      ) : (
        <ul className="plain">
          {tetra.map((e) => (
            <li key={e.key}>
              <button className="link" onClick={pick(e, onSelect)}>
                TETRA {e.identity!.tetra!.mcc}/{e.identity!.tetra!.mnc}
              </button>{" "}
              <span className="sub">
                {country(e.identity!.tetra!.mcc)}, kod koloru {e.identity!.tetra!.colour}, {f(shownFreq(e))}
              </span>
            </li>
          ))}
          {dmr.map((e) => {
            const d = e.identity!.dmr!;
            const last = d.calls.at(-1);
            return (
              <li key={e.key}>
                <button className="link" onClick={pick(e, onSelect)}>
                  DMR {f(shownFreq(e))}
                </button>{" "}
                <span className="sub">
                  {sourcesText(d.sources)}
                  {d.colour_codes.length > 0 && `, kod koloru ${d.colour_codes.join(", ")}`}
                  {last && `, ostatnio ${last.group ? "grupa" : "radio"} ${last.target} ← ${last.source}`}
                </span>
              </li>
            );
          })}
          {dect.map((e) => (
            <li key={e.key}>
              <button className="link" onClick={pick(e, onSelect)}>
                Baza DECT
              </button>{" "}
              <span className="sub">
                {e.identity!.dect!.bases.map((b) => `${dectMaker(b.ari_class, b.emc)} ${b.rfpi}`).join(", ")}
              </span>
            </li>
          ))}
          {other.map((e) => (
            <li key={e.key}>
              <button className="link" onClick={pick(e, onSelect)}>
                {e.emitter?.label || classLabel(e.identity!, e.rds)}
              </button>{" "}
              <span className="sub">{f(shownFreq(e))}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

function DevicesSummary({ entries, onSelect }: SProps) {
  const snap = useStore();
  const all: { e?: Entry; d: IsmDevice }[] = [
    ...entries.flatMap((e) => (e.identity?.ism?.devices ?? []).map((d) => ({ e, d }))),
    ...(snap.sensing?.devices ?? []).map((d) => ({ d })),
  ];
  const by = new Map<string, { e?: Entry; d: IsmDevice }>();
  for (const x of all) if (!by.has(x.d.key) || by.get(x.d.key)!.d.last < x.d.last) by.set(x.d.key, x);
  const devices = [...by.values()].sort((a, b) => b.d.last - a.d.last);
  const canSense = snap.radios.hackrf.status !== "absent";
  return (
    <div className="summary">
      <p>
        Czujniki nadają co kilkanaście sekund do minuty, więc najpewniej złapie je nasłuch:{" "}
        {[433.92e6, 868.3e6].map((hz) => {
          const here = snap.sensing && Math.abs(snap.sensing.freqHz - hz) < 150e3;
          return (
            <button
              key={hz}
              className="btn"
              disabled={!canSense}
              onClick={() => (here ? store.endSensing() : store.sense(hz))}
            >
              <Radar className="icon" size={16} aria-hidden="true" /> {here ? "Przestań" : f(hz)}
            </button>
          );
        })}
      </p>
      {devices.length > 0 ? (
        <ul className="devices">
          {devices.map(({ e, d }) => (
            <li key={d.key}>
              <div className="what">
                {e ? (
                  <button className="link" onClick={pick(e, onSelect)}>
                    {d.model}
                  </button>
                ) : (
                  d.model
                )}
                {ismIdentity(d.message) && <span className="icao">{ismIdentity(d.message)}</span>}
              </div>
              <div className="facts">{ismFacts(d.message).join("; ") || "bez odczytów"}</div>
            </li>
          ))}
        </ul>
      ) : (
        <p className="note small">Jeszcze żadnego urządzenia.</p>
      )}
    </div>
  );
}

function Empty({ text }: { text: string }) {
  return <p className="note summary">{text}</p>;
}

export function screenColor(id: ScreenId): string {
  const family = { radio: "broadcast", tv: "tv", cellular: "cellular", wireless: "wifi", aviation: "aviation", voice: "voice", devices: "data", unknown: "unknown" }[id];
  return FAMILIES[family as keyof typeof FAMILIES].color;
}
