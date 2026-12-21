// Utility meters on Wireless M-Bus (dsp/src/wmbus.rs, and rtl_433 for its mode S) as device messages of the shape
// rtl_433's have, and in words. A meter says what it is and whose number it bears; what it measured is its owner's
// business, so readings are dropped even when they go out unencrypted.
import { tr } from "./i18n.ts";
import type { IsmEvent, MeterTelegram } from "./radio/protocol.ts";

/** rtl_433's name for them and its field names (M, id, version, type, mode), so that both sources make one device. */
export const METER = "Wireless-MBus";

export const isMeter = (ev: IsmEvent) => ev.model === METER;

const number = (id: unknown) => String(id).padStart(8, "0");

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

/** What it measures: EN 13757-3, table 17. */
export function meterModel(ev: IsmEvent): string {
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
  return [
    ev.mode ? tr("Wireless M-Bus, mode {mode}", { mode: String(ev.mode) }) : "Wireless M-Bus",
    ev.encrypted === undefined ? null : ev.encrypted ? tr("readings encrypted") : tr("readings not encrypted"),
  ].filter((s): s is string => !!s);
}
