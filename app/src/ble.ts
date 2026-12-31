// Words for what the Bluetooth LE decoder (dsp/src/ble.rs) returns as numbers and keys.
// Apple's Continuity codes come from reverse engineering. Nearby Info's activity codes
// are left out: on current iPhones the old tables read nonsense ("driving" for a phone on a desk).
import { broadcastFacts } from "./auracast.ts";
import { droneName } from "./drones.ts";
import { tr } from "./i18n.ts";
import { SHOW_ALL_READINGS } from "./meters.ts";
import type { BleDevice } from "./radio/protocol.ts";
import { readingsText, tellsOfHome } from "./readings.ts";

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
  0x1852: "Broadcast Audio", 0x1853: "Common Audio", 0x1856: "Public Broadcast", 0xfcd2: "BTHome", 0xfcf1: "Google", 0xfd5a: "Samsung SmartTag", 0xfd69: "Samsung",
  0xfd6f: "Exposure Notification", 0xfe03: "Amazon", 0xfe07: "Sonos", 0xfe0f: "Philips Hue",
  0xfe2c: "Google Fast Pair", 0xfe59: "Nordic DFU", 0xfe78: "HP", 0xfe95: "Xiaomi MiBeacon", 0xfe9f: "Google",
  0xfeaa: "Eddystone", 0xfeec: "Tile", 0xfeed: "Tile", 0xfef3: "Google", 0xfef5: "Dialog", 0xfffa: "Remote ID",
};

const APPLE: Record<number, string> = {
  0x02: "iBeacon", 0x03: "AirPrint", 0x05: "AirDrop", 0x06: "HomeKit",
  get 0x07() { return tr("headphone pairing"); },
  0x08: "Hey Siri",
  get 0x09() { return tr("AirPlay target"); },
  get 0x0a() { return tr("AirPlay source"); },
  0x0b: "Magic Switch", 0x0c: "Handoff",
  get 0x0d() { return tr("tethering target"); },
  0x0e: "hotspot", 0x0f: "Nearby Action", 0x10: "Nearby Info", 0x12: "Find My",
};

const AIRPODS: Record<number, string> = {
  0x0220: "AirPods", 0x0f20: "AirPods 2", 0x1320: "AirPods 3", 0x0e20: "AirPods Pro", 0x1420: "AirPods Pro 2",
  0x2420: "AirPods Pro 2 USB-C", 0x0a20: "AirPods Max", 0x0320: "Powerbeats3", 0x0b20: "Powerbeats Pro",
  0x0c20: "Beats Solo Pro", 0x0520: "BeatsX", 0x0620: "Beats Solo3", 0x0920: "Beats Studio3", 0x1020: "Beats Flex",
  0x1120: "Beats Studio Buds", 0x1220: "Beats Fit Pro",
};

const NEARBY_ACTION: Record<number, string> = {
  get 0x01() { return tr("Apple TV setup"); },
  get 0x05() { return tr("watch setup"); },
  get 0x06() { return tr("Apple TV pairing"); },
  get 0x08() { return tr("Wi-Fi password sharing"); },
  get 0x09() { return tr("iPhone setup"); },
  get 0x0b() { return tr("speaker setup"); },
};

const MS_CDP: Record<number, string> = {
  1: "Xbox One", 6: "iPhone", 7: "iPad", 8: "Android",
  get 9() { return tr("Windows (desktop)"); },
  11: "Windows Phone", 12: "Linux", 13: "Windows IoT", 14: "Surface Hub", 15: "Windows (laptop)", 16: "Windows (tablet)",
};

const APPEARANCE: Record<number, string> = {
  get 1() { return tr("phone"); },
  get 2() { return tr("computer"); },
  get 3() { return tr("watch"); },
  get 4() { return tr("clock"); },
  get 5() { return tr("display"); },
  get 6() { return tr("remote control"); },
  get 7() { return tr("glasses"); },
  get 8() { return tr("tag"); },
  get 9() { return tr("keyring"); },
  get 10() { return tr("media player"); },
  get 12() { return tr("thermometer"); },
  get 13() { return tr("heart rate monitor"); },
  get 15() { return tr("keyboard, mouse or gamepad"); },
  get 17() { return tr("pedometer"); },
  get 18() { return tr("cycling sensor"); },
  get 37() { return tr("headphones or speaker"); },
};

const findMyKind = (k: number): string | undefined =>
  [tr("Apple device"), "AirTag", tr("Find My accessory"), "AirPods"][k];

const EDDYSTONE: Record<number, string> = {
  0x00: "UID", 0x10: "URL", 0x20: "TLM", 0x30: "EID", 0x40: "Google Find Hub",
  get 0x41() { return tr("Google Find Hub, tracking alert"); },
};

export const BLE_CATEGORIES: Record<string, string> = {
  get drone() { return tr("Drone"); },
  broadcast: "Auracast",
  get scanner() { return tr("Device scanner"); },
  get apple_headphones() { return tr("Apple or Beats headphones"); },
  get airplay_receiver() { return tr("AirPlay receiver"); },
  apple_watch: "Apple Watch",
  get apple_device() { return tr("iPhone, iPad or Mac"); },
  find_my: "Find My",
  get apple_other() { return tr("Apple hardware"); },
  get ms_cdp() { return tr("Windows or Xbox"); },
  get swift_pair() { return tr("Windows accessory"); },
  get tv() { return tr("TV set"); },
  get watch() { return tr("Watch or fitness band"); },
  get headphones() { return tr("Headphones or speaker"); },
  google_find_hub: "Google Find Hub",
  get tag() { return tr("Tag or keyring"); },
  get sensor() { return tr("Sensor"); },
  get fast_pair() { return tr("Fast Pair accessory"); },
  get google_android() { return tr("Android phone"); },
  samsung: "Samsung",
  get exposure_notification() { return tr("Exposure notifications"); },
  xiaomi: "Xiaomi",
  get tile() { return tr("Tile tag"); },
  get other() { return tr("Other"); },
};

const ADDRESS_KINDS: Record<string, string> = {
  get public() { return tr("public address"); },
  get static() { return tr("static random address"); },
  get rpa() { return tr("rotating private address"); },
  get nrpa() { return tr("one-time address"); },
  get random() { return tr("random address"); },
  get none() { return tr("no address"); },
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
  if (d.drone) out.push(droneName(d.drone));
  if (d.broadcast) out.push(...broadcastFacts(d.broadcast));
  if (d.long_range) out.push(tr("long range"));
  if (d.sensor) {
    // a door, a lock or a meter tells whether somebody is at home
    out.push(...readingsText(d.sensor.readings.filter((r) => SHOW_ALL_READINGS || !tellsOfHome(r.what))));
    if (d.sensor.encrypted) out.push(tr("readings encrypted"));
  }
  for (const n of d.names) out.push(tr("name “{name}”", { name: n }));
  for (const c of d.companies) if (c !== 0x004c || !d.apple.length) out.push(COMPANIES[c] ?? tr("manufacturer {id}", { id: hex(c, 4) }));
  for (const t of d.apple) {
    if (t === 0x07 && d.apple_model !== null) out.push(AIRPODS[d.apple_model] ?? tr("headphones, model {model}", { model: hex(d.apple_model, 4) }));
    else if (t === 0x0f && d.nearby_action !== null) out.push(NEARBY_ACTION[d.nearby_action] ?? `Nearby Action ${hex(d.nearby_action, 2)}`);
    else if (t === 0x09 && d.airplay_ip) out.push(tr("AirPlay at {ip}", { ip: d.airplay_ip.join(".") }));
    else if (t === 0x12) {
      const kind = d.find_my_kind !== null ? findMyKind(d.find_my_kind) : undefined;
      out.push(
        d.find_my !== "away"
          ? tr("Find My, near owner")
          : kind !== undefined
            ? tr("Find My, away from owner ({kind}?)", { kind })
            : tr("Find My, away from owner"),
      );
    }
    else if (t === 0x02 && d.ibeacon) out.push(`iBeacon ${d.ibeacon[0]}…, major ${d.ibeacon[1]}, minor ${d.ibeacon[2]}`);
    else out.push(APPLE[t] ?? tr("Apple, type {type}", { type: hex(t, 2) }));
  }
  if (d.ms_cdp !== null) out.push(MS_CDP[d.ms_cdp] ?? `Microsoft CDP ${d.ms_cdp}`);
  if (d.swift_pair) out.push("Swift Pair");
  if (d.fast_pair !== null) out.push(d.fast_pair ? `Fast Pair, model ${hex(d.fast_pair, 6)}` : tr("Fast Pair, paired"));
  if (d.eddystone !== null) {
    const frame = EDDYSTONE[d.eddystone];
    out.push(frame !== undefined ? `Eddystone ${frame}` : tr("Eddystone frame {id}", { id: hex(d.eddystone, 2) }));
  }
  if (d.appearance !== null) out.push(APPEARANCE[d.appearance >> 6] ?? tr("appearance {id}", { id: hex(d.appearance, 4) }));
  for (const u of new Set([...d.uuids, ...d.service_data])) if (u !== 0xfe2c && u !== 0xfeaa) out.push(UUID16[u] ?? tr("service {id}", { id: hex(u, 4) }));
  if (d.tx_power !== null) out.push(tr("transmit power {power} dBm", { power: d.tx_power }));
  return out;
}
