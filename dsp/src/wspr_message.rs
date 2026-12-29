//! What a WSPR transmission says, and its code: a call sign, a place and a power in 50 bits, spread over 162 by a
//! convolutional code whose register is 32 bits long. The polynomials, the order of the bits, the synchronisation and how
//! long call signs are packed are those of Joe Taylor's program, which defines the mode.
//!
//! There is no CRC. A word stands on being much nearer to what was heard than any found in noise, and on making sense.

use std::collections::HashMap;

use crate::osd::{self, Row};

pub const SYMBOLS: usize = 162;
/// Bits of a message; the 31 zeros after them empty the register.
const MESSAGE: usize = 50;
const STEPS: usize = MESSAGE + 31;
const POLYNOMIALS: [u32; 2] = [0xf2d0_5351, 0xe461_3c47];

/// The lower bit of each symbol, known beforehand.
pub const SYNC: [u8; SYMBOLS] = {
    let s = b"110000001000111000100101111000000010010100000010110011010001101000011010101010010010110001101010001000001001001110110011010001110000010100110000000110101100011000";
    let mut v = [0; SYMBOLS];
    let mut k = 0;
    while k < SYMBOLS {
        v[k] = s[k] - b'0';
        k += 1;
    }
    v
};

#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// None if only its hash is sent, and the whole was not heard.
    pub call: Option<String>,
    /// Four or six characters.
    pub locator: Option<String>,
    /// Of the transmitter, dBm.
    pub power: i32,
}

/// The place of a coded bit among the symbols.
fn places() -> impl Iterator<Item = usize> {
    (0..=255u8).map(|i| i.reverse_bits() as usize).filter(|&j| j < SYMBOLS)
}

fn coded(register: u32) -> [u8; 2] {
    POLYNOMIALS.map(|p| ((register & p).count_ones() & 1) as u8)
}

/// The symbols of 50 bits, the first the highest.
pub fn symbols(message: u64) -> [u8; SYMBOLS] {
    let mut register = 0u32;
    let bits = (0..STEPS).flat_map(|k| {
        register = register << 1 | if k < MESSAGE { (message >> (MESSAGE - 1 - k)) as u32 & 1 } else { 0 };
        coded(register)
    });
    let mut s = SYNC;
    places().zip(bits.collect::<Vec<_>>()).for_each(|(j, b)| s[j] += 2 * b);
    s
}

/// The likeliest message, and what part of all sureness speaks against it; none that has `limit` of it against. `soft` is
/// how sure the upper bit of each symbol is, positive for 0.
pub fn decode(soft: &[f32; SYMBOLS], limit: f32) -> Option<(u64, f32)> {
    let row = |k: usize| {
        let mut r = Row::default();
        r[3] = 1 << k;
        symbols(1 << k).iter().enumerate().filter(|(_, s)| **s > 1).for_each(|(j, _)| r[j / 64] |= 1 << (j % 64));
        r
    };
    osd::nearest(soft, (0..MESSAGE).map(row).collect(), 3, limit).map(|(w, far)| (w[3], far))
}

/// Bob Jenkins's `hashlittle` (lookup3, public domain), which the program takes 15 bits of.
fn hashlittle(key: &[u8], seed: u32) -> u32 {
    let start = 0xdead_beefu32.wrapping_add(key.len() as u32).wrapping_add(seed);
    let [mut a, mut b, mut c] = [start; 3];
    let word = |k: &[u8], i: usize| (0..4).fold(0u32, |w, j| w | (k.get(4 * i + j).copied().unwrap_or(0) as u32) << (8 * j));
    let mut k = key;
    while k.len() > 12 {
        a = a.wrapping_add(word(k, 0));
        b = b.wrapping_add(word(k, 1));
        c = c.wrapping_add(word(k, 2));
        for (r, t) in [4, 6, 8, 16, 19, 4].into_iter().enumerate() {
            let (x, y, z) = match r % 3 {
                0 => (&mut a, &mut c, &mut b),
                1 => (&mut b, &mut a, &mut c),
                _ => (&mut c, &mut b, &mut a),
            };
            *x = x.wrapping_sub(*y) ^ y.rotate_left(t);
            *y = y.wrapping_add(*z);
        }
        k = &k[12..];
    }
    if k.is_empty() {
        return c;
    }
    a = a.wrapping_add(word(k, 0));
    b = b.wrapping_add(word(k, 1));
    c = c.wrapping_add(word(k, 2));
    for (r, t) in [14, 11, 25, 16, 4, 14, 24].into_iter().enumerate() {
        let (x, y) = match r % 3 {
            0 => (&mut c, b),
            1 => (&mut a, c),
            _ => (&mut b, a),
        };
        *x = (*x ^ y).wrapping_sub(y.rotate_left(t));
    }
    c
}

fn hash(call: &str) -> u16 {
    (hashlittle(call.as_bytes(), 146) & 0x7fff) as u16
}

/// Call signs by their hash, for the messages that have only that.
#[derive(Default)]
pub struct Calls(HashMap<u16, String>);

const DIGITS: &[u8; 37] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ ";

fn unpack(mut n: u32) -> Option<[u8; 6]> {
    let mut c = [b' '; 6];
    for (k, d) in c.iter_mut().enumerate().rev() {
        let (base, from) = [(37, 0), (36, 0), (10, 0), (27, 10), (27, 10), (27, 10)][k];
        *d = DIGITS[(n % base) as usize + from];
        n /= base;
    }
    (n == 0).then_some(c)
}

/// A usual call sign.
fn call(n: u32) -> Option<String> {
    let c = unpack(n)?;
    let s = std::str::from_utf8(&c).ok()?.trim();
    let letters = c[..2].iter().any(|c| c.is_ascii_alphabetic());
    (!s.contains(' ') && s.len() > 2 && letters && !s.starts_with('Q')).then(|| s.to_string())
}

/// Powers that are sent end with 0, 3 or 7.
fn usual_power(dbm: i32) -> bool {
    (0..=60).contains(&dbm) && matches!(dbm % 10, 0 | 3 | 7)
}

pub fn read(message: u64, calls: &mut Calls) -> Option<Report> {
    let (n, m) = ((message >> 22) as u32, message as u32 & 0x3f_ffff);
    let (place, kind) = (m >> 7, (m & 127) as i32 - 64);
    if kind < 0 {
        // six characters of a locator, the first at the end, and a hash of who it is
        let c = unpack(n)?;
        let l = [c[5], c[0], c[1], c[2], c[3], c[4]];
        let good = l[..2].iter().all(|c| (b'A'..=b'R').contains(c)) && l[2..4].iter().all(u8::is_ascii_digit) && l[4..].iter().all(|c| (b'A'..=b'X').contains(c));
        let power = -(kind + 1);
        return (good && usual_power(power)).then(|| Report {
            call: calls.0.get(&(place as u16)).cloned(),
            locator: Some(String::from_utf8_lossy(&l).to_string()),
            power,
        });
    }
    let own = call(n)?;
    if usual_power(kind) {
        let (a, b) = (place / 180, place % 180);
        if place >= 32_400 || a > 179 {
            return None;
        }
        let a = 179 - a;
        let l = [b'A' + (a / 10) as u8, b'A' + (b / 10) as u8, b'0' + (a % 10) as u8, b'0' + (b % 10) as u8];
        calls.0.insert(hash(&own), own.clone());
        return Some(Report { call: Some(own), locator: Some(String::from_utf8_lossy(&l).to_string()), power: kind });
    }
    // something before or after the call sign instead of the place, and the last digit of the power says it
    let over = [0, 1, 2, 0, 1, 2, 0, 0, 1, 2][kind as usize % 10];
    if over == 0 || !usual_power(kind - over) {
        return None;
    }
    let extra = place + 32_768 * (over as u32 - 1);
    let whole = match extra {
        0..50_653 => {
            let c = [extra / 1369, extra / 37 % 37, extra % 37].map(|d| DIGITS[d as usize]);
            let prefix = std::str::from_utf8(&c).ok()?.trim_start();
            if prefix.is_empty() || prefix.contains(' ') {
                return None;
            }
            format!("{prefix}/{own}")
        }
        60_000..60_036 => format!("{own}/{}", DIGITS[extra as usize - 60_000] as char),
        60_036..60_126 => format!("{own}/{}", extra - 60_026),
        _ => return None,
    };
    calls.0.insert(hash(&whole), whole.clone());
    Some(Report { call: Some(whole), locator: None, power: kind - over })
}

fn pack(c: &[u8; 6]) -> Option<u32> {
    let bases = [(37, 0), (36, 0), (10, 0), (27, 10), (27, 10), (27, 10)];
    c.iter().zip(bases).try_fold(0u32, |n, (c, (base, from))| {
        let d = DIGITS.iter().position(|d| d == c)?.checked_sub(from)?;
        (d < base).then_some(n * base as u32 + d as u32)
    })
}

fn pack_call(call: &str) -> Option<u32> {
    let b = call.as_bytes();
    let s = if b.get(2)?.is_ascii_digit() { format!("{call:<6}") } else { format!(" {call:<5}") };
    pack(s.as_bytes().try_into().ok()?)
}

/// The bits of `call place power`, for the demo and tests: `K1ABC FN42 37`; `PJ4/K1ABC 37`; `<PJ4/K1ABC> FK52UD 37`.
pub fn write(text: &str) -> Option<u64> {
    let words: Vec<&str> = text.split(' ').collect();
    let power: i32 = words.last()?.parse().ok()?;
    let (n, place, kind) = match &words[..] {
        [who, l, _] if who.starts_with('<') => {
            let l = l.as_bytes();
            let turned: [u8; 6] = [l[1], l[2], l[3], l[4], l[5], l[0]];
            (pack(&turned)?, hash(who.trim_matches(['<', '>'])) as u32, -(power + 1))
        }
        [call, l, _] => {
            let l = l.as_bytes();
            let (a, b) = ((l[0] - b'A') as u32 * 10 + (l[2] - b'0') as u32, (l[1] - b'A') as u32 * 10 + (l[3] - b'0') as u32);
            (pack_call(call)?, (179 - a) * 180 + b, power)
        }
        [call, _] => {
            let (a, b) = call.split_once('/')?;
            let digit = |c: u8| DIGITS.iter().position(|&d| d == c).map(|d| d as u32);
            let (own, extra) = match b.len() {
                1 => (a, 60_000 + digit(b.as_bytes()[0])?),
                2 => (a, 60_026 + b.parse::<u32>().ok()?),
                _ => (b, format!("{a:>3}").bytes().try_fold(0, |n, c| Some(n * 37 + digit(c)?))?),
            };
            (pack_call(own)?, extra % 32_768, power + 1 + (extra / 32_768) as i32)
        }
        _ => return None,
    };
    Some((n as u64) << 22 | (place as u64) << 7 | (kind + 64) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_the_published_one() {
        // the examples of lookup3.c
        assert_eq!(hashlittle(b"", 0), 0xdead_beef);
        assert_eq!(hashlittle(b"", 0xdead_beef), 0xbd5b_7dde);
        assert_eq!(hashlittle(b"Four score and seven years ago", 0), 0x1777_0551);
        assert_eq!(hashlittle(b"Four score and seven years ago", 1), 0xcd62_8161);
    }

    #[test]
    fn messages_there_and_back() {
        let mut calls = Calls::default();
        let mut back = |text: &str| read(write(text).unwrap(), &mut calls).unwrap();
        let of = |call: &str, l: Option<&str>, power| Report { call: Some(call.into()), locator: l.map(str::to_string), power };
        // the example of the program that shows how it is coded: F7 0C 23 8B 0D 19 40
        assert_eq!(write("K1ABC FN42 37").unwrap(), 0xf7_0c23_8b0d_1940 >> 6);
        assert_eq!(back("K1ABC FN42 37"), of("K1ABC", Some("FN42"), 37));
        assert_eq!(back("SP9XYZ JO90 0"), of("SP9XYZ", Some("JO90"), 0));
        assert_eq!(back("<PJ4/K1ABC> FK52UD 37"), Report { call: None, locator: Some("FK52UD".into()), power: 37 });
        for call in ["PJ4/K1ABC", "F/G0XYZ", "ZB2/G0XYZ", "K1ABC/P", "K1ABC/7", "K1ABC/37"] {
            assert_eq!(back(&format!("{call} 23")), of(call, None, 23));
        }
        assert_eq!(back("<PJ4/K1ABC> FK52UD 37"), of("PJ4/K1ABC", Some("FK52UD"), 37));
    }

    #[test]
    fn the_code_mends_what_noise_breaks() {
        let message = write("K1ABC FN42 37").unwrap();
        let s = symbols(message);
        assert!(s.iter().zip(SYNC).all(|(s, y)| s & 1 == y));
        let mut soft = s.map(|s| if s > 1 { -1.0 } else { 1.0f32 });
        assert_eq!(decode(&soft, 0.3), Some((message, 0.0)));
        // one in six the other way round, less sure
        soft.iter_mut().step_by(6).for_each(|v| *v *= -0.7);
        let (m, against) = decode(&soft, 0.3).unwrap();
        assert_eq!(m, message);
        assert!(against > 0.1 && against < 0.14, "{against}");
    }
}
