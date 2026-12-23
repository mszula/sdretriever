//! What a Z-Wave device says of itself in a frame that is not encrypted (the command classes of the Z-Wave Alliance's
//! public application specification): its sensors, its meter, its switch, its lock, its battery. Newer devices wrap
//! this in Security 0 or 2, whose keys belong to the network, and then there is nothing to read. Compared with zwave-js,
//! the open implementation that most home automation uses; the code is our own.
//!
//! Only reports are read, where the sender tells its own state. What somebody asks a device to do is not: the device
//! reports it when it is done.

use crate::reading::{Reading, put, scaled};

const REPORT: u8 = 3;

/// A number under an octet with its decimal places, unit and size: the value and the unit.
fn number(b: &[u8]) -> Option<(f64, u8)> {
    let how = *b.first()?;
    let n = (how & 7) as usize;
    let v = b.get(1..1 + n).filter(|_| matches!(n, 1 | 2 | 4))?;
    let raw = v.iter().fold(if v[0] >> 7 == 1 { -1i64 } else { 0 }, |s, &o| s << 8 | o as i64);
    Some((scaled(raw, 10f64.powi(-((how >> 5) as i32))), how >> 3 & 3))
}

fn celsius(v: f64, unit: u8) -> Option<f64> {
    match unit {
        0 => Some(v),
        1 => Some(((v - 32.0) * 500.0 / 9.0).round() / 100.0),
        _ => None,
    }
}

/// Multilevel Sensor's kinds that have a name here, in the unit that goes with it.
fn sensor(kind: u8, v: f64, unit: u8) -> Option<(&'static str, f64)> {
    Some(match (kind, unit) {
        (0x01, _) => ("temperature_C", celsius(v, unit)?),
        (0x03, 1) => ("light_lux", v),
        (0x04, 0) => ("power_W", v),
        (0x05, 0) => ("humidity", v),
        (0x06, 0) => ("wind_avg_m_s", v),
        (0x07, 0) => ("wind_dir_deg", v),
        (0x08 | 0x09, 0) => ("pressure_hPa", scaled((v * 1000.0).round() as i64, 0.01)),
        (0x0B, _) => ("dewpoint_C", celsius(v, unit)?),
        (0x0C, 0) => ("rain_rate_mm_h", v),
        (0x0F, 0) => ("voltage_V", v),
        (0x0F, 1) => ("voltage_V", v / 1000.0),
        (0x10, 0) => ("current_A", v),
        (0x10, 1) => ("current_A", v / 1000.0),
        (0x11, 0) => ("co2_ppm", v),
        (0x1B, 0) => ("uvi", v),
        (0x1F | 0x29, 0) => ("moisture", v),
        _ => return None,
    })
}

/// The readings in a frame's payload.
pub fn said(p: &[u8]) -> Vec<Reading> {
    let mut out = Vec::new();
    read(p, 0, &mut out);
    out
}

fn read(p: &[u8], depth: u8, out: &mut Vec<Reading>) {
    let on = |v: u8| (v != 0) as u8 as f64;
    match *p {
        // wrappings: an endpoint of the device, delivery that is confirmed, a CRC of its own
        [0x60, 0x0D, _, _, ref inner @ ..] | [0x60, 0x06, _, ref inner @ ..] | [0x6C, 0x01, _, _, ref inner @ ..] | [0x56, 0x01, ref inner @ ..] if depth < 3 => {
            read(inner, depth + 1, out)
        }
        // several in one frame, each after its length
        [0x8F, 0x01, count, ref all @ ..] if depth < 3 => {
            let mut rest = all;
            for _ in 0..count {
                let Some((one, next)) = rest.split_first().and_then(|(&n, r)| r.split_at_checked(n as usize)) else { break };
                read(one, depth + 1, out);
                rest = next;
            }
        }
        // 254 is a state the device doesn't know
        [0x20 | 0x25 | 0x26, REPORT, 0xFE, ..] => {}
        [0x20 | 0x25, REPORT, v, ..] => put(out, "on", on(v)),
        // 99 is all of it, and older devices say 255
        [0x26, REPORT, v @ (0..=99 | 0xFF), ..] => put(out, "level", v.min(99) as f64),
        [0x30, REPORT, v, ref kind @ ..] => {
            let what = match kind.first() {
                None => "on",
                Some(0x02) => "smoke",
                Some(0x03) => "co_alarm",
                Some(0x06) => "leak",
                Some(0x08) => "tamper",
                Some(0x0A | 0x0B) => "open",
                Some(0x0C) => "motion",
                _ => return,
            };
            put(out, what, on(v));
        }
        [0x31, 0x05, kind, ref v @ ..] => {
            if let Some((what, v)) = number(v).and_then(|(v, unit)| sensor(kind, v, unit)) {
                put(out, what, v);
            }
        }
        [0x32, 0x02, kind, ref v @ ..] => {
            // the unit's highest bit is in the first octet; energy given back is no reading of what was used
            let Some((v, unit)) = number(v).filter(|_| kind >> 5 & 3 != 2) else { return };
            let what = match (kind & 31, unit | kind >> 7 << 2) {
                (1, 0) => "energy_kWh",
                (1, 2) => "power_W",
                (1, 4) => "voltage_V",
                (1, 5) => "current_A",
                // heat and cold
                (4 | 5, 0) => "energy_kWh",
                (2, 0) => "gas_m3",
                (3, 0) => "volume_m3",
                _ => return,
            };
            put(out, what, v);
        }
        [0x43, REPORT, _, ref v @ ..] => {
            if let Some(c) = number(v).and_then(|(v, unit)| celsius(v, unit)) {
                put(out, "target_temperature_C", c);
            }
        }
        // open to one side or for a while is open
        [0x62, REPORT, mode, ..] if mode != 0xFE => put(out, "unlocked", (mode != 0xFF) as u8 as f64),
        [0x71, 0x05, _, _, _, _, kind, event, ref more @ ..] => {
            // an event that ended says which in its parameter
            let (event, v) = if event == 0 { (more.get(1).copied().unwrap_or(0), 0.0) } else { (event, 1.0) };
            match (kind, event) {
                (1, 0..=2) => put(out, "smoke", v),
                (2, 0..=2) => put(out, "co_alarm", v),
                (5, 0..=2) => put(out, "leak", v),
                // by hand, by radio, by the keypad, by itself, with somebody's code
                (6, 1 | 3 | 5 | 9 | 0x21) if v == 1.0 => put(out, "unlocked", 0.0),
                (6, 2 | 4 | 6 | 0x22) if v == 1.0 => put(out, "unlocked", 1.0),
                (6, 0x16) => put(out, "open", v),
                (6, 0x17) if v == 1.0 => put(out, "open", 0.0),
                (7, 3 | 9) => put(out, "tamper", v),
                (7, 7 | 8) => put(out, "motion", v),
                (7, 0) => put(out, "motion", 0.0),
                (0x12, 0..=4) => put(out, "gas_alarm", v),
                _ => {}
            }
        }
        [0x80, REPORT, 0xFF, ..] => put(out, "battery_low", 1.0),
        [0x80, REPORT, v @ 0..=100, ..] => put(out, "battery", v as f64),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_of_every_kind() {
        for (p, want) in [
            (&[0x31, 0x05, 0x01, 0x22, 0x00, 0xEB][..], Some(("temperature_C", 23.5))),
            (&[0x31, 0x05, 0x01, 0x22, 0xFF, 0x9C], Some(("temperature_C", -10.0))),
            // 72.5 °F, 98.4 kPa
            (&[0x31, 0x05, 0x01, 0x2A, 0x02, 0xD5], Some(("temperature_C", 22.5))),
            (&[0x31, 0x05, 0x09, 0x22, 0x03, 0xD8], Some(("pressure_hPa", 984.0))),
            (&[0x31, 0x05, 0x05, 0x01, 0x2F], Some(("humidity", 47.0))),
            (&[0x31, 0x05, 0x03, 0x0A, 0x01, 0x2C], Some(("light_lux", 300.0))),
            // light in per cent has no name here
            (&[0x31, 0x05, 0x03, 0x01, 0x2C], None),
            (&[0x32, 0x02, 0x21, 0x44, 0x00, 0x00, 0x1A, 0x2B], Some(("energy_kWh", 66.99))),
            (&[0x32, 0x02, 0x21, 0x32, 0x00, 0x7B], Some(("power_W", 12.3))),
            (&[0x32, 0x02, 0xA1, 0x22, 0x09, 0x01], Some(("voltage_V", 230.5))),
            (&[0x32, 0x02, 0x41, 0x44, 0x00, 0x00, 0x1A, 0x2B], None),
            (&[0x32, 0x02, 0x24, 0x44, 0x00, 0x00, 0x1A, 0x2B], Some(("energy_kWh", 66.99))),
            // 2950 mV, 45 mA
            (&[0x31, 0x05, 0x0F, 0x0A, 0x0B, 0x86], Some(("voltage_V", 2.95))),
            (&[0x31, 0x05, 0x10, 0x09, 0x2D], Some(("current_A", 0.045))),
            (&[0x25, 0x03, 0xFF], Some(("on", 1.0))),
            (&[0x25, 0x03, 0xFE], None),
            (&[0x26, 0x03, 0x2D], Some(("level", 45.0))),
            (&[0x26, 0x03, 0xFF], Some(("level", 99.0))),
            (&[0x26, 0x03, 0xFE], None),
            (&[0x30, 0x03, 0xFF, 0x0A], Some(("open", 1.0))),
            (&[0x62, 0x03, 0xFF, 0x00, 0x02], Some(("unlocked", 0.0))),
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 7, 8, 0], Some(("motion", 1.0))),
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 7, 0, 1, 8], Some(("motion", 0.0))),
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 6, 0x16, 0], Some(("open", 1.0))),
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 6, 0x22, 0], Some(("unlocked", 1.0))),
            // that a lock was locked by hand is over: it says nothing of the lock
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 6, 0, 1, 1], None),
            (&[0x71, 0x05, 0, 0, 0, 0xFF, 0x12, 2, 0], Some(("gas_alarm", 1.0))),
            (&[0x80, 0x03, 0x5C], Some(("battery", 92.0))),
            (&[0x80, 0x03, 0xFF], Some(("battery_low", 1.0))),
            (&[0x43, 0x03, 0x01, 0x22, 0x00, 0xD2], Some(("target_temperature_C", 21.0))),
            // in an endpoint, with a CRC
            (&[0x60, 0x0D, 0x02, 0x01, 0x25, 0x03, 0x00], Some(("on", 0.0))),
            (&[0x60, 0x06, 0x02, 0x25, 0x03, 0x00], Some(("on", 0.0))),
            (&[0x56, 0x01, 0x80, 0x03, 0x14, 0xAB, 0xCD], Some(("battery", 20.0))),
            // two in one, and one cut short after the first
            (&[0x8F, 0x01, 0x02, 0x03, 0x80, 0x03, 0x14, 0x03, 0x25, 0x03, 0xFF], Some(("battery", 20.0))),
            (&[0x8F, 0x01, 0x02, 0x03, 0x80, 0x03, 0x14, 0x03, 0x25], Some(("battery", 20.0))),
            // what is asked of a device, Security 0 and 2, and cut short
            (&[0x25, 0x01, 0xFF], None),
            (&[0x98, 0x81, 0x31, 0x05, 0x01, 0x22, 0x00, 0xEB], None),
            (&[0x9F, 0x03, 0x05, 0x00, 0x25, 0x03, 0xFF], None),
            (&[0x31, 0x05, 0x01, 0x22, 0x00], None),
            (&[], None),
        ] {
            let got = said(p);
            assert_eq!(got.first().map(|r| (r.what, r.value)), want, "{p:02X?}");
        }
        assert_eq!(said(&[0x8F, 0x01, 0x02, 0x03, 0x80, 0x03, 0x14, 0x03, 0x25, 0x03, 0xFF]).len(), 2);
    }
}
