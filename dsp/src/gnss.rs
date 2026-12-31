//! GNSS: which navigation satellites are in view and how well each is heard, from their open ranging codes alone. On the
//! ground they lie some 20 dB under the noise, and correlating with a satellite's own code finds it: for every carrier
//! offset the satellite's motion and the radio's clock may give, the correlation at every code phase at once is one
//! inverse FFT. On 1575.42 MHz, all at 1.023 Mchip/s:
//! - GPS, L1 C/A: a Gold code of 1023 chips, a millisecond, under 50 bit/s (IS-GPS-200). Japan's QZSS and the geostationary
//!   satellites that carry corrections (SBAS) send codes of the same family.
//! - Galileo, E1: two codes of 4092 chips, 4 ms, one under 250 symbols/s and one a pilot, both on BOC(1,1) (OS SIS ICD).
//! - BeiDou, B1C: a pilot of 10230 chips, 10 ms, on BOC(1,1), from its third generation (BDS-SIS-ICD-B1C).
//! Beside it:
//! - BeiDou, B1I, on 1561.098 MHz: a code of 2046 chips, a millisecond, from all its satellites (BDS-SIS-ICD-B1I).
//! - GLONASS, G1: one code of 511 chips for all, each satellite on a channel of its own, 562.5 kHz apart around 1602 MHz.
//!
//! On L1 GPS goes first. The satellites found say how far the radio's clock is off, which leaves the codes of the others
//! fewer offsets to try; where not one of GPS is heard, the others are not looked for.
//! A fix would also give the receiver's position. That stays out: it would tell where the radio is.

use std::f64::consts::PI;
use std::ops::RangeInclusive;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

/// GPS L1, Galileo E1 and BeiDou B1C.
pub const L1_HZ: f64 = 1_575.42e6;
/// BeiDou B1I.
pub const B1I_HZ: f64 = 1_561.098e6;
/// GLONASS G1: channel 0, and the distance between channels.
pub const G1_HZ: f64 = 1_602.0e6;
const G1_STEP_HZ: f64 = 562.5e3;
const G1_CHANNELS: RangeInclusive<i16> = -7..=6;
const CHIPS: usize = 1023;
/// The rate the capture is brought to: a millisecond's 2048 samples make a fast FFT.
pub(crate) const FS: f64 = 2.048e6;
/// What is kept of the capture on each side of L1: nearly all of C/A, and two thirds of BOC(1,1).
const BAND_HZ: f64 = 1.0e6;
/// The part of the capture that is looked at.
const SPAN_S: f64 = 0.05;
/// Skipped at the start of a capture, while the radio's gain settles.
const SETTLE_S: f64 = 0.005;
/// How far the radio's own reference may move a carrier: 5 ppm at L1.
pub(crate) const REFERENCE_HZ: f64 = 8e3;
/// One offset in this many goes on after the first look.
const PASSED: usize = 8;
/// The best offsets after all stretches, whose code phases are weighed closely.
const WEIGHED: usize = 2;
/// A GPS peak this much weaker than another satellite's, a whole number of kHz from its carrier, is the other's code
/// leaking through (Gold codes keep their cross-correlation 24 dB down).
const LEAK_DB: f32 = 17.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Gps,
    Sbas,
    Qzss,
    Galileo,
    Beidou,
    Glonass,
}

impl System {
    /// The letter that receivers put before a satellite's number (RINEX).
    pub fn letter(self) -> char {
        match self {
            System::Gps => 'G',
            System::Sbas => 'S',
            System::Qzss => 'J',
            System::Galileo => 'E',
            System::Beidou => 'C',
            System::Glonass => 'R',
        }
    }
}

/// How a system's satellites are looked for.
struct Search {
    system: System,
    prns: RangeInclusive<i16>,
    /// The codes of a satellite, as chips of 0 and 1.
    codes: fn(i16) -> Vec<Vec<u8>>,
    carrier_hz: f64,
    /// Samples in a period of the code.
    n: usize,
    /// Periods added coherently, as long as no data bit changes inside, and stretches of them added in power.
    coherent: usize,
    stretches: usize,
    /// The stretches of the first look, which goes over every offset. The rest are added at the most likely ones.
    first: usize,
    /// How far a satellite's motion moves its carrier for a receiver standing still.
    doppler_hz: f64,
    /// A peak this many times the mean is a satellite. Noise passes it in fewer than one capture of a hundred, over all
    /// codes and offsets.
    least_ratio: f32,
    /// The part of the signal's power that the codes looked for carry, all together.
    share: f32,
    /// The code rides on a square wave of its own rate, which moves its power off the carrier, to both sides.
    boc: bool,
}

const GPS: Search = Search {
    system: System::Gps, prns: 1..=32, codes: |prn| vec![ca_code(prn)], carrier_hz: L1_HZ,
    n: 2048, coherent: 5, stretches: 8, first: 6, doppler_hz: 5e3, least_ratio: 6.0, share: 1.0, boc: false,
};
const QZSS: Search = Search {
    system: System::Qzss, prns: QZSS_FIRST..=QZSS_FIRST + QZSS_LAGS.len() as i16 - 1, codes: |prn| vec![lagged(QZSS_LAGS[(prn - QZSS_FIRST) as usize])],
    ..GPS
};
/// 500 symbols a second: several milliseconds would cancel out. A geostationary satellite only sways.
const SBAS: Search = Search {
    system: System::Sbas, prns: SBAS_FIRST..=SBAS_FIRST + SBAS_LAGS.len() as i16 - 1, codes: |prn| vec![lagged(SBAS_LAGS[(prn - SBAS_FIRST) as usize])],
    doppler_hz: 300.0, ..RESTLESS
};
/// What signals that may change sign with every millisecond have in common.
const RESTLESS: Search = Search { coherent: 1, stretches: 40, first: 40, least_ratio: 2.4, ..GPS };
/// Of its 4 MHz the middle two, with three quarters of the power. A second code turns its sign every millisecond.
const B1I: Search = Search {
    system: System::Beidou, prns: 1..=B1I_STAGES.len() as i16, codes: |prn| vec![b1i(B1I_STAGES[prn as usize - 1], 2046)], carrier_hz: B1I_HZ, ..RESTLESS
};
/// A satellite's number here is its channel.
const GLONASS: Search = Search { system: System::Glonass, prns: G1_CHANNELS, codes: |_| vec![glonass_code()], carrier_hz: G1_HZ, ..GPS };
/// The pilot's secondary code changes its sign as the data does the other's, so a single period adds up coherently.
/// Beside BOC(1,1) both have an eleventh of their power on a faster wave.
const GALILEO: Search = Search {
    system: System::Galileo, prns: 1..=36, codes: |prn| e1_codes(prn as usize).into(), carrier_hz: L1_HZ,
    n: 8192, coherent: 1, stretches: 11, first: 4, doppler_hz: 4e3, least_ratio: 3.0, share: 10.0 / 11.0, boc: true,
};
/// The third generation's satellites in medium and inclined orbits, the only ones that send B1C. The pilot has three
/// quarters of the power, and most of that on BOC(1,1).
const B1C: Search = Search {
    system: System::Beidou, prns: 19..=46, codes: |prn| vec![b1c_pilot(prn as usize)], carrier_hz: L1_HZ,
    n: 20480, coherent: 1, stretches: 4, first: 2, doppler_hz: 4e3, least_ratio: 8.8, share: 29.0 / 44.0, boc: true,
};

/// G2's two taps whose sum, with G1, makes each satellite's code (IS-GPS-200, table 3-Ia).
const TAPS: [(usize, usize); 32] = [
    (2, 6), (3, 7), (4, 8), (5, 9), (1, 9), (2, 10), (1, 8), (2, 9), (3, 10), (2, 3), (3, 4), (5, 6), (6, 7), (7, 8), (8, 9), (9, 10),
    (1, 4), (2, 5), (3, 6), (4, 7), (5, 8), (6, 9), (1, 3), (4, 6), (5, 7), (6, 8), (7, 9), (8, 10), (1, 6), (2, 7), (3, 8), (4, 9),
];

/// The codes of the same family beyond GPS's own, by how many chips G2 lags: SBAS from PRN 120, QZSS from PRN 193.
const SBAS_FIRST: i16 = 120;
const SBAS_LAGS: [usize; 39] = [
    145, 175, 52, 21, 237, 235, 886, 657, 634, 762, 355, 1012, 176, 603, 130, 359, 595, 68, 386, 797, 456, 499, 883, 307, 127, 211, 121, 118,
    163, 628, 853, 484, 289, 811, 202, 1021, 463, 568, 904,
];
const QZSS_FIRST: i16 = 193;
const QZSS_LAGS: [usize; 10] = [339, 208, 711, 189, 263, 537, 663, 942, 173, 900];

/// The stages of G2 whose sum, with G1, makes the code of each BeiDou satellite from PRN 1 (BDS-SIS-ICD-B1I).
const B1I_STAGES: [&[u8]; 63] = [
    &[1, 3], &[1, 4], &[1, 5], &[1, 6], &[1, 8], &[1, 9], &[1, 10], &[1, 11], &[2, 7], &[3, 4], &[3, 5], &[3, 6], &[3, 8], &[3, 9], &[3, 10], &[3, 11],
    &[4, 5], &[4, 6], &[4, 8], &[4, 9], &[4, 10], &[4, 11], &[5, 6], &[5, 8], &[5, 9], &[5, 10], &[5, 11], &[6, 8], &[6, 9], &[6, 10], &[6, 11],
    &[8, 9], &[8, 10], &[8, 11], &[9, 10], &[9, 11], &[10, 11], &[1, 2, 7], &[1, 3, 4], &[1, 3, 6], &[1, 3, 8], &[1, 3, 10], &[1, 3, 11], &[1, 4, 5],
    &[1, 4, 9], &[1, 5, 6], &[1, 5, 8], &[1, 5, 10], &[1, 5, 11], &[1, 6, 9], &[1, 8, 9], &[1, 9, 10], &[1, 9, 11], &[2, 3, 7], &[2, 5, 7], &[2, 7, 9],
    &[3, 4, 5], &[3, 4, 9], &[3, 5, 6], &[3, 5, 8], &[3, 5, 10], &[3, 5, 11], &[3, 6, 9],
];

/// Galileo's E1-B and E1-C codes 1–36, 512 bytes each, the first chip in the highest bit (OS SIS ICD 2.3, annex C,
/// © European Union 2026). They follow no formula.
const E1_CODES: &[u8] = include_bytes!("galileo_e1.bin");
pub(crate) const E1_CHIPS: usize = 4092;

/// Phase difference and truncation point of B1C's pilot codes for satellites 19–46 (BDS-SIS-ICD-B1C-1.0, table 5-3).
const B1C_PILOT: [(usize, usize); 28] = [
    (1428, 1546), (2371, 6887), (2285, 1883), (3377, 5613), (4965, 5062), (3779, 1038), (4547, 10170), (1646, 6484), (1430, 1718), (607, 2535),
    (2118, 1158), (4709, 526), (1149, 7331), (3283, 5844), (2473, 6423), (1006, 6968), (3670, 1280), (1817, 1838), (771, 1989), (2173, 6468),
    (740, 2091), (1433, 1581), (2458, 1453), (3459, 6252), (2155, 7122), (1205, 7711), (413, 7216), (874, 2113),
];
const B1C_CHIPS: usize = 10230;
/// The length of the Weil codes that B1C's are cut from, a prime.
const WEIL: usize = 10243;

#[derive(Clone, Debug, Serialize)]
pub struct Satellite {
    pub system: System,
    /// Its number in the system: GPS 1–32, SBAS 120–158, QZSS 193–202, Galileo 1–36, BeiDou 1–63. GLONASS: its channel,
    /// −7 to 6.
    pub prn: i16,
    /// Carrier to noise density, dB-Hz: some 45 to 50 for a satellite high in a clear sky, 30 through a window.
    pub cn0_db: f32,
    /// Where its carrier was, Hz from its nominal place: the satellite's motion plus the radio's own error.
    pub offset_hz: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sky {
    /// Strongest first.
    pub satellites: Vec<Satellite>,
}

/// GPS's two registers, G1 and G2 as it leaves the last stage or summed from two of them.
fn gold(taps: Option<(usize, usize)>) -> [Vec<u8>; 2] {
    let (mut g1, mut g2) = ([1u8; 11], [1u8; 11]);
    let mut out = [Vec::with_capacity(CHIPS), Vec::with_capacity(CHIPS)];
    for _ in 0..CHIPS {
        out[0].push(g1[10]);
        out[1].push(taps.map_or(g2[10], |(a, b)| g2[a] ^ g2[b]));
        let f1 = g1[3] ^ g1[10];
        let f2 = g2[2] ^ g2[3] ^ g2[6] ^ g2[8] ^ g2[9] ^ g2[10];
        g1.copy_within(1..10, 2);
        g2.copy_within(1..10, 2);
        g1[1] = f1;
        g2[1] = f2;
    }
    out
}

/// The C/A code of satellite `prn` (1–32), as chips of 0 and 1.
pub fn ca_code(prn: i16) -> Vec<u8> {
    let [g1, g2] = gold(Some(TAPS[prn as usize - 1]));
    g1.iter().zip(&g2).map(|(a, b)| a ^ b).collect()
}

/// A code of GPS's family by the lag of its G2, in chips.
fn lagged(delay: usize) -> Vec<u8> {
    let [g1, g2] = gold(None);
    (0..CHIPS).map(|i| g1[i] ^ g2[(i + CHIPS - delay) % CHIPS]).collect()
}

/// BeiDou's B1I code: two registers of eleven stages, whose 2047 chips are cut to `count`, 2046.
fn b1i(stages: &[u8], count: usize) -> Vec<u8> {
    // stage s is bit 11 − s
    let start = 0b01010101010u16;
    let (mut g1, mut g2) = (start, start);
    let taps = stages.iter().fold(0u16, |m, s| m | 1 << (11 - s));
    let sum = |v: u16| (v.count_ones() & 1) as u16;
    (0..count)
        .map(|_| {
            let chip = (g1 & 1) ^ sum(g2 & taps);
            g1 = sum(g1 & 0b10000011111) << 10 | g1 >> 1;
            g2 = sum(g2 & 0b11111001101) << 10 | g2 >> 1;
            chip as u8
        })
        .collect()
}

/// GLONASS's code, the same for every satellite: 1 + x⁵ + x⁹, out of the seventh stage.
fn glonass_code() -> Vec<u8> {
    let mut r = 0b111111111u16;
    (0..511)
        .map(|_| {
            let chip = r >> 2 & 1;
            r = ((r ^ r >> 4) & 1) << 8 | r >> 1;
            chip as u8
        })
        .collect()
}

/// Galileo's codes of satellite `prn` (1–36), E1-B and E1-C, as chips of 0 and 1.
pub fn e1_codes(prn: usize) -> [Vec<u8>; 2] {
    [prn - 1, 36 + prn - 1].map(|at| (0..E1_CHIPS).map(|i| E1_CODES[512 * at + i / 8] >> (7 - i % 8) & 1).collect())
}

/// BeiDou's B1C pilot code of satellite `prn` (19–46), as chips of 0 and 1.
pub fn b1c_pilot(prn: usize) -> Vec<u8> {
    let (w, p) = B1C_PILOT[prn - *B1C.prns.start() as usize];
    let mut legendre = vec![0u8; WEIL];
    for i in 1..WEIL {
        legendre[i * i % WEIL] = 1;
    }
    (0..B1C_CHIPS).map(|i| (i + p - 1) % WEIL).map(|k| legendre[k] ^ legendre[(k + w) % WEIL]).collect()
}

/// Where navigation satellites are looked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    L1,
    B1I,
    G1,
}

impl Band {
    pub const ALL: [Band; 3] = [Band::L1, Band::B1I, Band::G1];

    /// What satellites found there are called (classify.rs).
    pub fn class(self) -> &'static str {
        match self {
            Band::L1 => "gps",
            Band::B1I => "beidou",
            Band::G1 => "glonass",
        }
    }

    pub fn hz(self) -> f64 {
        match self {
            Band::L1 => L1_HZ,
            Band::B1I => B1I_HZ,
            Band::G1 => G1_HZ,
        }
    }

    /// A target `width_hz` wide on `hz` reaches into the band.
    pub fn near(self, hz: f64, width_hz: f64) -> bool {
        let (middle, half) = match self {
            Band::G1 => (G1_HZ - G1_STEP_HZ / 2.0, 7.0 * G1_STEP_HZ),
            _ => (self.hz(), 1.1e6),
        };
        (hz - middle).abs() < width_hz / 2.0 + half
    }

    /// The satellites heard there in `iq`, sampled at `fs` around `center_hz`. None when the capture is too short or does
    /// not hold the band (of GLONASS, a channel).
    pub fn sky(self, iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Sky> {
        let at = self.hz() - center_hz;
        let iq = iq.get((SETTLE_S * fs) as usize..)?;
        let mut planner = FftPlanner::<f32>::new();
        let mut satellites = match self {
            Band::G1 => glonass(iq, fs, at, &mut planner)?,
            _ if at.abs() >= fs / 2.0 - 1.05e6 => return None,
            Band::L1 => l1(&to_rate(iq, fs, at, &mut planner)?, &mut planner),
            Band::B1I => anywhere(&B1I, &to_rate(iq, fs, at, &mut planner)?, &mut planner),
        };
        satellites.sort_by(|a, b| b.cn0_db.total_cmp(&a.cn0_db));
        Some(Sky { satellites })
    }

    /// How the satellites of `system` are looked for in this band.
    fn search(self, system: System) -> &'static Search {
        match (self, system) {
            (Band::B1I, _) => &B1I,
            (Band::G1, _) => &GLONASS,
            (_, System::Sbas) => &SBAS,
            (_, System::Qzss) => &QZSS,
            (_, System::Galileo) => &GALILEO,
            (_, System::Beidou) => &B1C,
            _ => &GPS,
        }
    }
}

/// A system's satellites, with the radio's clock off by as much as it may be.
fn anywhere(s: &Search, x: &[Complex32], planner: &mut FftPlanner<f32>) -> Vec<Satellite> {
    let wide = s.doppler_hz + REFERENCE_HZ;
    find(s, x, -wide, wide, planner)
}

/// All that send on L1.
fn l1(x: &[Complex32], planner: &mut FftPlanner<f32>) -> Vec<Satellite> {
    let mut satellites = without_leaks(anywhere(&GPS, x, planner));
    if satellites.is_empty() {
        return satellites;
    }
    // where the radio's own error can lie, that each GPS satellite moves no more than it may
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for s in &satellites {
        (lo, hi) = (lo.min(s.offset_hz as f64), hi.max(s.offset_hz as f64));
    }
    let (from, to) = ((hi - GPS.doppler_hz).max(-REFERENCE_HZ), (lo + GPS.doppler_hz).min(REFERENCE_HZ));
    let mut more = |s: &Search| find(s, x, from.min(to) - s.doppler_hz, to.max(from) + s.doppler_hz, planner);
    satellites.extend(more(&QZSS));
    satellites.extend(more(&SBAS));
    satellites = without_leaks(satellites);
    satellites.extend(more(&GALILEO));
    satellites.extend(more(&B1C));
    satellites
}

/// Every channel of GLONASS that the capture holds, channel 0 `offset_hz` from its centre.
fn glonass(iq: &[Complex32], fs: f64, offset_hz: f64, planner: &mut FftPlanner<f32>) -> Option<Vec<Satellite>> {
    let held: Vec<(i16, f64)> = G1_CHANNELS.map(|k| (k, offset_hz + k as f64 * G1_STEP_HZ)).filter(|(_, at)| at.abs() < fs / 2.0 - 0.55e6).collect();
    let mut found = Vec::new();
    for &(k, at) in &held {
        found.extend(anywhere(&Search { prns: k..=k, ..GLONASS }, &to_rate(iq, fs, at, planner)?, planner));
    }
    (!held.is_empty()).then_some(found)
}

fn without_leaks(mut found: Vec<Satellite>) -> Vec<Satellite> {
    found.sort_by(|a, b| b.cn0_db.total_cmp(&a.cn0_db));
    let mut kept: Vec<Satellite> = Vec::new();
    for s in found {
        let leak = kept.iter().any(|t| {
            let apart = (s.offset_hz - t.offset_hz).rem_euclid(1000.0);
            // over a single millisecond a code leaks through at any distance
            t.cn0_db - s.cn0_db >= LEAK_DB && (s.system == System::Sbas || apart.min(1000.0 - apart) < 120.0)
        });
        if !leak {
            kept.push(s);
        }
    }
    kept
}

/// `SPAN_S` of the capture at `FS`, L1 at zero, nothing beyond `BAND_HZ`: the bins of one long FFT, cut out.
fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64, planner: &mut FftPlanner<f32>) -> Option<Vec<Complex32>> {
    let (n, count) = ((SPAN_S * fs).round() as usize, (SPAN_S * FS).round() as usize);
    if fs < 2.0 * BAND_HZ {
        return None;
    }
    let mut x = iq.get(..n)?.to_vec();
    // the radio's own spike at the centre may lie within a code's width
    let dc = x.iter().sum::<Complex32>() / n as f32;
    x.iter_mut().for_each(|v| *v -= dc);
    Mixer::new(offset_hz, fs).process(&mut x);
    planner.plan_fft_forward(n).process(&mut x);
    let mut y = vec![Complex32::default(); count];
    let edge = (BAND_HZ * SPAN_S) as usize;
    y[..edge].copy_from_slice(&x[..edge]);
    y[count - edge..].copy_from_slice(&x[n - edge..]);
    planner.plan_fft_inverse(count).process(&mut y);
    y.iter_mut().for_each(|v| *v /= n as f32);
    Some(y)
}

/// The conjugate spectrum of a code repeating every `n` samples, the chips of 0 as +1, as far as `BAND_HZ`; the power of
/// all of it, the part beyond included, is 1.
pub(crate) fn code_spectrum(chips: &[u8], n: usize, boc: bool, planner: &mut FftPlanner<f32>) -> Vec<Complex32> {
    let len = chips.len();
    let mut d: Vec<Complex32> = chips.iter().map(|&c| Complex32::new((1.0 - 2.0 * c as f32) / len as f32, 0.0)).collect();
    planner.plan_fft_forward(len).process(&mut d);
    let edge = (BAND_HZ * n as f64 / FS) as i64;
    let mut out = vec![Complex32::default(); n];
    for k in -edge + 1..edge {
        // the spectrum of one chip, or of a chip whose second half is turned over
        let u = k as f64 / len as f64;
        let sinc = |v: f64| if v == 0.0 { 1.0 } else { (PI * v).sin() / (PI * v) };
        let (size, turn) = if boc { (sinc(u / 2.0) * (PI * u / 2.0).sin(), PI / 2.0 - PI * u) } else { (sinc(u), -PI * u) };
        let chip = Complex32::from_polar(size as f32, turn as f32);
        out[k.rem_euclid(n as i64) as usize] = (d[k.rem_euclid(len as i64) as usize] * chip).conj();
    }
    out
}

/// A stretch's spectrum, as received and moved down by half a bin, each dealt out bin by bin over as many parts as
/// periods were added up: whole parts are the spectra of the sum of them, for carriers a bin apart.
type Stretch = [Vec<Vec<Complex32>>; 2];

/// A system's satellites with their carriers from `lo` to `hi` Hz off L1.
fn find(s: &Search, x: &[Complex32], lo: f64, hi: f64, planner: &mut FftPlanner<f32>) -> Vec<Satellite> {
    place(s, x, lo, hi, planner).into_iter().map(|(s, _)| s).collect()
}

/// The least of L1 that `galileo` takes.
pub(crate) const GALILEO_SPAN_S: f64 = 0.1;

/// Galileo's satellite `prn` in `GALILEO_SPAN_S` of L1 at `FS`, with its carrier from `lo` to `hi` Hz off, and where its codes
/// start: samples from the first. For a caller that follows it and so sees by itself whether it is there: noise passes for one
/// once in some hundred calls. `thorough` takes four times as long and finds most of them from 34 dB-Hz, else it takes 37.
pub(crate) fn galileo(x: &[Complex32], prn: u8, lo: f64, hi: f64, thorough: bool, planner: &mut FftPlanner<f32>) -> Option<(Satellite, f64)> {
    let (stretches, first, least_ratio) = if thorough { (22, 22, 2.0) } else { (11, 4, 2.4) };
    place(&Search { prns: prn as i16..=prn as i16, stretches, first, least_ratio, ..GALILEO }, x, lo, hi, planner).pop()
}

/// The same as `find`, each with the start of its code.
fn place(s: &Search, x: &[Complex32], lo: f64, hi: f64, planner: &mut FftPlanner<f32>) -> Vec<(Satellite, f64)> {
    let len = s.coherent * s.n;
    // half a bin of a stretch's FFT
    let step = FS / len as f64 / 2.0;
    let long = planner.plan_fft_forward(len);
    // where the data turns the code over inside a stretch it cancels itself, the more the nearer to the middle: every
    // other stretch starts half a period later, so that not all of them can be hit there
    let start = |i: usize| i * len + if s.coherent == 1 { i % 2 * s.n / 2 } else { 0 };
    let stretches: Vec<Stretch> = (0..s.stretches)
        .map(|i| {
            [0usize, 1].map(|half| {
                let mut b: Vec<Complex32> = (start(i)..start(i) + len)
                    .map(|t| x[t] * Complex32::from_polar(1.0, -PI as f32 * (half * (t % (2 * len))) as f32 / len as f32))
                    .collect();
                long.process(&mut b);
                (0..s.coherent).map(|r| b.iter().skip(r).step_by(s.coherent).copied().collect()).collect()
            })
        })
        .collect();
    // a square wave under the code splits its power in two lobes, which narrows the peak to a third of a chip. Each lobe
    // alone gives a peak a chip wide: half the code phases to try
    let lobes = if s.boc { 2 } else { 1 };
    let cells = s.n / lobes;
    let inv = planner.plan_fft_inverse(cells);
    let mut scratch = vec![Complex32::default(); inv.get_inplace_scratch_len()];
    let offsets: Vec<i32> = ((lo / step).floor() as i32..=(hi / step).ceil() as i32).collect();
    let mut sums = vec![0f32; cells * offsets.len()];
    let mut found = Vec::new();
    for prn in s.prns.clone() {
        let codes: Vec<Vec<Complex32>> = (s.codes)(prn).iter().map(|c| code_spectrum(c, s.n, s.boc, planner)).collect();
        let mut z = vec![vec![Complex32::default(); s.n]; codes.len()];
        // adds stretches at the offset number `o` and gives how far its best code phase stands out, and the phase
        let mut look = |o: usize, which: std::ops::Range<usize>, sum: &mut [f32]| -> (f32, usize) {
            let j = offsets[o];
            let f = j as f64 * step;
            let (half, q) = (j.rem_euclid(2) as usize, j.div_euclid(2).rem_euclid(len as i32) as usize);
            for (i, x) in stretches.iter().enumerate().take(which.end).skip(which.start) {
                let part = &x[half][q % s.coherent];
                for (z, code) in z.iter_mut().zip(&codes) {
                    let (low, high) = part.split_at(q / s.coherent);
                    for ((o, v), c) in z.iter_mut().zip(high.iter().chain(low)).zip(code) {
                        *o = v * c;
                    }
                    inv.process_with_scratch(z, &mut scratch);
                }
                // the code phase at the span's start: the code's clock is off as much as the carrier
                let late = (start(i) % s.n) as f64 + start(i) as f64 * f / s.carrier_hz;
                let late = ((late / lobes as f64).round() as i64).rem_euclid(cells as i64) as usize;
                let (early, rest) = sum.split_at_mut(late);
                add(rest, &z, 0, cells);
                add(early, &z, cells - late, cells);
            }
            let (tau, &top) = sum.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
            (top / sum.iter().sum::<f32>(), tau)
        };
        sums.fill(0.0);
        let mut best: Vec<(f32, usize, usize)> = sums
            .chunks_mut(cells)
            .enumerate()
            .map(|(o, sum)| {
                let (top, tau) = look(o, 0..s.first, sum);
                (top, tau, o)
            })
            .collect();
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        best.truncate(offsets.len().div_ceil(PASSED));
        for (top, tau, o) in &mut best {
            (*top, *tau) = look(*o, s.first..s.stretches, &mut sums[*o * cells..(*o + 1) * cells]);
        }
        best.sort_by(|a, b| b.0.total_cmp(&a.0));
        let weigh = |tau: f64, f: f64, reach: (f64, f64)| weigh(s, x, &codes, tau, f, reach, &long);
        let better = |a: Weight, b: Weight| if b.ratio > a.ratio { b } else { a };
        let Some(top) = best.iter().take(WEIGHED).map(|&(_, tau, o)| weigh((tau * lobes) as f64, offsets[o] as f64 * step, (1.0, 0.5))).reduce(better) else { continue };
        // off the best phase and carrier by half a step, some half of it is seen
        if top.ratio - 1.0 < 0.55 * (s.least_ratio - 1.0) {
            continue;
        }
        let w = [-0.5, -0.25, 0.0, 0.25, 0.5].map(|d| weigh(top.tau, top.f + d * step, (0.375, 0.125))).into_iter().fold(top, better);
        if w.ratio >= s.least_ratio {
            // what the band cut off, and what other codes of the satellite carry
            let heard = codes[0].iter().map(|c| c.norm_sqr()).sum::<f32>() * s.share / codes.len() as f32;
            let cn0_db = 10.0 * (w.snr.max(1e-6) / heard / (len as f64 / FS) as f32).log10();
            found.push((Satellite { system: s.system, prn, cn0_db, offset_hz: w.f as f32 }, w.tau));
        }
    }
    found
}

/// Adds to `sum` the power at the code phases from `from` on: `z` holds the correlations with each code, of a code on a
/// square wave with its lower lobe behind the upper one, `cells` phases each. What belongs together adds up in amplitude:
/// the two lobes at whatever phase between them, and the two codes with whichever sign the data gives them.
fn add(sum: &mut [f32], z: &[Vec<Complex32>], from: usize, cells: usize) {
    let to = from + sum.len();
    let lobe = |code: usize, k: usize| &z[code][k * cells + from..k * cells + to];
    let size = |v: Complex32| v.norm_sqr().sqrt();
    match (z.len(), z[0].len() / cells) {
        (1, 1) => sum.iter_mut().zip(lobe(0, 0)).for_each(|(s, v)| *s += v.norm_sqr()),
        (1, _) => sum.iter_mut().zip(lobe(0, 0)).zip(lobe(0, 1)).for_each(|((s, u), l)| *s += (size(*u) + size(*l)).powi(2)),
        _ => {
            let first = lobe(0, 0).iter().zip(lobe(0, 1));
            let second = lobe(1, 0).iter().zip(lobe(1, 1));
            for ((s, (u, l)), (v, m)) in sum.iter_mut().zip(first).zip(second) {
                let (a, b) = (size(u + v) + size(l + m), size(u - v) + size(l - m));
                *s += if a > b { a * a } else { b * b };
            }
        }
    }
}

/// A satellite's code at one phase and carrier, over the whole span.
struct Weight {
    /// The peak over the mean of all code phases, a stretch and code on average.
    ratio: f32,
    /// Signal over noise in a stretch.
    snr: f32,
    /// Where the code starts, samples from the span's start, and the carrier.
    tau: f64,
    f: f64,
}

/// Weighs the code near `tau` (as far as `reach.0` samples from it, in steps of `reach.1`) on the carrier `f`. Each stretch
/// starts with the code, so that the data turns nothing over inside.
fn weigh(s: &Search, x: &[Complex32], codes: &[Vec<Complex32>], tau: f64, f: f64, reach: (f64, f64), long: &Arc<dyn Fft<f32>>) -> Weight {
    let len = s.coherent * s.n;
    let side = (reach.0 / reach.1).round() as i32;
    let mut power = vec![0f64; 2 * side as usize + 1];
    let (mut total, mut looks) = (0f64, 0);
    let edge = (BAND_HZ * s.n as f64 / FS) as usize;
    // what of a code's own power lies at any other phase on average
    let sizes = || codes[0].iter().map(|c| c.norm_sqr() as f64);
    let own = sizes().map(|p| p * p).sum::<f64>() / sizes().sum::<f64>().powi(2);
    // the bins of the band, in order, from one phase to the next
    let on = turning(-(edge as f64) * reach.1 / s.n as f64, reach.1 / s.n as f64, 2 * edge);
    for i in 0..s.stretches {
        let at = tau + (i * len) as f64 / (1.0 + f / s.carrier_hz);
        let from = at.max(0.0) as usize;
        let Some(part) = x.get(from..from + len) else { break };
        let mut b: Vec<Complex32> = part.iter().zip(turning(0.0, -f / FS, len)).map(|(v, w)| v * w).collect();
        long.process(&mut b);
        let late = (at - from as f64 - reach.0) / s.n as f64;
        let first = turning(-(edge as f64) * late, late, 2 * edge);
        for code in codes {
            let bin = |k: usize| (k + s.n - edge) % s.n;
            let mut z: Vec<Complex32> = first.iter().enumerate().map(|(k, w)| b[bin(k) * s.coherent] * code[bin(k)] * w).collect();
            total += z.iter().map(|v| v.norm_sqr() as f64).sum::<f64>();
            looks += 1;
            for p in &mut power {
                *p += z.iter().sum::<Complex32>().norm_sqr() as f64;
                z.iter_mut().zip(&on).for_each(|(v, w)| *v *= w);
            }
        }
    }
    let (d, &top) = power.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
    let tau = tau + (d as i32 - side) as f64 * reach.1;
    if looks == 0 || total <= 0.0 {
        return Weight { ratio: 0.0, snr: 0.0, tau, f };
    }
    let noise = (total - top * own).max(0.05 * total);
    Weight { ratio: (top / total) as f32, snr: ((top - noise) / noise).max(0.0) as f32, tau, f }
}

/// `count` steps of a vector that starts `from` turns round and goes `by` turns on each time.
fn turning(from: f64, by: f64, count: usize) -> Vec<Complex32> {
    let step = Complex32::from_polar(1.0, (2.0 * PI * by) as f32);
    let mut out = Vec::with_capacity(count);
    for i in (0..count).step_by(64) {
        let mut w = Complex32::from_polar(1.0, (2.0 * PI * (from + by * i as f64).fract()) as f32);
        for _ in i..(i + 64).min(count) {
            out.push(w);
            w *= step;
        }
    }
    out
}

// ---------- synthesis (tests and the demo) ----------

/// A satellite on air: which one, C/N0 (dB-Hz), carrier offset (Hz) and code phase (chips) at the start.
#[derive(Clone, Copy, Debug)]
pub struct OnAir {
    pub system: System,
    pub prn: i16,
    pub cn0_db: f64,
    pub offset_hz: f64,
    pub phase: f64,
}

/// What turns the sign of a satellite's code from one millisecond to the next: its data, and the pattern over them.
fn turns(s: &OnAir, count: usize, bits: &mut crate::voice::Lcg) -> Vec<f32> {
    /// BeiDou's secondary code, a bit of 20 ms long.
    const NH: [u8; 20] = [0, 0, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 0, 1, 0, 0, 1, 1, 1, 0];
    let geo = matches!(s.prn, 1..=5 | 59..=63);
    let bit_ms = if s.system == System::Sbas || (s.system == System::Beidou && geo) { 2 } else { 20 };
    let first = ((bits.next() + 0.5) as f64 * bit_ms as f64) as usize;
    let data: Vec<u8> = (0..count / bit_ms + 2).map(|_| bits.bit()).collect();
    (first..first + count)
        .map(|ms| {
            let over = match s.system {
                System::Beidou if !geo => NH[ms % 20],
                System::Glonass => (ms / 10 % 2) as u8,
                _ => 0,
            };
            1.0 - 2.0 * (data[ms / bit_ms] ^ over) as f32
        })
        .collect()
}

/// `seconds` of the satellites of a band in complex noise of unit power at `fs`, its frequency (`Band::hz`) at `centre_hz`
/// from the middle. Each satellite's code runs fast by its offset over its carrier (the radio's clock and its motion move
/// code and carrier alike) and carries random data. Of BeiDou's B1C only the pilot is there.
pub fn synth(band: Band, satellites: &[OnAir], fs: f64, centre_hz: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
    let n = (seconds * fs) as usize;
    let mut rng = crate::voice::Lcg(seed);
    let mut gauss = move || {
        let u = (rng.next() + 0.5).max(1e-7) as f64;
        let v = (rng.next() + 0.5) as f64;
        let r = (-u.ln()).sqrt();
        let a = 2.0 * PI * v;
        Complex32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    };
    let mut x: Vec<Complex32> = (0..n).map(|_| gauss()).collect();
    if satellites.is_empty() {
        return x;
    }
    // the codes' square edges at several times the rate, then as a radio's own filter leaves them
    let over = (9e6 / fs).ceil().max(1.0) as usize;
    let taps = if over > 1 { lowpass(24 * over + 1, 0.47 * fs, fs * over as f64) } else { vec![1.0] };
    let fine = fs * over as f64;
    let mut clean = vec![Complex32::default(); n * over + taps.len()];
    for (i, s) in satellites.iter().enumerate() {
        let mut bits = crate::voice::Lcg(seed ^ (0x9e37 + i as u64 * 7919));
        let mut signs = |rate: f64| -> Vec<f32> { (0..(seconds * rate) as usize + 22).map(|_| if bits.bit() == 1 { 1.0 } else { -1.0 }).collect() };
        let search = band.search(s.system);
        let codes = (search.codes)(s.prn);
        let period = codes[0].len();
        // each code with its signs, a sign for so many periods, and what of the power goes on the slow and the fast wave
        let parts: Vec<(&Vec<u8>, Vec<f32>, usize, f32, f32)> = match s.system {
            System::Gps => vec![(&codes[0], signs(50.0), 20, 1.0, 0.0)],
            _ if !search.boc => vec![(&codes[0], turns(s, (seconds * 1e3) as usize + 22, &mut bits), 1, 1.0, 0.0)],
            System::Galileo => {
                let (slow, fast) = ((5f32 / 11.0).sqrt(), (0.5f32 / 11.0).sqrt());
                vec![(&codes[0], signs(250.0), 1, slow, fast), (&codes[1], signs(250.0), 1, -slow, fast)]
            }
            _ => vec![(&codes[0], signs(100.0), 1, (29f32 / 44.0).sqrt(), (1f32 / 11.0).sqrt())],
        };
        let amp = (10f64.powf(s.cn0_db / 10.0) / fs).sqrt() as f32;
        // the chips of a period of `search.n` samples at `FS`
        let rate = period as f64 / (search.n as f64 / FS) * (1.0 + s.offset_hz / search.carrier_hz) / fine;
        let channel = if band == Band::G1 { s.prn as f64 * G1_STEP_HZ } else { 0.0 };
        let step = 2.0 * PI * (centre_hz + channel + s.offset_hz) / fine;
        for (k, v) in clean.iter_mut().enumerate() {
            let chip = s.phase + k as f64 * rate;
            let (at, within) = (chip as usize, chip.fract());
            let mut c = 0f32;
            for (code, signs, periods, slow, fast) in &parts {
                let wave = match search.boc {
                    false => 1.0,
                    true => slow * if within < 0.5 { 1.0 } else { -1.0 } + fast * if (within * 12.0) as usize % 2 == 0 { 1.0 } else { -1.0 },
                };
                c += (1.0 - 2.0 * code[at % period] as f32) * signs[at / period / periods] * wave;
            }
            *v += Complex32::from_polar(amp * c, (step * k as f64 % (2.0 * PI)) as f32);
        }
    }
    let mut y = Vec::with_capacity(n + 1);
    ComplexDecimator::new(taps, over).process(&clean, &mut y);
    for (v, c) in x.iter_mut().zip(&y) {
        *v += c;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS_TEST: f64 = 4.56e6;

    #[test]
    fn each_code_starts_as_the_interface_specification_says() {
        // the first ten chips of each code, in octal (IS-GPS-200, table 3-Ia)
        let first: [u16; 32] = [
            0o1440, 0o1620, 0o1710, 0o1744, 0o1133, 0o1455, 0o1131, 0o1454, 0o1626, 0o1504, 0o1642, 0o1750, 0o1764, 0o1772, 0o1775, 0o1776,
            0o1156, 0o1467, 0o1633, 0o1715, 0o1746, 0o1763, 0o1063, 0o1706, 0o1743, 0o1761, 0o1770, 0o1774, 0o1127, 0o1453, 0o1625, 0o1712,
        ];
        for (p, &want) in first.iter().enumerate() {
            let c = ca_code(p as i16 + 1);
            let got = c[..10].iter().fold(0u16, |a, &b| (a << 1) | b as u16);
            assert_eq!(got, want, "PRN {}", p + 1);
        }
    }

    #[test]
    fn codes_are_gold_codes() {
        // balanced, and any two cross-correlate at −1, −65 or 63 at every shift
        let codes: Vec<Vec<i32>> = (1..=32).map(|p| ca_code(p).iter().map(|&b| 1 - 2 * b as i32).collect()).collect();
        for c in &codes {
            assert_eq!(c.iter().sum::<i32>(), -1);
        }
        for a in 0..32 {
            for b in (a + 1)..32 {
                for shift in (0..CHIPS).step_by(31) {
                    let r: i32 = (0..CHIPS).map(|i| codes[a][i] * codes[b][(i + shift) % CHIPS]).sum();
                    assert!([-1, -65, 63].contains(&r), "{} {} {} {}", a + 1, b + 1, shift, r);
                }
            }
        }
    }

    fn sky(on_air: &[OnAir], seed: u64) -> Sky {
        let x = synth(Band::L1, on_air, FS_TEST, 300e3, 0.06, seed);
        Band::L1.sky(&x, FS_TEST, L1_HZ - 300e3).expect("long enough")
    }

    #[test]
    fn finds_each_satellite_with_its_strength_and_carrier() {
        // the radio's clock 4 ppm off (−6.3 kHz at L1), each satellite's motion on top
        let on_air = [
            OnAir { system: System::Gps, prn: 3, cn0_db: 47.0, offset_hz: -6_300.0 + 2_310.0, phase: 117.3 },
            OnAir { system: System::Gps, prn: 11, cn0_db: 42.0, offset_hz: -6_300.0 - 3_870.0, phase: 802.9 },
            OnAir { system: System::Gps, prn: 22, cn0_db: 38.0, offset_hz: -6_300.0 + 640.0, phase: 455.5 },
            OnAir { system: System::Gps, prn: 31, cn0_db: 35.0, offset_hz: -6_300.0 - 1_125.0, phase: 3.1 },
        ];
        let s = sky(&on_air, 7);
        assert_eq!(s.satellites.len(), on_air.len(), "{s:?}");
        for a in &on_air {
            let got = s.satellites.iter().find(|g| g.prn == a.prn).unwrap_or_else(|| panic!("PRN {} missing: {s:?}", a.prn));
            assert!((got.cn0_db as f64 - a.cn0_db).abs() < 2.0, "PRN {} C/N0 {} not {}", a.prn, got.cn0_db, a.cn0_db);
            assert!((got.offset_hz as f64 - a.offset_hz).abs() < 60.0, "PRN {} at {} not {}", a.prn, got.offset_hz, a.offset_hz);
        }
    }

    #[test]
    fn a_satellite_seen_through_a_window_is_still_found() {
        for seed in 1..=4 {
            let s = sky(&[OnAir { system: System::Gps, prn: 14, cn0_db: 35.0, offset_hz: 3_170.0, phase: 222.2 }], seed);
            let got: Vec<i16> = s.satellites.iter().map(|g| g.prn).collect();
            assert_eq!(got, [14], "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn at_the_rates_radios_capture_with() {
        // an RTL-SDR's 2.4 MS/s, and HackRF's 20 MS/s for wide targets, which last 80 ms
        for (fs, seconds) in [(2.4e6, 0.06), (20e6, 0.08)] {
            let on_air = [OnAir { system: System::Gps, prn: 26, cn0_db: 44.0, offset_hz: -2_480.0, phase: 900.0 }];
            let x = synth(Band::L1, &on_air, fs, -140e3, seconds, 5);
            let s = Band::L1.sky(&x, fs, L1_HZ + 140e3).expect("long enough");
            assert_eq!(s.satellites.len(), 1, "{fs}: {s:?}");
            assert!((s.satellites[0].cn0_db - 44.0).abs() < 2.0, "{fs}: {s:?}");
        }
    }

    #[test]
    fn noise_alone_holds_no_satellite() {
        for seed in 1..=4 {
            let s = sky(&[], seed);
            assert!(s.satellites.is_empty(), "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn a_strong_satellite_leaks_into_no_other_code() {
        let on_air = [
            OnAir { system: System::Gps, prn: 5, cn0_db: 53.0, offset_hz: 4_000.0, phase: 600.0 },
            OnAir { system: System::Gps, prn: 17, cn0_db: 36.0, offset_hz: -2_250.0, phase: 40.0 },
        ];
        let s = sky(&on_air, 11);
        let prns: Vec<i16> = s.satellites.iter().map(|g| g.prn).collect();
        assert_eq!(prns, [5, 17], "{s:?}");
    }

    #[test]
    fn the_longer_codes_are_like_noise_to_each_other() {
        // Galileo's first chips as the specification prints them, in hexadecimal
        for (codes, want) in [(e1_codes(1), [0xF5D7u32, 0xB393]), (e1_codes(36), [0x87F0, 0xFB2C])] {
            for (code, want) in codes.iter().zip(want) {
                assert_eq!(code[..16].iter().fold(0, |a, &b| a << 1 | b as u32), want);
            }
        }
        let sign = |c: Vec<u8>| -> Vec<i32> { c.iter().map(|&b| 1 - 2 * b as i32).collect() };
        for codes in [(1..=36).flat_map(e1_codes).map(sign).collect::<Vec<_>>(), (19..=46).map(b1c_pilot).map(sign).collect()] {
            let len = codes[0].len();
            // some 5 times what chance gives two random codes
            let most = 5.0 * (len as f64).sqrt();
            for (i, a) in codes.iter().enumerate() {
                for (j, b) in codes.iter().enumerate().skip(i) {
                    for shift in (0..len).step_by(len / 7) {
                        let r: i32 = (0..len).map(|k| a[k] * b[(k + shift) % len]).sum();
                        assert!((i == j && shift == 0 && r == len as i32) || (r.abs() as f64) < most, "{i} {j} {shift}: {r}");
                    }
                }
            }
        }
    }

    #[test]
    fn finds_galileo_and_beidou_beside_gps() {
        let on_air = [
            OnAir { system: System::Gps, prn: 7, cn0_db: 45.0, offset_hz: -5_100.0, phase: 512.0 },
            OnAir { system: System::Galileo, prn: 7, cn0_db: 46.0, offset_hz: -2_030.0, phase: 3_010.7 },
            OnAir { system: System::Galileo, prn: 33, cn0_db: 40.0, offset_hz: -7_460.0, phase: 95.2 },
            OnAir { system: System::Beidou, prn: 38, cn0_db: 45.0, offset_hz: -4_215.0, phase: 9_876.5 },
            OnAir { system: System::Beidou, prn: 21, cn0_db: 41.0, offset_hz: -6_640.0, phase: 5_115.0 },
        ];
        // at an RTL-SDR's rate, which holds two thirds of the two lobes, and at a wider one
        for (fs, centre) in [(2.4e6, 100e3), (FS_TEST, 500e3)] {
            let s = Band::L1.sky(&synth(Band::L1, &on_air, fs, centre, 0.06, 21), fs, L1_HZ - centre).expect("long enough");
            assert_eq!(s.satellites.len(), on_air.len(), "{s:?}");
            for a in &on_air {
                let got = s.satellites.iter().find(|g| (g.system, g.prn) == (a.system, a.prn)).unwrap_or_else(|| panic!("{a:?} missing: {s:?}"));
                assert!((got.cn0_db as f64 - a.cn0_db).abs() < 2.0, "{a:?}: {got:?}");
                assert!((got.offset_hz as f64 - a.offset_hz).abs() < 60.0, "{a:?}: {got:?}");
            }
        }
    }

    #[test]
    fn a_gps_satellite_alone_is_no_other_system() {
        for seed in 1..=2 {
            let s = sky(&[OnAir { system: System::Gps, prn: 20, cn0_db: 52.0, offset_hz: 700.0, phase: 10.0 }], seed);
            assert_eq!(s.satellites.iter().map(|g| (g.system, g.prn)).collect::<Vec<_>>(), [(System::Gps, 20)], "{s:?}");
        }
    }

    #[test]
    fn a_lag_of_g2_makes_the_same_codes_as_its_taps() {
        // the lags of GPS's own codes, as the same table gives them beside the taps
        let lags = [
            5, 6, 7, 8, 17, 18, 139, 140, 141, 251, 252, 254, 255, 256, 257, 258, 469, 470, 471, 472, 473, 474, 509, 512, 513, 514, 515, 516, 859,
            860, 861, 862,
        ];
        for (i, &lag) in lags.iter().enumerate() {
            assert_eq!(lagged(lag), ca_code(i as i16 + 1), "PRN {}", i + 1);
        }
    }

    #[test]
    fn beidou_and_glonass_codes_are_what_they_should_be() {
        // GLONASS: a sequence of maximal length, so its sum with itself shifted is −1 anywhere
        let g: Vec<i32> = glonass_code().iter().map(|&b| 1 - 2 * b as i32).collect();
        assert_eq!(glonass_code()[..9], [1, 1, 1, 1, 1, 1, 1, 0, 0]);
        for shift in 1..511 {
            assert_eq!((0..511).map(|i| g[i] * g[(i + shift) % 511]).sum::<i32>(), -1, "{shift}");
        }
        // BeiDou: before the last chip is cut off, Gold codes of 2047 chips
        let codes: Vec<Vec<i32>> = B1I_STAGES.iter().map(|s| b1i(s, 2047).iter().map(|&b| 1 - 2 * b as i32).collect()).collect();
        for (a, c) in codes.iter().enumerate() {
            for (b, d) in codes.iter().enumerate().skip(a + 1) {
                for shift in (0..2047).step_by(89) {
                    let r: i32 = (0..2047).map(|i| c[i] * d[(i + shift) % 2047]).sum();
                    assert!([-1, -65, 63].contains(&r), "{} {} {shift}: {r}", a + 1, b + 1);
                }
            }
        }
    }

    /// Every satellite of `on_air` and no other, its strength within 2 dB and its carrier within `hz`.
    fn same(s: &Sky, on_air: &[OnAir], hz: f64) {
        assert_eq!(s.satellites.len(), on_air.len(), "{s:?}");
        for a in on_air {
            let got = s.satellites.iter().find(|g| g.prn == a.prn && g.system == a.system).unwrap_or_else(|| panic!("{a:?} missing: {s:?}"));
            assert!((got.cn0_db as f64 - a.cn0_db).abs() < 2.0, "{a:?} not {got:?}");
            assert!((got.offset_hz as f64 - a.offset_hz).abs() < hz, "{a:?} not {got:?}");
        }
    }

    #[test]
    fn beside_gps_come_its_relatives_on_the_same_carrier() {
        let clock = 5_200.0;
        let on_air = [
            OnAir { system: System::Gps, prn: 7, cn0_db: 46.0, offset_hz: clock + 2_900.0, phase: 12.0 },
            OnAir { system: System::Gps, prn: 30, cn0_db: 40.0, offset_hz: clock - 3_100.0, phase: 700.4 },
            OnAir { system: System::Sbas, prn: 123, cn0_db: 41.0, offset_hz: clock + 40.0, phase: 333.3 },
            OnAir { system: System::Sbas, prn: 136, cn0_db: 37.0, offset_hz: clock - 90.0, phase: 1000.7 },
            OnAir { system: System::Qzss, prn: 194, cn0_db: 42.0, offset_hz: clock + 600.0, phase: 81.2 },
        ];
        for seed in 1..=3 {
            same(&sky(&on_air, seed), &on_air, 150.0);
        }
    }

    #[test]
    fn beidou_at_the_rates_radios_capture_with() {
        // one that stays over the equator, whose data changes every two milliseconds, and two that move
        let on_air = [
            OnAir { system: System::Beidou, prn: 3, cn0_db: 39.0, offset_hz: -2_100.0, phase: 1500.5 },
            OnAir { system: System::Beidou, prn: 21, cn0_db: 46.0, offset_hz: 3_330.0, phase: 77.0 },
            OnAir { system: System::Beidou, prn: 44, cn0_db: 36.0, offset_hz: -7_040.0, phase: 2000.2 },
        ];
        for (fs, at) in [(2.28e6, -40e3), (4.56e6, -500e3), (20e6, 6e6)] {
            let s = Band::B1I.sky(&synth(Band::B1I, &on_air, fs, at, 0.06, 4), fs, B1I_HZ - at).expect("long enough");
            same(&s, &on_air, 150.0);
        }
    }

    #[test]
    fn glonass_by_its_channels() {
        let on_air = [
            OnAir { system: System::Glonass, prn: -7, cn0_db: 45.0, offset_hz: 2_100.0, phase: 100.0 },
            OnAir { system: System::Glonass, prn: -1, cn0_db: 38.0, offset_hz: -3_330.0, phase: 7.7 },
            OnAir { system: System::Glonass, prn: 0, cn0_db: 50.0, offset_hz: 1_040.0, phase: 500.0 },
            OnAir { system: System::Glonass, prn: 6, cn0_db: 42.0, offset_hz: 4_000.0, phase: 250.0 },
        ];
        // all channels in one capture, their middle at its centre with the radio's own spike there
        let (fs, at) = (12e6, G1_STEP_HZ / 2.0);
        let mut x = synth(Band::G1, &on_air, fs, at, 0.06, 9);
        x.iter_mut().for_each(|v| *v += Complex32::new(0.7, -0.4));
        same(&Band::G1.sky(&x, fs, G1_HZ - at).expect("long enough"), &on_air, 60.0);
        // three channels in a stick's
        let s = Band::G1.sky(&synth(Band::G1, &on_air, 2.28e6, 25e3, 0.06, 9), 2.28e6, G1_HZ - 25e3).expect("long enough");
        same(&s, &on_air[1..3], 60.0);
    }

    #[test]
    fn noise_alone_holds_no_satellite_of_the_others() {
        for seed in 1..=3 {
            let x = synth(Band::B1I, &[], 4.56e6, 0.0, 0.06, seed);
            assert!(Band::B1I.sky(&x, 4.56e6, B1I_HZ).unwrap().satellites.is_empty(), "{seed}");
            let x = synth(Band::G1, &[], 12e6, 0.0, 0.06, seed);
            assert!(Band::G1.sky(&x, 12e6, G1_HZ).unwrap().satellites.is_empty(), "{seed}");
        }
        // and a sky full of GPS makes no SBAS
        let on_air: Vec<OnAir> = [2, 5, 12, 15, 18, 25, 29, 31]
            .iter()
            .enumerate()
            .map(|(i, &prn)| OnAir { system: System::Gps, prn, cn0_db: 51.0 - i as f64, offset_hz: 1_130.0 * i as f64 - 4_100.0, phase: 97.0 * i as f64 })
            .collect();
        for seed in 1..=3 {
            same(&sky(&on_air, seed), &on_air, 60.0);
        }
    }

    #[test]
    fn too_short_a_capture_says_nothing() {
        let x = synth(Band::L1, &[], FS_TEST, 0.0, 0.01, 1);
        assert!(Band::L1.sky(&x, FS_TEST, L1_HZ).is_none());
    }
}
