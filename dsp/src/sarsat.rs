//! Distress beacons of Cospas-Sarsat on 406.0-406.1 MHz, of the first generation (C/S T.001): ships' EPIRBs, aircraft's
//! ELTs, people's PLBs and ships' silent alarms. They call satellites, which pass the message on to rescuers: whose the
//! beacon is, and where it is when it knows. A beacon sends for half a second every 50 s, a self-test only once.
//!
//! A burst is 160 ms of bare carrier, then 400 bit/s in two phases, 1.1 rad to either side of the carrier, each bit there
//! and back (biphase-L). The message is 112 or 144 bits: 15 ones, a frame sync that is another one in a self-test, 61 bits
//! of data with a BCH code that mends three errors, and in the long one 26 more with a code that mends two.
//!
//! A personal beacon is somebody in distress, so it leaves here without its number and its position, only with whether it
//! sends one (`Heard::shown`), and so does one that doesn't say what it is on. A ship and an aircraft are named the way
//! they are in AIS and ADS-B.
//!
//! Beacons of the second generation (C/S T.018, spread spectrum) are not read. Checked on synthetic bursts, and on the
//! example that the specification gives, only.

use std::collections::{HashMap, VecDeque};
use std::f64::consts::TAU;
use std::sync::{Arc, OnceLock};

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::narrow::Narrow;

/// The band of the beacons, and its middle.
pub const BAND_HZ: (f64, f64) = (406.0e6, 406.1e6);
const MIDDLE_HZ: f64 = 406.05e6;

// ---------- the message ----------

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Beacon {
    /// The 15 hexadecimal digits that a beacon is registered under, without its position.
    pub id: String,
    /// "epirb", "elt", "plb", "ssas" (a ship's silent alarm), "reference" (a transmitter the system measures itself with)
    /// or None when the message doesn't say.
    pub kind: Option<&'static str>,
    /// The country it is registered in, as the first three digits of a ship's number (MID).
    pub mid: u16,
    /// A self-test, or a protocol made for tests.
    pub test: bool,
    /// The alert is called off (ELT(DT) only).
    pub cancelled: bool,
    pub mmsi: Option<String>,
    pub call: Option<String>,
    pub registration: Option<String>,
    pub icao: Option<String>,
    /// An airline's three letters.
    pub operator: Option<String>,
    pub serial: Option<u32>,
    /// The number of the model's type approval.
    pub approval: Option<u16>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// It sent a position, which is left out.
    pub withheld: bool,
    /// How far off the position may be by its resolution, metres.
    pub within_m: Option<u32>,
    /// From, to, metres above the sea; the second is None above 10 km.
    pub altitude_m: Option<(u32, Option<u32>)>,
    /// "fire", "flooding", "collision", "grounding", "listing", "sinking", "disabled", "abandoning", "medical".
    pub nature: Vec<&'static str>,
    /// How it was switched on: true by itself, false by hand. None when it only says what it can do.
    pub automatic: Option<bool>,
    /// It sends on 121.5 MHz as well, for finding it from near.
    pub homing: bool,
}

impl Beacon {
    /// Somebody's own, as far as the message lets one know: a country's own protocol, those for tests and two kinds of
    /// serial number don't say what carries the beacon.
    pub fn personal(&self) -> bool {
        !matches!(self.kind, Some("epirb" | "elt" | "ssas" | "reference"))
    }
}

const SYNC_ONES: usize = 15;
const FRAME: [u8; 9] = [0, 0, 0, 1, 0, 1, 1, 1, 1];
/// The frame sync of a self-test, which satellites ignore.
const FRAME_TEST: [u8; 9] = [0, 1, 1, 0, 1, 0, 0, 0, 0];
const HEAD: usize = SYNC_ONES + FRAME.len();
const SHORT: usize = 112;
const LONG: usize = 144;

/// A BCH code: its check bits, and which bits of the word a remainder says are wrong.
struct Code {
    generator: u64,
    checks: usize,
    len: usize,
    mends: usize,
    /// The remainder of an error in each bit, the first bit first, and the bit of a remainder.
    single: Vec<u64>,
    by: HashMap<u64, usize>,
}

impl Code {
    fn new(generator: u64, checks: usize, len: usize, mends: usize) -> Self {
        let mut c = Self { generator, checks, len, mends, single: Vec::new(), by: HashMap::new() };
        for i in 0..len {
            let mut word = vec![0; len];
            word[i] = 1;
            let r = c.remainder(&word);
            c.single.push(r);
            c.by.insert(r, i);
        }
        c
    }

    fn remainder(&self, word: &[u8]) -> u64 {
        word.iter().fold(0, |r, &b| {
            let r = r << 1 | b as u64;
            if r >> self.checks & 1 == 1 { r ^ self.generator } else { r }
        })
    }

    fn encode(&self, data: &[u8]) -> Vec<u8> {
        let mut word = data.to_vec();
        word.resize(self.len, 0);
        let r = self.remainder(&word);
        (0..self.checks).rev().map(|i| (r >> i & 1) as u8).collect()
    }

    /// Puts the word right, and says how many bits were wrong; None when there were too many.
    fn mend(&self, word: &mut [u8]) -> Option<usize> {
        let r = self.remainder(word);
        let wrong = self.wrong(r, self.mends, 0)?;
        wrong.iter().for_each(|&i| word[i] ^= 1);
        Some(wrong.len())
    }

    /// The fewest bits from `from` on that give the remainder.
    fn wrong(&self, r: u64, most: usize, from: usize) -> Option<Vec<usize>> {
        if r == 0 {
            return Some(Vec::new());
        }
        if most == 0 {
            return None;
        }
        if let Some(&i) = self.by.get(&r).filter(|&&i| i >= from) {
            return Some(vec![i]);
        }
        (2..=most).find_map(|n| {
            (from..self.len).find_map(|i| self.wrong(r ^ self.single[i], n - 1, i + 1).filter(|w| w.len() < n).map(|mut w| { w.push(i); w }))
        })
    }
}

fn codes() -> &'static [Code; 2] {
    static CODES: OnceLock<[Code; 2]> = OnceLock::new();
    CODES.get_or_init(|| [Code::new(0b10_0110_1101_1001_1110_0011, 21, 82, 3), Code::new(0b1_0101_0011_1001, 12, 38, 2)])
}

/// The modified Baudot code, six bits a character.
const BAUDOT: [(u8, char); 38] = [
    (0b111000, 'A'), (0b110011, 'B'), (0b101110, 'C'), (0b110010, 'D'), (0b110000, 'E'), (0b110110, 'F'), (0b101011, 'G'),
    (0b100101, 'H'), (0b101100, 'I'), (0b111010, 'J'), (0b111110, 'K'), (0b101001, 'L'), (0b100111, 'M'), (0b100110, 'N'),
    (0b100011, 'O'), (0b101101, 'P'), (0b111101, 'Q'), (0b101010, 'R'), (0b110100, 'S'), (0b100001, 'T'), (0b111100, 'U'),
    (0b101111, 'V'), (0b111001, 'W'), (0b110111, 'X'), (0b110101, 'Y'), (0b110001, 'Z'), (0b011000, '-'), (0b010111, '/'),
    (0b001101, '0'), (0b011101, '1'), (0b011001, '2'), (0b010000, '3'), (0b001010, '4'), (0b000001, '5'), (0b010101, '6'),
    (0b011100, '7'), (0b001100, '8'), (0b000011, '9'),
];
const SPACE: u8 = 0b100100;

/// A message by the numbers its bits have in the specification, from 1.
struct Bits<'a>(&'a [u8]);

impl Bits<'_> {
    fn of(&self, from: usize, to: usize) -> u32 {
        self.0[from - 1..to].iter().fold(0, |v, &b| v << 1 | b as u32)
    }

    fn is(&self, at: usize) -> bool {
        self.0[at - 1] == 1
    }

    /// Characters of `size` bits, a letter's first bit left out when they have five; None for what isn't in the code, or
    /// for spaces alone.
    fn text(&self, from: usize, n: usize, size: usize) -> Option<String> {
        let mut out = String::new();
        for k in 0..n {
            let at = from + k * size;
            let code = self.of(at, at + size - 1) as u8 | if size == 5 { 0b100000 } else { 0 };
            if code != SPACE {
                out.push(BAUDOT.iter().find(|c| c.0 == code)?.1);
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// Degrees in steps of `1 / per`, the hemisphere before them.
    fn degrees(&self, from: usize, to: usize, per: f64) -> f64 {
        self.of(from + 1, to) as f64 / per
    }

    /// A finer position's share: the sign, then minutes and steps of four seconds, in degrees.
    fn finer(&self, from: usize, minutes: usize) -> Option<f64> {
        let (m, s) = (self.of(from + 1, from + minutes), self.of(from + minutes + 1, from + minutes + 4));
        (s < 15).then(|| (m as f64 * 60.0 + s as f64 * 4.0) / 3600.0 * if self.is(from) { 1.0 } else { -1.0 })
    }
}

/// What a message says, from its bits after mending. `second`: whether the second field's code held. None for one that no
/// beacon sends.
fn read(bits: &[u8], test: bool, second: bool) -> Option<Beacon> {
    let b = Bits(bits);
    let long = b.is(25);
    let mid = b.of(27, 36) as u16;
    // the countries' numbers (ITU's MID)
    if !(200..=799).contains(&mid) {
        return None;
    }
    let mut out = Beacon { mid, test, ..Default::default() };
    // the identity has nothing in the place of the position
    let mut own = bits[25..85].to_vec();
    let mut place = None;
    if b.is(26) {
        let maritime = user(&b, &mut out);
        if long && second && b.of(37, 39) != 0b100 && b.of(37, 39) != 0 {
            place = Some((b.is(108), b.of(109, 115) as f64 + b.of(116, 119) as f64 / 15.0, b.is(120), b.of(121, 128) as f64 + b.of(129, 132) as f64 / 15.0, 5200));
        }
        if !long && b.of(37, 39) != 0b100 && b.of(37, 39) != 0 && b.is(107) {
            out.nature = nature(b.of(109, 112), maritime);
        }
    } else {
        if !long {
            return None;
        }
        let (from, lat, lon, per, within, lat2, lon2, minutes) = match b.of(37, 40) {
            0b0010..=0b0111 | 0b1100 | 0b1110 => (65, (65, 74), (75, 85), 4.0, 20_000, 113, 123, 5),
            0b1000 | 0b1010 | 0b1011 | 0b1111 => (59, (59, 71), (72, 85), 30.0, 2600, 113, 120, 2),
            0b1101 | 0b1001 => (67, (67, 75), (76, 85), 2.0, 40_000, 115, 124, 4),
            _ => return None,
        };
        location(&b, &mut out);
        let called_off = b.of(37, 40) == 0b1001 && b.of(67, 85) == 0b1_1111_1010_1_1111_1101_0;
        out.cancelled = called_off;
        // degrees that are all ones: not known
        let national = per == 30.0;
        let whole = |(from, to): (usize, usize)| if national { b.of(from + 1, to - 5) as f64 + b.of(to - 4, to) as f64 / 30.0 } else { b.degrees(from, to, per) };
        let known = |(from, to): (usize, usize)| (from + 1..=if national { to - 5 } else { to }).any(|i| !b.is(i));
        if !called_off && known(lat) && known(lon) {
            let mut at = (b.is(lat.0), whole(lat), b.is(lon.0), whole(lon), within);
            // ELT(DT)s send the operator's letters there from time to time
            let turning = b.of(37, 40) == 0b1001 && b.of(113, 114) == 0;
            let finer = second && !turning && (!national || b.is(110));
            if let Some((dlat, dlon)) = b.finer(lat2, minutes).zip(b.finer(lon2, minutes)).filter(|_| finer) {
                at = (at.0, at.1 + dlat, at.2, at.3 + dlon, 90);
            }
            place = Some(at);
        }
        let mut k = |from: usize, bits: &str| bits.bytes().enumerate().for_each(|(i, c)| own[from + i - 26] = c - b'0');
        match from {
            65 => k(65, "011111111101111111111"),
            59 => k(59, "011111110000001111111100000"),
            _ => k(67, "0111111110111111111"),
        }
        if second && b.of(37, 40) == 0b1001 && !called_off {
            details(&b, &mut out);
        } else if second && b.of(37, 40) == 0b1101 {
            out.homing = b.is(108);
        } else if second {
            out.homing = b.is(112);
        }
    }
    if let Some((south, lat, west, lon, within)) = place.filter(|p| (0.0..=90.0).contains(&p.1) && (0.0..=180.0).contains(&p.3)) {
        out.lat = Some(if south { -lat } else { lat });
        out.lon = Some(if west { -lon } else { lon });
        out.within_m = Some(within);
    }
    out.id = own.chunks(4).map(|c| format!("{:X}", c.iter().fold(0, |v, &b| v << 1 | b))).collect();
    Some(out)
}

/// The user protocols: whose the beacon is, in its first field. Gives whether it is a ship's.
fn user(b: &Bits, out: &mut Beacon) -> bool {
    out.homing = b.of(84, 85) == 1;
    match b.of(37, 39) {
        0b010 => {
            out.kind = Some("epirb");
            match b.text(40, 6, 6) {
                Some(t) if t.len() == 6 && t.bytes().all(|c| c.is_ascii_digit()) => out.mmsi = Some(format!("{:03}{t}", out.mid)),
                t => out.call = t,
            }
            true
        }
        0b110 => {
            out.kind = Some("epirb");
            let end: String = (0..3).filter_map(|k| char::from_digit(b.of(64 + 4 * k, 67 + 4 * k), 10)).collect();
            out.call = b.text(40, 4, 6).map(|t| t + &end);
            true
        }
        0b001 => {
            out.kind = Some("elt");
            out.registration = b.text(40, 7, 6);
            false
        }
        0b011 => {
            let kind = b.of(40, 42);
            out.kind = match kind {
                0b000 | 0b001 | 0b011 => Some("elt"),
                0b010 | 0b100 => Some("epirb"),
                0b110 => Some("plb"),
                _ => None,
            };
            match kind {
                0b011 => out.icao = Some(format!("{:06X}", b.of(44, 67))),
                0b001 => (out.operator, out.serial) = (b.text(44, 3, 6), Some(b.of(62, 73))),
                _ => out.serial = Some(b.of(44, 63)),
            }
            out.approval = b.is(43).then(|| b.of(74, 83) as u16);
            matches!(kind, 0b010 | 0b100)
        }
        0b111 => {
            out.test = true;
            false
        }
        0b000 => {
            out.kind = Some("reference");
            out.homing = false;
            false
        }
        // a country's own, whose bits only it can read
        _ => {
            out.homing = false;
            false
        }
    }
}

/// The location protocols: whose the beacon is, in fewer bits.
fn location(b: &Bits, out: &mut Beacon) {
    let ship = |digits: u32| (digits < 1_000_000).then(|| format!("{:03}{digits:06}", out.mid));
    match b.of(37, 40) {
        0b0010 => (out.kind, out.mmsi) = (Some("epirb"), ship(b.of(41, 60))),
        0b1100 => (out.kind, out.mmsi) = (Some("ssas"), ship(b.of(41, 60))),
        0b0011 => (out.kind, out.icao) = (Some("elt"), Some(format!("{:06X}", b.of(41, 64)))),
        0b0101 => (out.kind, out.operator, out.serial) = (Some("elt"), b.text(41, 3, 5), Some(b.of(56, 64))),
        p @ (0b0100 | 0b0110 | 0b0111) => {
            out.kind = Some(match p { 0b0100 => "elt", 0b0110 => "epirb", _ => "plb" });
            (out.approval, out.serial) = (Some(b.of(41, 50) as u16), Some(b.of(51, 64)));
        }
        p @ (0b1000 | 0b1010 | 0b1011) => {
            out.kind = Some(match p { 0b1000 => "elt", 0b1010 => "epirb", _ => "plb" });
            out.serial = Some(b.of(41, 58));
        }
        0b1110 | 0b1111 => out.test = true,
        // with an answer to the beacon: Galileo's return link
        0b1101 => {
            let ship_s = b.of(43, 46) == 0b1111;
            out.kind = match (b.of(41, 42), ship_s) {
                (0, false) => Some("elt"),
                (0 | 1, _) => Some("epirb"),
                (2, _) => Some("plb"),
                _ => None,
            };
            out.test |= b.of(41, 42) == 3;
            if ship_s {
                out.mmsi = ship(b.of(47, 66));
            } else {
                (out.approval, out.serial) = ((b.of(41, 42) < 3).then(|| [2000, 1000, 3000][b.of(41, 42) as usize] + b.of(43, 52) as u16), Some(b.of(53, 66)));
            }
        }
        // set off in flight
        _ => {
            out.kind = Some("elt");
            let own = b.of(43, 66);
            if own == 0 || own == 0xFF_FFFF {
                out.test = true;
                return;
            }
            match b.of(41, 42) {
                0 => out.icao = Some(format!("{own:06X}")),
                1 => (out.operator, out.serial) = (b.text(43, 3, 5), Some(b.of(58, 66))),
                2 => (out.approval, out.serial) = (Some(b.of(43, 52) as u16), Some(b.of(53, 66))),
                _ => {}
            }
        }
    }
}

/// What a beacon set off in flight says besides: how, and how high.
fn details(b: &Bits, out: &mut Beacon) {
    const STEPS_M: [u32; 15] = [0, 400, 800, 1200, 1600, 2200, 2800, 3400, 4000, 4800, 5600, 6600, 7600, 8800, 10_000];
    out.automatic = match b.of(107, 108) {
        0 => Some(false),
        1 | 2 => Some(true),
        _ => None,
    };
    let step = b.of(109, 112) as usize;
    out.altitude_m = STEPS_M.get(step).map(|&from| (from, STEPS_M.get(step + 1).copied()));
    if b.of(113, 114) == 0 && b.of(115, 117) == 0 {
        // ZLR: the aircraft has none
        out.operator = out.operator.take().or(b.text(118, 3, 5).filter(|t| t != "ZLR"));
    }
}

/// The nature of distress that somebody set on the beacon.
fn nature(code: u32, maritime: bool) -> Vec<&'static str> {
    if maritime {
        ["", "fire", "flooding", "collision", "grounding", "listing", "sinking", "disabled", "abandoning"].get(code as usize).filter(|n| !n.is_empty()).copied().into_iter().collect()
    } else {
        [(8, "fire"), (4, "medical"), (2, "disabled")].into_iter().filter(|n| code & n.0 != 0).map(|n| n.1).collect()
    }
}

// ---------- the burst ----------

/// The rate of the whole band.
const RATE: usize = 120_000;
/// The spectra that carriers are looked for in: 10 ms each, twice as often.
const WINDOW: usize = RATE / 100;
const HOP: usize = WINDOW / 2;
/// A carrier has to last for so many of them, of the 31 that fit in 160 ms.
const LASTS: usize = 22;
/// How many times stronger than the noise it has to be on average.
const STANDS: f32 = 4.0;

/// The rate of one beacon, twelve samples a bit, and what is left of the band around it.
const FINE: f64 = 4800.0;
const BY: usize = RATE / FINE as usize;
const HALF_HZ: f64 = 1300.0;
const BIT_S: f64 = 1.0 / 400.0;
const CARRIER_S: f64 = 0.16;
/// The longest burst, and what is around it in the piece that is read.
const PIECE_S: f64 = 0.62;
/// How far off a beacon's clock may be, and more.
const CLOCK: f64 = 0.012;
/// So many bits of the sync and the first code may be wrong together: more, and noise would pass for a message once in
/// some thousand tries.
const WRONG: usize = 3;

/// One burst read.
struct Burst {
    beacon: Beacon,
    hz: f64,
    /// The strength against the noise in the same 100 Hz, dB.
    db: f32,
    /// When it began, in samples of the band.
    at: u64,
}

/// Reads the burst whose carrier is near `hz` (off the middle) in a piece of the band.
fn burst(x: &[Complex32], hz: f64) -> Option<(Beacon, f64, f64)> {
    let mut x = x.to_vec();
    Mixer::new(hz, RATE as f64).process(&mut x);
    let taps = lowpass(8 * BY, HALF_HZ, RATE as f64);
    let late = (taps.len() - 1) as f64 / 2.0 / BY as f64;
    let mut y = Vec::new();
    ComplexDecimator::new(taps, BY).process(&x, &mut y);
    // the carrier's phase from the mean of eight bits around: what the data adds to it cancels out within a bit
    let sum: Vec<Complex64> = std::iter::once(Complex64::default()).chain(y.iter().scan(Complex64::default(), |s, v| { *s += Complex64::new(v.re as f64, v.im as f64); Some(*s) })).collect();
    let n = y.len();
    let half = (4.0 * BIT_S * FINE) as usize;
    let side: Vec<f64> = (0..n)
        .map(|i| {
            let mean = sum[(i + half).min(n)] - sum[i.saturating_sub(half)];
            (Complex64::new(y[i].re as f64, y[i].im as f64) * mean.conj()).im / (mean.norm() + 1e-12)
        })
        .collect();
    let level: Vec<f64> = std::iter::once(0.0).chain(side.iter().scan(0.0, |s, v| { *s += v; Some(*s) })).collect();
    let upto = |t: f64| {
        let t = t.clamp(0.0, n as f64 - 1e-6);
        level[t as usize] + (level[(t as usize + 1).min(n)] - level[t as usize]) * t.fract()
    };
    // a one goes ahead of the carrier first, then behind it
    let bit = |start: f64, long: f64, k: usize| {
        let a = start + k as f64 * long;
        2.0 * upto(a + long / 2.0) - upto(a) - upto(a + long)
    };
    let sync = |test: bool| std::iter::repeat_n(1u8, SYNC_ONES).chain(if test { FRAME_TEST } else { FRAME }).map(|b| if b == 1 { 1.0 } else { -1.0 }).collect::<Vec<f64>>();
    let nominal = BIT_S * FINE;
    let last = n as f64 - SHORT as f64 * nominal * (1.0 - CLOCK);
    // the best place for either sync, and for either the wrong way round (a radio may have the band mirrored). Data may
    // look like the one that wasn't sent, so the code decides between them
    let mut places: Vec<(f64, f64, f64, bool)> = Vec::new();
    for test in [false, true] {
        let signs = sync(test);
        let mut best = [(0.0f64, 0.0, nominal, test); 2];
        for clock in [-0.008, 0.0, 0.008] {
            let long = nominal * (1.0 + clock);
            for k in 0..(last.max(0.0) as usize) {
                let fit: f64 = signs.iter().enumerate().map(|(i, s)| s * bit(k as f64, long, i)).sum();
                let b = &mut best[(fit < 0.0) as usize];
                if fit.abs() > b.0.abs() {
                    *b = (fit, k as f64, long, test);
                }
            }
        }
        places.extend(best);
    }
    places.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
    places.into_iter().find_map(|(fit, near, near_long, test)| {
        // the clock and the beginning by all the bits of a short message
        let (mut start, mut long, mut most) = (near, near_long, 0.0);
        for c in -12..=12 {
            let l = nominal * (1.0 + c as f64 / 12.0 * CLOCK);
            for k in -8..=8 {
                let s = near + k as f64 * 0.5;
                let all: f64 = (0..SHORT).map(|i| bit(s, l, i).abs()).sum();
                if all > most {
                    (start, long, most) = (s, l, all);
                }
            }
        }
        let way = fit.signum();
        let room = ((n as f64 - start) / long + 0.2) as usize;
        let mut bits: Vec<u8> = (0..LONG.min(room)).map(|i| (bit(start, long, i) * way > 0.0) as u8).collect();
        if bits.len() < SHORT {
            return None;
        }
        let off = sync(test).iter().zip(&bits).filter(|(s, b)| (**s > 0.0) != (**b == 1)).count();
        let [first, second] = codes();
        let mended = first.mend(&mut bits[HEAD..106])?;
        if off + mended > WRONG {
            return None;
        }
        let held = bits.len() == LONG && bits[HEAD] == 1 && second.mend(&mut bits[106..LONG]).is_some();
        let beacon = read(&bits, test, held)?;
        // the carrier's own frequency, by how the phase of the mean turns through the burst
        let at = |i: usize| sum[(i + half).min(n)] - sum[i.saturating_sub(half)];
        let (from, to) = ((start as usize + half).min(n - 1), ((start + 104.0 * long) as usize).min(n - 1));
        let turned: Complex64 = (from..to).step_by(half).map(|i| at(i + half) * at(i).conj()).sum();
        let hz = hz + turned.arg() / TAU * FINE / half as f64;
        Some((beacon, hz, (start - late) / FINE - CARRIER_S))
    })
}

/// Looks for carriers that appear, and reads what follows them.
struct Finder {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// The power of each frequency in the last spectra, and its sum.
    rows: VecDeque<Vec<f32>>,
    sums: Vec<f32>,
    /// The next spectrum's first sample.
    at: u64,
    /// The sample until which something is on each frequency.
    held: Vec<u64>,
    /// What to read, once all of it is there: the first sample, the frequency and the strength.
    due: Vec<(u64, f64, f32)>,
}

impl Finder {
    fn new() -> Self {
        let window = (0..WINDOW).map(|i| (0.5 - 0.5 * (TAU * (i as f64 + 0.5) / WINDOW as f64).cos()) as f32).collect();
        Self { fft: FftPlanner::new().plan_fft_forward(WINDOW), window, rows: VecDeque::new(), sums: vec![0.0; WINDOW], at: 0, held: vec![0; WINDOW], due: Vec::new() }
    }

    fn push(&mut self, narrow: &mut Narrow) -> Vec<Burst> {
        while self.at + WINDOW as u64 <= narrow.all() {
            let mut x = narrow.piece(self.at, WINDOW);
            x.iter_mut().zip(&self.window).for_each(|(v, w)| *v *= w);
            self.fft.process(&mut x);
            let row: Vec<f32> = x.iter().map(|v| v.norm_sqr()).collect();
            self.sums.iter_mut().zip(&row).for_each(|(s, v)| *s += v);
            self.rows.push_back(row);
            if self.rows.len() > LASTS {
                let old = self.rows.pop_front().unwrap();
                self.sums.iter_mut().zip(&old).for_each(|(s, v)| *s -= v);
            }
            self.at += HOP as u64;
            if self.rows.len() == LASTS {
                self.look();
            }
        }
        let all = narrow.all();
        let long = (PIECE_S * RATE as f64) as usize;
        let ready: Vec<_> = self.due.extract_if(.., |d| d.0 + long as u64 <= all).collect();
        let out = ready.into_iter().filter_map(|(from, hz, db)| burst(&narrow.piece(from, long), hz).map(|(beacon, off, at_s)| Burst { beacon, hz: MIDDLE_HZ + off, db, at: (from as f64 + at_s * RATE as f64).max(0.0) as u64 })).collect();
        let keep = self.due.iter().map(|d| d.0).min().unwrap_or(self.at).min(self.at.saturating_sub(((LASTS + 12) * HOP) as u64));
        narrow.drop_before(keep);
        out
    }

    /// Carriers that weren't there before.
    fn look(&mut self) {
        // within the band and a little more, by the frequencies' order from the lowest
        let reach = (56e3 / (RATE as f64 / WINDOW as f64)) as i64;
        let bin = |k: i64| k.rem_euclid(WINDOW as i64) as usize;
        let mut sorted: Vec<f32> = (-reach..=reach).map(|k| self.sums[bin(k)]).collect();
        let half = sorted.len() / 2;
        let floor = *sorted.select_nth_unstable_by(half, f32::total_cmp).1 + 1e-20;
        for k in -reach..=reach {
            let v = self.sums[bin(k)] / floor;
            if self.held[bin(k)] > self.at {
                if v > STANDS / 2.0 {
                    self.held[bin(k)] = self.held[bin(k)].max(self.at + HOP as u64 + 1);
                }
                continue;
            }
            // the highest around, and in each spectrum of the time, not a crackle in some of them
            let top = || (1..=8).all(|d| self.sums[bin(k)] >= self.sums[bin(k - d)] && self.sums[bin(k)] > self.sums[bin(k + d)]);
            let steady = || self.rows.iter().filter(|r| r[bin(k)] * LASTS as f32 > 0.25 * self.sums[bin(k)]).count() >= LASTS - 3;
            if v < STANDS || !top() || !steady() {
                continue;
            }
            // its data will be on the frequencies beside it
            (k - 8..=k + 8).for_each(|d| self.held[bin(d)] = self.at + (PIECE_S * RATE as f64) as u64);
            let (a, b, c) = (self.sums[bin(k - 1)].ln(), self.sums[bin(k)].ln(), self.sums[bin(k + 1)].ln());
            let finer = (0.5 * (a - c) / (a - 2.0 * b + c)).clamp(-0.5, 0.5);
            let hz = (k as f64 + finer as f64) * RATE as f64 / WINDOW as f64;
            let from = self.at.saturating_sub(((LASTS + 10) * HOP) as u64);
            self.due.push((from, hz, 10.0 * (v - 1.0).max(0.1).log10()));
        }
    }
}

// ---------- listening ----------

/// A beacon heard, with what its last message said.
#[derive(Clone, Debug, Serialize)]
pub struct Heard {
    #[serde(flatten)]
    pub beacon: Beacon,
    pub hz: f64,
    pub db: f32,
    pub bursts: u32,
    /// Seconds from the beginning of the stream.
    pub first_s: f64,
    pub last_s: f64,
}

impl Heard {
    /// What the app gets: a person's beacon without its number and its position. Two of them are told apart by where in
    /// the band they are, as each keeps to its own frequency within some hertz.
    fn shown(&self) -> Heard {
        let b = &self.beacon;
        if !b.personal() {
            return self.clone();
        }
        let id = format!("{} {} {:.0}", if b.kind.is_some() { "PLB" } else { "beacon" }, b.mid, self.hz / 1e3);
        let beacon = Beacon { id, kind: b.kind, mid: b.mid, test: b.test, cancelled: b.cancelled, withheld: b.lat.is_some(), nature: b.nature.clone(), automatic: b.automatic, homing: b.homing, ..Beacon::default() };
        Heard { beacon, ..self.clone() }
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// The latest at the end.
    pub beacons: Vec<Heard>,
    pub bursts: u32,
}

/// The whole band at once, from a stream tuned to `center_hz`.
pub struct Listener {
    fs: f64,
    samples: u64,
    narrow: Narrow,
    finder: Finder,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self { fs, samples: 0, narrow: Narrow::new(fs, MIDDLE_HZ - center_hz, RATE, 0.0), finder: Finder::new(), summary: Summary::default() }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.samples += iq.len() as u64;
        self.narrow.push(iq);
        for b in self.finder.push(&mut self.narrow) {
            let at_s = self.narrow.seconds(b.at as f64).max(0.0);
            self.summary.add(b, at_s);
        }
    }
}

impl Summary {
    pub fn shown(&self) -> Summary {
        Summary { beacons: self.beacons.iter().map(Heard::shown).collect(), bursts: self.bursts }
    }

    fn add(&mut self, b: Burst, at_s: f64) {
        self.bursts += 1;
        // a self-test and an alert of the same beacon are two things
        let old = self.beacons.iter().position(|h| h.beacon.id == b.beacon.id && h.beacon.test == b.beacon.test).map(|i| self.beacons.remove(i));
        let mut now = Heard { beacon: b.beacon, hz: b.hz, db: b.db, bursts: 1, first_s: at_s, last_s: at_s };
        if let Some(old) = old {
            (now.bursts, now.first_s) = (old.bursts + 1, old.first_s);
            // a burst whose second field was lost has the place in its first field alone, and one of some has no place
            let coarse = |h: &Heard| h.beacon.within_m.unwrap_or(u32::MAX);
            if coarse(&now) > coarse(&old) && !now.beacon.cancelled {
                (now.beacon.lat, now.beacon.lon, now.beacon.within_m) = (old.beacon.lat, old.beacon.lon, old.beacon.within_m);
            }
            now.beacon.operator = now.beacon.operator.or(old.beacon.operator);
        }
        self.beacons.push(now);
        if self.beacons.len() > KEPT {
            self.beacons.remove(0);
        }
    }
}

const KEPT: usize = 200;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub beacons: Vec<Heard>,
}

/// The beacons whose bursts are in a capture. None without any.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let mut l = Listener::new(fs, center_hz);
    l.push(iq);
    // the end of a burst that ends with the capture
    l.push(&vec![Complex32::default(); (0.3 * fs) as usize]);
    (!l.summary.beacons.is_empty()).then(|| Report { beacons: l.summary.shown().beacons })
}

// ---------- made-up beacons ----------

/// The bits of a message field after field, for the tests and the demo.
#[derive(Clone, Default)]
pub struct Fields(Vec<u8>);

impl Fields {
    pub fn put(mut self, value: u32, bits: usize) -> Self {
        self.0.extend((0..bits).rev().map(|i| (value >> i & 1) as u8));
        self
    }

    /// Text in the modified Baudot code, to the right of the field; five bits a letter without the first one.
    pub fn text(self, t: &str, n: usize, size: usize) -> Self {
        let mut out = self;
        for c in format!("{t:>n$}").chars() {
            let code = BAUDOT.iter().find(|b| b.1 == c).map_or(SPACE, |b| b.0);
            out = out.put(code as u32 & ((1 << size) - 1), size);
        }
        out
    }

    /// The whole transmission: the syncs, the first field (61 bits from the format flag on) with its code, and what comes
    /// after it, with a code of its own in a long message.
    pub fn message(self, after: Fields, test: bool) -> Vec<u8> {
        let [first, second] = codes();
        assert_eq!(self.0.len(), 61);
        let mut out: Vec<u8> = std::iter::repeat_n(1, SYNC_ONES).chain(if test { FRAME_TEST } else { FRAME }).collect();
        out.extend(&self.0);
        out.extend(first.encode(&self.0));
        out.extend(&after.0);
        if self.0[0] == 1 {
            out.extend(second.encode(&after.0));
        }
        assert_eq!(out.len(), if self.0[0] == 1 { LONG } else { SHORT });
        out
    }
}

/// A position of the standard location protocols: the 21 bits of the first field, and the second field's 26.
pub fn standard_place(lat: f64, lon: f64) -> (Fields, Fields) {
    let rough = |v: f64| (v.abs() * 4.0).round() as u32;
    let finer = |v: f64| {
        let off = ((v.abs() - rough(v) as f64 / 4.0) * 900.0).round() as i32;
        Fields::default().put((off >= 0) as u32, 1).put(off.unsigned_abs() / 15, 5).put(off.unsigned_abs() % 15, 4)
    };
    let mut second = Fields::default().put(0b110111, 6);
    second.0.extend(finer(lat).0.into_iter().chain(finer(lon).0));
    (Fields::default().put((lat < 0.0) as u32, 1).put(rough(lat), 9).put((lon < 0.0) as u32, 1).put(rough(lon), 10), second)
}

/// A beacon's burst at `offset_hz` of a stream of `fs`: the carrier, then the bits. `clock`: how many times faster they
/// come than they should.
pub fn modulate(bits: &[u8], fs: f64, offset_hz: f64, clock: f64, amp: f32) -> Vec<Complex32> {
    const SWING: f64 = 1.1;
    const RISE_S: f64 = 150e-6;
    let n = ((CARRIER_S + bits.len() as f64 * BIT_S / clock) * fs) as usize;
    let half = BIT_S / 2.0 / clock;
    // the phase during each half of a bit, none before the first and after the last
    let phase = |k: i64| match usize::try_from(k).ok().and_then(|k| bits.get(k / 2).map(|b| (*b == 1) == (k % 2 == 0))) {
        Some(ahead) => if ahead { SWING } else { -SWING },
        None => 0.0,
    };
    (0..n)
        .map(|i| {
            let t = i as f64 / fs;
            let x = (t - CARRIER_S) / half;
            let k = x.floor();
            let into = ((x - k) * half / RISE_S).min(1.0);
            let p = phase(k as i64 - 1) + (phase(k as i64) - phase(k as i64 - 1)) * into;
            Complex32::from_polar(amp, ((TAU * (offset_hz * t).fract()) + p) as f32)
        })
        .collect()
}

/// The demo sends a burst so often, seconds, the first after a while.
const DEMO_EVERY_S: f64 = 12.0;
const DEMO_FIRST_S: f64 = 3.6;

/// Adds what of the demo's beacons falls in `x`, which begins with sample `from`: a ship's alert from `at`, and each
/// fourth time a self-test of somebody's PLB.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, from: u64, at: (f64, f64)) {
    let (rough, finer) = standard_place(at.0, at.1);
    let mut epirb = Fields::default().put(0b10, 2).put(261, 10).put(0b0010, 4).put(123_456, 20).put(0, 4);
    epirb.0.extend(rough.0);
    let plb = Fields::default().put(0b01, 2).put(261, 10).put(0b011, 3).put(0b110, 3).put(1, 1).put(20_261, 20).put(0, 10).put(204, 10).put(1, 2);
    let end = from + x.len() as u64;
    let first = ((from as f64 / fs - DEMO_FIRST_S - 1.0) / DEMO_EVERY_S).floor().max(0.0) as u64;
    for k in first.. {
        let start = ((k as f64 * DEMO_EVERY_S + DEMO_FIRST_S) * fs) as u64;
        if start >= end {
            return;
        }
        let burst = if k % 4 == 1 {
            modulate(&plb.clone().message(Fields::default().put(0, 6), true), fs, 406.031e6 - center_hz, 1.002, 0.25)
        } else {
            modulate(&epirb.clone().message(finer.clone(), false), fs, 406.0372e6 - center_hz, 0.997, 0.2)
        };
        for i in start.max(from)..(start + burst.len() as u64).min(end) {
            x[(i - from) as usize] += burst[(i - start) as usize];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    const FS: f64 = 1_140_000.0;
    const CENTER: f64 = 406.15e6;

    fn add_noise(x: &mut [Complex32], p: f64, seed: u64) {
        let mut g = Lcg(seed);
        let a = p.sqrt() as f32;
        x.iter_mut().for_each(|v| *v += Complex32::new((0..6).map(|_| g.next()).sum::<f32>(), (0..6).map(|_| g.next()).sum::<f32>()) * a);
    }

    /// The bursts in a second and a half of noise each. `db`: the carrier against the noise in 1 Hz.
    fn hear(messages: &[(Vec<u8>, f64)], clock: f64, db: f64) -> Listener {
        let mut l = Listener::new(FS, CENTER);
        for (k, (bits, hz)) in messages.iter().enumerate() {
            let mut x = vec![Complex32::default(); (1.5 * FS) as usize];
            let at = ((0.4 + 0.07 * (k % 6) as f64) * FS) as usize;
            modulate(bits, FS, hz - CENTER, clock, 1.0).into_iter().enumerate().for_each(|(i, v)| x[at + i] += v);
            add_noise(&mut x, FS / 10f64.powf(db / 10.0), k as u64 + 3);
            x.chunks(50_000).for_each(|c| l.push(c));
        }
        l
    }

    fn one(bits: Vec<u8>) -> Beacon {
        let l = hear(&[(bits, 406.028e6)], 1.0, 60.0);
        assert_eq!(l.summary.beacons.len(), 1, "{:?}", l.summary);
        assert!((l.summary.beacons[0].hz - 406.028e6).abs() < 2.0, "{}", l.summary.beacons[0].hz);
        assert!((l.summary.beacons[0].first_s - 0.4).abs() < 0.005, "{}", l.summary.beacons[0].first_s);
        l.summary.beacons[0].beacon.clone()
    }

    fn bits_of(hex: &str) -> Vec<u8> {
        hex.chars().flat_map(|c| { let v = c.to_digit(16).unwrap(); (0..4).rev().map(move |i| (v >> i & 1) as u8) }).collect()
    }

    /// The examples of T.001's Annex B.
    #[test]
    fn the_specifications_examples() {
        let sent = bits_of("56E680400220200965525 0".replace(' ', "").as_str());
        let mut bits: Vec<u8> = std::iter::repeat_n(1, SYNC_ONES).chain(FRAME).collect();
        bits.extend(&sent);
        assert_eq!(codes()[0].encode(&sent[..61]), sent[61..82]);
        let b = one(bits);
        assert_eq!((b.id.as_str(), b.kind, b.mid, b.test, b.homing), ("ADCD00800440401", Some("epirb"), 366, false, true));
        assert!(b.nature.is_empty() && b.lat.is_none());
        let place = Fields::default().put(1, 1).put(0, 1).put(43, 7).put(8, 4).put(0, 1).put(1, 8).put(7, 4);
        assert_eq!(codes()[1].encode(&place.0), [0, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 1]);
    }

    #[test]
    fn who_and_where_by_each_protocol() {
        let head = |long: u32, user: u32, mid: u32| Fields::default().put(long, 1).put(user, 1).put(mid, 10);
        let near = |b: &Beacon, lat: f64, lon: f64, by: f64| assert!((b.lat.unwrap() - lat).abs() < by && (b.lon.unwrap() - lon).abs() < by, "{b:?}");
        let with = |mut a: Fields, b: Fields| { a.0.extend(b.0); a };
        // a ship by its number, sinking
        let b = one(head(0, 1, 261).put(0b010, 3).text("123456", 6, 6).text("0", 1, 6).put(0, 2).put(1, 2).message(Fields::default().put(0b110110, 6), false));
        assert_eq!((b.kind, b.mmsi.as_deref(), b.nature.as_slice(), b.homing), (Some("epirb"), Some("261123456"), &["sinking"][..], true));
        // by its call sign, in both ways
        let b = one(head(0, 1, 261).put(0b010, 3).text("SPAB", 6, 6).text("0", 1, 6).put(0, 4).message(Fields::default().put(0, 6), false));
        assert_eq!((b.call.as_deref(), b.mmsi), (Some("SPAB"), None));
        let b = one(head(0, 1, 261).put(0b110, 3).text("SPAB", 4, 6).put(0x12A, 12).text("0", 1, 6).put(0, 4).message(Fields::default().put(0, 6), false));
        assert_eq!(b.call.as_deref(), Some("SPAB12"));
        // an aircraft by its registration, on fire, with somebody hurt, at 4 minutes' resolution or none
        let b = one(head(0, 1, 261).put(0b001, 3).text("SP-ABC", 7, 6).put(0, 4).message(Fields::default().put(0b101100, 6), false));
        assert_eq!((b.kind, b.registration.as_deref(), b.nature.as_slice(), b.lat), (Some("elt"), Some("SP-ABC"), &["fire", "medical"][..], None));
        let place = Fields::default().put(1, 1).put(1, 1).put(10, 7).put(8, 4).put(1, 1).put(20, 8).put(7, 4);
        let b = one(head(1, 1, 261).put(0b001, 3).text("SP-ABC", 7, 6).put(0, 4).message(place, false));
        near(&b, -10.533, -20.467, 0.001);
        // by its address, an airline's by its letters, and a person's by its number
        let serial = |kind: u32| head(0, 1, 261).put(0b011, 3).put(kind, 3).put(1, 1);
        let last = || Fields::default().put(0, 6);
        let b = one(serial(0b011).put(0x48_ABCD, 24).put(0, 6).put(77, 10).put(1, 2).message(last(), false));
        assert_eq!((b.icao.as_deref(), b.approval), (Some("48ABCD"), Some(77)));
        let b = one(serial(0b001).text("ABC", 3, 6).put(321, 12).put(77, 10).put(1, 2).message(last(), false));
        assert_eq!((b.operator.as_deref(), b.serial), (Some("ABC"), Some(321)));
        let b = one(serial(0b110).put(4321, 20).put(0, 10).put(77, 10).put(1, 2).message(last(), true));
        assert_eq!((b.kind, b.serial, b.test), (Some("plb"), Some(4321), true));
        // the standard location protocol, with a position and without
        let ship = || head(1, 0, 261).put(0b0010, 4).put(123_456, 20).put(0, 4);
        let (rough, finer) = standard_place(-10.1234, 20.4321);
        let b = one(with(ship(), rough).message(finer, false));
        near(&b, -10.1234, 20.4321, 0.0006);
        let none = Fields::default().put(0b0_1111_1111_1, 10).put(0b0_1111_1111_11, 11);
        let c = one(with(ship(), none).message(Fields::default().put(0b110111, 6).put(0b1_00000_1111, 10).put(0b1_00000_1111, 10), true));
        assert_eq!((c.lat, c.id, c.mmsi.as_deref(), c.test), (None, b.id, Some("261123456"), true));
        // a country's own
        let place = Fields::default().put(0, 1).put(10, 7).put(3, 5).put(0, 1).put(20, 8).put(13, 5);
        let finer = Fields::default().put(0b110111, 6).put(0b1_01_0011, 7).put(0b0_00_0101, 7).put(0, 6);
        let b = one(with(head(1, 0, 261).put(0b1011, 4).put(4321, 18), place).message(finer, false));
        near(&b, 10.0 + 6.0 / 60.0 + 72.0 / 3600.0, 20.0 + 26.0 / 60.0 - 20.0 / 3600.0, 1e-6);
        assert_eq!((b.kind, b.serial), (Some("plb"), Some(4321)));
        // Galileo's return link
        let place = || Fields::default().put(0, 1).put(21, 8).put(1, 1).put(40, 9);
        let finer = Fields::default().put(0b01_1000_01, 8).put(0b0_0011_0010, 9).put(0b1_0001_0000, 9);
        let b = one(with(head(1, 0, 261).put(0b1101, 4).put(0b10, 2).put(42, 10).put(4321, 14), place()).message(finer, false));
        near(&b, 10.5 - 188.0 / 3600.0, -20.0 - 60.0 / 3600.0, 1e-6);
        assert_eq!((b.kind, b.approval, b.serial, b.homing), (Some("plb"), Some(3042), Some(4321), true));
        // one set off in flight, whose operator comes in turns with the position, and the end of its alert
        let flight = || head(1, 0, 261).put(0b1001, 4).put(0, 2).put(0x48_ABCD, 24);
        let turns = Fields::default().put(0b01_1000_00, 8).put(0, 3).text("ABC", 3, 5);
        let b = one(with(flight(), place()).message(turns, false));
        assert_eq!((b.icao.as_deref(), b.operator.as_deref(), b.automatic, b.altitude_m, b.within_m), (Some("48ABCD"), Some("ABC"), Some(true), Some((4000, Some(4800))), Some(40_000)));
        let over = Fields::default().put(0b1_1111_1010, 9).put(0b1_1111_1101_0, 10);
        let c = one(with(flight(), over).message(Fields::default().put(0b0011_1100, 8).put(0b0_1111_0000, 9).put(0b0_1111_0000, 9), false));
        assert_eq!((c.cancelled, c.lat, c.id), (true, None, b.id));
        // what no beacon sends
        assert!(read(&head(0, 0, 261).put(0, 49).message(last(), false), false, false).is_none());
    }

    /// Whose a personal beacon is and where it is stay out of what the app gets, in each protocol that has them.
    #[test]
    fn a_person_stays_unnamed() {
        let (rough, finer) = standard_place(10.1234, 20.4321);
        let with = |mut head: Fields, place: Fields| {
            head.0.extend(place.0);
            head
        };
        let own = with(Fields::default().put(0b10, 2).put(261, 10).put(0b0111, 4).put(77, 10).put(4321, 14), rough);
        let l = hear(&[(own.message(finer, false), 406.0281e6)], 1.0, 50.0);
        let (full, shown) = (&l.summary.beacons[0].beacon, &l.summary.shown().beacons[0]);
        assert_eq!((full.kind, full.serial, full.lat.is_some()), (Some("plb"), Some(4321), true));
        let b = &shown.beacon;
        assert_eq!((b.kind, b.mid, b.test, b.withheld, b.id.as_str()), (Some("plb"), 261, false, true, "PLB 261 406028"));
        assert_eq!((b.serial, b.approval, b.lat, b.lon, b.within_m), (None, None, None, None, None));
        assert!(!serde_json::to_string(shown).unwrap().contains(&full.id));
        // nor does the app get them of a beacon that doesn't say what it is on: a country's own protocol, two kinds of
        // serial number, and the protocols for tests
        let user = |long: u32, protocol: u32| Fields::default().put(long, 1).put(1, 1).put(261, 10).put(protocol, 3);
        let last = || Fields::default().put(0, 6);
        let place = || Fields::default().put(1, 1).put(0, 1).put(10, 7).put(8, 4).put(0, 1).put(20, 8).put(7, 4);
        let (rough, finer) = standard_place(10.1234, 20.4321);
        for (what, bits, placed) in [
            ("national", user(0, 0b100).put(4321, 46).message(last(), false), false),
            ("serial 101", user(1, 0b011).put(0b101, 3).put(1, 1).put(4321, 20).put(0, 10).put(77, 10).put(1, 2).message(place(), false), true),
            ("serial 111", user(1, 0b011).put(0b111, 3).put(1, 1).put(4321, 20).put(0, 10).put(77, 10).put(1, 2).message(place(), false), true),
            ("test", user(1, 0b111).put(4321, 46).message(place(), false), true),
            ("standard test", with(Fields::default().put(0b10, 2).put(261, 10).put(0b1110, 4).put(4321, 24), rough).message(finer, false), true),
        ] {
            let l = hear(&[(bits, 406.0281e6)], 1.0, 50.0);
            let (full, shown) = (&l.summary.beacons[0].beacon, &l.summary.shown().beacons[0]);
            assert_eq!((full.kind, full.lat.is_some()), (None, placed), "{what}");
            let b = &shown.beacon;
            assert_eq!((b.id.as_str(), b.kind, b.mid, b.test, b.withheld), ("beacon 261 406028", None, 261, full.test, placed), "{what}");
            assert_eq!((b.serial, b.approval, b.lat, b.lon, b.within_m), (None, None, None, None, None), "{what}");
            assert!(!serde_json::to_string(shown).unwrap().contains(&full.id), "{what}");
        }
    }

    /// Several at once, near each other and off in clock, and the same one again.
    #[test]
    fn a_band_of_them() {
        let plb = |n: u32| Fields::default().put(0b01, 2).put(261, 10).put(0b011, 3).put(0b110, 3).put(0, 1).put(n, 20).put(0, 22).message(Fields::default().put(0, 6), false);
        for clock in [0.991, 1.009] {
            let l = hear(&[(plb(1), 406.022e6), (plb(2), 406.0761e6), (plb(1), 406.0221e6), (plb(3), 406.0405e6)], clock, 50.0);
            assert_eq!(l.summary.beacons.iter().map(|b| (b.beacon.serial.unwrap(), b.bursts)).collect::<Vec<_>>(), [(2, 1), (1, 2), (3, 1)]);
        }
        let mut x = vec![Complex32::default(); (1.5 * FS) as usize];
        for (n, hz) in [(1, 406.022e6), (2, 406.0295e6), (3, 406.0761e6)] {
            modulate(&plb(n), FS, hz - CENTER, 1.0, 1.0).into_iter().enumerate().for_each(|(i, v)| x[i + 300_000 + 40_000 * n as usize] += v);
        }
        add_noise(&mut x, FS / 1e5, 9);
        let r = report(&x, FS, CENTER).unwrap();
        assert_eq!(r.beacons.len(), 3, "{r:?}");
        // the band the wrong way round
        let mirrored: Vec<Complex32> = x.iter().map(|v| v.conj()).collect();
        assert_eq!(report(&mirrored, FS, 2.0 * MIDDLE_HZ - CENTER).unwrap().beacons.len(), 3);
    }

    /// A carrier that stays, a carrier with speech, crackles, and noise: nothing.
    #[test]
    fn nothing_else() {
        let mut l = Listener::new(FS, CENTER);
        let speech = crate::am::synth_voice(FS, 3.0, 3);
        for k in 0..20u64 {
            let mut x: Vec<Complex32> = (0..(FS / 2.0) as usize)
                .map(|i| {
                    let t = (k as f64 * 0.5 * FS + i as f64) / FS;
                    let tone = |hz: f64, a: f32| Complex32::from_polar(a, (TAU * ((hz - CENTER) * t).fract()) as f32);
                    let on = ((t * 1.7) as u64 % 2 == 0) as u32 as f32;
                    let s = speech[(t * FS) as usize % speech.len()];
                    tone(406.01e6, 0.3) + tone(406.06e6, on) + Complex32::from_polar(1.0, (TAU * ((406.09e6 - CENTER) * t).fract()) as f32 + 1.1 * s) + tone(406.03e6, if (t * 40.0) as u64 % 7 == 0 { 3.0 } else { 0.0 })
                })
                .collect();
            add_noise(&mut x, FS / 1e5, k + 1);
            l.push(&x);
        }
        for k in 0..60u64 {
            let mut x = vec![Complex32::default(); (FS / 2.0) as usize];
            add_noise(&mut x, 1.0, 100 + k);
            l.push(&x);
        }
        assert!(l.summary.beacons.is_empty(), "{:?}", l.summary);
    }

    /// How weak a beacon may be.
    #[test]
    #[ignore]
    fn measure() {
        let plb = |n: u32| Fields::default().put(0b01, 2).put(261, 10).put(0b011, 3).put(0b110, 3).put(0, 1).put(n, 20).put(0, 22).message(Fields::default().put(0, 6), false);
        for db in [40.0, 38.0, 36.0, 35.0, 34.0, 33.0, 32.0, 31.0, 30.0] {
            let all: Vec<_> = (0..40).map(|n| (plb(n), 406.02e6 + 1.37e3 * n as f64)).collect();
            let l = hear(&all, 1.004, db);
            println!("{db} dBHz: {} of 40, wrong {}", l.summary.bursts, l.summary.beacons.iter().filter(|b| b.beacon.serial.is_none_or(|s| s >= 40)).count());
        }
    }
}
