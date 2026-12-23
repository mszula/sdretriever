//! What Bluetooth LE sensors put in their advertisements for everybody: BTHome v2 (bthome.io), Xiaomi's MiBeacon and
//! the two formats of the open firmware for its thermometers (ATC, pvvx), and Ruuvi's tags (formats 3 and 5). An
//! encrypted one, with a key of its own that nobody published, is only named as such.
//!
//! The names of readings are those of reading.rs; a state (door, motion) is 1 or 0.

use serde::Serialize;

use crate::reading::{Reading, put, scaled};

pub const BTHOME: u16 = 0xFCD2;
pub const MIBEACON: u16 = 0xFE95;
/// Environmental Sensing: the open firmware's own packets go under it.
pub const ENVIRONMENT: u16 = 0x181A;
pub const RUUVI: u16 = 0x0499;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Sensor {
    /// "bthome", "mibeacon", "atc", "pvvx" or "ruuvi".
    pub format: &'static str,
    pub encrypted: bool,
    /// The latest of each kind.
    pub readings: Vec<Reading>,
}

/// BTHome's objects: identifier, what it is ("" for one that is no reading), octets, signed, the size of a step.
const OBJECTS: [(u8, &str, usize, bool, f64); 97] = [
    (0x00, "", 1, false, 1.0),
    (0x01, "battery", 1, false, 1.0),
    (0x02, "temperature_C", 2, true, 0.01),
    (0x03, "humidity", 2, false, 0.01),
    (0x04, "pressure_hPa", 3, false, 0.01),
    (0x05, "light_lux", 3, false, 0.01),
    (0x06, "mass_kg", 2, false, 0.01),
    (0x07, "", 2, false, 0.01), // the same in pounds
    (0x08, "dewpoint_C", 2, true, 0.01),
    (0x09, "count", 1, false, 1.0),
    (0x0A, "energy_kWh", 3, false, 0.001),
    (0x0B, "power_W", 3, false, 0.01),
    (0x0C, "voltage_V", 2, false, 0.001),
    (0x0D, "pm2_5_ug_m3", 2, false, 1.0),
    (0x0E, "pm10_ug_m3", 2, false, 1.0),
    (0x0F, "on", 1, false, 1.0),
    (0x10, "on", 1, false, 1.0),
    (0x11, "open", 1, false, 1.0),
    (0x12, "co2_ppm", 2, false, 1.0),
    (0x13, "tvoc_ug_m3", 2, false, 1.0),
    (0x14, "moisture", 2, false, 0.01),
    (0x15, "battery_low", 1, false, 1.0),
    (0x16, "", 1, false, 1.0), // charging
    (0x17, "co_alarm", 1, false, 1.0),
    (0x18, "", 1, false, 1.0), // cold
    (0x19, "", 1, false, 1.0), // connected
    (0x1A, "open", 1, false, 1.0),
    (0x1B, "open", 1, false, 1.0),
    (0x1C, "gas_alarm", 1, false, 1.0),
    (0x1D, "", 1, false, 1.0), // hot
    (0x1E, "", 1, false, 1.0), // light seen
    (0x1F, "unlocked", 1, false, 1.0),
    (0x20, "leak", 1, false, 1.0),
    (0x21, "motion", 1, false, 1.0),
    (0x22, "motion", 1, false, 1.0),
    (0x23, "motion", 1, false, 1.0),
    (0x24, "", 1, false, 1.0), // plugged in
    (0x25, "motion", 1, false, 1.0),
    (0x26, "problem", 1, false, 1.0),
    (0x27, "on", 1, false, 1.0),
    (0x28, "", 1, false, 1.0), // safe
    (0x29, "smoke", 1, false, 1.0),
    (0x2A, "", 1, false, 1.0), // sound
    (0x2B, "tamper", 1, false, 1.0),
    (0x2C, "", 1, false, 1.0), // vibration
    (0x2D, "open", 1, false, 1.0),
    (0x2E, "humidity", 1, false, 1.0),
    (0x2F, "moisture", 1, false, 1.0),
    (0x3A, "", 1, false, 1.0), // a button pressed
    (0x3C, "", 2, false, 1.0), // a dimmer turned
    (0x3D, "count", 2, false, 1.0),
    (0x3E, "count", 4, false, 1.0),
    (0x3F, "", 2, true, 0.1), // turned by, °
    (0x40, "distance_m", 2, false, 0.001),
    (0x41, "distance_m", 2, false, 0.1),
    (0x42, "", 3, false, 0.001), // a duration
    (0x43, "current_A", 2, false, 0.001),
    (0x44, "wind_avg_m_s", 2, false, 0.01),
    (0x45, "temperature_C", 2, true, 0.1),
    (0x46, "uvi", 1, false, 0.1),
    (0x47, "volume_l", 2, false, 0.1),
    (0x48, "volume_l", 2, false, 0.001),
    (0x49, "flow_m3_h", 2, false, 0.001),
    (0x4A, "voltage_V", 2, false, 0.1),
    (0x4B, "gas_m3", 3, false, 0.001),
    (0x4C, "gas_m3", 4, false, 0.001),
    (0x4D, "energy_kWh", 4, false, 0.001),
    (0x4E, "volume_l", 4, false, 0.001),
    (0x4F, "water_l", 4, false, 0.001),
    (0x50, "", 4, false, 1.0), // a time
    (0x51, "", 2, false, 0.001), // an acceleration
    (0x52, "", 2, false, 0.001), // a turning rate
    (0x55, "volume_l", 4, false, 0.001),
    (0x56, "conductivity_uS_cm", 2, false, 1.0),
    (0x57, "temperature_C", 1, true, 1.0),
    (0x58, "temperature_C", 1, true, 0.35),
    (0x59, "count", 1, true, 1.0),
    (0x5A, "count", 2, true, 1.0),
    (0x5B, "count", 4, true, 1.0),
    (0x5C, "power_W", 4, true, 0.01),
    (0x5D, "current_A", 2, true, 0.001),
    (0x5E, "wind_dir_deg", 2, false, 0.01),
    (0x5F, "rain_mm", 2, false, 0.1),
    (0x60, "", 1, false, 1.0), // a channel
    (0x61, "", 2, false, 1.0), // turns a minute
    (0x62, "", 4, true, 1e-6),
    (0x63, "", 4, true, 1e-6),
    (0x64, "", 1, false, 1.0), // dark, twilight, bright
    (0x65, "", 1, false, 1.0),
    (0x66, "", 2, false, 0.01), // the mains' frequency
    (0x67, "", 1, false, 1.0),
    (0xF0, "", 2, false, 1.0),
    (0xF1, "", 4, false, 1.0),
    (0xF2, "", 3, false, 1.0),
    // Lengths of their own: a command (its low five bits), a text and raw octets.
    (0x3B, "", 0, false, 0.0),
    (0x53, "", 0, false, 0.0),
    (0x54, "", 0, false, 0.0),
];

/// Up to four octets, the lowest first.
fn little(b: &[u8], signed: bool) -> i64 {
    let v = b.iter().rev().fold(0i64, |v, &o| v << 8 | o as i64);
    let bits = 8 * b.len() as u32;
    if signed && v >> (bits - 1) & 1 == 1 { v - (1 << bits) } else { v }
}

/// The service data of a BTHome device; None when it is another version or does not add up.
pub fn bthome(b: &[u8]) -> Option<Sensor> {
    let (&info, mut rest) = b.split_first()?;
    if info >> 5 != 2 {
        return None;
    }
    let mut out = Sensor { format: "bthome", encrypted: info & 1 == 1, readings: Vec::new() };
    if out.encrypted {
        return Some(out);
    }
    while let Some((&id, body)) = rest.split_first() {
        // an object of a later edition ends the reading: nobody knows its length
        let Some(&(_, what, n, signed, step)) = OBJECTS.iter().find(|o| o.0 == id) else { break };
        let n = match id {
            0x3B => 2 + (*body.first()? & 0x1F) as usize,
            0x53 | 0x54 => 1 + *body.first()? as usize,
            _ => n,
        };
        let v = body.get(..n)?;
        if !what.is_empty() {
            put(&mut out.readings, what, scaled(little(v, signed), step));
        }
        rest = &body[n..];
    }
    Some(out)
}

/// The service data of a Xiaomi device: flags, the product, a counter, then maybe its address, its abilities and one
/// object with readings.
pub fn mibeacon(b: &[u8]) -> Option<Sensor> {
    let flags = u16::from_le_bytes([*b.first()?, *b.get(1)?]);
    let mut out = Sensor { format: "mibeacon", encrypted: flags & 0x08 != 0, readings: Vec::new() };
    if out.encrypted {
        return Some(out);
    }
    let mut i = 5;
    if flags & 0x10 != 0 {
        i += 6;
    }
    if flags & 0x20 != 0 {
        // two more octets where the device tells what it can put in and out
        i += if b.get(i)? & 0x20 != 0 { 3 } else { 1 };
    }
    if flags & 0x40 == 0 {
        return Some(out);
    }
    let kind = u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]);
    let n = *b.get(i + 2)? as usize;
    let v = b.get(i + 3..i + 3 + n)?;
    let mut read = |what, at: std::ops::Range<usize>, signed, step| {
        if let Some(o) = v.get(at) {
            put(&mut out.readings, what, scaled(little(o, signed), step));
        }
    };
    match kind {
        0x1004 => read("temperature_C", 0..2, true, 0.1),
        0x1006 => read("humidity", 0..2, false, 0.1),
        0x1007 => read("light_lux", 0..3, false, 1.0),
        0x1008 => read("moisture", 0..1, false, 1.0),
        0x1009 => read("conductivity_uS_cm", 0..2, false, 1.0),
        0x100A => read("battery", 0..1, false, 1.0),
        0x100D => {
            read("temperature_C", 0..2, true, 0.1);
            read("humidity", 2..4, false, 0.1);
        }
        0x1010 => read("formaldehyde_mg_m3", 0..2, false, 0.01),
        _ => {}
    }
    Some(out)
}

/// The packets of the open firmware for Xiaomi's thermometers, under Environmental Sensing: the first one's octets go
/// high first, its successor's low first and to a hundredth. Both begin with the device's address, which has to be
/// the advertiser's (`from`, as on air), or it is somebody else's data under the same number.
pub fn open_thermometer(b: &[u8], from: &[u8]) -> Option<Sensor> {
    let big = |at: usize| i16::from_be_bytes([b[at], b[at + 1]]) as i64;
    let mut r = Vec::new();
    let format = match b.len() {
        13 if from.iter().rev().eq(&b[..6]) => {
            put(&mut r, "temperature_C", scaled(big(6), 0.1));
            put(&mut r, "humidity", b[8] as f64);
            put(&mut r, "battery", b[9] as f64);
            "atc"
        }
        15 if from == &b[..6] => {
            put(&mut r, "temperature_C", scaled(little(&b[6..8], true), 0.01));
            put(&mut r, "humidity", scaled(little(&b[8..10], false), 0.01));
            put(&mut r, "battery", b[12] as f64);
            "pvvx"
        }
        _ => return None,
    };
    Some(Sensor { format, encrypted: false, readings: r })
}

/// A RuuviTag's manufacturer data, format 5 or the older 3. What it could not measure is left out.
pub fn ruuvi(b: &[u8]) -> Option<Sensor> {
    let u = |at: usize| u16::from_be_bytes([b[at], b[at + 1]]);
    let mut r = Vec::new();
    match (*b.first()?, b.len()) {
        (5, 24..) => {
            if u(1) != 0x8000 {
                put(&mut r, "temperature_C", scaled(u(1) as i16 as i64, 0.005));
            }
            if u(3) != 0xFFFF {
                put(&mut r, "humidity", scaled(u(3) as i64, 0.0025));
            }
            if u(5) != 0xFFFF {
                put(&mut r, "pressure_hPa", scaled(u(5) as i64 + 50_000, 0.01));
            }
            if u(13) >> 5 != 0x7FF {
                put(&mut r, "battery_V", scaled((u(13) >> 5) as i64 + 1600, 0.001));
            }
        }
        (3, 14..) => {
            // a sign and whole degrees, then hundredths
            let t = (b[2] & 0x7F) as i64 * 100 + b[3] as i64;
            put(&mut r, "temperature_C", scaled(if b[2] & 0x80 != 0 { -t } else { t }, 0.01));
            put(&mut r, "humidity", b[1] as f64 / 2.0);
            put(&mut r, "pressure_hPa", scaled(u(4) as i64 + 50_000, 0.01));
            put(&mut r, "battery_V", scaled(u(12) as i64, 0.001));
        }
        _ => return None,
    }
    Some(Sensor { format: "ruuvi", encrypted: false, readings: r })
}

/// A later packet of the same device on top of what it said before: many send one reading at a time.
pub fn merge(old: Option<Sensor>, new: Sensor) -> Sensor {
    let Some(mut s) = old.filter(|o| o.format == new.format) else { return new };
    s.encrypted = new.encrypted;
    for r in new.readings {
        put(&mut s.readings, r.what, r.value);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    fn told(s: &Sensor) -> Vec<(&'static str, f64)> {
        s.readings.iter().map(|r| (r.what, r.value)).collect()
    }

    #[test]
    fn bthome_as_its_page_has_it() {
        // the full example, and single objects with the values given there
        assert_eq!(told(&bthome(&hex("4002C40903BF13")).unwrap()), [("temperature_C", 25.0), ("humidity", 50.55)]);
        for (object, want) in [
            ("0161", ("battery", 97.0)),
            ("04138A01", ("pressure_hPa", 1008.83)),
            ("05138A14", ("light_lux", 13460.67)),
            ("0A138A14", ("energy_kWh", 1346.067)),
            ("0B021B00", ("power_W", 69.14)),
            ("5C02FBFFFF", ("power_W", -12.78)),
            ("08CA06", ("dewpoint_C", 17.38)),
            ("12E204", ("co2_ppm", 1250.0)),
            ("14020C", ("moisture", 30.74)),
            ("451101", ("temperature_C", 27.3)),
            ("58EA", ("temperature_C", -7.7)),
            ("5BEA0234EA", ("count", -365_690_134.0)),
            ("4C41018A01", ("gas_m3", 25821.505)),
            ("4F87562A01", ("water_l", 19551.879)),
            ("5FA00F", ("rain_mm", 400.0)),
            ("2D01", ("open", 1.0)),
        ] {
            assert_eq!(told(&bthome(&hex(&format!("40{object}"))).unwrap()), [want], "{object}");
        }
        // a packet number, a text and a command are stepped over; an object nobody knows ends it
        assert_eq!(told(&bthome(&hex("440009530248693B0103050161FE0202CA09")).unwrap()), [("battery", 97.0)]);
        // cut short, another version, encrypted
        assert_eq!(bthome(&hex("4002C4")), None);
        assert_eq!(bthome(&hex("2002C409")), None);
        let e = bthome(&hex("41A47266C95F730011223378237214")).unwrap();
        assert!(e.encrypted && e.readings.is_empty());
        let mut ids: Vec<u8> = OBJECTS.iter().map(|o| o.0).collect();
        ids.sort();
        assert!(ids.windows(2).all(|w| w[0] != w[1]), "an object listed twice");
    }

    #[test]
    fn xiaomi_and_the_open_firmware() {
        // address made up: a thermometer's temperature and humidity in one object, then one that is encrypted
        let s = mibeacon(&hex("5020AA01DA6655443322110D1004FE004802")).unwrap();
        assert_eq!(told(&s), [("temperature_C", 25.4), ("humidity", 58.4)]);
        // abilities before the object, a plant sensor's soil
        let s = mibeacon(&hex("712098005F6655443322110D0910025E00")).unwrap();
        assert_eq!(told(&s), [("conductivity_uS_cm", 94.0)]);
        assert!(mibeacon(&hex("5858E4162C665544332211A1B2C3D4E5F6071829")).unwrap().encrypted);
        assert_eq!(mibeacon(&hex("5020AA01DA6655443322110D1004FE00")), None);

        let from = hex("665544332211");
        let atc = hex("11223344556600E9292F0A5B07");
        assert_eq!(told(&open_thermometer(&atc, &from).unwrap()), [("temperature_C", 23.3), ("humidity", 41.0), ("battery", 47.0)]);
        let pvvx = hex("66554433221138FF9A105B0A2F070F");
        assert_eq!(told(&open_thermometer(&pvvx, &from).unwrap()), [("temperature_C", -2.0), ("humidity", 42.5), ("battery", 47.0)]);
        // somebody else's data of the same length
        assert_eq!(open_thermometer(&atc, &hex("010203040506")), None);
    }

    #[test]
    fn ruuvi_tags() {
        // Ruuvi's published test vectors (the address at the end of format 5 made up)
        let s = ruuvi(&hex("0512FC5394C37C0004FFFC040CAC364200CD112233445566")).unwrap();
        assert_eq!(told(&s), [("temperature_C", 24.3), ("humidity", 53.49), ("pressure_hPa", 1000.44), ("battery_V", 2.977)]);
        // what it cannot measure
        let s = ruuvi(&hex("058000FFFFFFFF800080008000FFFFFFFFFF112233445566")).unwrap();
        assert!(s.readings.is_empty(), "{s:?}");
        let s = ruuvi(&hex("03291A1ECE1EFC18F94202CA0B53")).unwrap();
        assert_eq!(told(&s), [("temperature_C", 26.3), ("humidity", 20.5), ("pressure_hPa", 1027.66), ("battery_V", 2.899)]);
    }

    #[test]
    fn one_reading_at_a_time() {
        let a = bthome(&hex("4002C409")).unwrap();
        let b = bthome(&hex("4003BF13")).unwrap();
        let c = bthome(&hex("4002CA09")).unwrap();
        let s = merge(Some(merge(Some(a), b)), c);
        assert_eq!(told(&s), [("temperature_C", 25.06), ("humidity", 50.55)]);
    }
}
