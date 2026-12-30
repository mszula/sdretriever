//! Time signals on long waves: the stations that set radio-controlled clocks. Each keys its carrier once a second, and
//! a minute of those seconds spells the date and the time.
//!
//! - DCF77, Germany, 77.5 kHz (PTB, "DCF77 time code"): the carrier drops to 15 % for 100 or 200 ms.
//! - MSF, Britain, 60 kHz (NPL, "MSF 60 kHz time and date code", CTM001): the carrier goes off, two bits a second.
//! - JJY, Japan, 40 and 60 kHz (NICT): full power for 800, 500 or 200 ms, then a tenth.
//! - WWVB, the USA, 60 kHz (NIST SP 250-67 and "Enhanced WWVB broadcast format"): reduced power for 200, 500 or
//!   800 ms. That code has no parity, so a minute counts only with the second code, in the carrier's phase, which has.
//! - ALS162, France, 162 kHz (LNE-SYRTE, which refers to B. Dubouis, Bulletin BNM 63-64, 1986): the power stays, the
//!   phase swings by a radian there and back, once around the second for a 0 and twice for a 1.
//! - e-CzasPL, Poland, 225 kHz (GUM, "Opis ramki czasu"): the carrier of a broadcaster of long waves turns by a tenth of
//!   a circle, 50 bits a second, and a frame of two seconds has the whole time.
//! - DCF49, DCF39 and HGA22, Germany and Hungary, 129.1, 139 and 135.6 kHz: telegrams, which `efr` reads.
//!
//! BPC (China, 68.5 kHz) is left out: its operator has published no description of the code.
//!
//! A reading takes a minute heard from its first second to its last, and counts only when its parity holds, its digits
//! are digits, its weekday is that date's, and no second it uses was near the border between two values.

use std::f64::consts::TAU;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::dfm::date_of;
use crate::efr;
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::sonde::date_ms;

const DAY_S: i64 = 86_400;
/// 2000-01-01 00:00 UTC.
const Y2000_S: i64 = 946_684_800;

/// What the channels are brought down to, about, Hz.
const RATE: f64 = 1000.0;
const MIDDLE_RATE: f64 = 32_000.0;
/// How much of a channel is kept: a minute, and the second it is being cut into.
const KEPT_S: f64 = 64.0;
/// Seconds before the beat of a carrier is told from noise.
const BEAT_S: usize = 8;
/// How sure a second has to be: 1 is a clean one, 0 halfway between two values.
const SURE: f64 = 0.25;
/// How far from its shape a second may be, of the step between the two powers (root mean square).
const FITS: f64 = 0.3;
/// How much of its power a second may lack, in the same measure. Noise takes up to 0.33 where a minute is still read, and
/// a second without the station lacks more than 0.5. Power there is too much of is crackle, and doesn't count.
const LACKS: f64 = 0.4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Code {
    Dcf77,
    Msf,
    Jjy,
    Wwvb,
    Als162,
    ECzas,
}

/// Where to listen, and for which codes there.
const CHANNELS: [(f64, &[Code]); 5] = [
    (40e3, &[Code::Jjy]),
    (60e3, &[Code::Msf, Code::Wwvb, Code::Jjy]),
    (77.5e3, &[Code::Dcf77]),
    (162e3, &[Code::Als162]),
    (225e3, &[Code::ECzas]),
];

impl Code {
    pub fn id(self) -> &'static str {
        match self {
            Code::Dcf77 => "DCF77",
            Code::Msf => "MSF",
            Code::Jjy => "JJY",
            Code::Wwvb => "WWVB",
            Code::Als162 => "ALS162",
            Code::ECzas => "e-CzasPL",
        }
    }

    /// How many shapes a second has.
    fn shapes(self) -> u8 {
        if self == Code::Msf { 5 } else { 3 }
    }

    /// Whether the carrier is at full power `t` seconds into a second of `shape`. The shapes are 0, 1 and the mark, and
    /// for MSF its bits A and B (A + 2 B), and the mark.
    fn full(self, shape: u8, t: f64) -> bool {
        let off = |s: f64| !(0.0..s).contains(&t);
        match (self, shape) {
            (Code::Dcf77, 2) => true,
            (Code::Dcf77, k) => off(0.1 * (k + 1) as f64),
            (Code::Msf, 4) => off(0.5),
            (Code::Msf, k) => off(0.1) && (k & 1 == 0 || !(0.1..0.2).contains(&t)) && (k & 2 == 0 || !(0.2..0.3).contains(&t)),
            (Code::Jjy, k) => !off([0.8, 0.5, 0.2][k as usize]),
            (_, k) => off([0.2, 0.5, 0.8][k as usize]),
        }
    }

    /// When in a second the carrier is always at full power, and when it is reduced in all of them (but DCF77's last).
    fn levels(self) -> [(f64, f64); 2] {
        match self {
            Code::Dcf77 => [(0.3, 0.95), (0.03, 0.08)],
            Code::Msf => [(0.55, 0.95), (0.03, 0.08)],
            Code::Jjy => [(0.03, 0.17), (0.84, 0.96)],
            _ => [(0.84, 0.96), (0.03, 0.17)],
        }
    }
}

/// How long before a second of ALS162 its swings begin, and how long one takes, s.
const SWING_BEFORE_S: f64 = 0.05;
const SWING_S: f64 = 0.1;

/// The phase of ALS162 `t` seconds into a second, radians: up, down through the second itself, and back. The mark has no
/// swing. From 0.15 s to 0.85 s the station sends something else, in swings too, which that paper leaves out.
fn swing(shape: u8, t: f64) -> f64 {
    let u = (t + SWING_BEFORE_S) / SWING_S;
    if shape == 2 || !(0.0..shape as f64 + 1.0).contains(&u) {
        return 0.0;
    }
    let quarter = 4.0 * u.fract();
    if quarter < 1.0 { quarter } else if quarter < 3.0 { 2.0 - quarter } else { quarter - 4.0 }
}

/// What a minute (or a frame of e-CzasPL) said.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Reading {
    /// The time, seconds since 1970 UTC.
    pub unix_s: i64,
    /// How far ahead of UTC the station's local time is. WWVB sends UTC.
    pub offset_min: i32,
    /// Whether summer time is on, for the stations that say so.
    pub summer: Option<bool>,
    /// Summer time is about to begin or end.
    pub change: bool,
    /// A leap second is announced.
    pub leap: bool,
    /// How far the Earth's rotation is ahead of UTC, for the stations that say so.
    pub dut1_ms: Option<i32>,
}

/// A station whose time was read, with the latest reading.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Station {
    pub id: &'static str,
    pub hz: f64,
    /// Minutes read (e-CzasPL: frames; the stations of EFR: telegrams).
    pub count: u32,
    /// When that time was, s of the stream.
    pub at_s: f64,
    pub unix_s: i64,
    pub offset_min: i32,
    pub summer: Option<bool>,
    pub change: bool,
    pub leap: bool,
    pub dut1_ms: Option<i32>,
}

/// A carrier that beats like a station's, on the way to a minute.
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Beat {
    pub id: &'static str,
    pub hz: f64,
    /// The shapes of the seconds of the minute that is being heard, the newest last (255 for an unclear one). Before
    /// the first mark these are the seconds since the start.
    pub seconds: Vec<u8>,
    /// Whether they start at the minute's mark.
    pub marked: bool,
    /// Whole minutes that could not be read.
    pub missed: u32,
}

#[derive(Clone, Default, Debug, Serialize)]
pub struct Summary {
    pub stations: Vec<Station>,
    pub beats: Vec<Beat>,
}

// ---------- the codes ----------

/// The number whose binary-coded digits have ones where `one` says so. None when a digit is past nine.
pub(crate) fn number(one: &impl Fn(usize) -> bool, bits: &[(usize, i64)]) -> Option<i64> {
    let digit = |unit: i64| bits.iter().filter(|b| b.1 / unit > 0 && b.1 / unit < 10 && one(b.0)).map(|b| b.1).sum::<i64>();
    let digits = [digit(1), digit(10), digit(100)];
    (digits[0] <= 9 && digits[1] <= 90).then(|| digits.iter().sum())
}

/// The bits of a number at consecutive places.
fn from(first: usize, weights: &'static [i64]) -> Vec<(usize, i64)> {
    weights.iter().enumerate().map(|(k, &w)| (first + k, w)).collect()
}

fn ones(one: &impl Fn(usize) -> bool, at: impl IntoIterator<Item = usize>) -> usize {
    at.into_iter().filter(|&k| one(k)).count()
}

const UP: &[i64] = &[1, 2, 4, 8, 10, 20, 40, 80];
const DOWN: &[i64] = &[80, 40, 20, 10, 8, 4, 2, 1];

/// Seconds since 1970 of a station's local date and time, whose weekday (0 is Sunday) has to be right.
fn moment(year: i64, month: i64, day: i64, weekday: i64, hour: i64, minute: i64) -> Option<i64> {
    let midnight = (date_ms(2000 + year, month, day)? / 1000.0) as i64;
    (hour < 24 && minute < 60 && (midnight / DAY_S + 4) % 7 == weekday).then_some(midnight + hour * 3600 + minute * 60)
}

/// A minute of DCF77, which describes the one that follows.
fn read_dcf77(s: &[u8]) -> Option<Reading> {
    let one = |k: usize| s[k] == 1;
    let even = |lo, hi| ones(&one, lo..=hi) % 2 == 0;
    if s[59] != 2 || s[15..59].contains(&2) || one(0) || !one(20) || one(17) == one(18) || !even(21, 28) || !even(29, 35) || !even(36, 58) {
        return None;
    }
    let n = |first: usize, bits: usize| number(&one, &from(first, &UP[..bits]));
    let weekday = n(42, 3).filter(|&d| d > 0)?;
    let local = moment(n(50, 8)?, n(45, 5)?, n(36, 6)?, weekday % 7, n(29, 6)?, n(21, 7)?)?;
    let offset_min = if one(17) { 120 } else { 60 };
    Some(Reading { unix_s: local - offset_min as i64 * 60, offset_min, summer: Some(one(17)), change: one(16), leap: one(19), dut1_ms: None })
}

/// A minute of ALS162. From second 15 its table is DCF77's, but second 19 announces no leap second: it is always 0.
fn read_als162(s: &[u8]) -> Option<Reading> {
    read_dcf77(s).filter(|r| !r.leap)
}

/// A minute of MSF, from its mark; it describes the one that follows.
fn read_msf(s: &[u8]) -> Option<Reading> {
    let a = |k: usize| s[k] & 1 == 1;
    let b = |k: usize| s[k] & 2 == 2;
    let odd = |parity: usize, lo, hi| (ones(&a, lo..=hi) + b(parity) as usize) % 2 == 1;
    if s[0] != 4 || s[1..].contains(&4) || (52..60).any(|k| a(k) != (53..59).contains(&k)) {
        return None;
    }
    if !odd(54, 17, 24) || !odd(55, 25, 35) || !odd(56, 36, 38) || !odd(57, 39, 51) {
        return None;
    }
    let n = |first: usize, bits: usize| number(&a, &from(first, &DOWN[8 - bits..]));
    let weekday = 4 * a(36) as i64 + 2 * a(37) as i64 + a(38) as i64;
    let local = moment(n(17, 8)?, n(25, 5)?, n(30, 6)?, weekday, n(39, 6)?, n(45, 7)?)?;
    let offset_min = if b(58) { 60 } else { 0 };
    let dut1 = 100 * (ones(&b, 1..=8) as i32 - ones(&b, 9..=16) as i32);
    Some(Reading { unix_s: local - offset_min as i64 * 60, offset_min, summer: Some(b(58)), change: b(53), leap: false, dut1_ms: Some(dut1) })
}

/// The frame JJY and WWVB share: marks at the start and at the end of every ten seconds, zeros, and the minute, the hour
/// and the day of the year at the same places. The minute it describes is its own.
fn ten_by_ten(s: &[u8], zeros: &[usize]) -> Option<(i64, i64, i64)> {
    let one = |k: usize| s[k] == 1;
    if (0..60).any(|k| (s[k] == 2) != (k == 0 || k % 10 == 9)) || zeros.iter().any(|&k| s[k] != 0) {
        return None;
    }
    let minute = number(&one, &[(1, 40), (2, 20), (3, 10), (5, 8), (6, 4), (7, 2), (8, 1)])?;
    let hour = number(&one, &[(12, 20), (13, 10), (15, 8), (16, 4), (17, 2), (18, 1)])?;
    let day = number(&one, &[(22, 200), (23, 100), (25, 80), (26, 40), (27, 20), (28, 10), (30, 8), (31, 4), (32, 2), (33, 1)])?;
    (minute < 60 && hour < 24 && day > 0).then_some((minute, hour, day))
}

/// Seconds since 1970 at the start of the `day`th day of a year.
pub(crate) fn day_of_year(year: i64, day: i64) -> Option<i64> {
    let first = (date_ms(2000 + year, 1, 1)? / 1000.0) as i64;
    let next = (date_ms(2001 + year, 1, 1)? / 1000.0) as i64;
    Some(first + (day - 1) * DAY_S).filter(|&t| t < next)
}

/// Twice an hour JJY sends its call sign in place of the year and the weekday.
fn without_year(s: &[u8]) -> bool {
    ten_by_ten(&[&s[..40], &[0; 9], &s[49..]].concat(), &[]).is_some_and(|(minute, ..)| minute == 15 || minute == 45)
}

fn read_jjy(s: &[u8]) -> Option<Reading> {
    let one = |k: usize| s[k] == 1;
    let (minute, hour, day) = ten_by_ten(s, &[4, 10, 11, 14, 20, 21, 24, 34, 35, 55, 56, 57, 58])?;
    if without_year(s) || (ones(&one, 12..=18) % 2 == 1) != one(36) || (ones(&one, 1..=8) % 2 == 1) != one(37) {
        return None;
    }
    let midnight = day_of_year(number(&one, &from(41, DOWN))?, day)?;
    let weekday = 4 * one(50) as i64 + 2 * one(51) as i64 + one(52) as i64;
    if (midnight / DAY_S + 4) % 7 != weekday {
        return None;
    }
    let unix_s = midnight + hour * 3600 + minute * 60 - 9 * 3600;
    Some(Reading { unix_s, offset_min: 540, summer: None, change: false, leap: one(53), dut1_ms: None })
}

/// A minute of WWVB's old code, which has no parity: `read_wwvb` takes it together with the phases.
fn read_wwvb_power(s: &[u8]) -> Option<Reading> {
    let one = |k: usize| s[k] == 1;
    let (minute, hour, day) = ten_by_ten(s, &[4, 10, 11, 14, 20, 21, 24, 34, 35, 44, 54])?;
    let year = number(&one, &[(45, 80), (46, 40), (47, 20), (48, 10), (50, 8), (51, 4), (52, 2), (53, 1)])?;
    if one(36) != one(38) || one(36) == one(37) {
        return None;
    }
    let tenths = number(&one, &from(40, &[8, 4, 2, 1]))? as i32;
    Some(Reading {
        unix_s: day_of_year(year, day)? + hour * 3600 + minute * 60,
        offset_min: 0,
        summer: Some(one(58)),
        change: one(57) != one(58),
        leap: one(56),
        dut1_ms: Some(if one(36) { 100 } else { -100 } * tenths),
    })
}

/// What a minute of WWVB's phases opens with when it carries the time.
const SYNC_T: [u8; 13] = [0, 0, 1, 1, 1, 0, 1, 1, 0, 1, 0, 0, 0];
/// Where bits 25 down to 0 of the minute's number are.
const MINUTES_AT: [usize; 26] = [18, 20, 21, 22, 23, 24, 25, 26, 27, 28, 30, 31, 32, 33, 34, 35, 36, 37, 38, 40, 41, 42, 43, 44, 45, 46];
/// The bits of that number behind each parity bit, the lowest first.
const PARITIES: [&[usize]; 5] = [
    &[23, 21, 20, 17, 16, 15, 14, 13, 9, 8, 6, 5, 4, 2, 0],
    &[24, 22, 21, 18, 17, 16, 15, 14, 10, 9, 7, 6, 5, 3, 1],
    &[25, 23, 22, 19, 18, 17, 16, 15, 11, 10, 8, 7, 6, 4, 2],
    &[24, 21, 19, 18, 15, 14, 13, 12, 11, 7, 6, 4, 3, 2, 0],
    &[25, 22, 20, 19, 16, 15, 14, 13, 12, 8, 7, 5, 4, 3, 1],
];

fn parity_of(minutes: i64, k: usize) -> u8 {
    PARITIES[k].iter().fold(0, |p, &b| p ^ (minutes >> b & 1) as u8)
}

/// Seconds since 1970 from a minute of WWVB's phases (1 for a turn by half a circle).
fn read_wwvb_phase(b: &[u8]) -> Option<i64> {
    let minutes = MINUTES_AT.iter().fold(0, |n, &k| n << 1 | b[k] as i64);
    let holds = b[..13] == SYNC_T && b[19] == b[46] && b[59] == 0 && (0..5).all(|k| b[17 - k] == parity_of(minutes, k));
    holds.then_some(Y2000_S + minutes * 60)
}

// ---------- e-CzasPL ----------

/// How every frame of the time begins. The last three bits mark the moment.
const HEAD: [u8; 27] = [0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0, 1];
/// The sixteen bits before it.
const LEAD: u16 = 0x680C;
const FRAME: usize = 96;
const BIT_S: f64 = 0.02;
/// What the 37 bits of the time and its flags are sent added to.
const MASK: u64 = 0x0A_4755_4D2B;

fn times(a: u8, b: u8) -> u8 {
    // GF(16) with x^4 + x + 1
    (0..4).rev().fold(0, |p: u8, k| {
        let p = if p & 8 == 0 { p << 1 } else { p << 1 ^ 0b10011 };
        if b >> k & 1 == 1 { p ^ a } else { p }
    })
}

fn power(k: usize) -> u8 {
    (0..k % 15).fold(1, |p, _| times(p, 2))
}

/// The six sums that are zero for a word of the Reed–Solomon code (nine symbols and six of parity).
fn syndromes(word: &[u8; 15]) -> [u8; 6] {
    std::array::from_fn(|j| word.iter().fold(0, |s, &v| times(s, power(9 + j)) ^ v))
}

/// The word with up to two wrong symbols put right.
fn corrected(word: [u8; 15]) -> Option<[u8; 15]> {
    let clean = |w: &[u8; 15]| syndromes(w) == [0; 6];
    if clean(&word) {
        return Some(word);
    }
    let s = syndromes(&word);
    // a wrong symbol at place p of size e adds e·x^(9+j) to sum j, where x = α^(14-p)
    let adds = |p: usize, e: u8| -> [u8; 6] { std::array::from_fn(|j| times(e, power((14 - p) * (9 + j)))) };
    let left = |s: &[u8; 6], a: &[u8; 6]| -> [u8; 6] { std::array::from_fn(|j| s[j] ^ a[j]) };
    let one = |s: &[u8; 6], from: usize| (from..15).flat_map(|p| (1..16).map(move |e| (p, e))).find(|&(p, e)| adds(p, e) == *s);
    let mut word = word;
    if let Some((p, e)) = one(&s, 0) {
        word[p] ^= e;
        return Some(word);
    }
    for p in 0..14 {
        for e in 1..16 {
            if let Some((q, f)) = one(&left(&s, &adds(p, e)), p + 1) {
                word[p] ^= e;
                word[q] ^= f;
                return Some(word);
            }
        }
    }
    None
}

fn value(bits: &[u8]) -> u64 {
    bits.iter().fold(0, |v, &b| v << 1 | b as u64)
}

fn crc8(bits: &[u8]) -> u8 {
    let bytes: Vec<u8> = bits.chunks(8).map(|c| value(c) as u8).collect();
    bytes.iter().fold(0, |c, b| (0..8).fold(c ^ b, |c, _| if c & 0x80 == 0 { c << 1 } else { c << 1 ^ 0x07 }))
}

/// A frame of e-CzasPL, or None when it carries something else or doesn't check out.
fn read_eczas(bits: &[u8]) -> Option<Reading> {
    if bits[..27] != HEAD {
        return None;
    }
    // the code covers all the flags but the last, then come its parity and the checksum of the frame as it was sent
    let nibbles: Vec<u8> = [&bits[27..63], &bits[64..88]].concat().chunks(4).map(|c| value(c) as u8).collect();
    let word = corrected(nibbles.try_into().ok()?)?;
    let mut sent = bits[24..64].to_vec();
    for (k, b) in sent[3..39].iter_mut().enumerate() {
        *b = word[k / 4] >> (3 - k % 4) & 1;
    }
    if crc8(&sent) as u64 != value(&bits[88..]) {
        return None;
    }
    let v = value(&sent[3..]) ^ MASK;
    let flag = |k: u32| (v >> (6 - k) & 1) as i64;
    let unix_s = Y2000_S + 3 * (v >> 7) as i64;
    let hours = flag(0) + 2 * flag(1);
    // Poland's two offsets, and the years since the service began
    if !(1..=2).contains(&hours) || !(1_672_531_200..4_102_444_800).contains(&unix_s) {
        return None;
    }
    Some(Reading { unix_s, offset_min: hours as i32 * 60, summer: Some(hours == 2), change: flag(4) == 1, leap: flag(2) == 1, dut1_ms: None })
}

// ---------- the receiver ----------

/// Where the strongest line of `x` is, turns a sample (−0.5 to 0.5), to a fraction of the resolution.
fn line(x: &[Complex32]) -> f64 {
    let n = (2 * x.len()).next_power_of_two();
    let mut buf = x.to_vec();
    buf.resize(n, Complex32::default());
    FftPlanner::new().plan_fft_forward(n).process(&mut buf);
    let p = |k: usize| buf[k % n].norm() as f64;
    let k = (0..n).max_by(|&a, &b| p(a).total_cmp(&p(b))).unwrap_or(0);
    let (l, m, r) = (p(k + n - 1), p(k), p(k + 1));
    let part = if l + r < 2.0 * m { 0.5 * (r - l) / (2.0 * m - l - r) } else { 0.0 };
    let at = (k as f64 + part) / n as f64;
    if at >= 0.5 { at - 1.0 } else { at }
}

/// How much the carrier that stands in `z` turns a sample, radians, from pieces of `step` samples.
fn offset(z: &[Complex32], step: usize) -> f64 {
    TAU * line(&z.chunks_exact(step).map(|c| c.iter().sum()).collect::<Vec<Complex32>>()) / step as f64
}

/// Running sums, so that the sum of any stretch is one subtraction.
fn sums(z: impl Iterator<Item = Complex32>) -> Vec<Complex64> {
    let mut at = Complex64::default();
    std::iter::once(at)
        .chain(z.map(|v| {
            at += Complex64::new(v.re as f64, v.im as f64);
            at
        }))
        .collect()
}

/// A moving mean over `w` samples, centred.
fn smooth(x: &[f32], w: usize) -> Vec<f32> {
    let (half, mut sum) = (w / 2, vec![0f64]);
    for v in x {
        sum.push(sum[sum.len() - 1] + *v as f64);
    }
    (0..x.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(x.len()));
            ((sum[b] - sum[a]) / (b - a) as f64) as f32
        })
        .collect()
}

/// What the seconds of a channel are told by.
enum Wave {
    /// The power of a keyed carrier, smoothed.
    Power(Vec<f32>),
    /// A carrier whose phase swings, with its offset taken away, smoothed.
    Carrier(Vec<Complex32>),
}

/// The shapes of a code's seconds, smoothed like the wave, over `window`.
enum Shapes {
    Power(Vec<Vec<f32>>),
    Carrier(Vec<Vec<Complex32>>),
}

/// A second as it was heard.
#[derive(Clone, Copy)]
struct Second {
    shape: u8,
    /// How clear it is that it wasn't the next best shape.
    sure: f64,
    off: f64,
}

/// The second whose shape misses the least, given how far apart two shapes are; `size` is what a miss of 1 would be.
fn nearest(misses: &[f64], apart: impl Fn(usize, usize) -> f64, size: f64) -> Second {
    let best = (0..misses.len()).min_by(|&a, &b| misses[a].total_cmp(&misses[b])).unwrap_or(0);
    let sure = (0..misses.len()).filter(|&k| k != best).map(|k| (misses[k] - misses[best]) / apart(k, best).max(1e-9)).fold(1.0, f64::min);
    Second { shape: best as u8, sure, off: (misses[best] / size.max(1.0)).sqrt() }
}

/// The second at the start of `w`, whatever the carrier's power and phase are in it.
fn swung(shapes: &[Vec<Complex32>], w: &[Complex32]) -> Second {
    let power = |x: &[Complex32]| x.iter().map(|v| v.norm_sqr() as f64).sum::<f64>();
    let shared = |x: &[Complex32], y: &[Complex32]| x.iter().zip(y).map(|(x, y)| x * y.conj()).sum::<Complex32>().norm_sqr() as f64;
    let w = &w[..shapes[0].len().min(w.len())];
    let total = power(w).max(1e-20);
    // what is left of the second once each shape, as strong and as turned as fits best, is taken away
    let misses: Vec<f64> = shapes.iter().map(|s| (1.0 - shared(w, s) / power(s) / total).max(0.0)).collect();
    let apart = |a: usize, b: usize| (1.0 - misses[b]) * (1.0 - shared(&shapes[a], &shapes[b]) / power(&shapes[a]) / power(&shapes[b]));
    nearest(&misses, apart, 1.0)
}

/// Into how many parts a second is cut to find where it starts.
const BINS: usize = 500;

/// The mean of all seconds.
fn fold(x: &[f32], rate: f64) -> Vec<f64> {
    let mut fold = [(0f64, 0u32); BINS];
    for (i, v) in x.iter().enumerate() {
        let f = &mut fold[((i as f64 / rate).fract() * BINS as f64) as usize % BINS];
        *f = (f.0 + *v as f64, f.1 + 1);
    }
    fold.iter().map(|f| f.0 / f.1.max(1) as f64).collect()
}

/// A code whose seconds are looked for on a channel.
struct Keyed {
    code: Code,
    shapes: Shapes,
    /// Where the last second taken ended, in the channel's samples.
    last: f64,
    /// The newest seconds: a minute, and the one before it.
    seconds: Vec<Second>,
    missed: u32,
}

/// Which part of a second is compared with the shapes: from how long before it to how long into it, s. ALS162 has other
/// data next to its swings.
fn window(code: Code) -> (f64, f64) {
    if code == Code::Als162 { (0.135, 0.14) } else { (0.02, 0.96) }
}

/// How the phase of a smoothed carrier turns within 24 ms around each sample, whatever the power.
fn turning(w: &[Complex32], rate: f64) -> Vec<f32> {
    let h = (0.012 * rate) as usize;
    (0..w.len())
        .map(|i| {
            let v = w[(i + h).min(w.len() - 1)] * w[i.saturating_sub(h)].conj();
            v.im / v.norm().max(1e-12)
        })
        .collect()
}

impl Keyed {
    fn new(code: Code, rate: f64, widths: [usize; 2]) -> Self {
        let pad = (0.2 * rate) as usize;
        let (before, until) = window(code);
        let (a, b) = (pad - (before * rate) as usize, pad + (until * rate) as usize);
        let at = |i: usize| (i as f64 - pad as f64) / rate;
        let power = |k| {
            let x: Vec<f32> = (0..b + pad).map(|i| code.full(k, at(i)) as u8 as f32).collect();
            smooth(&smooth(&x, widths[0]), widths[1])[a..b].to_vec()
        };
        let carrier = |k| {
            let x: Vec<Complex32> = (0..b + pad).map(|i| Complex32::from_polar(1.0, swing(k, at(i)) as f32)).collect();
            mean_around(&x, widths[0])[a..b].to_vec()
        };
        let all = 0..code.shapes();
        let shapes = if code == Code::Als162 { Shapes::Carrier(all.map(carrier).collect()) } else { Shapes::Power(all.map(power).collect()) };
        Self { code, shapes, last: f64::NEG_INFINITY, seconds: Vec::new(), missed: 0 }
    }

    /// Where in a second it starts, 0 to 1: the power falls there (rises for JJY), or the phase swings, in all of them.
    fn phase(&self, wave: &Wave, rate: f64) -> f64 {
        let fits: Vec<f64> = match (wave, &self.shapes) {
            (Wave::Power(env), _) => {
                let mean = fold(env, rate);
                let reach = BINS * 9 / 100;
                let around = |k: usize, lo: usize| (lo..lo + reach).map(|j| mean[(k + j) % BINS]).sum::<f64>();
                let sign = if self.code == Code::Jjy { -1.0 } else { 1.0 };
                (0..BINS).map(|k| sign * (around(k, BINS - reach) - around(k, 0))).collect()
            }
            // the swing of a 0 is in a 1 as well
            (Wave::Carrier(w), Shapes::Carrier(shapes)) => {
                let (mean, swing) = (fold(&turning(w, rate), rate), turning(&shapes[0], rate));
                let bin = |i: usize| ((i as f64 / rate - window(self.code).0).rem_euclid(1.0) * BINS as f64) as usize;
                (0..BINS).map(|k| swing.iter().enumerate().map(|(i, v)| *v as f64 * mean[(k + bin(i)) % BINS]).sum()).collect()
            }
            _ => return 0.0,
        };
        (0..BINS).max_by(|&a, &b| fits[a].total_cmp(&fits[b])).unwrap_or(0) as f64 / BINS as f64
    }

    /// The seconds that end at `end` (in samples), as many as there are up to a minute and one.
    fn cut(&mut self, wave: &Wave, rate: f64, end: f64) {
        let before = window(self.code).0;
        let whole = (((end / rate - 2.0 * before) as usize).min(61)) as i64;
        let starts: Vec<f64> = (0..whole).map(|k| end - (whole - k) as f64 * rate).collect();
        self.seconds = match (wave, &self.shapes) {
            (Wave::Power(env), Shapes::Power(shapes)) => self.powers(shapes, env, rate, &starts),
            (Wave::Carrier(w), Shapes::Carrier(shapes)) => starts.iter().map(|s| swung(shapes, &w[(s - before * rate).round() as usize..])).collect(),
            _ => Vec::new(),
        };
    }

    fn powers(&self, shapes: &[Vec<f32>], env: &[f32], rate: f64, starts: &[f64]) -> Vec<Second> {
        let part = |s: f64, (a, b): (f64, f64)| {
            let x = &env[(s + a * rate) as usize..((s + b * rate) as usize).min(env.len())];
            x.iter().sum::<f32>() as f64 / x.len().max(1) as f64
        };
        let [full, low] = self.code.levels();
        let highs: Vec<f64> = starts.iter().map(|&s| part(s, full)).collect();
        let mut lows: Vec<f64> = starts.iter().map(|&s| part(s, low)).collect();
        lows.sort_by(f64::total_cmp);
        let low = lows.get(lows.len() / 2).copied().unwrap_or(0.0);
        (0..starts.len())
            .map(|k| {
                // the power around here, as it may fade
                let near = &highs[k.saturating_sub(2)..(k + 3).min(highs.len())];
                let step = near.iter().sum::<f64>() / near.len() as f64 - low;
                if step < 0.6 * low {
                    return Second { shape: 0, sure: 0.0, off: 1.0 };
                }
                let from = (starts[k] - window(self.code).0 * rate).round() as usize;
                let y: Vec<f64> = env[from..(from + shapes[0].len()).min(env.len())].iter().map(|v| ((*v as f64 - low) / step).min(1.5)).collect();
                let miss = |s: &[f32]| y.iter().zip(s).map(|(y, s)| (y - *s as f64).powi(2)).sum::<f64>();
                let misses: Vec<f64> = shapes.iter().map(|s| miss(s)).collect();
                let apart = |a: usize, b: usize| shapes[a].iter().zip(&shapes[b]).map(|(a, b)| (a - b).powi(2) as f64).sum::<f64>();
                let second = nearest(&misses, apart, y.len() as f64);
                // a gap in the stream looks like a long dash
                let lacks = y.iter().zip(&shapes[second.shape as usize]).map(|(y, s)| (*s as f64 - y).max(0.0).powi(2)).sum::<f64>();
                if lacks > LACKS * LACKS * y.len() as f64 {
                    return Second { sure: 0.0, ..second };
                }
                second
            })
            .collect()
    }

    /// How far the seconds are from the code's shapes. None until there are enough, and for a carrier that doesn't beat.
    fn off(&self) -> Option<f64> {
        let n = self.seconds.len();
        let mean = self.seconds.iter().map(|s| s.off.min(1.0)).sum::<f64>() / n.max(1) as f64;
        // to a code in the phase a steady carrier is a row of marks
        let marks = self.seconds.iter().filter(|s| s.shape == 2).count();
        (n >= BEAT_S && mean < FITS && (self.code != Code::Als162 || 4 * marks < n)).then_some(mean)
    }

    /// How many of the newest seconds are of the minute that is being heard, if its mark was.
    fn since_mark(&self) -> Option<usize> {
        let (s, n) = (&self.seconds, self.seconds.len());
        let mark = |k: usize| s[k].shape == self.code.shapes() - 1 && s[k].sure >= SURE;
        // the mark is before the minute's first second, that second, or both
        (0..=n).rev().find(|&k| match self.code {
            Code::Dcf77 | Code::Als162 => k > 0 && mark(k - 1),
            Code::Msf => k < n && mark(k),
            _ => k > 0 && k < n && mark(k - 1) && mark(k),
        })
        .map(|k| n - k)
    }
}

struct Channel {
    hz: f64,
    piece: usize,
    mixer: Mixer,
    first: ComplexDecimator,
    second: ComplexDecimator,
    middle: Vec<Complex32>,
    rate: f64,
    /// How late the filters are, s.
    late_s: f64,
    z: Vec<Complex32>,
    /// Samples dropped before z[0].
    gone: u64,
    /// When the channel was last looked at, in samples.
    looked: u64,
    keyed: Vec<Keyed>,
    /// e-CzasPL: up to where a frame's start was looked for, in samples.
    searched: Option<u64>,
}

impl Channel {
    fn new(fs: f64, center_hz: f64, hz: f64, codes: &[Code]) -> Self {
        let a = ((fs / MIDDLE_RATE).round() as usize).max(1);
        let fs1 = fs / a as f64;
        let b = ((fs1 / RATE).round() as usize).max(1);
        let rate = fs1 / b as f64;
        let (first, second) = (lowpass(4 * a, 0.5 * fs1, fs), lowpass(8 * b, 0.2 * rate, fs1));
        let late_s = (first.len() - 1) as f64 / 2.0 / fs + (second.len() - 1) as f64 / 2.0 / fs1;
        let widths = widths(rate);
        Self {
            hz,
            piece: (fs / 2.0) as usize,
            mixer: Mixer::new(hz - center_hz, fs),
            first: ComplexDecimator::new(first, a),
            second: ComplexDecimator::new(second, b),
            middle: Vec::new(),
            rate,
            late_s,
            z: Vec::new(),
            gone: 0,
            looked: 0,
            keyed: codes.iter().filter(|c| **c != Code::ECzas).map(|&c| Keyed::new(c, rate, widths)).collect(),
            searched: codes.contains(&Code::ECzas).then_some(0),
        }
    }

    /// New samples of the stream; what was read by them, with the stream's second when that time was.
    fn push(&mut self, iq: &[Complex32]) -> Vec<(Code, f64, Reading)> {
        let mut read = Vec::new();
        // in pieces of half a second, so that a long one is looked at every second too
        for part in iq.chunks(self.piece) {
            let mut x = part.to_vec();
            self.mixer.process(&mut x);
            self.middle.clear();
            self.first.process(&x, &mut self.middle);
            self.second.process(&self.middle, &mut self.z);
            let now = self.gone + self.z.len() as u64;
            if (now - self.looked) as f64 >= self.rate {
                self.looked = now;
                self.look(&mut read);
                let extra = self.z.len().saturating_sub((KEPT_S * self.rate) as usize);
                self.z.drain(..extra);
                self.gone += extra as u64;
            }
        }
        read
    }

    /// The stream's second at sample `i` of `z`.
    fn at_s(&self, i: f64) -> f64 {
        (self.gone as f64 + i) / self.rate - self.late_s
    }

    fn look(&mut self, read: &mut Vec<(Code, f64, Reading)>) {
        if !self.keyed.is_empty() {
            let mut keyed = std::mem::take(&mut self.keyed);
            let wave = if keyed[0].code == Code::Als162 { Wave::Carrier(self.carrier()) } else { Wave::Power(envelope(&self.z, self.rate)) };
            for k in &mut keyed {
                read.extend(self.seconds(k, &wave).into_iter().map(|(at, r)| (k.code, at, r)));
            }
            self.keyed = keyed;
        }
        if self.searched.is_some() {
            read.extend(self.frames().into_iter().map(|(at, r)| (Code::ECzas, at, r)));
        }
    }

    /// The seconds that have ended since the last look, and the minutes that ended with them.
    fn seconds(&self, k: &mut Keyed, wave: &Wave) -> Vec<(f64, Reading)> {
        let mut read = Vec::new();
        let (rate, n) = (self.rate, self.z.len() as f64);
        // the smoothing has nothing to go by at the very end
        let settled = n - 0.05 * rate;
        let phase = k.phase(wave, rate) * rate;
        let mut end = phase + ((settled - phase) / rate).floor() * rate;
        let mut ends = Vec::new();
        while end > 2.0 * rate && self.gone as f64 + end > k.last + 0.5 * rate {
            ends.push(end);
            end -= rate;
        }
        for end in ends.into_iter().rev() {
            k.last = self.gone as f64 + end;
            k.cut(wave, rate, end);
            let Some(first) = k.seconds.len().checked_sub(60).filter(|_| k.off().is_some()) else { continue };
            let minute = &k.seconds[first..];
            let mark = |i: usize| minute[i].shape == k.code.shapes() - 1;
            let whole = match k.code {
                Code::Dcf77 | Code::Als162 => mark(59),
                Code::Msf => mark(0),
                _ => mark(0) && mark(59),
            };
            if !whole {
                continue;
            }
            let s: Vec<u8> = minute.iter().map(|s| s.shape).collect();
            // DCF77's first seconds are the weather's, in a code of its own, and ALS162's say nothing of the time either
            let sure = (0..60).all(|i| minute[i].sure >= SURE || (matches!(k.code, Code::Dcf77 | Code::Als162) && (1..15).contains(&i)));
            let told = match k.code {
                _ if !sure => None,
                Code::Dcf77 => read_dcf77(&s),
                Code::Als162 => read_als162(&s),
                Code::Msf => read_msf(&s),
                Code::Jjy => read_jjy(&s),
                _ => read_wwvb_power(&s),
            };
            // WWVB and JJY speak of the minute they are in, the others of the one that starts now
            let start = self.at_s(end - 60.0 * rate);
            match told {
                Some(r) if k.code != Code::Wwvb => read.push((if k.code == Code::Jjy { start } else { self.at_s(end) }, r)),
                Some(r) if self.phases(end).is_some_and(|b| read_wwvb_phase(&b) == Some(r.unix_s)) => read.push((start, r)),
                // some minutes have something else in their phases, or in place of the year
                None if !(sure && k.code == Code::Jjy && without_year(&s)) => k.missed += 1,
                _ => {}
            }
        }
        read
    }

    /// The channel with the carrier's offset taken away, smoothed.
    fn carrier(&self) -> Vec<Complex32> {
        let turn = offset(&self.z, (BIT_S * self.rate).round() as usize);
        let still: Vec<Complex32> = self.z.iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, -((turn * i as f64) % TAU) as f32)).collect();
        mean_around(&still, widths(self.rate)[0])
    }

    /// A minute of WWVB's phases, a bit a second, from the turn a tenth into it.
    fn phases(&self, end: f64) -> Option<Vec<u8>> {
        const PARTS: usize = 20;
        let sum = sums(self.z.iter().copied());
        let start = end - 60.0 * self.rate;
        let stretch = |a: f64, b: f64| {
            let at = |s: f64| ((start + s * self.rate).max(0.0) as usize).min(self.z.len());
            let v = sum[at(b)] - sum[at(a)];
            Complex32::new(v.re as f32, v.im as f32)
        };
        // the square of the carrier has a line at twice its offset, whatever the turns
        let part_s = 1.0 / PARTS as f64;
        let parts: Vec<Complex32> = (0..60 * PARTS).map(|k| stretch(k as f64 * part_s, (k + 1) as f64 * part_s)).collect();
        let squares: Vec<Complex32> = parts.iter().map(|v| v * v / v.norm().max(1e-12)).collect();
        let turn = TAU * line(&squares) / 2.0;
        // each second from 0.15 to 0.95, turned back
        let seconds: Vec<Complex32> = (0..60)
            .map(|s| (3..19).map(|k| s * PARTS + k).map(|k| parts[k] * Complex32::from_polar(1.0, -((turn * k as f64) % TAU) as f32)).sum())
            .collect();
        let mut axis = 0f32;
        let turned: Vec<u8> = (0..60usize)
            .map(|s| {
                let near = &seconds[s.saturating_sub(5)..(s + 6).min(60)];
                let twice = near.iter().map(|v| v * v / v.norm().max(1e-12)).sum::<Complex32>().arg();
                let pi = std::f32::consts::PI;
                axis = twice / 2.0 + ((axis - twice / 2.0) / pi).round() * pi;
                ((seconds[s] * Complex32::from_polar(1.0, -axis)).re < 0.0) as u8
            })
            .collect();
        // which of the two is the turn, the opening tells
        [0, 1].into_iter().map(|flip| turned.iter().map(|b| b ^ flip).collect::<Vec<u8>>()).find(|b| b[..13] == SYNC_T)
    }

    /// The frames of e-CzasPL that have come whole since the last look.
    fn frames(&mut self) -> Vec<(f64, Reading)> {
        let (rate, n) = (self.rate, self.z.len());
        let bit = BIT_S * rate;
        let whole = (FRAME as f64 * bit).ceil() as usize + 2;
        let from = (self.searched.unwrap_or(0).max(self.gone) - self.gone) as usize;
        if n < from + whole || n < (4.0 * rate) as usize {
            return Vec::new();
        }
        // the carrier stands in the modulation: its offset from the last seconds, in pieces of a bit
        let span = n.min((9.0 * rate) as usize).max(n - from);
        let all = &self.z[n - span..];
        let step = bit.round() as usize;
        let turn = offset(all, step);
        let sum = sums(self.z[from..].iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, -((turn * i as f64) % TAU) as f32)));
        // a bit without its edges
        let part = |start: usize, k: usize| {
            let at = |b: f64| start + ((k as f64 + b) * bit).round() as usize;
            sum[at(0.85)] - sum[at(0.2)]
        };
        // Where the head fits best. The angles are from the head's own mean, with a slope for what is left of the offset.
        let fit = |start: usize| -> (f64, f64) {
            let c: Vec<Complex64> = (0..HEAD.len()).map(|k| part(start, k)).collect();
            let mean = c.iter().sum::<Complex64>().conj();
            let angles: Vec<f64> = c.iter().map(|v| (v * mean).arg()).collect();
            head_fit(&angles)
        };
        let last = n - from - whole;
        let (mut read, mut start) = (Vec::new(), 0);
        while start <= last {
            let (mut score, _) = fit(start);
            if score < 0.75 {
                start += 3;
                continue;
            }
            // the best place around, once all of it is here
            if start + step > last {
                break;
            }
            let mut best = start;
            for s in start + 1..=start + step {
                let (f, _) = fit(s);
                if f > score {
                    (score, best) = (f, s);
                }
            }
            let (_, size) = fit(best);
            let c: Vec<Complex64> = (0..FRAME).map(|k| part(best, k)).collect();
            if let Some(r) = read_eczas(&follow(&c, size)) {
                read.push((self.at_s((from + best) as f64), r));
            }
            start = best + step;
        }
        self.searched = Some(self.gone + (from + start) as u64);
        read
    }
}

/// How well angles follow the head's bits (the correlation without a line through them), and by how much they turn.
fn head_fit(angles: &[f64]) -> (f64, f64) {
    let n = angles.len() as f64;
    let mid = (n - 1.0) / 2.0;
    // both without their mean and slope
    let flat = |x: &dyn Fn(usize) -> f64| -> Vec<f64> {
        let v: Vec<f64> = (0..angles.len()).map(x).collect();
        let mean = v.iter().sum::<f64>() / n;
        let slope = v.iter().enumerate().map(|(i, v)| (i as f64 - mid) * v).sum::<f64>() / (0..v.len()).map(|i| (i as f64 - mid).powi(2)).sum::<f64>();
        v.iter().enumerate().map(|(i, v)| v - mean - slope * (i as f64 - mid)).collect()
    };
    let (a, h) = (flat(&|i| angles[i]), flat(&|i| HEAD[i] as f64));
    let dot = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(x, y)| x * y).sum::<f64>();
    let size = dot(&a, &h) / dot(&h, &h);
    // a tenth of a circle, less what the filters round off
    let fits = (0.2..1.0).contains(&size);
    (if fits { dot(&a, &h) / (dot(&a, &a) * dot(&h, &h)).sqrt().max(1e-12) } else { 0.0 }, size)
}

/// The bits of a frame whose ones are `size` radians ahead of its zeros, on a carrier whose angle wanders: the best way
/// through both values of each bit, where every way keeps its own idea of the carrier's angle.
fn follow(c: &[Complex64], size: f64) -> Vec<u8> {
    const KEEPS: f64 = 0.5;
    type Way = (f64, f64, Vec<u8>);
    let angles: Vec<f64> = c.iter().map(|v| v.arg()).collect();
    let mut ways: [Option<Way>; 2] = [Some((0.0, angles[0], vec![0])), None];
    for (i, angle) in angles.iter().enumerate().skip(1) {
        ways = std::array::from_fn(|b| {
            if HEAD.get(i).is_some_and(|&h| h as usize != b) {
                return None;
            }
            let off = |w: &Way| (angle - b as f64 * size - w.1 + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
            let way = ways.iter().flatten().min_by(|v, w| (v.0 + off(v).powi(2)).total_cmp(&(w.0 + off(w).powi(2))))?;
            Some((way.0 + off(way).powi(2), way.1 + KEEPS * off(way), [&way.2[..], &[b as u8]].concat()))
        });
    }
    ways.into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0)).map(|w| w.2).unwrap_or_default()
}

/// The two smoothings of the envelope, samples.
fn widths(rate: f64) -> [usize; 2] {
    [(0.024 * rate) as usize, (0.03 * rate) as usize]
}

/// A moving mean over `w` samples, centred.
fn mean_around(z: &[Complex32], w: usize) -> Vec<Complex32> {
    let (half, sum) = (w / 2, sums(z.iter().copied()));
    (0..z.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half + 1).min(z.len()));
            let v = (sum[b] - sum[a]) / (b - a) as f64;
            Complex32::new(v.re as f32, v.im as f32)
        })
        .collect()
}

fn envelope(z: &[Complex32], rate: f64) -> Vec<f32> {
    let [narrow, wide] = widths(rate);
    smooth(&mean_around(z, narrow).iter().map(|v| v.norm()).collect::<Vec<f32>>(), wide)
}

/// Every station in a stream, listened to at once.
pub struct Listener {
    fs: f64,
    samples: u64,
    /// Takes a wide stream down to the part with the channels, once for all of them.
    narrow: Option<ComplexDecimator>,
    /// How late that is, s.
    late_s: f64,
    channels: Vec<Channel>,
    efr: Vec<efr::Channel>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let within = |hz: f64| (hz - center_hz).abs() < 0.46 * fs;
        let heard: Vec<_> = CHANNELS.iter().filter(|c| within(c.0)).collect();
        let telegrams: Vec<_> = efr::STATIONS.into_iter().filter(|s| within(s.0)).collect();
        let far = heard.iter().map(|c| c.0).chain(telegrams.iter().map(|s| s.0)).map(|hz| (hz - center_hz).abs()).fold(0.0, f64::max);
        let by = ((fs / (2.6 * far + 40e3)) as usize).max(1);
        let fs1 = fs / by as f64;
        let taps = (3.3 * fs / (fs1 - 2.0 * far)) as usize | 1;
        let narrow = (by > 1).then(|| ComplexDecimator::new(lowpass(taps, fs1 / 2.0, fs), by));
        let late_s = if by > 1 { (taps - 1) as f64 / 2.0 / fs } else { 0.0 };
        let channels = heard.iter().map(|c| Channel::new(fs1, center_hz, c.0, c.1)).collect();
        let efr = telegrams.into_iter().map(|s| efr::Channel::new(fs1, center_hz, s)).collect();
        Self { fs, samples: 0, narrow, late_s, channels, efr, summary: Summary::default() }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many times were read in them.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let mut part = Vec::new();
        let iq = match &mut self.narrow {
            Some(n) => {
                n.process(iq, &mut part);
                &part
            }
            None => iq,
        };
        let mut read: Vec<(&'static str, f64, f64, Reading)> = Vec::new();
        for c in &mut self.channels {
            read.extend(c.push(iq).into_iter().map(|(code, at_s, r)| (code.id(), c.hz, at_s, r)));
        }
        for c in &mut self.efr {
            read.extend(c.push(iq).into_iter().map(|(at_s, r)| (c.id, c.hz, at_s, r)));
        }
        let count = read.len();
        for (id, hz, at_s, r) in read {
            let of = |s: &&mut Station| s.id == id && s.hz == hz;
            let count = self.summary.stations.iter_mut().find(of).map_or(0, |s| s.count) + 1;
            let Reading { unix_s, offset_min, summer, change, leap, dut1_ms } = r;
            let station = Station { id, hz, count, at_s: at_s - self.late_s, unix_s, offset_min, summer, change, leap, dut1_ms };
            match self.summary.stations.iter_mut().find(of) {
                Some(s) => *s = station,
                None => self.summary.stations.push(station),
            }
        }
        self.summary.beats = self.channels.iter().filter_map(Channel::beat).collect();
        count
    }
}

impl Channel {
    /// The code that the channel's seconds are most like.
    fn beat(&self) -> Option<Beat> {
        let (_, k) = self.keyed.iter().filter_map(|k| Some((k.off()?, k))).min_by(|a, b| a.0.total_cmp(&b.0))?;
        let marked = k.since_mark();
        let newest = marked.unwrap_or(k.seconds.len()) % 60;
        let seconds = k.seconds[k.seconds.len() - newest..].iter().map(|s| if s.sure < SURE { 255 } else { s.shape }).collect();
        Some(Beat { id: k.code.id(), hz: self.hz, seconds, marked: marked.is_some(), missed: k.missed })
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A station on the air.
#[derive(Clone, Copy, Debug)]
pub struct Sent {
    pub code: Code,
    pub hz: f64,
    pub power: f32,
    pub offset_min: i32,
    pub change: bool,
    pub leap: bool,
    pub dut1_ms: i32,
}

impl Sent {
    /// A station with nothing to announce, on winter time.
    pub fn new(code: Code, hz: f64) -> Self {
        let offset_min = match code {
            Code::Dcf77 | Code::Als162 | Code::ECzas => 60,
            Code::Jjy => 540,
            _ => 0,
        };
        Self { code, hz, power: 0.1, offset_min, change: false, leap: false, dut1_ms: 0 }
    }
}

/// The digits of `v` at places of these weights, the highest first.
fn put(s: &mut [u8], v: i64, bits: &[(usize, i64)], one: u8) {
    let mut left = v;
    let mut bits = bits.to_vec();
    bits.sort_by_key(|b| -b.1);
    for (k, w) in bits {
        if left >= w {
            left -= w;
            s[k] |= one;
        }
    }
}

/// Year (of the century), month, day, weekday (0 is Sunday), hour, minute.
fn clock(local_s: i64) -> [i64; 6] {
    let day = local_s.div_euclid(DAY_S);
    let (y, m, d) = date_of(day);
    let s = local_s.rem_euclid(DAY_S);
    [y as i64 - 2000, m as i64, d as i64, (day + 4) % 7, s / 3600, s / 60 % 60]
}

/// The shapes of the seconds of the minute that starts at `unix_s`.
fn minute_of(x: &Sent, unix_s: i64) -> [u8; 60] {
    let mut s = [0u8; 60];
    let local = |unix_s: i64| clock(unix_s + x.offset_min as i64 * 60);
    let count = |s: &[u8], lo: usize, hi: usize| s[lo..=hi].iter().filter(|v| **v & 1 == 1).count() as u8;
    match x.code {
        Code::Dcf77 | Code::Als162 => {
            let [y, m, d, w, h, min] = local(unix_s + 60);
            // weather, and ALS162's own matters: they mean nothing here
            (1..15).for_each(|k| s[k] = (k as i64 * 7 + min) as u8 % 5 % 2);
            (s[16], s[17], s[18], s[19], s[20]) = (x.change as u8, (x.offset_min == 120) as u8, (x.offset_min == 60) as u8, x.leap as u8, 1);
            for (v, first, n) in [(min, 21, 7), (h, 29, 6), (d, 36, 6), ((w + 6) % 7 + 1, 42, 3), (m, 45, 5), (y, 50, 8)] {
                put(&mut s, v, &from(first, &UP[..n]), 1);
            }
            if x.code == Code::Als162 {
                s[19] = 0;
            }
            (s[28], s[35], s[58]) = (count(&s, 21, 27) % 2, count(&s, 29, 34) % 2, count(&s, 36, 57) % 2);
            s[59] = 2;
        }
        Code::Msf => {
            let [y, m, d, w, h, min] = local(unix_s + 60);
            for (v, first, n) in [(y, 17, 8), (m, 25, 5), (d, 30, 6), (h, 39, 6), (min, 45, 7)] {
                put(&mut s, v, &from(first, &DOWN[8 - n..]), 1);
            }
            put(&mut s, w, &[(36, 4), (37, 2), (38, 1)], 1);
            (53..59).for_each(|k| s[k] = 1);
            let tenths = (x.dut1_ms / 100) as i64;
            (0..tenths.abs() as usize).for_each(|k| s[if tenths > 0 { 1 } else { 9 } + k] |= 2);
            for (at, lo, hi) in [(54, 17, 24), (55, 25, 35), (56, 36, 38), (57, 39, 51)] {
                s[at] |= 2 * (1 - count(&s, lo, hi) % 2);
            }
            s[53] |= 2 * x.change as u8;
            s[58] |= 2 * (x.offset_min == 60) as u8;
            s[0] = 4;
        }
        _ => {
            let [y, _, _, w, h, min] = local(unix_s);
            let day = (unix_s + x.offset_min as i64 * 60).div_euclid(DAY_S) - day_of_year(y, 1).unwrap_or(0) / DAY_S + 1;
            put(&mut s, min, &[(1, 40), (2, 20), (3, 10), (5, 8), (6, 4), (7, 2), (8, 1)], 1);
            put(&mut s, h, &[(12, 20), (13, 10), (15, 8), (16, 4), (17, 2), (18, 1)], 1);
            put(&mut s, day, &[(22, 200), (23, 100), (25, 80), (26, 40), (27, 20), (28, 10), (30, 8), (31, 4), (32, 2), (33, 1)], 1);
            if x.code == Code::Jjy {
                (s[36], s[37]) = (count(&s, 12, 18) % 2, count(&s, 1, 8) % 2);
                if min != 15 && min != 45 {
                    put(&mut s, y, &from(41, DOWN), 1);
                    put(&mut s, w, &[(50, 4), (51, 2), (52, 1)], 1);
                    (s[53], s[54]) = (x.leap as u8, x.leap as u8);
                }
            } else {
                put(&mut s, y, &[(45, 80), (46, 40), (47, 20), (48, 10), (50, 8), (51, 4), (52, 2), (53, 1)], 1);
                (s[36], s[37], s[38]) = ((x.dut1_ms >= 0) as u8, (x.dut1_ms < 0) as u8, (x.dut1_ms >= 0) as u8);
                put(&mut s, x.dut1_ms.abs() as i64 / 100, &from(40, &[8, 4, 2, 1]), 1);
                (s[56], s[57]) = (x.leap as u8, x.change as u8);
            }
            [0, 9, 19, 29, 39, 49, 59].into_iter().for_each(|k| s[k] = 2);
        }
    }
    s
}

/// The phases of a minute of WWVB.
fn phases_of(unix_s: i64) -> [u8; 60] {
    let minutes = (unix_s - Y2000_S) / 60;
    let mut b = [0u8; 60];
    b[..13].copy_from_slice(&SYNC_T);
    (0..5).for_each(|k| b[17 - k] = parity_of(minutes, k));
    MINUTES_AT.iter().enumerate().for_each(|(k, &at)| b[at] = (minutes >> (25 - k) & 1) as u8);
    b[19] = b[46];
    // no daylight saving, nothing announced
    (b[47], b[51], b[52]) = (1, 1, 1);
    b
}

/// A frame of e-CzasPL.
fn frame_of(x: &Sent, unix_s: i64) -> Vec<u8> {
    let hours = x.offset_min as u64 / 60;
    let flags = (hours & 1) << 6 | (hours >> 1) << 5 | (x.leap as u64) << 4 | (x.change as u64) << 2;
    let v = (((unix_s - Y2000_S) / 3) as u64) << 7 | flags;
    let mut b = HEAD.to_vec();
    b.extend((0..37).rev().map(|k| ((v ^ MASK) >> k & 1) as u8));
    // the parity that makes all six sums zero, a symbol at a time through a register
    let generator = (0..6).fold(vec![1u8], |g, j| {
        let root = power(9 + j);
        let mut next = vec![0u8; g.len() + 1];
        for (k, c) in g.iter().enumerate() {
            next[k] ^= c;
            next[k + 1] ^= times(*c, root);
        }
        next
    });
    let mut rest: Vec<u8> = b[27..63].chunks(4).map(|c| value(c) as u8).chain([0; 6]).collect();
    for k in 0..9 {
        let lead = rest[k];
        generator.iter().enumerate().for_each(|(j, g)| rest[k + j] ^= times(lead, *g));
    }
    b.extend(rest[9..].iter().flat_map(|n| (0..4).rev().map(move |k| n >> k & 1)));
    let crc = crc8(&b[24..64]);
    b.extend((0..8).rev().map(|k| crc >> k & 1));
    b
}

/// How the signals arrive.
#[derive(Clone, Copy, Debug, Default)]
pub struct Path {
    /// As `voice::Air::noise`.
    pub noise: f32,
    /// How far off the receiver is tuned.
    pub off_hz: f64,
    /// How much faster than the receiver's the stations' clocks are.
    pub drift_ppm: f64,
}

/// The stations on the air from `start_s` (seconds since 1970 UTC), as a receiver at `fs` hears them around `center_hz`.
pub fn synth(sent: &[Sent], start_s: f64, seconds: f64, fs: f64, center_hz: f64, path: Path, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let n = (seconds * fs) as usize;
    let mut out: Vec<Complex32> = (0..n).map(|_| Complex32::new(path.noise * g.next(), path.noise * g.next())).collect();
    // the power and the phase hold for a millisecond at a time
    let hold = (fs / 1000.0).round() as usize;
    for x in sent {
        let hz = x.hz - center_hz + path.off_hz;
        let (mut minute, mut shapes, mut turns, mut before) = (i64::MIN, [0; 60], [0; 60], [0; 60]);
        let (mut slot, mut frame, mut next, mut angle) = (i64::MIN, Vec::new(), Vec::new(), 0f64);
        for (k, chunk) in out.chunks_mut(hold).enumerate() {
            let i = k * hold;
            let t = start_s + i as f64 / fs * (1.0 + path.drift_ppm * 1e-6);
            let mut level = x.power;
            if x.code == Code::ECzas {
                let at = t.div_euclid(3.0) as i64;
                if at != slot {
                    slot = at;
                    frame = if next.is_empty() { frame_of(x, slot * 3) } else { next };
                    next = frame_of(x, slot * 3 + 3);
                }
                let bit = (t.rem_euclid(3.0) / BIT_S) as usize;
                let one = frame.get(bit).copied().unwrap_or(if bit < 134 { 1 } else { (LEAD >> (149 - bit.min(149)) & 1) as u8 });
                let goal = if one == 1 { 0.0 } else { -TAU / 10.0 };
                // a turn takes 4 ms
                angle += (goal - angle).clamp(-TAU / 40.0, TAU / 40.0);
            } else if x.code == Code::Als162 {
                // a second's swings begin before it, in the minute before for the first one
                let ahead = t + SWING_BEFORE_S;
                let at = ahead.div_euclid(60.0) as i64;
                if at != minute {
                    (minute, shapes) = (at, minute_of(x, at * 60));
                }
                let shape = shapes[ahead.rem_euclid(60.0) as usize];
                let s = ahead.rem_euclid(1.0) - SWING_BEFORE_S;
                // the other data: a new angle to go to every 25 ms
                let any = ahead as i64 % 97 * 31;
                let to = |k: usize| if (1..28).contains(&k) { ((any as usize + k * k * 7) % 5 % 3) as f64 - 1.0 } else { 0.0 };
                let step = (s - 0.15).clamp(0.0, 0.7) / 0.025;
                let other = to(step as usize) + step.fract() * (to(step as usize + 1) - to(step as usize));
                angle = if s < 0.15 { swing(shape, s) } else if shape == 2 { 0.0 } else { other };
            } else {
                let at = t.div_euclid(60.0) as i64;
                if at != minute {
                    (minute, shapes) = (at, minute_of(x, at * 60));
                    if x.code == Code::Wwvb {
                        (before, turns) = (phases_of(at * 60 - 60), phases_of(at * 60));
                    }
                }
                let s = t.rem_euclid(60.0);
                if !x.code.full(shapes[s as usize], s.fract()) {
                    level *= match x.code {
                        Code::Dcf77 => 0.15,
                        Code::Msf => 0.0,
                        Code::Jjy => 0.1,
                        _ => 0.14,
                    };
                }
                let turned = if s < 0.1 { before[59] } else { turns[(s - 0.1) as usize] };
                angle = if turned == 1 { TAU / 2.0 } else { 0.0 };
            }
            let turn = Complex32::from_polar(1.0, (TAU * hz / fs) as f32);
            let mut v = Complex32::from_polar(level, ((TAU * (hz * i as f64 / fs).fract()) + angle) as f32);
            for o in chunk {
                *o += v;
                v *= turn;
            }
        }
    }
    out
}

/// Whether Europe has summer time: from the last Sunday of March to that of October, 01:00 UTC.
fn european_summer(unix_s: i64) -> bool {
    let year = date_of(unix_s.div_euclid(DAY_S)).0 as i64;
    let last_sunday = |month| {
        let day = (date_ms(year, month, 31).unwrap_or(0.0) / 1000.0) as i64 / DAY_S;
        (day - (day + 4) % 7) * DAY_S + 3600
    };
    (last_sunday(3)..last_sunday(10)).contains(&unix_s)
}

/// Where the demo's receiver is tuned.
pub const DEMO_HZ: f64 = 187.75e3;

/// What the demo hears in the `seconds` from `start_s` (seconds since 1970 UTC): the German, the British, the French and
/// the Polish station, and two that send telegrams.
pub fn demo(start_s: f64, seconds: f64, fs: f64, seed: u64) -> Vec<Complex32> {
    let summer = european_summer(start_s as i64) as i32 * 60;
    let sent = [(Code::Dcf77, 77.5e3, 0.12), (Code::Msf, 60e3, 0.05), (Code::Als162, 162e3, 0.2), (Code::ECzas, 225e3, 0.2)].map(|(code, hz, power)| {
        let x = Sent::new(code, hz);
        Sent { power, offset_min: x.offset_min + summer, ..x }
    });
    let mut out = synth(&sent, start_s, seconds, fs, DEMO_HZ, Path { noise: 0.1, off_hz: 0.0, drift_ppm: 0.0 }, seed);
    for ((hz, _), power) in efr::STATIONS.into_iter().zip([0.1, 0.06]) {
        efr::send(&mut out, fs, hz - DEMO_HZ, start_s, power, 60 + summer, 0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 48e3;
    const CENTER: f64 = 65e3;
    /// 2026-12-02 22:29 UTC.
    const T0: i64 = 1_796_250_540;

    fn heard(sent: &[Sent], start_s: f64, seconds: f64, path: Path) -> Listener {
        let mut l = Listener::new(FS, CENTER);
        // in pieces, as they come from the radio
        synth(sent, start_s, seconds, FS, CENTER, path, 5).chunks(7001).for_each(|c| {
            l.push(c);
        });
        l
    }

    #[test]
    fn german_and_british_minutes_with_the_tuning_and_the_clock_off() {
        let sent = [Sent::new(Code::Dcf77, 77.5e3), Sent { dut1_ms: -100, ..Sent::new(Code::Msf, 60e3) }];
        let path = Path { noise: 0.3, off_hz: 4.0, drift_ppm: 60.0 };
        let l = heard(&sent, T0 as f64 - 7.3, 130.0, path);
        let s = &l.summary.stations;
        assert_eq!(s.iter().map(|s| (s.id, s.count, s.unix_s, s.offset_min)).collect::<Vec<_>>(), [("MSF", 2, T0 + 120, 0), ("DCF77", 2, T0 + 120, 60)]);
        assert_eq!(s.iter().map(|s| s.dut1_ms).collect::<Vec<_>>(), [Some(-100), None]);
        for s in s {
            assert!((s.at_s - 127.3 * (1.0 - 60e-6)).abs() < 0.004, "{}: {}", s.id, s.at_s);
        }
        let beats = &l.summary.beats;
        assert_eq!(beats.iter().map(|b| (b.id, b.seconds.len(), b.marked, b.missed)).collect::<Vec<_>>(), [("MSF", 2, true, 0), ("DCF77", 2, true, 0)]);
    }

    #[test]
    fn a_french_minute_with_the_tuning_and_the_clock_off() {
        let sent = [Sent { offset_min: 120, change: true, ..Sent::new(Code::Als162, 162e3) }];
        let path = Path { noise: 0.3, off_hz: -9.0, drift_ppm: -60.0 };
        let mut l = Listener::new(FS, 150e3);
        synth(&sent, T0 as f64 - 7.3, 130.0, FS, 150e3, path, 6).chunks(7001).for_each(|c| {
            l.push(c);
        });
        let s = &l.summary.stations[0];
        assert_eq!((s.id, s.count, s.unix_s, s.offset_min, s.summer, s.change, s.leap), ("ALS162", 2, T0 + 120, 120, Some(true), true, false));
        assert!((s.at_s - 127.3 * (1.0 + 60e-6)).abs() < 0.004, "{}", s.at_s);
        let b = &l.summary.beats[0];
        assert_eq!((b.id, b.seconds.len(), b.marked, b.missed), ("ALS162", 2, true, 0));
    }

    #[test]
    fn a_french_minute_as_it_was_sent() {
        // from the air, 2 December 2026: the minute before 22:30 UTC, with something in seconds 3 to 5 that the paper has not
        let sent = shapes("0001110000 0000000010 1000011001 1000110100 0011001001 011001000M");
        let r = read_als162(&sent).expect("a minute");
        assert_eq!(r, Reading { unix_s: T0 + 60, offset_min: 60, summer: Some(false), change: false, leap: false, dut1_ms: None });
        assert_eq!(minute_of(&Sent::new(Code::Als162, 162e3), T0)[15..], sent[15..]);
    }

    /// A minute as the documents write it: 0, 1 and M for the mark.
    fn shapes(s: &str) -> Vec<u8> {
        s.bytes().filter(|b| *b != b' ').map(|b| if b == b'M' { 2 } else { b - b'0' }).collect()
    }

    #[test]
    fn the_worked_example_of_nist() {
        // "Enhanced WWVB broadcast format", table 10: 4 July 2012, 17:30 UTC, in both codes
        let power = shapes("M01100000M 000100111M 000101000M 011000101M 010000001M 001001011M");
        let phase = shapes("0011101101 0001001000 0011001000 0110001101 0011010001 0110110110");
        let r = read_wwvb_power(&power).expect("the old code");
        assert_eq!(r, Reading { unix_s: 1_341_423_000, offset_min: 0, summer: Some(true), change: false, leap: false, dut1_ms: Some(400) });
        assert_eq!(read_wwvb_phase(&phase), Some(r.unix_s));
        assert_eq!((r.unix_s - Y2000_S) / 60, 6_578_970);
        for k in (0..60).filter(|k| ![29, 39, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58].contains(k)) {
            let mut wrong = phase.clone();
            wrong[k] ^= 1;
            assert_eq!(read_wwvb_phase(&wrong), None, "bit {k}");
        }
    }

    #[test]
    fn frames_of_e_czaspl_as_they_were_sent() {
        // from the air, 2 December 2026: 22:29:54, 22:30:00 and 22:30:03 UTC
        let bits = |time: u64, parity: u64, crc: u64| -> Vec<u8> {
            let of = |v: u64, n: u32| (0..n).rev().map(move |k| (v >> k & 1) as u8);
            HEAD[..24].iter().copied().chain(of(time, 40)).chain(of(parity, 24)).chain(of(crc, 8)).collect()
        };
        for (after, time, parity, crc) in [(54, 0xa2_37db_f66b, 0xbe1327, 0x43), (60, 0xa2_37db_f16b, 0x0d9548, 0x28), (63, 0xa2_37db_f1eb, 0x1a6401, 0xa1)] {
            let sent = bits(time, parity, crc);
            let r = read_eczas(&sent).expect("a frame");
            assert_eq!((r.unix_s, r.offset_min, r.summer), (T0 + after, 60, Some(false)));
            assert_eq!(frame_of(&Sent::new(Code::ECzas, 225e3), T0 + after), sent);
            // two symbols wrong are put right, a third is one too many
            let mut wrong = sent.clone();
            (wrong[31], wrong[32], wrong[70]) = (wrong[31] ^ 1, wrong[32] ^ 1, wrong[70] ^ 1);
            assert_eq!(read_eczas(&wrong), Some(r));
            wrong[50] ^= 1;
            assert_eq!(read_eczas(&wrong), None);
            // the last flag has only the checksum
            let mut wrong = sent;
            wrong[63] ^= 1;
            assert_eq!(read_eczas(&wrong), None);
        }
    }

    #[test]
    fn every_code_reads_back_what_was_sent() {
        let (day, year) = (DAY_S, 366 * DAY_S);
        for start in [T0, T0 + 91 * 60, T0 + 28 * day, T0 + 29 * day + 5400, T0 + 100 * day, T0 + year, T0 + 5 * year + 777 * 60] {
            let european = [(Code::Dcf77, [60, 120]), (Code::Als162, [60, 120]), (Code::ECzas, [60, 120]), (Code::Msf, [0, 60])];
            for (k, offsets) in european.into_iter().chain([(Code::Jjy, [540, 540]), (Code::Wwvb, [0, 0])]) {
                for (offset_min, change) in offsets.into_iter().zip([false, true]) {
                    let x = Sent { offset_min, change, leap: change, dut1_ms: if change { -300 } else { 200 }, ..Sent::new(k, 0.0) };
                    let (told, r) = match k {
                        Code::Dcf77 => (start + 60, read_dcf77(&minute_of(&x, start))),
                        Code::Msf => (start + 60, read_msf(&minute_of(&x, start))),
                        Code::Jjy => (start, read_jjy(&minute_of(&x, start))),
                        Code::Wwvb => (start, read_wwvb_power(&minute_of(&x, start))),
                        Code::Als162 => (start + 60, read_als162(&minute_of(&x, start))),
                        Code::ECzas => (start, read_eczas(&frame_of(&x, start))),
                    };
                    let r = r.unwrap_or_else(|| panic!("{k:?} at {start}"));
                    let summer = match k {
                        Code::Jjy => None,
                        Code::Wwvb => Some(false),
                        _ => Some(change),
                    };
                    assert_eq!((r.unix_s, r.offset_min, r.summer), (told, offset_min, summer), "{k:?}");
                    assert_eq!(r.change, change && k != Code::Jjy, "{k:?}");
                    assert_eq!(r.leap, change && !matches!(k, Code::Msf | Code::Als162), "{k:?}");
                    assert_eq!(r.dut1_ms, matches!(k, Code::Msf | Code::Wwvb).then_some(x.dut1_ms), "{k:?}");
                }
            }
            assert_eq!(read_wwvb_phase(&phases_of(start)), Some(start));
        }
    }

    #[test]
    fn one_wrong_bit_is_never_a_time() {
        let covered = |k: Code| -> Vec<usize> {
            match k {
                Code::Dcf77 => [0, 17, 18, 20].into_iter().chain(21..59).collect(),
                Code::Als162 => (17..59).collect(),
                Code::Msf => (17..60).collect(),
                _ => (1..38).filter(|k| k % 10 != 9 && *k != 38).chain(50..53).collect(),
            }
        };
        for (k, read) in [(Code::Dcf77, read_dcf77 as fn(&[u8]) -> Option<Reading>), (Code::Als162, read_als162), (Code::Msf, read_msf), (Code::Jjy, read_jjy)] {
            let sent = minute_of(&Sent::new(k, 0.0), T0);
            assert!(read(&sent).is_some());
            for i in covered(k) {
                let mut wrong = sent;
                wrong[i] ^= 1;
                assert_eq!(read(&wrong), None, "{k:?}, second {i}");
            }
        }
    }

    #[test]
    fn american_and_japanese_minutes() {
        let path = Path { noise: 0.2, off_hz: -3.0, drift_ppm: -40.0 };
        let sent = [Sent { dut1_ms: 300, ..Sent::new(Code::Wwvb, 60e3) }];
        let s = heard(&sent, T0 as f64 - 5.5, 128.0, path).summary;
        assert_eq!(s.stations.iter().map(|s| (s.id, s.count, s.unix_s, s.dut1_ms)).collect::<Vec<_>>(), [("WWVB", 2, T0 + 60, Some(300))]);
        assert!((s.stations[0].at_s - 65.5).abs() < 0.006, "{}", s.stations[0].at_s);
        assert_eq!((s.beats[0].id, s.beats[0].missed), ("WWVB", 0));
        // from 14 minutes past: the next one has a call sign where the year is
        let sent = [Sent::new(Code::Jjy, 60e3), Sent::new(Code::Jjy, 40e3 + 5e3)];
        let mut l = Listener::new(FS, 60e3);
        l.push(&synth(&sent[..1], T0 as f64 + 45.0 * 60.0 - 4.0, 190.0, FS, 60e3, path, 3));
        let s = &l.summary;
        assert_eq!(s.stations.iter().map(|s| (s.id, s.count, s.unix_s, s.offset_min, s.summer)).collect::<Vec<_>>(), [("JJY", 2, T0 + 47 * 60, 540, None)]);
        assert_eq!((s.beats[0].id, s.beats[0].missed), ("JJY", 0));
    }

    #[test]
    fn a_broadcaster_with_the_time_in_its_phase() {
        let sent = [Sent { offset_min: 120, ..Sent::new(Code::ECzas, 225e3) }];
        let mut iq = synth(&sent, T0 as f64 + 1.1, 20.0, FS, 220e3, Path { noise: 0.3, off_hz: -7.0, drift_ppm: 30.0 }, 9);
        // its programme, in the amplitude
        for (i, v) in iq.iter_mut().enumerate() {
            let t = i as f64 / FS;
            *v *= 1.0 + 0.4 * (TAU * 130.0 * t).sin() as f32 + 0.3 * (TAU * 900.0 * t).sin() as f32;
        }
        let mut l = Listener::new(FS, 220e3);
        iq.chunks(5000).for_each(|c| {
            l.push(c);
        });
        let s = &l.summary.stations[0];
        assert_eq!((s.id, s.count, s.unix_s, s.offset_min, s.summer), ("e-CzasPL", 6, T0 + 18, 120, Some(true)));
        assert!((s.at_s - 16.9).abs() < 0.004, "{}", s.at_s);
    }

    /// How many of 30 minutes are read at a noise, none of them wrong. 12 kS/s around the station alone, for speed.
    fn minutes_read(code: Code, hz: f64, noise: f32) -> usize {
        let (fs, center) = (12e3, hz - 500.0);
        let mut l = Listener::new(fs, center);
        let read = (0..30).filter(|&turn| {
            let start = T0 + turn * 60;
            let read = l.push(&synth(&[Sent::new(code, hz)], start as f64, 60.0, fs, center, Path { noise, off_hz: 2.0, drift_ppm: 0.0 }, turn as u64 + 7)) > 0;
            if read {
                let s = &l.summary.stations[0];
                assert_eq!(s.unix_s, T0 + (s.at_s / 60.0).round() as i64 * 60, "{code:?}, noise {noise}");
            }
            read
        });
        read.count()
    }

    #[test]
    fn a_weak_station_is_read_or_missed_but_never_wrong() {
        // the first two pushes have no whole minute yet. At the last level, 400 minutes gave 209 readings and no wrong one
        let read = [0.2, 0.7, 1.4].map(|noise| minutes_read(Code::Dcf77, 77.5e3, noise));
        assert!(read[0] == 28 && read[1] >= 26 && (5..25).contains(&read[2]), "{read:?}");
    }

    #[test]
    fn a_weak_french_station_too() {
        // from 0.3 to 2, 2800 minutes gave 1169 readings and no wrong one
        let read = [0.6, 1.1].map(|noise| minutes_read(Code::Als162, 162e3, noise));
        assert!(read[0] >= 26 && (3..25).contains(&read[1]), "{read:?}");
    }

    #[test]
    fn a_french_minute_with_silence_in_it_is_no_time() {
        let (fs, center) = (12e3, 161.5e3);
        let mut iq = synth(&[Sent::new(Code::Als162, 162e3)], T0 as f64 - 2.0, 126.0, fs, center, Path::default(), 1);
        // two seconds, so that the parity may hold
        iq[(23.8 * fs) as usize..(25.8 * fs) as usize].fill(Complex32::default());
        let mut l = Listener::new(fs, center);
        assert_eq!(iq.chunks(6000).map(|c| l.push(c)).sum::<usize>(), 1, "{:?}", l.summary);
        assert_eq!((l.summary.stations[0].unix_s, l.summary.beats[0].missed), (T0 + 120, 1));
        // and nothing but silence
        let mut l = Listener::new(fs, center);
        assert_eq!(l.push(&vec![Complex32::default(); 100 * fs as usize]), 0);
        assert!(l.summary.beats.is_empty(), "{:?}", l.summary);
    }

    #[test]
    fn a_gap_in_the_stream_is_no_dash() {
        let fs = 12e3;
        for (code, hz) in [(Code::Dcf77, 77.5e3), (Code::Msf, 60e3), (Code::Jjy, 40e3), (Code::Wwvb, 60e3)] {
            let clean = synth(&[Sent::new(code, hz)], T0 as f64 - 2.0, 66.0, fs, hz - 500.0, Path { noise: 0.05, ..Path::default() }, 1);
            let read = |iq: &[Complex32]| {
                let mut l = Listener::new(fs, hz - 500.0);
                iq.chunks(6000).map(|c| l.push(c)).sum::<usize>()
            };
            assert_eq!(read(&clean), 1, "{code:?}");
            // two seconds, so that the parity may hold
            for s in 15..57 {
                let mut iq = clean.clone();
                iq[((s as f64 + 1.9) * fs) as usize..((s as f64 + 4.1) * fs) as usize].fill(Complex32::default());
                assert_eq!(read(&iq), 0, "{code:?}, seconds {s} and {}", s + 1);
            }
            // while a crackle in the middle of a second is heard through
            let mut iq = clean;
            for s in (13..60).step_by(20) {
                iq[((s as f64 + 2.6) * fs) as usize..((s as f64 + 2.8) * fs) as usize].iter_mut().for_each(|v| *v *= 3.0);
            }
            assert_eq!(read(&iq), 1, "{code:?} with a crackle");
        }
    }

    #[test]
    fn noise_a_carrier_and_morse_are_no_clock() {
        for center in [77e3, 161.5e3] {
            let mut iq = synth(&[], 0.0, 200.0, 12e3, center, Path { noise: 0.3, ..Default::default() }, 8);
            for (i, v) in iq.iter_mut().enumerate() {
                let t = i as f64 / 12e3;
                // a carrier for a minute, then dashes, one a second for a while
                let on = t < 60.0 || (t < 130.0 && t.fract() > 0.3) || (t > 130.0 && (t / 0.7).fract() > 0.4);
                *v += Complex32::from_polar(if on { 0.1 } else { 0.0 }, (TAU * (500.0 * t).fract()) as f32);
            }
            let mut l = Listener::new(12e3, center);
            for c in iq.chunks(6000) {
                assert_eq!(l.push(c), 0);
                // the dashes beat like DCF77 for a while, but no power is a beat of ALS162
                assert!(center < 100e3 || l.summary.beats.is_empty(), "{:.1} s: {:?}", l.seconds(), l.summary);
            }
            assert!(l.summary.stations.is_empty() && l.summary.beats.is_empty(), "{:?}", l.summary);
        }
    }

    #[test]
    fn a_wide_stream_and_the_demo() {
        let mut l = Listener::new(2e6, DEMO_HZ);
        assert_eq!((l.channels.len(), l.efr.len()), (5, 3));
        // half a second at a time, as the demo makes it
        for k in 0..132 {
            l.push(&demo(T0 as f64 - 2.0 + 0.5 * k as f64, 0.5, 2e6, k));
        }
        let mut s = l.summary.stations.clone();
        s.sort_by(|a, b| a.hz.total_cmp(&b.hz));
        let last = |id| if id == "DCF49" || id == "HGA22" { T0 + 62 } else { T0 + 60 };
        assert_eq!(s.iter().map(|s| (s.id, s.unix_s - last(s.id))).collect::<Vec<_>>(), ["MSF", "DCF77", "DCF49", "HGA22", "ALS162", "e-CzasPL"].map(|id| (id, 0)));
        assert!(s.iter().all(|s| (s.at_s + (T0 - 2 - s.unix_s) as f64).abs() < 0.004), "{s:?}");
    }

    #[test]
    fn summer_time_in_europe() {
        // 29 March and 25 October 2026, 01:00 UTC
        for (at, before) in [(1_774_746_000, false), (1_792_890_000, true)] {
            assert_eq!((european_summer(at - 1), european_summer(at)), (before, !before));
        }
    }
}
