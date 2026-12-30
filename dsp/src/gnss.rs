//! GNSS: which navigation satellites are in view and how well each is heard, from their open ranging codes alone. On the
//! ground they lie some 20 dB under the noise, and correlating with a satellite's own code finds it: for every carrier
//! offset the satellite's motion and the radio's clock may give, the correlation at every code phase at once is one
//! inverse FFT. Three systems share 1575.42 MHz, all at 1.023 Mchip/s:
//! - GPS, L1 C/A: a Gold code of 1023 chips, a millisecond, under 50 bit/s (IS-GPS-200).
//! - Galileo, E1: two codes of 4092 chips, 4 ms, one under 250 symbols/s and one a pilot, both on BOC(1,1) (OS SIS ICD).
//! - BeiDou, B1C: a pilot of 10230 chips, 10 ms, on BOC(1,1), from its third generation (BDS-SIS-ICD-B1C).
//!
//! GPS goes first. The satellites found say how far the radio's clock is off, which leaves the longer codes of the other
//! two fewer offsets to try; where not one of GPS is heard, the others are not looked for.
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
const CHIPS: usize = 1023;
const CHIP_RATE: f64 = 1.023e6;
/// The rate the capture is brought to: a millisecond's 2048 samples make a fast FFT.
const FS: f64 = 2.048e6;
/// What is kept of the capture on each side of L1: nearly all of C/A, and two thirds of BOC(1,1).
const BAND_HZ: f64 = 1.0e6;
/// The part of the capture that is looked at.
const SPAN_S: f64 = 0.05;
/// Skipped at the start of a capture, while the radio's gain settles.
const SETTLE_S: f64 = 0.005;
/// How far the radio's own reference may move a carrier: 5 ppm at L1.
const REFERENCE_HZ: f64 = 8e3;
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
    Galileo,
    Beidou,
}

impl System {
    /// The letter that receivers put before a satellite's number.
    pub fn letter(self) -> char {
        match self {
            System::Gps => 'G',
            System::Galileo => 'E',
            System::Beidou => 'C',
        }
    }
}

/// How a system's satellites are looked for.
struct Search {
    system: System,
    prns: RangeInclusive<usize>,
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

const GPS: Search =
    Search { system: System::Gps, prns: 1..=32, n: 2048, coherent: 5, stretches: 8, first: 6, doppler_hz: 5e3, least_ratio: 6.0, share: 1.0, boc: false };
/// The pilot's secondary code changes its sign as the data does the other's, so a single period adds up coherently.
/// Beside BOC(1,1) both have an eleventh of their power on a faster wave.
const GALILEO: Search = Search {
    system: System::Galileo, prns: 1..=36, n: 8192, coherent: 1, stretches: 11, first: 4, doppler_hz: 4e3, least_ratio: 3.0, share: 10.0 / 11.0, boc: true,
};
/// The third generation's satellites in medium and inclined orbits, the only ones that send B1C. The pilot has three
/// quarters of the power, and most of that on BOC(1,1).
const BEIDOU: Search = Search {
    system: System::Beidou, prns: 19..=46, n: 20480, coherent: 1, stretches: 4, first: 2, doppler_hz: 4e3, least_ratio: 8.8, share: 29.0 / 44.0, boc: true,
};

/// G2's two taps whose sum, with G1, makes each satellite's code (IS-GPS-200, table 3-Ia).
const TAPS: [(usize, usize); 32] = [
    (2, 6), (3, 7), (4, 8), (5, 9), (1, 9), (2, 10), (1, 8), (2, 9), (3, 10), (2, 3), (3, 4), (5, 6), (6, 7), (7, 8), (8, 9), (9, 10),
    (1, 4), (2, 5), (3, 6), (4, 7), (5, 8), (6, 9), (1, 3), (4, 6), (5, 7), (6, 8), (7, 9), (8, 10), (1, 6), (2, 7), (3, 8), (4, 9),
];

/// Galileo's E1-B and E1-C codes 1–36, 512 bytes each, the first chip in the highest bit (OS SIS ICD 2.3, annex C,
/// © European Union 2026). They follow no formula.
const E1_CODES: &[u8] = include_bytes!("galileo_e1.bin");
const E1_CHIPS: usize = 4092;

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
    /// Its number in the system: 1–32 GPS, 1–36 Galileo, 19–46 BeiDou.
    pub prn: u8,
    /// Carrier to noise density, dB-Hz: some 45 to 50 for a satellite high in a clear sky, 30 through a window.
    pub cn0_db: f32,
    /// Where its carrier was, Hz from L1: the satellite's motion plus the radio's own error.
    pub offset_hz: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sky {
    /// Strongest first.
    pub satellites: Vec<Satellite>,
}

/// The C/A code of satellite `prn` (1–32), as chips of 0 and 1.
pub fn ca_code(prn: usize) -> Vec<u8> {
    let (a, b) = TAPS[prn - 1];
    let (mut g1, mut g2) = ([1u8; 11], [1u8; 11]);
    (0..CHIPS)
        .map(|_| {
            let chip = g1[10] ^ g2[a] ^ g2[b];
            let f1 = g1[3] ^ g1[10];
            let f2 = g2[2] ^ g2[3] ^ g2[6] ^ g2[8] ^ g2[9] ^ g2[10];
            g1.copy_within(1..10, 2);
            g2.copy_within(1..10, 2);
            g1[1] = f1;
            g2[1] = f2;
            chip
        })
        .collect()
}

/// Galileo's codes of satellite `prn` (1–36), E1-B and E1-C, as chips of 0 and 1.
pub fn e1_codes(prn: usize) -> [Vec<u8>; 2] {
    [prn - 1, 36 + prn - 1].map(|at| (0..E1_CHIPS).map(|i| E1_CODES[512 * at + i / 8] >> (7 - i % 8) & 1).collect())
}

/// BeiDou's B1C pilot code of satellite `prn` (19–46), as chips of 0 and 1.
pub fn b1c_pilot(prn: usize) -> Vec<u8> {
    let (w, p) = B1C_PILOT[prn - *BEIDOU.prns.start()];
    let mut legendre = vec![0u8; WEIL];
    for i in 1..WEIL {
        legendre[i * i % WEIL] = 1;
    }
    (0..B1C_CHIPS).map(|i| (i + p - 1) % WEIL).map(|k| legendre[k] ^ legendre[(k + w) % WEIL]).collect()
}

fn codes(system: System, prn: usize) -> Vec<Vec<u8>> {
    match system {
        System::Gps => vec![ca_code(prn)],
        System::Galileo => e1_codes(prn).into(),
        System::Beidou => vec![b1c_pilot(prn)],
    }
}

/// The satellites heard in `iq` (at `fs`), whose L1 lies `offset_hz` from its centre.
pub fn sky(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sky> {
    let skip = (SETTLE_S * fs) as usize;
    let mut planner = FftPlanner::<f32>::new();
    let x = to_rate(iq.get(skip..)?, fs, offset_hz, &mut planner)?;
    let wide = GPS.doppler_hz + REFERENCE_HZ;
    let mut satellites = without_leaks(find(&GPS, &x, -wide, wide, &mut planner));
    // where the radio's own error can lie, that each GPS satellite moves no more than it may
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for s in &satellites {
        (lo, hi) = (lo.min(s.offset_hz as f64), hi.max(s.offset_hz as f64));
    }
    if !satellites.is_empty() {
        let (from, to) = ((hi - GPS.doppler_hz).max(-REFERENCE_HZ), (lo + GPS.doppler_hz).min(REFERENCE_HZ));
        for s in [&GALILEO, &BEIDOU] {
            satellites.extend(find(s, &x, from.min(to) - s.doppler_hz, to.max(from) + s.doppler_hz, &mut planner));
        }
    }
    satellites.sort_by(|a, b| b.cn0_db.total_cmp(&a.cn0_db));
    Some(Sky { satellites })
}

fn without_leaks(mut found: Vec<Satellite>) -> Vec<Satellite> {
    found.sort_by(|a, b| b.cn0_db.total_cmp(&a.cn0_db));
    let mut kept: Vec<Satellite> = Vec::new();
    for s in found {
        let leak = kept.iter().any(|t| {
            let apart = (s.offset_hz - t.offset_hz).rem_euclid(1000.0);
            t.cn0_db - s.cn0_db >= LEAK_DB && apart.min(1000.0 - apart) < 120.0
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
fn code_spectrum(chips: &[u8], n: usize, boc: bool, planner: &mut FftPlanner<f32>) -> Vec<Complex32> {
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
        let codes: Vec<Vec<Complex32>> = codes(s.system, prn).iter().map(|c| code_spectrum(c, s.n, s.boc, planner)).collect();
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
                // the code phase at the span's start: a carrier off by f is a code clock off by f/1540
                let late = (start(i) % s.n) as f64 + start(i) as f64 * f / L1_HZ;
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
            found.push(Satellite { system: s.system, prn: prn as u8, cn0_db, offset_hz: w.f as f32 });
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
        let at = tau + (i * len) as f64 / (1.0 + f / L1_HZ);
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

/// A satellite on air: its PRN, C/N0 (dB-Hz), carrier offset (Hz) and code phase (chips) at the start.
#[derive(Clone, Copy, Debug)]
pub struct OnAir {
    pub system: System,
    pub prn: usize,
    pub cn0_db: f64,
    pub offset_hz: f64,
    pub phase: f64,
}

/// `seconds` of satellites in complex noise of unit power at `fs`, L1 at `centre_hz` from the middle. Each satellite's
/// code runs fast by its offset over L1 (the radio's clock and its motion move code and carrier alike) and carries
/// random data. Of BeiDou's signal only the pilot is there.
pub fn synth(satellites: &[OnAir], fs: f64, centre_hz: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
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
        let codes = codes(s.system, s.prn);
        let period = codes[0].len();
        // each code with its signs, a sign for so many periods, and what of the power goes on the slow and the fast wave
        let parts: Vec<(&Vec<u8>, Vec<f32>, usize, f32, f32)> = match s.system {
            System::Gps => vec![(&codes[0], signs(50.0), 20, 1.0, 0.0)],
            System::Galileo => {
                let (slow, fast) = ((5f32 / 11.0).sqrt(), (0.5f32 / 11.0).sqrt());
                vec![(&codes[0], signs(250.0), 1, slow, fast), (&codes[1], signs(250.0), 1, -slow, fast)]
            }
            System::Beidou => vec![(&codes[0], signs(100.0), 1, (29f32 / 44.0).sqrt(), (1f32 / 11.0).sqrt())],
        };
        let amp = (10f64.powf(s.cn0_db / 10.0) / fs).sqrt() as f32;
        let rate = CHIP_RATE * (1.0 + s.offset_hz / L1_HZ) / fine;
        let step = 2.0 * PI * (centre_hz + s.offset_hz) / fine;
        for (k, v) in clean.iter_mut().enumerate() {
            let chip = s.phase + k as f64 * rate;
            let (at, within) = (chip as usize, chip.fract());
            let mut c = 0f32;
            for (code, signs, periods, slow, fast) in &parts {
                let wave = match s.system {
                    System::Gps => 1.0,
                    _ => slow * if within < 0.5 { 1.0 } else { -1.0 } + fast * if (within * 12.0) as usize % 2 == 0 { 1.0 } else { -1.0 },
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
            let c = ca_code(p + 1);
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
        let x = synth(on_air, FS_TEST, 300e3, 0.06, seed);
        super::sky(&x, FS_TEST, 300e3).expect("long enough")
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
            let got = s.satellites.iter().find(|g| g.prn as usize == a.prn).unwrap_or_else(|| panic!("PRN {} missing: {s:?}", a.prn));
            assert!((got.cn0_db as f64 - a.cn0_db).abs() < 2.0, "PRN {} C/N0 {} not {}", a.prn, got.cn0_db, a.cn0_db);
            assert!((got.offset_hz as f64 - a.offset_hz).abs() < 60.0, "PRN {} at {} not {}", a.prn, got.offset_hz, a.offset_hz);
        }
    }

    #[test]
    fn a_satellite_seen_through_a_window_is_still_found() {
        for seed in 1..=4 {
            let s = sky(&[OnAir { system: System::Gps, prn: 14, cn0_db: 35.0, offset_hz: 3_170.0, phase: 222.2 }], seed);
            let got: Vec<u8> = s.satellites.iter().map(|g| g.prn).collect();
            assert_eq!(got, [14], "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn at_the_rates_radios_capture_with() {
        // an RTL-SDR's 2.4 MS/s, and HackRF's 20 MS/s for wide targets, which last 80 ms
        for (fs, seconds) in [(2.4e6, 0.06), (20e6, 0.08)] {
            let on_air = [OnAir { system: System::Gps, prn: 26, cn0_db: 44.0, offset_hz: -2_480.0, phase: 900.0 }];
            let x = synth(&on_air, fs, -150e3, seconds, 5);
            let s = super::sky(&x, fs, -150e3).expect("long enough");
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
        let prns: Vec<u8> = s.satellites.iter().map(|g| g.prn).collect();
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
            let s = super::sky(&synth(&on_air, fs, centre, 0.06, 21), fs, centre).expect("long enough");
            assert_eq!(s.satellites.len(), on_air.len(), "{s:?}");
            for a in &on_air {
                let got = s.satellites.iter().find(|g| (g.system, g.prn as usize) == (a.system, a.prn)).unwrap_or_else(|| panic!("{a:?} missing: {s:?}"));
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
    fn too_short_a_capture_says_nothing() {
        let x = synth(&[], FS_TEST, 0.0, 0.01, 1);
        assert!(super::sky(&x, FS_TEST, 0.0).is_none());
    }
}
