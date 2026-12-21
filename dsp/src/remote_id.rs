//! Remote ID: the number plate drones broadcast over Bluetooth LE and Wi-Fi beacons (ASTM F3411, EN 4709-002; the
//! layout follows opendroneid-core-c). Messages of 25 octets: which drone it is, where it flies and how, and several
//! at once in a pack. Read here: the drone's identity, type, status and flight. Where its operator stands, the
//! operator's registration and the free text are somebody's private matter and stay unread.
//!
//! Not heard: Wi-Fi NAN and Bluetooth's long range, the other two ways the standard allows.

use serde::Serialize;

/// Open Drone ID's application code, after Bluetooth's service UUID 0xFFFA and in the Wi-Fi vendor element.
const APP_CODE: u8 = 0x0D;
pub const BLE_UUID: u16 = 0xFFFA;
/// ASD-STAN's identifier in a Wi-Fi vendor element.
const WIFI_OUI: [u8; 3] = [0xFA, 0x0B, 0xBC];
const MESSAGE: usize = 25;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Drone {
    pub id: Option<String>,
    /// What the ID is: "serial" (ANSI/CTA-2063-A), "registration", "utm" or "session".
    pub id_kind: Option<&'static str>,
    /// Aircraft type by the standard's number: 1 aeroplane, 2 helicopter or multirotor…, 0 not said.
    pub kind: u8,
    /// "ground", "airborne", "emergency" or "failure" (of the Remote ID itself).
    pub status: Option<&'static str>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Above the WGS-84 ellipsoid.
    pub altitude_m: Option<f32>,
    pub height_m: Option<f32>,
    /// What the height counts from: "takeoff" or "ground".
    pub height_over: Option<&'static str>,
    pub speed_ms: Option<f32>,
    pub climb_ms: Option<f32>,
    pub heading_deg: Option<f32>,
}

impl Drone {
    /// One message, or a pack of them; false when it is neither.
    fn read(&mut self, b: &[u8]) -> bool {
        match b.first().map(|t| t >> 4) {
            Some(0xF) if b.len() >= 3 && b[1] as usize == MESSAGE && (1..=9).contains(&b[2]) => {
                // a pack holds no packs
                b[3..].chunks_exact(MESSAGE).take(b[2] as usize).filter(|m| m[0] >> 4 != 0xF).fold(false, |any, m| self.read(m) || any)
            }
            Some(0) if b.len() >= MESSAGE => {
                let kind = match b[1] >> 4 {
                    1 => "serial",
                    2 => "registration",
                    3 => "utm",
                    4 => "session",
                    _ => return true,
                };
                let raw = &b[2..22];
                let id = if matches!(kind, "serial" | "registration") {
                    String::from_utf8_lossy(raw).trim_end_matches(['\0', ' ']).to_string()
                } else {
                    raw.iter().map(|v| format!("{v:02x}")).collect::<String>().trim_end_matches("00").to_string()
                };
                // a drone may send several; the serial number is on its body
                if !id.is_empty() && id.chars().all(|c| c.is_ascii_graphic() || c == ' ') && self.id_kind != Some("serial") {
                    (self.id, self.id_kind) = (Some(id), Some(kind));
                }
                self.kind = b[1] & 15;
                true
            }
            Some(1) if b.len() >= MESSAGE => {
                let bit = |i: u8| b[1] >> i & 1 == 1;
                let i32_at = |i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as f64 * 1e-7;
                // half metres from −1000 m; zero means unknown
                let metres = |i: usize| Some(u16::from_le_bytes([b[i], b[i + 1]])).filter(|&v| v != 0).map(|v| v as f32 * 0.5 - 1000.0);
                self.status = match b[1] >> 4 {
                    1 => Some("ground"),
                    2 => Some("airborne"),
                    3 => Some("emergency"),
                    4 => Some("failure"),
                    _ => None,
                };
                self.heading_deg = Some(b[2] as f32 + if bit(1) { 180.0 } else { 0.0 }).filter(|d| *d < 360.0);
                self.speed_ms = Some(if bit(0) { b[3] as f32 * 0.75 + 63.75 } else { b[3] as f32 * 0.25 }).filter(|v| *v < 255.0);
                self.climb_ms = Some(b[4] as i8 as f32 * 0.5).filter(|v| v.abs() <= 62.0);
                let (lat, lon) = (i32_at(5), i32_at(9));
                let placed = (lat != 0.0 || lon != 0.0) && lat.abs() <= 90.0 && lon.abs() <= 180.0;
                (self.lat, self.lon) = (placed.then_some(lat), placed.then_some(lon));
                self.altitude_m = metres(15);
                self.height_m = metres(17);
                self.height_over = self.height_m.map(|_| if bit(2) { "ground" } else { "takeoff" });
                true
            }
            // authentication, the description, the operator: not read
            Some(2..=5) => b.len() >= MESSAGE,
            _ => false,
        }
    }

    /// Adds what a Bluetooth advertisement's service data says (after the UUID): the code, a counter, a message.
    pub fn from_ble(old: Option<Drone>, body: &[u8]) -> Option<Drone> {
        let mut d = old.clone().unwrap_or_default();
        match body {
            [APP_CODE, _, m @ ..] if d.read(m) => Some(d),
            _ => old,
        }
    }

    /// From a beacon's vendor element (221), its OUI included.
    pub fn from_wifi(v: &[u8]) -> Option<Drone> {
        let mut d = Drone::default();
        (v.len() > 5 && v[..3] == WIFI_OUI && v[3] == APP_CODE && d.read(&v[5..])).then_some(d)
    }
}

// ---------- messages to send, for tests and the demo ----------

pub fn basic_id(kind: u8, serial: &str) -> [u8; MESSAGE] {
    let mut m = [0u8; MESSAGE];
    (m[0], m[1]) = (0x02, 1 << 4 | kind);
    m[2..2 + serial.len()].copy_from_slice(serial.as_bytes());
    m
}

/// Airborne: at a place, `height` metres over where it took off, heading in degrees and speed in m/s.
pub fn location(lat: f64, lon: f64, height: f32, heading: f32, speed: f32) -> [u8; MESSAGE] {
    let mut m = [0u8; MESSAGE];
    (m[0], m[1]) = (0x12, 2 << 4 | if heading >= 180.0 { 2 } else { 0 });
    m[2] = (heading % 180.0) as u8;
    m[3] = (speed / 0.25) as u8;
    m[5..9].copy_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
    m[9..13].copy_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
    m[17..19].copy_from_slice(&(((height + 1000.0) * 2.0) as u16).to_le_bytes());
    m
}

/// Bluetooth's service data after the UUID.
pub fn ble_body(counter: u8, message: &[u8; MESSAGE]) -> Vec<u8> {
    [&[APP_CODE, counter], &message[..]].concat()
}

/// The Wi-Fi beacon's vendor element with a pack of messages, its number and length included.
pub fn wifi_element(counter: u8, messages: &[[u8; MESSAGE]]) -> Vec<u8> {
    let mut v = [&WIFI_OUI[..], &[APP_CODE, counter, 0xF2, MESSAGE as u8, messages.len() as u8]].concat();
    v.extend(messages.concat());
    [vec![221, v.len() as u8], v].concat()
}

/// The demo's drone, a made-up serial number under no maker's code.
pub const DEMO_SERIAL: &str = "0000DEMO0001";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drone_piece_by_piece() {
        let d = Drone::from_ble(None, &ble_body(0, &basic_id(2, DEMO_SERIAL))).expect("basic ID");
        assert_eq!((d.id.as_deref(), d.id_kind, d.kind, d.status), (Some(DEMO_SERIAL), Some("serial"), 2, None));
        let d = Drone::from_ble(Some(d), &ble_body(1, &location(10.5, -20.25, 42.5, 275.0, 7.5))).expect("location");
        assert_eq!((d.id.as_deref(), d.status), (Some(DEMO_SERIAL), Some("airborne")));
        assert_eq!((d.lat, d.lon), (Some(10.5), Some(-20.25)));
        assert_eq!((d.height_m, d.height_over, d.altitude_m), (Some(42.5), Some("takeoff"), None));
        assert_eq!((d.heading_deg, d.speed_ms, d.climb_ms), (Some(275.0), Some(7.5), Some(0.0)));
        // somebody else's service data changes nothing
        assert_eq!(Drone::from_ble(Some(d.clone()), &[0x0E, 0, 1, 2]), Some(d));
    }

    #[test]
    fn unknown_values_stay_unknown() {
        let mut m = location(0.0, 0.0, -1000.0, 0.0, 0.0);
        // direction 361, speed 255 with the multiplier, climb 63: the standard's "unknown"
        (m[1], m[2], m[3], m[4]) = (1 << 4 | 2 | 1, 181, 255, 126);
        let d = Drone::from_ble(None, &ble_body(0, &m)).unwrap();
        assert_eq!(d, Drone { status: Some("ground"), ..Drone::default() });
    }

    #[test]
    fn a_pack_leaves_the_operator_out() {
        let mut operator = [0x33u8; MESSAGE];
        operator[0] = 0x42;
        let v = wifi_element(9, &[basic_id(2, DEMO_SERIAL), location(10.5, -20.25, 42.5, 90.0, 5.0), operator]);
        let d = Drone::from_wifi(&v[2..]).expect("pack");
        assert_eq!((d.id.as_deref(), d.lat, d.heading_deg), (Some(DEMO_SERIAL), Some(10.5), Some(90.0)));
        // cut short, another maker's element, a pack of packs
        assert_eq!(Drone::from_wifi(&v[2..9]), None);
        assert_eq!(Drone::from_wifi(&[0x00, 0x50, 0xF2, 0x01, 1, 0, 0]), None);
        let nested = [&WIFI_OUI[..], &[APP_CODE, 0, 0xF2, 25, 1], &[0xF2; 25]].concat();
        assert_eq!(Drone::from_wifi(&nested), None);
    }
}
