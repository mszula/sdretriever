//! GNSS: which navigation satellites are in view and how well each is heard, from their open ranging codes alone. Each
//! GPS satellite sends its own 1023-chip Gold code (C/A) on 1575.42 MHz at 1.023 Mchip/s, so the code repeats every
//! millisecond; on the ground it lies some 20 dB under the noise of its 2 MHz. Correlating with a satellite's code
//! finds it: for every carrier offset the satellite's motion and the radio's own clock may give, the correlation at
//! every code phase at once is one inverse FFT. Five milliseconds add up coherently (the 50 bit/s data changes at most
//! every twenty), from one FFT of all five whose every fifth bin is their sum, and eight such stretches in power.
//!
//! The others are found the same way. Japan's QZSS and the geostationary satellites that carry corrections (SBAS) send
//! codes of GPS's family on the same carrier. GLONASS sends one code of 511 chips for all, each satellite on a channel
//! of its own, 562.5 kHz apart around 1602 MHz. BeiDou's B1I has codes of 2046 chips on 1561.098 MHz. SBAS and BeiDou
//! change sign every millisecond or two, so for them forty single milliseconds add up in power.
//!
//! A fix would also give the receiver's position. That stays out: it would tell where the radio is.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

/// GPS L1, QZSS and SBAS.
pub const L1_HZ: f64 = 1_575.42e6;
/// BeiDou B1I.
pub const B1I_HZ: f64 = 1_561.098e6;
/// GLONASS G1: channel 0, and the distance between channels.
pub const G1_HZ: f64 = 1_602.0e6;
const G1_STEP_HZ: f64 = 562.5e3;
const G1_CHANNELS: std::ops::RangeInclusive<i16> = -7..=6;
/// The rate the capture is brought to: two samples of a GPS chip, so that a millisecond's 2048 make a fast FFT.
const FS: f64 = 2.048e6;
const N: usize = 2048;
/// How far a satellite's motion moves its carrier for a receiver standing still: up to about 4.5 kHz.
const DOPPLER_HZ: f64 = 5e3;
/// The same for a geostationary one, which only sways.
const SWAY_HZ: f64 = 300.0;
/// How far the radio's own reference may move it: 5 ppm at L1.
const REFERENCE_HZ: f64 = 8e3;
/// Milliseconds a look adds up, in all.
const BLOCKS: usize = 40;

/// Milliseconds added coherently, stretches of them added in power, and how many times the mean around it a correlation
/// peak has to be to be a satellite: noise passes in about one look of a hundred, over all codes and offsets.
#[derive(Clone, Copy)]
struct Sums {
    coherent: usize,
    stretches: usize,
    least: f32,
}
/// For data that changes every ten milliseconds or more.
const CALM: Sums = Sums { coherent: 5, stretches: BLOCKS / 5, least: 5.0 };
/// For signals that may change sign with every millisecond.
const RESTLESS: Sums = Sums { coherent: 1, stretches: BLOCKS, least: 2.25 };

impl Sums {
    /// Spacing of the carrier offsets tried: a bin of the stretch's FFT, and half of one by a second FFT moved down by
    /// it. Half a step off costs 1 dB.
    fn step_hz(self) -> f64 {
        500.0 / self.coherent as f64
    }
}

/// A peak this much weaker than another satellite's, a whole number of kHz from its carrier, is the other's code
/// leaking through (Gold codes of 1023 chips keep their cross-correlation 24 dB down).
const LEAK_DB: f32 = 17.0;
/// Skipped at the start of a capture, while the radio's gain settles.
const SETTLE_S: f64 = 0.005;

/// G2's two taps whose sum, with G1, makes each GPS satellite's code (IS-GPS-200, table 3-Ia).
const TAPS: [(usize, usize); 32] = [
    (2, 6), (3, 7), (4, 8), (5, 9), (1, 9), (2, 10), (1, 8), (2, 9), (3, 10), (2, 3), (3, 4), (5, 6), (6, 7), (7, 8), (8, 9), (9, 10),
    (1, 4), (2, 5), (3, 6), (4, 7), (5, 8), (6, 9), (1, 3), (4, 6), (5, 7), (6, 8), (7, 9), (8, 10), (1, 6), (2, 7), (3, 8), (4, 9),
];
/// The codes of the same family beyond GPS's own, by how many chips G2 lags: SBAS from PRN 120, QZSS from PRN 193.
const SBAS_FIRST: i16 = 120;
const SBAS_DELAYS: [usize; 39] = [
    145, 175, 52, 21, 237, 235, 886, 657, 634, 762, 355, 1012, 176, 603, 130, 359, 595, 68, 386, 797, 456, 499, 883, 307, 127, 211, 121, 118,
    163, 628, 853, 484, 289, 811, 202, 1021, 463, 568, 904,
];
const QZSS_FIRST: i16 = 193;
const QZSS_DELAYS: [usize; 10] = [339, 208, 711, 189, 263, 537, 663, 942, 173, 900];

/// The stages of G2 whose sum, with G1, makes the code of each BeiDou satellite from PRN 1 (BDS-SIS-ICD-B1I).
const B1I_STAGES: [&[u8]; 63] = [
    &[1, 3], &[1, 4], &[1, 5], &[1, 6], &[1, 8], &[1, 9], &[1, 10], &[1, 11], &[2, 7], &[3, 4], &[3, 5], &[3, 6], &[3, 8], &[3, 9], &[3, 10], &[3, 11],
    &[4, 5], &[4, 6], &[4, 8], &[4, 9], &[4, 10], &[4, 11], &[5, 6], &[5, 8], &[5, 9], &[5, 10], &[5, 11], &[6, 8], &[6, 9], &[6, 10], &[6, 11],
    &[8, 9], &[8, 10], &[8, 11], &[9, 10], &[9, 11], &[10, 11], &[1, 2, 7], &[1, 3, 4], &[1, 3, 6], &[1, 3, 8], &[1, 3, 10], &[1, 3, 11], &[1, 4, 5],
    &[1, 4, 9], &[1, 5, 6], &[1, 5, 8], &[1, 5, 10], &[1, 5, 11], &[1, 6, 9], &[1, 8, 9], &[1, 9, 10], &[1, 9, 11], &[2, 3, 7], &[2, 5, 7], &[2, 7, 9],
    &[3, 4, 5], &[3, 4, 9], &[3, 5, 6], &[3, 5, 8], &[3, 5, 10], &[3, 5, 11], &[3, 6, 9],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum System {
    Gps,
    Sbas,
    Qzss,
    Beidou,
    Glonass,
}

#[derive(Clone, Debug, Serialize)]
pub struct Satellite {
    pub system: System,
    /// The number of its code (PRN): GPS 1–32, SBAS 120–158, QZSS 193–202, BeiDou 1–63. GLONASS: its channel, −7 to 6.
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
        let whole = at.abs() < fs / 2.0 - 1.05e6;
        match self {
            Band::L1 => whole.then(|| gps(iq, fs, at)).flatten(),
            Band::B1I => whole.then(|| beidou(iq, fs, at)).flatten(),
            Band::G1 => glonass(iq, fs, at),
        }
    }
}

/// GPS's two registers, G1 and G2 as it leaves the last stage or summed from two of them.
fn gold(taps: Option<(usize, usize)>) -> [Vec<u8>; 2] {
    let (mut g1, mut g2) = ([1u8; 11], [1u8; 11]);
    let mut out = [Vec::with_capacity(1023), Vec::with_capacity(1023)];
    for _ in 0..1023 {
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

/// A code of GPS's family by the lag of its G2, in chips.
fn lagged(delay: usize) -> Vec<u8> {
    let [g1, g2] = gold(None);
    (0..1023).map(|i| g1[i] ^ g2[(i + 1023 - delay) % 1023]).collect()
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

/// The code of a satellite, as chips of 0 and 1; it repeats every millisecond.
pub fn code(system: System, prn: i16) -> Vec<u8> {
    match system {
        System::Gps => {
            let [g1, g2] = gold(Some(TAPS[prn as usize - 1]));
            g1.iter().zip(&g2).map(|(a, b)| a ^ b).collect()
        }
        System::Sbas => lagged(SBAS_DELAYS[(prn - SBAS_FIRST) as usize]),
        System::Qzss => lagged(QZSS_DELAYS[(prn - QZSS_FIRST) as usize]),
        System::Beidou => b1i(B1I_STAGES[prn as usize - 1], 2046),
        System::Glonass => glonass_code(),
    }
}

/// GPS, QZSS and SBAS, L1 `offset_hz` from the capture's centre.
fn gps(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sky> {
    let x = to_rate(iq, fs, offset_hz)?;
    let mut planner = FftPlanner::<f32>::new();
    let calm = Look::new(&x, L1_HZ, CALM, &mut planner);
    let anywhere = DOPPLER_HZ + REFERENCE_HZ;
    let mut found: Vec<Satellite> = (1..=32).filter_map(|prn| calm.find(System::Gps, prn, -anywhere, anywhere, &mut planner)).collect();
    // GPS is heard everywhere: without it the antenna hears no satellites. With it, the radio's own error lies where
    // every satellite's motion can explain the rest, and the others need not be looked for as widely
    let (lo, hi) = found.iter().fold((-REFERENCE_HZ, REFERENCE_HZ), |(lo, hi), s| (lo.max(s.offset_hz as f64 - DOPPLER_HZ), hi.min(s.offset_hz as f64 + DOPPLER_HZ)));
    if !found.is_empty() && lo <= hi {
        let numbers = |first: i16, n: usize| first..first + n as i16;
        found.extend(numbers(QZSS_FIRST, QZSS_DELAYS.len()).filter_map(|prn| calm.find(System::Qzss, prn, lo - DOPPLER_HZ, hi + DOPPLER_HZ, &mut planner)));
        let restless = Look::new(&x, L1_HZ, RESTLESS, &mut planner);
        found.extend(numbers(SBAS_FIRST, SBAS_DELAYS.len()).filter_map(|prn| restless.find(System::Sbas, prn, lo - SWAY_HZ, hi + SWAY_HZ, &mut planner)));
    }
    let mut satellites: Vec<Satellite> = Vec::new();
    for s in strongest_first(found) {
        let leak = satellites.iter().any(|t| {
            let apart = (s.offset_hz - t.offset_hz).rem_euclid(1000.0);
            t.cn0_db - s.cn0_db >= LEAK_DB && apart.min(1000.0 - apart) < 120.0
        });
        if !leak {
            satellites.push(s);
        }
    }
    Some(Sky { satellites })
}

fn beidou(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sky> {
    let x = to_rate(iq, fs, offset_hz)?;
    let mut planner = FftPlanner::<f32>::new();
    let look = Look::new(&x, B1I_HZ, RESTLESS, &mut planner);
    let reach = DOPPLER_HZ + REFERENCE_HZ;
    let found = (1..=B1I_STAGES.len() as i16).filter_map(|prn| look.find(System::Beidou, prn, -reach, reach, &mut planner)).collect();
    Some(Sky { satellites: strongest_first(found) })
}

/// Every channel of GLONASS that the capture holds, channel 0 `offset_hz` from its centre.
fn glonass(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sky> {
    let mut planner = FftPlanner::<f32>::new();
    let reach = DOPPLER_HZ + REFERENCE_HZ;
    let mut looked = false;
    let mut found = Vec::new();
    for k in G1_CHANNELS {
        let step = k as f64 * G1_STEP_HZ;
        if (offset_hz + step).abs() >= fs / 2.0 - 0.55e6 {
            continue;
        }
        let x = to_rate(iq, fs, offset_hz + step)?;
        looked = true;
        found.extend(Look::new(&x, G1_HZ + step, CALM, &mut planner).find(System::Glonass, k, -reach, reach, &mut planner));
    }
    looked.then(|| Sky { satellites: strongest_first(found) })
}

fn strongest_first(mut s: Vec<Satellite>) -> Vec<Satellite> {
    s.sort_by(|a, b| b.cn0_db.total_cmp(&a.cn0_db));
    s
}

/// What a look adds up of the capture, at `FS`, the carrier `offset_hz` from its centre at zero.
fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Vec<Complex32>> {
    let count = BLOCKS * N;
    let iq = iq.get((SETTLE_S * fs) as usize..)?;
    // decimate by a whole number to twice the rate or more, so that straight lines between samples are near enough
    let d = ((fs / (2.0 * FS)).floor() as usize).max(1);
    let mid = fs / d as f64;
    let taps = lowpass((8 * d).max(48) + 1, 1.0e6, fs);
    let need = ((count + 2) as f64 * mid / FS).ceil() as usize * d + taps.len();
    if iq.len() < need {
        return None;
    }
    // the radio's own spike at the centre, which may lie within a code's width
    let dc = iq[..need].iter().sum::<Complex32>() / need as f32;
    let mut x: Vec<Complex32> = iq[..need].iter().map(|v| v - dc).collect();
    Mixer::new(offset_hz, fs).process(&mut x);
    let mut y = Vec::with_capacity(need / d + 1);
    ComplexDecimator::new(taps, d).process(&x, &mut y);
    let step = mid / FS;
    let out: Vec<Complex32> = (0..count)
        .map(|k| {
            let t = k as f64 * step;
            let i = t as usize;
            let fr = (t - i as f64) as f32;
            y[i] * (1.0 - fr) + y[i + 1] * fr
        })
        .collect();
    Some(out)
}

/// A satellite's code as the search needs it: its conjugate spectrum at `FS`, chips of 0 as +1.
struct Replica {
    spectrum: Vec<Complex32>,
    /// A sample is as long as a chip, not half as long or less.
    coarse: bool,
    /// How much of the peak's power the code leaves at every other phase: one over its chips, but next to nothing for
    /// GLONASS's.
    floor: f32,
}

impl Replica {
    fn new(chips: &[u8], planner: &mut FftPlanner<f32>) -> Self {
        // B1I is wider than FS: its middle, from twice the rate
        let coarse = chips.len() > 1023;
        let n = if coarse { 2 * N } else { N };
        let mut c: Vec<Complex32> = (0..n).map(|i| Complex32::new(1.0 - 2.0 * chips[i * chips.len() / n] as f32, 0.0)).collect();
        planner.plan_fft_forward(n).process(&mut c);
        c.drain(N / 2..n - N / 2);
        let floor = if chips.len() < 1023 { 0.0 } else { 1.0 / chips.len() as f32 };
        Replica { spectrum: c.iter().map(|v| v.conj()).collect(), coarse, floor }
    }
}

/// A capture ready to be searched for one code after another, its carrier (`carrier_hz` on air) at zero.
struct Look<'a> {
    x: &'a [Complex32],
    carrier_hz: f64,
    sums: Sums,
    /// Each stretch's spectrum, as received and moved down by half a bin.
    spectra: [Vec<Vec<Complex32>>; 2],
    fwd: Arc<dyn Fft<f32>>,
    inv: Arc<dyn Fft<f32>>,
}

impl<'a> Look<'a> {
    fn new(x: &'a [Complex32], carrier_hz: f64, sums: Sums, planner: &mut FftPlanner<f32>) -> Self {
        let len = sums.coherent * N;
        let long = planner.plan_fft_forward(len);
        let period = (FS / sums.step_hz()) as usize;
        let spectra = [0usize, 1].map(|half| {
            (0..sums.stretches)
                .map(|s| {
                    let at = s * len;
                    let mut b: Vec<Complex32> = (0..len)
                        .map(|i| {
                            let turn = (half * (at + i) % period) as f32 / period as f32;
                            x[at + i] * Complex32::from_polar(1.0, -2.0 * std::f32::consts::PI * turn)
                        })
                        .collect();
                    long.process(&mut b);
                    b
                })
                .collect()
        });
        Look { x, carrier_hz, sums, spectra, fwd: planner.plan_fft_forward(N), inv: planner.plan_fft_inverse(N) }
    }

    /// The satellite, if its code is there with its carrier `lo` to `hi` Hz from its place.
    fn find(&self, system: System, prn: i16, lo: f64, hi: f64, planner: &mut FftPlanner<f32>) -> Option<Satellite> {
        let code = Replica::new(&code(system, prn), planner);
        let step = self.sums.step_hz();
        let mut best = Best::default();
        let (mut sum, mut z) = (vec![0f32; N], vec![Complex32::default(); N]);
        for j in (lo / step).floor() as i32..=(hi / step).ceil() as i32 {
            self.search(&code, j, &mut sum, &mut z);
            best.offer(&sum, j as f64 * step);
        }
        let (tau, f, ratio) = best.peak()?;
        if ratio < self.sums.least {
            return None;
        }
        let (cn0_db, f) = self.refine(&code, tau, f);
        Some(Satellite { system, prn, cn0_db, offset_hz: f as f32 })
    }

    /// How many samples the code of a carrier off by `f` has moved after `ms` milliseconds: its clock is off as much.
    fn drift(&self, ms: usize, f: f64) -> i64 {
        (ms as f64 * f / self.carrier_hz * N as f64).round() as i64
    }

    /// Power at each code phase for the carrier `j` steps off, summed over the stretches into `sum`. The stretch's
    /// spectrum, moved down by whole bins, has in every so many-th bin the spectrum of its milliseconds added up.
    fn search(&self, code: &Replica, j: i32, sum: &mut [f32], z: &mut [Complex32]) {
        let half = j.rem_euclid(2);
        let q = (j - half) / 2;
        let len = (self.sums.coherent * N) as i32;
        sum.fill(0.0);
        for (s, x) in self.spectra[half as usize].iter().enumerate() {
            for (i, o) in z.iter_mut().enumerate() {
                *o = x[((self.sums.coherent * i) as i32 + q).rem_euclid(len) as usize] * code.spectrum[i];
            }
            self.inv.process(z);
            // which moves the peak to earlier phases
            let drift = self.drift(s * self.sums.coherent, j as f64 * self.sums.step_hz());
            for (tau, v) in z.iter().enumerate() {
                sum[(tau as i64 + drift).rem_euclid(N as i64) as usize] += v.norm_sqr();
            }
        }
    }

    /// C/N0 of a satellite found at code phase `tau` and carrier `f`, measured again nearer its carrier (less lost
    /// between the offsets tried) with the stretches starting where its data changes sign, and the carrier within a
    /// quarter of a step.
    fn refine(&self, code: &Replica, tau: usize, f: f64) -> (f32, f64) {
        let mut best = (f32::MIN, f);
        let tries = [-0.5, -0.25, 0.0, 0.25, 0.5].map(|k| f + k * self.sums.step_hz());
        for (g, first) in tries.iter().flat_map(|&g| (0..self.sums.coherent).map(move |first| (g, first))) {
            let step = -2.0 * std::f64::consts::PI * g / FS;
            let mut power = vec![0f32; N];
            for s in 0..(BLOCKS - first) / self.sums.coherent {
                let mut acc = vec![Complex32::default(); N];
                for m in 0..self.sums.coherent {
                    let at = (first + s * self.sums.coherent + m) * N;
                    let mut b: Vec<Complex32> = (0..N)
                        .map(|i| self.x[at + i] * Complex32::from_polar(1.0, ((step * (at + i) as f64) % std::f64::consts::TAU) as f32))
                        .collect();
                    self.fwd.process(&mut b);
                    for (v, c) in b.iter_mut().zip(&code.spectrum) {
                        *v *= c;
                    }
                    self.inv.process(&mut b);
                    for (a, v) in acc.iter_mut().zip(&b) {
                        *a += v;
                    }
                }
                let drift = self.drift(first + s * self.sums.coherent, g);
                for (t, a) in acc.iter().enumerate() {
                    power[(t as i64 + drift).rem_euclid(N as i64) as usize] += a.norm_sqr();
                }
            }
            let at = |d: i64| power[(tau as i64 + d).rem_euclid(N as i64) as usize];
            let (top, centre) = (-2..=2).map(|d| (at(d), d)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
            let near = |t: usize| {
                let d = t.abs_diff((tau as i64 + centre).rem_euclid(N as i64) as usize);
                d.min(N - d) <= 3
            };
            let rest: Vec<f32> = power.iter().enumerate().filter(|(t, _)| !near(*t)).map(|(_, &p)| p).collect();
            let mean = rest.iter().sum::<f32>() / rest.len() as f32;
            let (mut noise, mut a) = (mean, 0f32);
            // what a strong satellite's own code leaves at every other phase is not noise
            for _ in 0..3 {
                noise = (mean - a * a * code.floor).max(0.05 * mean);
                // between two samples the triangle's top: the nearer neighbour rises above the farther by twice what is
                // missing, or by what is missing where a sample is as long as a chip
                let amp = |p: f32| (p - noise).max(0.0).sqrt();
                let (l, r) = (amp(at(centre - 1)), amp(at(centre + 1)));
                let part = if code.coarse { 1.0 } else { 0.5 };
                a = amp(top) + (l.max(r) - l.min(r)) * part;
            }
            let snr = a * a / noise;
            if snr > best.0 {
                best = (snr, g);
            }
        }
        let t = (self.sums.coherent as f64 * 1e-3) as f32;
        ((best.0.max(1e-6) / t).log10() * 10.0, best.1)
    }
}

/// The strongest cell of a satellite's search and the mean of the rest of its offset.
#[derive(Default)]
struct Best {
    peak: f32,
    tau: usize,
    f: f64,
    mean: f32,
}

impl Best {
    fn offer(&mut self, s: &[f32], f: f64) {
        let (tau, &peak) = s.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        if peak <= self.peak {
            return;
        }
        let near = |t: usize| {
            let d = t.abs_diff(tau);
            d.min(N - d) <= 3
        };
        let (total, count) = s.iter().enumerate().filter(|(t, _)| !near(*t)).fold((0f64, 0usize), |(a, n), (_, &v)| (a + v as f64, n + 1));
        *self = Best { peak, tau, f, mean: (total / count.max(1) as f64) as f32 };
    }

    fn peak(&self) -> Option<(usize, f64, f32)> {
        (self.mean > 0.0).then(|| (self.tau, self.f, self.peak / self.mean))
    }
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
fn signs(s: &OnAir, count: usize, bits: &mut crate::voice::Lcg) -> Vec<f32> {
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

/// `seconds` of satellites in complex noise of unit power at `fs`, their band's frequency (`Band::hz`) at `centre_hz` from
/// the middle. Each satellite's code runs fast by its offset over its carrier (the radio's clock and its motion move
/// code and carrier alike) and carries random data.
pub fn synth(satellites: &[OnAir], fs: f64, centre_hz: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
    let n = (seconds * fs) as usize;
    let mut rng = crate::voice::Lcg(seed);
    let mut gauss = move || {
        let u = (rng.next() + 0.5).max(1e-7) as f64;
        let v = (rng.next() + 0.5) as f64;
        let r = (-u.ln()).sqrt();
        let a = 2.0 * std::f64::consts::PI * v;
        Complex32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    };
    let mut x: Vec<Complex32> = (0..n).map(|_| gauss()).collect();
    for (i, s) in satellites.iter().enumerate() {
        let code = code(s.system, s.prn);
        let amp = (10f64.powf(s.cn0_db / 10.0) / fs).sqrt() as f32;
        let (carrier, channel) = match s.system {
            System::Beidou => (B1I_HZ, 0.0),
            System::Glonass => (G1_HZ, s.prn as f64 * G1_STEP_HZ),
            _ => (L1_HZ, 0.0),
        };
        let rate = code.len() as f64 * 1e3 * (1.0 + s.offset_hz / carrier) / fs;
        let mut bits = crate::voice::Lcg(seed ^ (0x9e37 + i as u64 * 7919));
        let signs = signs(s, (seconds * 1e3) as usize + 2, &mut bits);
        let step = 2.0 * std::f64::consts::PI * (centre_hz + channel + s.offset_hz) / fs;
        for (k, v) in x.iter_mut().enumerate() {
            let chip = s.phase + k as f64 * rate;
            let c = 1.0 - 2.0 * code[(chip as usize) % code.len()] as f32;
            let d = signs[(chip / code.len() as f64) as usize];
            *v += Complex32::from_polar(amp * c * d, (step * k as f64 % (2.0 * std::f64::consts::PI)) as f32);
        }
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
            let c = code(System::Gps, p as i16 + 1);
            let got = c[..10].iter().fold(0u16, |a, &b| (a << 1) | b as u16);
            assert_eq!(got, want, "PRN {}", p + 1);
        }
    }

    #[test]
    fn codes_are_gold_codes() {
        // balanced, and any two cross-correlate at −1, −65 or 63 at every shift
        let codes: Vec<Vec<i32>> = (1..=32).map(|p| code(System::Gps, p).iter().map(|&b| 1 - 2 * b as i32).collect()).collect();
        for c in &codes {
            assert_eq!(c.iter().sum::<i32>(), -1);
        }
        for a in 0..32 {
            for b in (a + 1)..32 {
                for shift in (0..1023usize).step_by(31) {
                    let r: i32 = (0..1023usize).map(|i| codes[a][i] * codes[b][(i + shift) % 1023]).sum();
                    assert!([-1, -65, 63].contains(&r), "{} {} {} {}", a + 1, b + 1, shift, r);
                }
            }
        }
    }

    fn sky(on_air: &[OnAir], seed: u64) -> Sky {
        let x = synth(on_air, FS_TEST, 300e3, 0.06, seed);
        gps(&x, FS_TEST, 300e3).expect("long enough")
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
            let x = synth(&on_air, fs, -150e3, seconds, 5);
            let s = gps(&x, fs, -150e3).expect("long enough");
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
    fn a_lag_of_g2_makes_the_same_codes_as_its_taps() {
        // the lags of GPS's own codes, as the same table gives them beside the taps
        let lags = [
            5, 6, 7, 8, 17, 18, 139, 140, 141, 251, 252, 254, 255, 256, 257, 258, 469, 470, 471, 472, 473, 474, 509, 512, 513, 514, 515, 516, 859,
            860, 861, 862,
        ];
        for (i, &lag) in lags.iter().enumerate() {
            assert_eq!(lagged(lag), code(System::Gps, i as i16 + 1), "PRN {}", i + 1);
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
            let s = beidou(&synth(&on_air, fs, at, 0.06, 4), fs, at).expect("long enough");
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
        let mut x = synth(&on_air, fs, at, 0.06, 9);
        x.iter_mut().for_each(|v| *v += Complex32::new(0.7, -0.4));
        same(&glonass(&x, fs, at).expect("long enough"), &on_air, 60.0);
        // three channels in a stick's
        let s = glonass(&synth(&on_air, 2.28e6, 25e3, 0.06, 9), 2.28e6, 25e3).expect("long enough");
        same(&s, &on_air[1..3], 60.0);
    }

    #[test]
    fn noise_alone_holds_no_satellite_of_the_others() {
        for seed in 1..=3 {
            let x = synth(&[], 4.56e6, 0.0, 0.06, seed);
            assert!(beidou(&x, 4.56e6, 0.0).unwrap().satellites.is_empty(), "{seed}");
            let x = synth(&[], 12e6, 0.0, 0.06, seed);
            assert!(glonass(&x, 12e6, 0.0).unwrap().satellites.is_empty(), "{seed}");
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
        let x = synth(&[], FS_TEST, 0.0, 0.01, 1);
        assert!(gps(&x, FS_TEST, 0.0).is_none());
    }
}
