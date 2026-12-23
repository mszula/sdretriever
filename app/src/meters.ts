// Utility meters on Wireless M-Bus (dsp/src/wmbus.rs, and rtl_433 for its mode S) as device messages of the shape
// rtl_433's have, and in words. A meter says what it is and whose number it bears. What it measured is its owner's
// business: the DSP reads it where it is sent in the clear (OMS) or scrambled with a published key (Diehl/IZAR's
// PRIOS), but we only put it on screen in the local/dev build, or for a meter the user marked as their own. The same
// gate holds back what a smart home's devices say (zwave.ts).
import { num, tr } from "./i18n.ts";
import type { IsmEvent, MeterTelegram } from "./radio/protocol.ts";
import { readingsText } from "./readings.ts";

/** rtl_433's name for them and its field names (M, id, version, type, mode), so that both sources make one device. */
export const METER = "Wireless-MBus";

export const isMeter = (ev: IsmEvent) => ev.model === METER;

const number = (id: unknown) => String(id).padStart(8, "0");

// --- whose readings may be shown ---------------------------------------------------------------------------------
// There is no server, so a reading never leaves the machine that heard it; this gate is only about what the
// interface puts on screen. We key "mine" on the meter's id (its hex number) or the smart home network's.

const OWN_KEY = "sdretriever.ownMeters";

/** The meter ids the user marked as their own. */
export function ownMeters(): Set<string> {
  if (typeof localStorage === "undefined") return new Set();
  try {
    return new Set(JSON.parse(localStorage.getItem(OWN_KEY) ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

/** Mark a meter as the user's own, or unmark it. */
export function setOwnMeter(id: string, mine: boolean): void {
  if (typeof localStorage === "undefined") return;
  const s = ownMeters();
  if (mine) s.add(id);
  else s.delete(id);
  localStorage.setItem(OWN_KEY, JSON.stringify([...s]));
}

/** The local/dev build shows every meter's readings; the published build only the user's own. (Guarded so the
 *  module also loads under the test runner, where Vite's `import.meta.env` is not there.) */
export const SHOW_ALL_READINGS = typeof import.meta.env !== "undefined" && import.meta.env.DEV === true;

/** Whether this meter's readings may be shown here. */
export const readingsVisible = (ev: IsmEvent): boolean => SHOW_ALL_READINGS || ownMeters().has(String(ev.id));

/** A Diehl/IZAR water meter's registers. */
const hasRegisters = (ev: IsmEvent): boolean => ev.total_l !== undefined && ev.total_l !== null;

/** What the DSP names in an open telegram (dsp/src/mbus.rs), in the order to show. */
const VALUES = ["energy_kWh", "energy_GJ", "volume_m3", "heat_units", "power_W", "flow_m3_h", "supply_temperature_C", "return_temperature_C", "temperature_C", "humidity", "voltage_V", "current_A"];
const valuesOf = (ev: IsmEvent) => VALUES.filter((k) => typeof ev[k] === "number").map((what) => ({ what, value: Number(ev[what]) }));

/** Whether a decoded reading rode along on the message at all (apart from whether it may be shown). */
export const hasReadings = (ev: IsmEvent): boolean => hasRegisters(ev) || valuesOf(ev).length > 0;

/** The telegrams of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function meterEvents(telegrams: MeterTelegram[], centerHz: number, at = 0): IsmEvent[] {
  return telegrams.map((t) => ({
    model: METER,
    at_s: at + t.at_s,
    freq: Math.round((centerHz + t.offset_hz) / 1e3) / 1e3,
    snr: Math.round(t.snr_db * 10) / 10,
    mode: t.mode,
    M: t.maker,
    id: t.number,
    version: t.version,
    type: t.kind,
    ...(t.encrypted === null ? {} : { encrypted: t.encrypted }),
    ...(t.readings ? { total_l: t.readings.total_l, ...(t.readings.prev_l === null ? {} : { prev_l: t.readings.prev_l }) } : {}),
    ...Object.fromEntries((t.values ?? []).map((v) => [v.what, v.value])),
  }));
}

/** rtl_433's message about a meter without the readings; null for modes T and C, which our own decoder reads from
 *  weaker signals (and rtl_433 only from the strongest at its 1 MS/s). */
export function withoutReadings<T extends IsmEvent>(ev: T): T | null {
  if (/^[TC]/.test(String(ev.mode))) return null;
  const keep = ["time", "model", "mode", "M", "id", "version", "type", "mod", "freq", "freq1", "freq2", "rssi", "snr", "noise"];
  const out = Object.fromEntries(Object.entries(ev).filter(([k]) => keep.includes(k)));
  return { ...out, id: number(ev.id), encrypted: !!ev.payload_encrypted } as unknown as T;
}

/** Makers by their three letters (the DLMS User Association's list, as wmbusmeters has it): the ones common on
 *  water, heat, gas and electricity meters. Any other shows as its letters. */
const MAKERS: Record<string, string> = {
  APA: "Apator", APT: "Apator", MII: "Apator Miitors", PAF: "Pafal", BMP: "BMeters", BMT: "BMeters", KAM: "Kamstrup",
  DME: "Diehl", HYD: "Diehl", SAP: "Diehl", SEN: "Sensus", SPX: "Sensus", ZRI: "Zenner", ITW: "Itron", ITR: "Itron",
  ACW: "Itron", TCH: "Techem", IST: "ista", QDS: "Qundis", LSE: "Landis+Staefa", LUG: "Landis+Gyr", LGZ: "Landis+Gyr",
  EFE: "Engelmann", ELS: "Elster", ELR: "Elster", ELV: "Elvaco", IMT: "Integra", AMT: "Integra", SON: "Sontex",
  AXI: "Axioma", MAD: "Maddalena", GWF: "GWF", EMH: "EMH", EBZ: "eBZ", ESY: "EasyMeter", INE: "Innotas", LAS: "Lansen",
  WEP: "Weptech", MET: "Metra", MWU: "Metrona", RKE: "ista", ISK: "Iskraemeco", SIE: "Siemens", EIE: "Ei Electronics",
  ARF: "Adeunis", REL: "Relay", DWZ: "Lorenz", RAM: "Rossweiner", WZG: "Neumann", PIP: "Pipersberg", ABB: "ABB",
  AUX: "Aux", TEC: "Tecson", DEV: "Develco",
};

/** What it measures: EN 13757-3, table 17. A Diehl/IZAR PRIOS telegram (registers present) is always a water meter,
 *  whatever its raw type byte says, because that maker packs the type elsewhere. */
export function meterModel(ev: IsmEvent): string {
  if (hasRegisters(ev)) return tr("Water meter");
  switch (Number(ev.type)) {
    case 0x02:
      return tr("Electricity meter");
    case 0x03:
      return tr("Gas meter");
    case 0x04:
    case 0x0c:
      return tr("Heat meter");
    case 0x06:
    case 0x15:
      return tr("Hot water meter");
    case 0x07:
    case 0x17:
      return tr("Water meter");
    case 0x16:
      return tr("Cold water meter");
    case 0x08:
      return tr("Heat cost allocator");
    case 0x0a:
    case 0x0b:
      return tr("Cooling meter");
    case 0x0d:
      return tr("Heat and cooling meter");
    case 0x1a:
      return tr("Smoke detector");
    case 0x1b:
      return tr("Room sensor");
    case 0x31:
    case 0x32:
    case 0x33:
    case 0x36:
    case 0x37:
      return tr("Radio module for meters");
    default:
      return tr("Meter");
  }
}

/** "Apator 01234567", as printed on it. */
export const meterIdentity = (ev: IsmEvent): string => [ev.M ? (MAKERS[String(ev.M)] ?? String(ev.M)) : null, number(ev.id)].filter(Boolean).join(" ");

export function meterFacts(ev: IsmEvent): string[] {
  const m3 = (l: number) => tr("{value} m³", { value: num(l / 1000, 3) });
  const facts: (string | null)[] = [ev.mode ? tr("Wireless M-Bus, mode {mode}", { mode: String(ev.mode) }) : "Wireless M-Bus"];
  if (hasReadings(ev) && readingsVisible(ev)) {
    if (hasRegisters(ev)) facts.push(tr("reads {value}", { value: m3(Number(ev.total_l)) }));
    facts.push(...readingsText(valuesOf(ev)));
    if (ev.prev_l !== undefined && ev.prev_l !== null) facts.push(tr("earlier {value}", { value: m3(Number(ev.prev_l)) }));
  } else {
    facts.push(ev.encrypted === undefined ? null : ev.encrypted ? tr("readings encrypted") : tr("readings not encrypted"));
  }
  return facts.filter((s): s is string => !!s);
}
