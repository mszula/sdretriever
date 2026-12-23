//! The records of an M-Bus telegram (EN 13757-3), the same on the wire and on the air: each says how long it is and
//! which reading it is of (DIF), what it measures and in what unit (VIF), then the number. Only what the meter shows
//! now is read: the first record of each kind without a tariff, a stored date, an extreme or a further qualifier
//! (one phase of three, energy fed back), because those are not the reading.

use crate::reading::{Reading, scaled};

/// How a number is written.
enum Form {
    Integer(usize),
    Real,
    /// Two digits an octet.
    Decimal(usize),
    /// An octet that says how many follow.
    Variable,
    Nothing,
}

fn form(dif: u8) -> Form {
    match dif & 15 {
        n @ 1..=4 => Form::Integer(n as usize),
        5 => Form::Real,
        6 => Form::Integer(6),
        7 => Form::Integer(8),
        n @ 9..=12 => Form::Decimal(n as usize - 8),
        13 => Form::Variable,
        14 => Form::Decimal(6),
        _ => Form::Nothing,
    }
}

/// What the unit's code stands for: the reading and the power of ten of one step. `table`: 0 the main one, 0xFB and
/// 0xFD the extensions.
fn unit(table: u8, code: u8) -> Option<(&'static str, i32)> {
    let (n3, n2, n4) = ((code & 7) as i32, (code & 3) as i32, (code & 15) as i32);
    Some(match (table, code) {
        (0, 0x00..=0x07) => ("energy_kWh", n3 - 6),
        (0, 0x08..=0x0F) => ("energy_GJ", n3 - 9),
        (0, 0x10..=0x17) => ("volume_m3", n3 - 6),
        (0, 0x28..=0x2F) => ("power_W", n3 - 3),
        (0, 0x38..=0x3F) => ("flow_m3_h", n3 - 6),
        (0, 0x58..=0x5B) => ("supply_temperature_C", n2 - 3),
        (0, 0x5C..=0x5F) => ("return_temperature_C", n2 - 3),
        (0, 0x64..=0x67) => ("temperature_C", n2 - 3),
        (0, 0x6E) => ("heat_units", 0),
        (0xFB, 0x00 | 0x01) => ("energy_kWh", 2 + (code & 1) as i32),
        (0xFB, 0x08 | 0x09) => ("energy_GJ", (code & 1) as i32 - 1),
        (0xFB, 0x10 | 0x11) => ("volume_m3", 2 + (code & 1) as i32),
        (0xFB, 0x1A | 0x1B) => ("humidity", (code & 1) as i32 - 1),
        (0xFD, 0x40..=0x4F) => ("voltage_V", n4 - 9),
        (0xFD, 0x50..=0x5F) => ("current_A", n4 - 12),
        _ => return None,
    })
}

/// Digits, the lowest octet first; a 0xF at the top is a minus. None where a digit is none: the meter's "invalid".
fn decimal(b: &[u8]) -> Option<i64> {
    let mut digits: Vec<u8> = b.iter().rev().flat_map(|o| [o >> 4, o & 15]).collect();
    let minus = digits.first() == Some(&15);
    if minus {
        digits[0] = 0;
    }
    let v = digits.iter().try_fold(0i64, |v, &d| (d < 10).then_some(v * 10 + d as i64))?;
    Some(if minus { -v } else { v })
}

fn integer(b: &[u8]) -> Option<i64> {
    let v = b.iter().rev().fold(0i64, |v, &o| v << 8 | o as i64);
    let free = 64 - 8 * b.len() as u32;
    let v = v << free >> free;
    // the most negative number says "invalid"
    (v != i64::MIN >> free).then_some(v)
}

/// The readings of a telegram's records, as far as they can be followed.
pub fn readings(mut b: &[u8]) -> Vec<Reading> {
    let mut out: Vec<Reading> = Vec::new();
    while let Some(one) = record(&mut b) {
        if let Some(r) = one.filter(|r| out.iter().all(|o| o.what != r.what)) {
            out.push(r);
        }
    }
    out
}

/// Takes one record off the front: None at the end, Some(None) when it is no reading of now.
fn record(b: &mut &[u8]) -> Option<Option<Reading>> {
    let mut take = |n: usize| {
        let (a, rest) = b.split_at_checked(n)?;
        *b = rest;
        Some(a)
    };
    let dif = take(1)?[0];
    match dif {
        0x2F => return Some(None),
        // the maker's own data up to the end
        0x0F | 0x1F | 0x7F => return None,
        _ => {}
    }
    // an extreme or an error's value, or one stored
    let mut now = dif & 0x70 == 0;
    let mut more = dif >> 7 == 1;
    while more {
        let e = take(1)?[0];
        now &= e & 0x7F == 0;
        more = e >> 7 == 1;
    }
    let vif = take(1)?[0];
    let (table, mut code) = match vif {
        0xFB | 0xFD => (vif, take(1)?[0]),
        _ => (0, vif),
    };
    let mut more = code >> 7 == 1;
    let known = if more { None } else { unit(table, code) };
    // a unit in letters comes before its further qualifiers
    if table == 0 && vif & 0x7F == 0x7C {
        let n = take(1)?[0] as usize;
        take(n)?;
    }
    while more {
        code = take(1)?[0];
        more = code >> 7 == 1;
    }
    let raw = match form(dif) {
        Form::Integer(n) => integer(take(n)?),
        Form::Decimal(n) => decimal(take(n)?),
        Form::Real => {
            let v = f32::from_le_bytes(take(4)?.try_into().ok()?) as f64;
            let r = known.filter(|_| now && v.is_finite()).map(|(what, ten)| Reading { what, value: v * 10f64.powi(ten) });
            return Some(r);
        }
        Form::Variable => {
            let n = take(1)?[0];
            take(match n {
                0..=0xBF => n as usize,
                0xC0..=0xEF => (n & 15) as usize,
                _ => return None,
            })?;
            None
        }
        Form::Nothing => None,
    };
    Some(raw.zip(known).filter(|_| now).map(|(v, (what, ten))| Reading { what, value: scaled(v, 10f64.powi(ten)) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(hex: &str) -> Vec<(&'static str, f64)> {
        let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        readings(&b).iter().map(|r| (r.what, r.value)).collect()
    }

    /// The records of telegrams that wmbusmeters tests itself with, and what it reads there.
    #[test]
    fn real_meters() {
        // water: Elster, Diehl, and one with a list of monthly values behind it
        assert_eq!(told("2F2F0C12495849004C12557545000FB10445007022C50BFFFFFFFF0000FFF000"), [("volume_m3", 49.5849)]);
        assert_eq!(told("2F2F04130347030002FD1700002F2F2F"), [("volume_m3", 214.787)]);
        assert_eq!(told("0C1389490000426CE1F14C130000000082046C21298C0413010000008D04931E3A3CFE01"), [("volume_m3", 4.989)]);
        // heat: energy and the water that carried it, then fifteen months
        assert_eq!(
            told("2F2F046D25248A2B04063D1F000001FD17000415265F00004406131F0000840106901E0000C40106841E00002F2F"),
            [("energy_kWh", 7997.0), ("volume_m3", 2435.8)]
        );
        // electricity: its phases' powers carry the maker's qualifiers
        assert_eq!(told("2F2F040330F92A0004A9FF01FF24000004A9FF026A29000004A9FF03460600000DFD11063132333435362F2F"), [("energy_kWh", 2816.304)]);
        // a room sensor and a heat cost allocator
        assert_eq!(told("2F2F0A6601020AFB1A570602FD971D00002F2F2F"), [("temperature_C", 20.1), ("humidity", 65.7)]);
        assert_eq!(told("0b6e2701004b6e450100426c5f2ccb086e790000c2086c7f21326cffff046d200b7422"), [("heat_units", 127.0)]);
    }

    #[test]
    fn numbers_of_every_form() {
        assert_eq!(told("0AFD480323"), [("voltage_V", 230.3)]);
        assert_eq!(told("02651CFF"), [("temperature_C", -2.28)]);
        // a minus in decimal, invalid digits, invalid integer
        assert_eq!(told("0C2A450100F0"), [("power_W", -14.5)]);
        assert_eq!(told("0C13FFFFFF0F"), []);
        assert_eq!(told("026500800A590521"), [("supply_temperature_C", 21.05)]);
        // a real number, a unit in letters stepped over, and one cut short
        assert_eq!(told("055E0000A841027C036C616201000C1378563412"), [("return_temperature_C", 2.1), ("volume_m3", 12345.678)]);
        assert_eq!(told("0C137856"), []);
    }
}
