// Words for what the Bluetooth LE decoder (dsp/src/ble.rs) returns as numbers and keys.
// Apple's Continuity codes come from reverse engineering. Nearby Info's activity codes
// are left out: on current iPhones the old tables read nonsense ("driving" for a phone on a desk).
import type { BleDevice } from "./radio/protocol.ts";

const COMPANIES: Record<number, string> = {
  0x0000: "Ericsson", 0x0001: "Nokia", 0x0002: "Intel", 0x0006: "Microsoft", 0x000a: "Qualcomm (CSR)",
  0x000d: "Texas Instruments", 0x000f: "Broadcom", 0x001d: "Qualcomm", 0x0030: "STMicroelectronics",
  0x0046: "MediaTek", 0x004c: "Apple", 0x0057: "Harman", 0x0059: "Nordic Semiconductor", 0x005d: "Realtek",
  0x0065: "HP", 0x0067: "GN Netcom (Jabra)", 0x0075: "Samsung", 0x0087: "Garmin", 0x0089: "GN ReSound",
  0x009e: "Bose", 0x00c4: "LG Electronics", 0x00e0: "Google", 0x0118: "Radius Networks", 0x012d: "Sony",
  0x0131: "Cypress", 0x0157: "Huami (Amazfit)", 0x0171: "Amazon", 0x027d: "Huawei", 0x02e5: "Espressif",
  0x038f: "Xiaomi", 0x0499: "Ruuvi", 0x05a7: "Sonos", 0x0822: "Adafruit", 0x0969: "Woan (SwitchBot)",
};

const UUID16: Record<number, string> = {
  0x1800: "GAP", 0x1801: "GATT", 0x1802: "Immediate Alert", 0x1803: "Link Loss", 0x1804: "Tx Power",
  0x180a: "Device Information", 0x180d: "Heart Rate", 0x180f: "Battery", 0x1812: "HID", 0x1816: "Cycling Speed",
  0x1818: "Cycling Power", 0x181a: "Environmental Sensing", 0x1826: "Fitness Machine", 0x1844: "Volume Control",
  0x184e: "Audio Stream Control", 0x184f: "Broadcast Audio Scan", 0x1850: "Published Audio Capabilities",
  0x1853: "Common Audio", 0xfcf1: "Google", 0xfd5a: "Samsung SmartTag", 0xfd69: "Samsung",
  0xfd6f: "Exposure Notification", 0xfe03: "Amazon", 0xfe07: "Sonos", 0xfe0f: "Philips Hue",
  0xfe2c: "Google Fast Pair", 0xfe59: "Nordic DFU", 0xfe78: "HP", 0xfe95: "Xiaomi MiBeacon", 0xfe9f: "Google",
  0xfeaa: "Eddystone", 0xfeec: "Tile", 0xfeed: "Tile", 0xfef3: "Google", 0xfef5: "Dialog",
};

const APPLE: Record<number, string> = {
  0x02: "iBeacon", 0x03: "AirPrint", 0x05: "AirDrop", 0x06: "HomeKit", 0x07: "parowanie słuchawek",
  0x08: "Hey Siri", 0x09: "odbiornik AirPlay", 0x0a: "źródło AirPlay", 0x0b: "Magic Switch", 0x0c: "Handoff",
  0x0d: "cel udostępniania internetu", 0x0e: "hotspot", 0x0f: "Nearby Action", 0x10: "Nearby Info", 0x12: "Find My",
};

const AIRPODS: Record<number, string> = {
  0x0220: "AirPods", 0x0f20: "AirPods 2", 0x1320: "AirPods 3", 0x0e20: "AirPods Pro", 0x1420: "AirPods Pro 2",
  0x2420: "AirPods Pro 2 USB-C", 0x0a20: "AirPods Max", 0x0320: "Powerbeats3", 0x0b20: "Powerbeats Pro",
  0x0c20: "Beats Solo Pro", 0x0520: "BeatsX", 0x0620: "Beats Solo3", 0x0920: "Beats Studio3", 0x1020: "Beats Flex",
  0x1120: "Beats Studio Buds", 0x1220: "Beats Fit Pro",
};

const NEARBY_ACTION: Record<number, string> = {
  0x01: "konfiguracja Apple TV", 0x05: "konfiguracja zegarka", 0x06: "parowanie Apple TV", 0x08: "udostępnianie hasła Wi-Fi",
  0x09: "konfiguracja iPhone'a", 0x0b: "konfiguracja głośnika",
};

const MS_CDP: Record<number, string> = {
  1: "Xbox One", 6: "iPhone", 7: "iPad", 8: "Android", 9: "Windows (stacjonarny)", 11: "Windows Phone", 12: "Linux",
  13: "Windows IoT", 14: "Surface Hub", 15: "Windows (laptop)", 16: "Windows (tablet)",
};

const APPEARANCE: Record<number, string> = {
  1: "telefon", 2: "komputer", 3: "zegarek", 4: "zegar", 5: "wyświetlacz", 6: "pilot", 7: "okulary", 8: "znacznik",
  9: "brelok", 10: "odtwarzacz", 12: "termometr", 13: "pulsometr", 15: "klawiatura, mysz lub pad", 17: "krokomierz",
  18: "czujnik rowerowy", 37: "słuchawki lub głośnik",
};

const FIND_MY_KIND = ["urządzenie Apple", "AirTag", "akcesorium Find My", "AirPods"];

const EDDYSTONE: Record<number, string> = {
  0x00: "UID", 0x10: "URL", 0x20: "TLM", 0x30: "EID", 0x40: "Google Find Hub", 0x41: "Google Find Hub (alarm niechcianego śledzenia)",
};

export const BLE_CATEGORIES: Record<string, string> = {
  scanner: "Skaner (szuka urządzeń w pobliżu)",
  apple_headphones: "Słuchawki Apple lub Beats",
  airplay_receiver: "Odbiornik AirPlay (Apple TV, HomePod lub Mac)",
  apple_watch: "Apple Watch",
  apple_device: "iPhone, iPad lub Mac",
  find_my: "Sieć Find My (AirTag, AirPods lub sprzęt Apple)",
  apple_other: "Sprzęt Apple",
  ms_cdp: "Windows lub Xbox",
  swift_pair: "Akcesorium do parowania z Windows",
  tv: "Telewizor",
  watch: "Zegarek lub opaska",
  headphones: "Słuchawki lub głośnik",
  google_find_hub: "Google Find Hub (Android lub znacznik)",
  tag: "Znacznik lub brelok",
  fast_pair: "Akcesorium Google Fast Pair",
  google_android: "Telefon z Androidem",
  samsung: "Samsung",
  exposure_notification: "Aplikacja powiadomień o kontaktach",
  xiaomi: "Xiaomi",
  tile: "Znacznik Tile",
  other: "Inne lub nieznane",
};

const ADDRESS_KINDS: Record<string, string> = {
  public: "adres stały",
  static: "adres losowy, stały do restartu",
  rpa: "adres prywatny, zmienia się co kilkanaście minut",
  nrpa: "adres jednorazowy",
  random: "adres losowy",
};

const hex = (v: number, n: number) => `0x${v.toString(16).toUpperCase().padStart(n, "0")}`;

export function categoryLabel(key: string): string {
  return BLE_CATEGORIES[key] ?? key;
}

export function addressKind(kind: string): string {
  return ADDRESS_KINDS[kind] ?? kind;
}

/** What one advertiser's packets say, one short phrase each. */
export function bleFacts(d: BleDevice): string[] {
  const out: string[] = [];
  for (const n of d.names) out.push(`nazwa „${n}”`);
  for (const c of d.companies) if (c !== 0x004c || !d.apple.length) out.push(COMPANIES[c] ?? `producent ${hex(c, 4)}`);
  for (const t of d.apple) {
    if (t === 0x07 && d.apple_model !== null) out.push(AIRPODS[d.apple_model] ?? `słuchawki, model ${hex(d.apple_model, 4)}`);
    else if (t === 0x0f && d.nearby_action !== null) out.push(NEARBY_ACTION[d.nearby_action] ?? `Nearby Action ${hex(d.nearby_action, 2)}`);
    else if (t === 0x09 && d.airplay_ip) out.push(`odbiornik AirPlay pod ${d.airplay_ip.join(".")} w sieci lokalnej`);
    else if (t === 0x12)
      out.push(
        d.find_my === "away"
          ? `Find My: z dala od właściciela${d.find_my_kind !== null ? ` (${FIND_MY_KIND[d.find_my_kind]}?)` : ""}`
          : "Find My: przy właścicielu",
      );
    else if (t === 0x02 && d.ibeacon) out.push(`iBeacon ${d.ibeacon[0]}…, major ${d.ibeacon[1]}, minor ${d.ibeacon[2]}`);
    else out.push(APPLE[t] ?? `Apple, typ ${hex(t, 2)}`);
  }
  if (d.ms_cdp !== null) out.push(`Microsoft CDP: ${MS_CDP[d.ms_cdp] ?? `urządzenie ${d.ms_cdp}`}`);
  if (d.swift_pair) out.push("Swift Pair");
  if (d.fast_pair !== null) out.push(d.fast_pair ? `Fast Pair, model ${hex(d.fast_pair, 6)}` : "Fast Pair (już sparowane)");
  if (d.eddystone !== null) out.push(`Eddystone ${EDDYSTONE[d.eddystone] ?? `ramka ${hex(d.eddystone, 2)}`}`);
  if (d.appearance !== null) out.push(`wygląd: ${APPEARANCE[d.appearance >> 6] ?? hex(d.appearance, 4)}`);
  for (const u of new Set([...d.uuids, ...d.service_data])) if (u !== 0xfe2c && u !== 0xfeaa) out.push(UUID16[u] ?? `usługa ${hex(u, 4)}`);
  if (d.tx_power !== null) out.push(`moc nadawania ${d.tx_power} dBm`);
  return out;
}
