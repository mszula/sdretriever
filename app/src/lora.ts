// LoRa transmitters as the device list, the signal card and the journal show them: Meshtastic and MeshCore nodes,
// LoRaWAN devices and gateways, radio amateurs' APRS stations, paragliders (gliders.ts has the words for these), other
// LoRa links. dsp/src/lora.rs decodes the packets; here they become device messages of the same shape rtl_433's have
// (so they share the device list, the inventory and the journal), and words.
import { symbolName, weatherText } from "./aprs.ts";
import { isAuracast } from "./auracast.ts";
import { isBtc, mergeBtc } from "./btc.ts";
import { isDrone } from "./drones.ts";
import { isElrs, mergeElrs } from "./elrs.ts";
import { FANET, fanetFields, isGlider, mergeGlider } from "./gliders.ts";
import { num, tr, trn } from "./i18n.ts";
import { compass, formatDistance, offset } from "./locate.ts";
import type { AprsWeather, IsmEvent, LoraPacket } from "./radio/protocol.ts";
import { latestText, mergeTexts } from "./texts.ts";
import { isWpan, mergeWpan } from "./zigbee.ts";
import { isZwave, mergeZwave } from "./zwave.ts";

/** The start of a packet the capture's end cut off: its CRC never came. */
export const cutShort = (p: LoraPacket, seconds: number) => p.header && p.has_crc && p.crc_ok === null && loraSpan(p)[1] > seconds;

/** Model names: the systems' own names, the same in every language (a gateway's is translated where shown). */
export const MESHTASTIC = "Meshtastic";
export const MESHCORE = "MeshCore";
export const LORAWAN = "LoRaWAN";
export const GATEWAY = "LoRaWAN gateway";
export const LORA_APRS = "LoRa APRS";
export const LORA = "LoRa";

/** One of the systems below: what flies on FANET is LoRa too, but has its own place and words. */
export const isLora = (ev: IsmEvent) => ev.lora === true && ev.model !== FANET;

/** MeshCore's messages on the public channel name their sender only in the text, so the channel is one line. */
const PUBLIC = "public";

type Point = { lat: number; lon: number };
type Place = { lat: number | null; lon: number | null };

/** A device's place, whole metres; its accuracy when it is rounded on purpose. */
const placeFields = (p: Place, accuracy: number | null = null, altitude: number | null = null): Partial<IsmEvent> =>
  p.lat === null || p.lon === null
    ? {}
    : {
        position: true,
        lat: p.lat,
        lon: p.lon,
        ...(accuracy ? { accuracy_m: Math.round(accuracy) } : {}),
        ...(altitude !== null ? { alt_m: Math.round(altitude) } : {}),
      };

/** Whether it says where it is, so that a map can show it. */
export const isPlaced = (ev: IsmEvent) => typeof ev.lat === "number" && typeof ev.lon === "number";

const hex2 = (v: number) => `0x${v.toString(16).toUpperCase().padStart(2, "0")}`;

/** Packets that say who sent them: a good CRC, or a gateway's downlink (LoRaWAN sends those without one). A
 *  packet cut off or garbled is still LoRa (the signal's class says so), but not a device of its own. */
const whole = (p: LoraPacket) => p.crc_ok === true || (p.crc_ok === null && p.inverted && p.lorawan !== null);

/** The packets of a capture or a monitor stretch as device messages. `at` adds the stretch's start (s). */
export function loraEvents(packets: LoraPacket[], centerHz: number, at = 0): IsmEvent[] {
  return packets.filter(whole).map((p) => {
    const ev: IsmEvent = {
      model: LORA,
      lora: true,
      at_s: at + p.at_s,
      freq: Math.round((centerHz + p.offset_hz) / 1e3) / 1e3,
      sf: p.sf,
      bw_khz: p.bw_hz / 1e3,
      snr: Math.round(p.snr_db * 10) / 10,
    };
    if (p.sync_word !== null) ev.sync = hex2(p.sync_word);
    const m = p.mesh;
    const w = p.lorawan;
    const c = p.core;
    const a = p.aprs;
    if (p.fanet) {
      Object.assign(ev, fanetFields(p.fanet));
    } else if (a) {
      // what the station says about itself; its messages to others stay out
      Object.assign(ev, { model: LORA_APRS, id: a.call, hops: a.hops }, placeFields(a, a.ambiguity_m, a.altitude_m));
      if (a.symbol) ev.symbol = a.symbol;
      if (a.device) ev.device = a.device;
      if (a.comment) ev.comment = a.comment;
      for (const [k, v] of Object.entries(a.weather ?? {})) if (v !== null) ev[`wx_${k}`] = v;
    } else if (c) {
      ev.model = MESHCORE;
      if (c.hops !== null) ev.hops = c.hops;
      // only adverts say who sends; the public channel's texts go in one line, and the rest of the traffic in another
      if (c.text) Object.assign(ev, { channel: PUBLIC, text: c.text });
      if (c.node) {
        Object.assign(ev, { id: c.node.id }, placeFields(c.node));
        if (c.node.name) ev.name = c.node.name;
        if (c.node.role) ev.role = c.node.role;
      }
    } else if (m) {
      Object.assign(ev, { model: MESHTASTIC, id: m.from }, placeFields(m, m.precision_m, m.altitude_m));
      if (m.hop_start > 0) ev.hops = m.hop_start - m.hop_limit;
      if (m.via_mqtt) ev.mqtt = true;
      if (m.preset) ev.channel_name = m.preset;
      else ev.private = true;
      if (m.port === 3) ev.position = true;
      if (m.text) ev.text = m.text;
      const u = m.user;
      if (u?.long_name) ev.name = u.long_name;
      if (u?.short_name) ev.short = u.short_name;
      if (u?.hw_model !== null && u?.hw_model !== undefined) ev.hw = u.hw_model;
      if (u?.role !== null && u?.role !== undefined) ev.role = u.role;
      if (m.battery !== null) ev.battery = m.battery;
      if (m.temperature !== null) ev.temperature_C = Math.round(m.temperature * 10) / 10;
      if (m.humidity !== null) ev.humidity = Math.round(m.humidity);
      if (m.pressure !== null) ev.pressure_hPa = Math.round(m.pressure);
    } else if (w && p.inverted) {
      // a gateway's downlink: the gateway transmits, addressed to a device
      Object.assign(ev, { model: GATEWAY, type: w.mtype });
      if (w.dev_addr) ev.to = w.dev_addr;
    } else if (w) {
      Object.assign(ev, { model: LORAWAN, id: w.dev_addr ?? w.dev_eui ?? undefined, type: w.mtype });
      if (w.network) ev.network = w.network;
      if (w.fcnt !== null) ev.fcnt = w.fcnt;
      if (w.port !== null) ev.port = w.port;
      if (w.join_eui) ev.join_eui = w.join_eui;
    } else {
      // something else on LoRa: told apart by its settings and sync word
      ev.id = `SF${p.sf}/${p.bw_hz / 1e3}/${ev.sync ?? "?"}`;
      if (p.header) ev.bytes = p.length;
    }
    // what was not read leaves no field, so a later message keeps an earlier one's (a node's name)
    for (const k of Object.keys(ev)) if (ev[k] === undefined) delete ev[k];
    return ev;
  });
}

/** When a packet was on the air, seconds in its capture: from the preamble (up to 16 chirps, as Meshtastic sends)
 *  to the last symbol. */
export function loraSpan(p: LoraPacket): [number, number] {
  const ts = 2 ** p.sf / p.bw_hz;
  const nibbles = Math.max(0, 2 * p.length - p.sf + 7 + (p.has_crc ? 4 : 0));
  const blocks = p.header ? Math.ceil(nibbles / (p.sf - (p.ldro ? 2 : 0))) * (4 + p.cr) : 0;
  return [p.at_s - 20.25 * ts, p.at_s + (8 + blocks) * ts];
}

/** A device's messages merge (a node names itself every few hours, its readings come in between). */
export function mergeMessage(old: IsmEvent, ev: IsmEvent): IsmEvent {
  if (isWpan(old) && isWpan(ev)) return mergeWpan(old, ev);
  if (isZwave(old) && isZwave(ev)) return mergeZwave(old, ev);
  if (isBtc(old) && isBtc(ev)) return mergeBtc(old, ev);
  if (isGlider(old) && isGlider(ev)) return mergeGlider(old, ev);
  if (isElrs(old) && isElrs(ev)) return mergeElrs(old, ev);
  if (isAuracast(ev) || isDrone(ev)) return { ...old, ...ev };
  if (!isLora(old) || !isLora(ev)) return ev;
  const kept = { ...old };
  // a new place comes with its own accuracy and altitude, or with none
  if (isPlaced(ev)) for (const k of ["accuracy_m", "alt_m"]) delete kept[k];
  return { ...kept, ...ev, ...mergeTexts(old, ev) };
}

export function loraModel(ev: IsmEvent): string {
  return ev.model === GATEWAY ? tr("LoRaWAN gateway") : ev.model;
}

/** What tells this one apart: a node's name and number, a device's address. */
export function loraIdentity(ev: IsmEvent): string {
  switch (ev.model) {
    case MESHTASTIC:
      return [ev.name ? (ev.short ? `${ev.name} (${ev.short})` : String(ev.name)) : null, ev.id].filter(Boolean).join(", ");
    case MESHCORE:
      return ev.channel === PUBLIC ? tr("public channel") : [ev.name, ev.id].filter(Boolean).join(", ");
    case LORAWAN:
      return ev.type === "join_request" ? `DevEUI ${ev.id}` : `DevAddr ${ev.id}`;
    case GATEWAY:
      return "";
    case LORA_APRS:
      return String(ev.id);
    default:
      return radio(ev);
  }
}

const radio = (ev: IsmEvent) => `SF${ev.sf}, ${num(Number(ev.bw_khz), Number(ev.bw_khz) % 1 ? 1 : 0)} kHz`;

/** Meshtastic's HardwareModel enum (mesh.proto), by number. */
const HW = (
  "UNSET TLORA_V2 TLORA_V1 TLORA_V2_1_1P6 TBEAM HELTEC_V2_0 TBEAM_V0P7 T_ECHO TLORA_V1_1P3 RAK4631 HELTEC_V2_1 " +
  "HELTEC_V1 LILYGO_TBEAM_S3_CORE RAK11200 NANO_G1 TLORA_V2_1_1P8 TLORA_T3_S3 NANO_G1_EXPLORER NANO_G2_ULTRA LORA_TYPE " +
  "WIPHONE WIO_WM1110 RAK2560 HELTEC_HRU_3601 HELTEC_WIRELESS_BRIDGE STATION_G1 RAK11310 MAKERFABS_TRACKER " +
  "MAKERFABS_RESERVED CANARYONE RP2040_LORA STATION_G2 LORA_RELAY_V1 T_ECHO_PLUS PPR GENIEBLOCKS NRF52_UNKNOWN " +
  "PORTDUINO ANDROID_SIM DIY_V1 NRF52840_PCA10059 DR_DEV M5STACK HELTEC_V3 HELTEC_WSL_V3 BETAFPV_2400_TX " +
  "BETAFPV_900_NANO_TX RPI_PICO HELTEC_WIRELESS_TRACKER HELTEC_WIRELESS_PAPER T_DECK T_WATCH_S3 PICOMPUTER_S3 " +
  "HELTEC_HT62 EBYTE_ESP32_S3 ESP32_S3_PICO CHATTER_2 HELTEC_WIRELESS_PAPER_V1_0 HELTEC_WIRELESS_TRACKER_V1_0 UNPHONE " +
  "TD_LORAC CDEBYTE_EORA_S3 TWC_MESH_V4 NRF52_PROMICRO_DIY RADIOMASTER_900_BANDIT_NANO HELTEC_CAPSULE_SENSOR_V3 " +
  "HELTEC_VISION_MASTER_T190 HELTEC_VISION_MASTER_E213 HELTEC_VISION_MASTER_E290 HELTEC_MESH_NODE_T114 " +
  "SENSECAP_INDICATOR TRACKER_T1000_E RAK3172 WIO_E5 RADIOMASTER_900_BANDIT ME25LS01_4Y10TD RP2040_FEATHER_RFM95 " +
  "M5STACK_COREBASIC M5STACK_CORE2 RPI_PICO2 M5STACK_CORES3 SEEED_XIAO_S3 MS24SF1 TLORA_C6 WISMESH_TAP ROUTASTIC " +
  "MESH_TAB MESHLINK XIAO_NRF52_KIT THINKNODE_M1 THINKNODE_M2 T_ETH_ELITE HELTEC_SENSOR_HUB MUZI_BASE " +
  "HELTEC_MESH_POCKET SEEED_SOLAR_NODE NOMADSTAR_METEOR_PRO CROWPANEL LINK_32 SEEED_WIO_TRACKER_L1 " +
  "SEEED_WIO_TRACKER_L1_EINK MUZI_R1_NEO T_DECK_PRO T_LORA_PAGER M5STACK_RESERVED WISMESH_TAG RAK3312 THINKNODE_M5 " +
  "HELTEC_MESH_SOLAR T_ECHO_LITE HELTEC_V4 M5STACK_C6L M5STACK_CARDPUTER_ADV HELTEC_WIRELESS_TRACKER_V2 T_WATCH_ULTRA " +
  "THINKNODE_M3 WISMESH_TAP_V2 RAK3401 RAK6421 THINKNODE_M4 THINKNODE_M6 MESHSTICK_1262 TBEAM_1_WATT T5_S3_EPAPER_PRO " +
  "TBEAM_BPF MINI_EPAPER_S3 TDISPLAY_S3_PRO HELTEC_MESH_NODE_T096 MESH_TRACKER_X1 THINKNODE_M7 THINKNODE_M8 " +
  "THINKNODE_M9 HELTEC_V4_R8 HELTEC_MESH_NODE_T1 STATION_G3 T_IMPULSE_PLUS T_ECHO_CARD SEEED_WIO_TRACKER_L2 " +
  "CROWPANEL_P4 HELTEC_MESH_TOWER_V2 MESHNOLOGY_W10 HELTEC_RC32 HELTEC_RC52 HELTEC_RCC6 SEEED_WIO_TRACKER_L1_PRO_1W " +
  "MESHNOLOGY_W12 MESHPAGER_X2 T_CONNECT_PRO AXIOMETA_GENESIS_MINI MAKERFABS_NOMAD_TERMINAL THINKNODE_MX NODARA " +
  "HELTEC_MESH_POCKET_V2 MESHNOLOGY_W15 M5STACK_SOLAR_NODE"
).split(" ");

/** The boards people know by another spelling than the enum's. */
const HW_NAMES: Record<string, string> = {
  TBEAM: "T-Beam",
  LILYGO_TBEAM_S3_CORE: "T-Beam S3",
  T_ECHO: "T-Echo",
  T_DECK: "T-Deck",
  T_DECK_PRO: "T-Deck Pro",
  TLORA_T3_S3: "T3-S3",
  TLORA_V2_1_1P6: "T-LoRa V2.1",
  TLORA_V2_1_1P8: "T-LoRa V2.1",
  T_WATCH_S3: "T-Watch S3",
  TRACKER_T1000_E: "SenseCAP T1000-E",
  SEEED_XIAO_S3: "XIAO ESP32-S3",
  WIO_E5: "Wio-E5",
  M5STACK: "M5Stack",
  PORTDUINO: "Linux (Portduino)",
  PRIVATE_HW: "DIY",
};

/** "Heltec V3" from HELTEC_V3: words of letters capitalised, the rest kept. */
export function hwName(n: number): string {
  const key = n === 255 ? "PRIVATE_HW" : HW[n];
  if (!key) return tr("board {n}", { n: String(n) });
  return HW_NAMES[key] ?? key.split("_").map((w) => (/^[A-Z]+$/.test(w) && w.length > 3 ? w[0] + w.slice(1).toLowerCase() : w)).join(" ");
}

/** Roles worth a word: the ones that make a node part of the mesh's infrastructure or a sensor. */
function roleName(n: number): string | null {
  switch (n) {
    case 2:
    case 3:
    case 11:
      return tr("router");
    case 4:
      return tr("repeater");
    case 5:
    case 10:
      return tr("tracker");
    case 6:
      return tr("sensor");
    default:
      return null;
  }
}

/** What a MeshCore node is, from its advert. */
function coreRole(r: string): string | null {
  switch (r) {
    case "companion":
      return tr("companion radio");
    case "repeater":
      return tr("repeater");
    case "room":
      return tr("room server");
    case "sensor":
      return tr("sensor");
    default:
      return null;
  }
}

function hopsText(hops: number): string {
  return hops === 0 ? tr("heard directly") : trn(hops, "{n} hop away", "{n} hops away");
}

const WEATHER = ["temp_c", "humidity", "pressure_hpa", "wind_dir", "wind_kmh", "gust_kmh", "rain_1h_mm"] as const;

/** The weather an APRS station sent, from its message's fields. */
const weatherOf = (ev: IsmEvent) => Object.fromEntries(WEATHER.map((k) => [k, ev[`wx_${k}`] === undefined ? null : Number(ev[`wx_${k}`])])) as AprsWeather;

/** What a LoRa APRS station is: its symbol says it best, else the software's name. */
function stationKind(ev: IsmEvent): string | null {
  const own = symbolName(ev.symbol === undefined ? null : String(ev.symbol));
  return own ?? (ev.device === "tracker" ? tr("tracker") : ev.device === "gateway" ? tr("internet gateway (I-gate)") : null);
}

function lorawanType(t: string): string | null {
  switch (t) {
    case "join_request":
      return tr("joining the network");
    case "rejoin_request":
      return tr("rejoining the network");
    case "join_accept":
      return tr("join accept");
    case "confirmed_up":
    case "confirmed_down":
      return tr("confirmed data");
    default:
      return null;
  }
}

/** Where it is from here, or only that it says so. */
function whereOf(ev: IsmEvent, home: Point | null): string | null {
  if (!isPlaced(ev) || !home) return ev.position ? tr("shares its position") : null;
  const o = offset(home, { lat: Number(ev.lat), lon: Number(ev.lon) });
  const [distance, direction] = [formatDistance(o.m), compass(o.deg)];
  return ev.accuracy_m
    ? tr("{distance} {direction} (±{accuracy})", { distance, direction, accuracy: formatDistance(Number(ev.accuracy_m)) })
    : tr("{distance} {direction} of you", { distance, direction });
}

const altitudeOf = (ev: IsmEvent) => (ev.alt_m === undefined ? null : tr("{alt} m above sea level", { alt: num(Number(ev.alt_m), 0) }));

/** The facts worth showing, one phrase each. `home`: where the receiver is, when it is known. */
export function loraFacts(ev: IsmEvent, home: Point | null = null): string[] {
  const out: (string | null)[] = [];
  switch (ev.model) {
    case MESHTASTIC: {
      // first, because a list cuts the end of a long line
      out.push(latestText(ev));
      if (ev.hw !== undefined) out.push(hwName(Number(ev.hw)));
      if (ev.role !== undefined) out.push(roleName(Number(ev.role)));
      if (ev.hops !== undefined) out.push(hopsText(Number(ev.hops)));
      if (ev.mqtt) out.push(tr("through the internet (MQTT)"));
      if (ev.battery !== undefined) out.push(Number(ev.battery) > 100 ? tr("on external power") : tr("battery {value}%", { value: num(Number(ev.battery)) }));
      if (ev.temperature_C !== undefined) out.push(tr("temperature {value} °C", { value: num(Number(ev.temperature_C), 1) }));
      if (ev.humidity !== undefined) out.push(tr("humidity {value}%", { value: num(Number(ev.humidity)) }));
      if (ev.pressure_hPa !== undefined) out.push(tr("pressure {value} hPa", { value: num(Number(ev.pressure_hPa)) }));
      out.push(whereOf(ev, home), altitudeOf(ev));
      out.push(ev.private ? tr("private channel") : ev.channel_name ? tr("public channel {name}", { name: String(ev.channel_name) }) : null);
      break;
    }
    case MESHCORE:
      if (ev.channel === PUBLIC) out.push(latestText(ev));
      else if (ev.id === undefined) out.push(tr("traffic between nodes"));
      else {
        if (ev.role !== undefined) out.push(coreRole(String(ev.role)));
        if (ev.hops !== undefined) out.push(hopsText(Number(ev.hops)));
        out.push(whereOf(ev, home));
      }
      out.push(radio(ev));
      break;
    case LORA_APRS:
      out.push(stationKind(ev));
      out.push(weatherText(weatherOf(ev)));
      if (ev.comment) out.push(String(ev.comment));
      if (ev.hops) out.push(tr("via a digipeater"));
      out.push(whereOf(ev, home), altitudeOf(ev));
      out.push(radio(ev));
      break;
    case LORAWAN:
      out.push(ev.network === "ttn" ? "The Things Network" : ev.network === "private" ? tr("private network") : null);
      out.push(lorawanType(String(ev.type)));
      if (ev.fcnt !== undefined) out.push(tr("frame {n}", { n: String(ev.fcnt) }));
      if (ev.port !== undefined) out.push(tr("port {n}", { n: String(ev.port) }));
      out.push(radio(ev));
      break;
    case GATEWAY:
      out.push(ev.to ? tr("downlink to {addr}", { addr: String(ev.to) }) : lorawanType(String(ev.type)));
      out.push(radio(ev));
      break;
    default:
      if (ev.sync) out.push(tr("sync word {word}", { word: String(ev.sync) }));
      if (ev.bytes !== undefined) out.push(trn(Number(ev.bytes), "{n} byte", "{n} bytes"));
  }
  return out.filter((s): s is string => !!s);
}
