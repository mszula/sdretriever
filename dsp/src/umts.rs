//! UMTS (3G, W-CDMA): a cell's identity from what it broadcasts without a break. A carrier is 3.84 million chips a second
//! wide and every cell of a network uses the same one, told apart by one of 512 scrambling codes. The search goes in
//! steps: what a carrier repeats every 10 ms (pilot and synchronisation) shows where carriers are; the primary
//! synchronisation code, the same in every cell, gives the slots and the frequency error; the secondary ones, one of 16 in
//! each slot, the frame and one of 64 groups of scrambling codes; the pilot, which of the group's eight it is. The
//! broadcast channel (BCH on the P-CCPCH) is then put together from the paths that the pilot shows, and its messages say
//! the network (MIB), the location and routing area (SIB1) and the cell (SIB3). Calls, paging and everything sent to one
//! phone are on other channels, which are not read.
//!
//! TS 25.211 (channels), 25.212 (coding), 25.213 (codes), 25.331 (the messages), FDD only.

use std::collections::HashMap;
use std::sync::LazyLock;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::cut_out;
use crate::fm::Mixer;
use crate::lte_cell::{Bits, Plmn};
use crate::turbo::{crc16, value_of};
use crate::voice::{conv_encode, viterbi};

/// Two samples a chip.
const RATE: f64 = 7.68e6;
const SPS: usize = 2;
/// Samples of a slot and of a frame.
const SLOT: usize = 2560 * SPS;
const FRAME: usize = 15 * SLOT;
const FRAME_S: f64 = 0.01;
/// The filter's edges: chips are shaped with a roll-off of 0.22.
const EDGES: (f64, f64) = (0.78 * 1.92e6, 1.22 * 1.92e6);
/// Rate 1/2, K = 9: 561 and 753 octal with the newest bit first, here with the newest bit last.
const CODE: [u32; 2] = [0o435, 0o657];
/// A transport block of the BCH and what goes on air of it in a frame.
const BLOCK: usize = 246;
const SENT: usize = 270;

/// Where UMTS is anywhere in the world, MHz (TS 25.101, table 5.0): the band's number and what its base stations send on.
const BANDS: [(&str, f64, f64); 16] = [
    ("1", 2110.0, 2170.0),
    ("2", 1930.0, 1990.0),
    ("3", 1805.0, 1880.0),
    ("4", 2110.0, 2155.0),
    ("5", 869.0, 894.0),
    ("7", 2620.0, 2690.0),
    ("8", 925.0, 960.0),
    ("9", 1844.9, 1879.9),
    ("10", 2110.0, 2170.0),
    ("11", 1475.9, 1510.9),
    ("12", 729.0, 746.0),
    ("13", 746.0, 756.0),
    ("14", 758.0, 768.0),
    ("19", 875.0, 890.0),
    ("22", 3510.0, 3590.0),
    ("26", 859.0, 894.0),
];

/// The bands that have base stations on a frequency.
pub fn bands(hz: f64) -> Vec<&'static str> {
    BANDS.iter().filter(|b| (b.1..=b.2).contains(&(hz / 1e6))).map(|b| b.0).collect()
}

// ---------- codes (TS 25.213) ----------

const A: [i8; 16] = [1, 1, 1, 1, 1, 1, -1, -1, 1, -1, 1, -1, 1, -1, -1, 1];
/// The primary synchronisation code is A sixteen times with these signs.
const PSC: [i8; 16] = [1, 1, 1, -1, -1, 1, -1, -1, 1, 1, 1, -1, 1, -1, 1, 1];
/// The secondary ones are B with these signs and those of a Hadamard row.
const Z: [i8; 16] = [1, 1, 1, -1, 1, 1, -1, -1, 1, -1, 1, -1, -1, -1, -1, -1];

/// The secondary code of each slot for each group of scrambling codes (table 4), less one.
const GROUPS: [&str; 64] = [
    "001789e79f16e6f", "004f62df294bdb9", "010e44bf5a1faeb", "012075414733526", "01f55ae4b0ebfa1", "023630442517657",
    "03a23981a19bb82", "0455d891c814d0c", "05993a6cfac530f", "05c1d1544c980d9", "067461327215534", "0698f68e07f7e11",
    "07b883cf40c4b37", "07d9d0ee74a3943", "081eef9670971f8", "08e5f1cd9a634b2", "098ae653f41bc2d", "0ad3c189bf742e5",
    "0bbcd617d10ca7a", "0be43d2f67519ac", "0e32659cb4df71a", "0f2ba8c471d639e", "1149fa29a74c2c7", "11b2e4724db878d",
    "125fbf2cc5681b6", "12718ed2d844e7b", "1368438a1d4daff", "13cbb6e941e4c63", "14882b7debd421e", "14a61a83f6f8dd3",
    "151c22b86f58fcb", "15866fc2b1cb8f5", "16be1b39cec3449", "16df4818faa463d", "174b41dd7e28be8", "18c31c7a5357eea",
    "1921cf797caaf24", "1ae2a5d9e9566d2", "1f34fd6a3ad8864", "2235abc5bd34c4d", "2254f8e48953e39", "234d35bc4c5aabd",
    "238f93fe2494e55", "23f949388fe524e", "24bad4ac25d5c33", "2539548e3e4ff89", "2677fab3ea36f2e", "26fa3e2eabb367f",
    "276e37eb2f3fbaa", "27e3f3766eba2fb", "299ef435f32e858", "2ca43b3a5542dcb", "2d68d9c767933c8", "447dfc5dc67e5e6",
    "45a697476bb958a", "45c7c4665fde7fe", "46896a5b8ba7759", "4857987b4a9ab66", "499b7a86784b565", "49b54b786567aa8",
    "4ceed756f76cd4f", "89c9aee8fbdcfda", "8abeb8ccad9fedf", "8b9ecd8deaacbf9",
];

fn b_chip(i: usize) -> f32 {
    (if i < 8 { A[i] } else { -A[i] }) as f32
}

/// The two m-sequences that the scrambling codes are made of.
static SEQUENCES: LazyLock<[Vec<u8>; 2]> = LazyLock::new(|| {
    let n = (1usize << 18) - 1;
    let mut x = vec![0u8; n];
    let mut y = vec![1u8; n];
    x[0] = 1;
    for i in 0..n - 18 {
        x[i + 18] = x[i + 7] ^ x[i];
        y[i + 18] = y[i + 10] ^ y[i + 7] ^ y[i + 5] ^ y[i];
    }
    [x, y]
});

/// A frame of the scrambling code of a cell (0 to 511), each chip ±1 ± j.
fn scrambling(cell: u16) -> Vec<Complex32> {
    let [x, y] = &*SEQUENCES;
    let n = 16 * cell as usize;
    let z = |i: usize| 1.0 - 2.0 * (x[(i + n) % x.len()] ^ y[i % y.len()]) as f32;
    (0..38400).map(|i| Complex32::new(z(i), z(i + 131_072))).collect()
}

/// The sign of the second antenna's pilot at a symbol of the frame, where a cell sends with two.
fn second_pilot(symbol: usize) -> f32 {
    [1.0, -1.0, -1.0, 1.0][symbol % 4]
}

// ---------- where carriers are ----------

/// How much of each part of the spectrum comes again after 10 ms.
struct Repeats {
    bin_hz: f64,
    /// Running sums over the bins, from the lowest: the products with 10 ms later, and the energy.
    products: Vec<Complex32>,
    energy: Vec<f32>,
    /// What chance gives.
    floor: f32,
}

/// The part that chance is judged over.
const PART_HZ: f64 = 200e3;

impl Repeats {
    fn new(iq: &[Complex32], fs: f64) -> Option<Self> {
        let lag = (fs * FRAME_S).round() as usize;
        let n = ((fs / 15e3) as usize).next_power_of_two();
        let blocks = iq.len().checked_sub(lag)? / n;
        if blocks < 100 {
            return None;
        }
        let fft = FftPlanner::new().plan_fft_forward(n);
        let (mut products, mut energy) = (vec![Complex32::default(); n], vec![0f32; n]);
        for b in 0..blocks {
            let [mut p, mut q] = [0, lag].map(|d| iq[b * n + d..][..n].to_vec());
            fft.process(&mut p);
            fft.process(&mut q);
            for k in 0..n {
                products[k] += q[k] * p[k].conj();
                energy[k] += 0.5 * (p[k].norm_sqr() + q[k].norm_sqr());
            }
        }
        products.rotate_right(n / 2);
        energy.rotate_right(n / 2);
        let bin_hz = fs / n as f64;
        let floor = 0.886 / (blocks as f64 * PART_HZ / bin_hz).sqrt() as f32;
        for k in 1..n {
            let (p, e) = (products[k - 1], energy[k - 1]);
            products[k] += p;
            energy[k] += e;
        }
        Some(Self { bin_hz, products, energy, floor })
    }

    /// The share that repeats between two offsets, in the middle one of its parts; None where little of it is in the
    /// capture.
    fn share(&self, lo: f64, hi: f64) -> Option<f32> {
        let n = self.products.len();
        let bin = |hz: f64| (hz / self.bin_hz + n as f64 / 2.0).round();
        let parts = ((hi - lo) / PART_HZ).round().max(1.0) as usize;
        let mut seen: Vec<f32> = (0..parts)
            .filter_map(|k| {
                let at = |k: usize| bin(lo + (hi - lo) * k as f64 / parts as f64);
                let (a, b) = (at(k), at(k + 1));
                if a < 1.0 || b >= n as f64 {
                    return None;
                }
                let (a, b) = (a as usize - 1, b as usize - 1);
                Some((self.products[b] - self.products[a]).norm() / (self.energy[b] - self.energy[a]).max(1e-20))
            })
            .collect();
        seen.sort_by(f32::total_cmp);
        (2 * seen.len() >= parts).then(|| seen[seen.len() / 2])
    }
}

/// The offsets worth a search between two others, the likeliest first.
fn candidates(iq: &[Complex32], fs: f64, center_hz: f64, lo: f64, hi: f64) -> Vec<f64> {
    let Some(r) = Repeats::new(&iq[..iq.len().min((0.08 * fs) as usize)], fs) else { return Vec::new() };
    // a target as narrow as a carrier is around it; a wider one may hold several
    let (mut a, mut b) = (lo + 1.9e6, hi - 1.9e6);
    if b - a < 600e3 {
        (a, b) = ((lo + hi) / 2.0 - 300e3, (lo + hi) / 2.0 + 300e3);
    }
    let reach = (fs / 2.0 - 1.2e6).max(0.0) + 100e3;
    (a, b) = (a.max(-reach), b.min(reach));
    let first = ((center_hz + a) / 200e3).ceil() as i64;
    let last = ((center_hz + b) / 200e3).floor() as i64;
    let mut out: Vec<(f64, f32)> = (first..=last)
        .map(|k| k as f64 * 200e3 - center_hz)
        .filter_map(|o| {
            let inside = r.share(o - 1.9e6, o + 1.9e6).or_else(|| r.share(-fs * 0.4, fs * 0.4))?;
            if inside < (1.7 * r.floor).max(0.01) {
                return None;
            }
            // little comes again between two carriers
            let edges = [o - 2.5e6, o + 2.5e6].map(|e| r.share(e - 100e3, e + 100e3).unwrap_or(inside));
            Some((o, inside - 0.5 * (edges[0] + edges[1])))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.into_iter().map(|c| c.0).collect()
}

// ---------- synchronisation ----------

/// The band of a carrier around `offset_hz`, from `from_s` on.
fn band(iq: &[Complex32], fs: f64, offset_hz: f64, from_s: f64, seconds: f64) -> (Vec<Complex32>, f64) {
    let from = ((from_s * fs) as usize).min(iq.len());
    let n = ((seconds * fs) as usize).min(iq.len() - from);
    let y = cut_out(n, fs, offset_hz, EDGES, RATE, |at, x| x.copy_from_slice(&iq[from + at..from + at + x.len()]));
    (y, from as f64 / fs)
}

/// Sums over 16 chips against the sequence that the synchronisation codes are built of.
fn sixteenths(y: &[Complex32], code: impl Fn(usize) -> f32) -> Vec<Complex32> {
    let c: [f32; 16] = std::array::from_fn(code);
    let last = y.len().saturating_sub(15 * SPS);
    (0..last).map(|i| c.iter().enumerate().map(|(k, c)| y[i + k * SPS] * *c).sum()).collect()
}

/// Where the slots of a carrier's strongest cell begin and its frequency error, by the primary code in each: whatever the
/// error within ±100 kHz.
fn slots(y: &[Complex32]) -> Option<(usize, f64)> {
    let s = sixteenths(y, |i| A[i] as f32);
    let step = 16 * SPS;
    let frames = (s.len().checked_sub(15 * step)? / FRAME).min(8);
    if frames < 2 {
        return None;
    }
    // each sixteenth of the code against the one before: the sum turns with the frequency error and doesn't fade by it
    let mut folded = vec![vec![Complex32::default(); SLOT]; frames];
    for (i, v) in (0..frames * FRAME).map(|i| (i, (0..15).map(|b| s[i + (b + 1) * step] * s[i + b * step].conj() * (PSC[b] * PSC[b + 1]) as f32).sum::<Complex32>())) {
        folded[i / FRAME][i % SLOT] += v;
    }
    let power = y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len() as f32;
    let sigma = 16.0 * power * (15.0 * 15.0 * frames as f32).sqrt();
    // a radio's clock that is off moves the slots from frame to frame
    let summed = |drift: f32| -> Vec<Complex32> {
        let mut sum = vec![Complex32::default(); SLOT];
        for (f, x) in folded.iter().enumerate() {
            let d = (f as f32 * drift).round() as i64;
            for (k, v) in sum.iter_mut().enumerate() {
                *v += x[(k as i64 + d).rem_euclid(SLOT as i64) as usize];
            }
        }
        sum
    };
    let best = (-10..=10).map(|k| summed(k as f32 * 0.25)).max_by(|a, b| {
        let peak = |x: &[Complex32]| x.iter().map(|v| v.norm_sqr()).fold(0f32, f32::max);
        peak(a).total_cmp(&peak(b))
    })?;
    let (at, peak) = best.iter().enumerate().max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr()))?;
    (peak.norm() > 5.5 * sigma).then(|| (at, peak.arg() as f64 / std::f64::consts::TAU * 3.84e6 / 16.0))
}

/// What is left of the frequency error, from the two halves of the code in each slot (within ±15 kHz).
fn finer(s: &[Complex32], at: usize, stretch: f64) -> f64 {
    let step = 16 * SPS;
    let half = |i: usize, from: usize| (from..from + 8).map(|b| s[i + b * step] * PSC[b] as f32).sum::<Complex32>();
    let turns = slot_starts(s.len(), at, stretch).map(|i| half(i, 8) * half(i, 0).conj()).sum::<Complex32>();
    turns.arg() as f64 / std::f64::consts::TAU * 3.84e6 / 128.0
}

/// The slots of every cell of a carrier once the frequency error is known, from the whole code in each.
fn all_slots(s: &[Complex32], stretch: f64) -> Vec<usize> {
    let step = 16 * SPS;
    let mut folded = vec![0f32; SLOT];
    let mut n = 0;
    for from in slot_starts(s.len().saturating_sub(SLOT), 0, stretch) {
        for (k, v) in folded.iter_mut().enumerate() {
            *v += (0..16).map(|b| s[from + k + b * step] * PSC[b] as f32).sum::<Complex32>().norm_sqr();
        }
        n += 1;
    }
    let mut sorted = folded.clone();
    sorted.sort_by(f32::total_cmp);
    let least = sorted[SLOT / 2] * (1.0 + 7.0 / (n as f32).max(1.0).sqrt());
    let around = |k: usize| (1..=3).flat_map(move |d| [(k + d) % SLOT, (k + SLOT - d) % SLOT]);
    let mut at: Vec<usize> = (0..SLOT).filter(|&k| folded[k] > least && around(k).all(|o| folded[o] <= folded[k])).collect();
    at.sort_by(|a, b| folded[*b].total_cmp(&folded[*a]));
    at.truncate(12);
    at
}

/// The beginnings of the slots whose code is there whole.
fn slot_starts(len: usize, at: usize, stretch: f64) -> impl Iterator<Item = usize> {
    (0..).map(move |k| (at as f64 + k as f64 * SLOT as f64 * stretch).round() as usize).take_while(move |i| i + 15 * 16 * SPS < len)
}

/// The likeliest groups of scrambling codes and slots of the frame (which one the first slot is).
fn groups(primary: &[Complex32], secondary: &[Complex32], at: usize, stretch: f64) -> Vec<(usize, usize)> {
    let step = 16 * SPS;
    let mut heard = [[0f32; 16]; 15];
    for (n, i) in slot_starts(primary.len().min(secondary.len()), at, stretch).enumerate() {
        let phase: Complex32 = (0..16).map(|b| primary[i + b * step] * PSC[b] as f32).sum();
        for (k, h) in heard[n % 15].iter_mut().enumerate() {
            let own: Complex32 = (0..16).map(|b| secondary[i + b * step] * Z[b] as f32 * (1.0 - 2.0 * ((k & b).count_ones() & 1) as f32)).sum();
            *h += (own * phase.conj()).re;
        }
    }
    let mut all: Vec<(f32, usize, usize)> = Vec::with_capacity(64 * 15);
    for (g, codes) in GROUPS.iter().enumerate() {
        let codes: Vec<usize> = codes.bytes().map(|c| (c as char).to_digit(16).unwrap() as usize).collect();
        all.extend((0..15).map(|first| ((0..15).map(|s| heard[s][codes[(s + first) % 15]]).sum(), g, first)));
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.into_iter().take(3).map(|(_, g, first)| (g, first)).collect()
}

/// The two halves of each symbol of 256 chips, descrambled, from the beginning of a frame on: their sum is the pilot,
/// their difference the broadcast channel.
fn halves(y: &[Complex32], code: &[Complex32], from: f64, stretch: f64, symbols: std::ops::Range<usize>) -> Vec<[Complex32; 2]> {
    symbols
        .map(|q| {
            let i = (from + (q * 256 * SPS) as f64 * stretch).round();
            if i < 0.0 || i as usize + 256 * SPS > y.len() {
                return [Complex32::default(); 2];
            }
            let (y, code) = (&y[i as usize..], &code[q % 150 * 256..]);
            [0, 128].map(|h| (h..h + 128).map(|c| y[c * SPS] * code[c].conj()).sum())
        })
        .collect()
}

/// The pilot's strength in a slot's sum against everything on the carrier (Ec/Io), from the sums over `slots` slots.
fn pilot(y: &[Complex32], code: &[Complex32], from: f64, stretch: f64, slots: usize) -> f32 {
    let sums = halves(y, code, from, stretch, 0..slots * 10);
    let power = y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len() as f32;
    let whole: f32 = sums.chunks_exact(10).map(|s| s.iter().map(|h| h[0] + h[1]).sum::<Complex32>().norm_sqr()).sum::<f32>() / slots as f32;
    // the code's chips are √2 long
    (whole / (2.0 * 2560.0 * power).max(1e-20) - 1.0) / 2560.0
}

#[derive(Clone)]
struct Found {
    code: u16,
    /// The beginning of a frame, samples, and how strong the pilot is.
    at: f64,
    ec_io: f32,
}

/// The cells of a carrier, the strongest first.
fn found(y: &[Complex32], stretch: f64) -> Vec<Found> {
    let (primary, secondary) = (sixteenths(y, |i| A[i] as f32), sixteenths(y, b_chip));
    let mut out: Vec<Found> = Vec::new();
    for at in all_slots(&primary, stretch) {
        for (group, first) in groups(&primary, &secondary, at, stretch) {
            let frame = at as f64 + ((15 - first) % 15 * SLOT) as f64 * stretch;
            let slots = (((y.len() as f64 - frame) / (SLOT as f64 * stretch)) as usize).saturating_sub(1).min(60);
            if slots < 8 {
                continue;
            }
            let best = (0..8).map(|k| (8 * group + k) as u16).map(|code| Found { code, at: frame, ec_io: pilot(y, &scrambling(code), frame, stretch, slots) }).max_by(|a, b| a.ec_io.total_cmp(&b.ec_io)).unwrap();
            // chance gives 1 ± 1/√slots before the one is taken off
            if best.ec_io * 2560.0 > 7.0 / (slots as f32).sqrt() {
                // another path of a cell that is there
                match out.iter_mut().find(|o| o.code == best.code) {
                    Some(o) if o.ec_io < best.ec_io => *o = best,
                    Some(_) => {}
                    None => out.push(best),
                }
                break;
            }
        }
    }
    out.sort_by(|a, b| b.ec_io.total_cmp(&a.ec_io));
    out
}

/// What is left of the frequency error by the pilot, from symbol to symbol and then from slot to slot.
fn by_pilot(y: &mut [Complex32], code: &[Complex32], f: &Found, stretch: f64, slots: usize) -> f64 {
    let mut all = 0.0;
    for n in [1, 10] {
        let sums = halves(y, code, f.at, stretch, 0..slots * 10);
        let x: Vec<Complex32> = sums.chunks_exact(n).map(|s| s.iter().map(|h| h[0] + h[1]).sum()).collect();
        let turn: Complex32 = x.windows(2).map(|w| w[1] * w[0].conj()).sum();
        let hz = turn.arg() as f64 / std::f64::consts::TAU * 15e3 / n as f64;
        Mixer::new(hz, RATE).process(y);
        all += hz;
    }
    all
}

// ---------- the broadcast channel ----------

/// Where the paths of a cell arrive, samples from the beginning of its frame.
fn paths(y: &[Complex32], code: &[Complex32], from: f64, stretch: f64, slots: usize) -> Vec<f64> {
    let all: Vec<f32> = (-20..=80).map(|d| pilot(y, code, from + d as f64, stretch, slots)).collect();
    let best = all.iter().copied().fold(0f32, f32::max);
    let least = (0.06 * best).max(5.0 / 2560.0 / (slots as f32).sqrt());
    let mut peaks: Vec<usize> = (0..all.len()).filter(|&k| all[k] > least && (k == 0 || all[k - 1] <= all[k]) && all.get(k + 1).is_none_or(|n| *n < all[k])).collect();
    peaks.sort_by(|a, b| all[*b].total_cmp(&all[*a]));
    peaks.truncate(5);
    peaks.into_iter().map(|k| k as f64 - 20.0).collect()
}

/// The symbols of the broadcast channel of some frames, nine a slot, each ±1 ± j times its strength.
fn broadcast(y: &[Complex32], code: &[Complex32], from: f64, stretch: f64, frames: usize) -> Vec<Complex32> {
    let paths = paths(y, code, from, stretch, (frames * 15).min(45));
    let symbols = 150 * frames;
    let mut out = vec![Complex32::default(); 135 * frames];
    let turn = Complex32::new(1.0, 1.0);
    for d in paths {
        let x = halves(y, code, from + d, stretch, 0..symbols);
        // the pilot of the one antenna or of both, over nine symbols around
        let mean = |second: bool| -> Vec<Complex32> {
            let p: Vec<Complex32> = x.iter().enumerate().map(|(q, h)| (h[0] + h[1]) * if second { second_pilot(q % 150) } else { 1.0 }).collect();
            (0..symbols).map(|q| p[q.saturating_sub(4)..(q + 4).min(symbols)].iter().sum::<Complex32>() / 8.0).collect()
        };
        let (one, two) = (mean(false), mean(true));
        let power = |h: &[Complex32]| h.iter().map(|v| v.norm_sqr()).sum::<f32>();
        // the sign comes from the pattern: over nine symbols the other antenna and the noise leave a tenth at most
        let pairs = power(&two) > 0.3 * power(&one);
        // the symbols of the broadcast channel, which leaves the first of each slot to the synchronisation codes
        let own: Vec<(usize, Complex32)> = (0..symbols).filter(|q| q % 10 != 0).map(|q| (q, x[q][0] - x[q][1])).collect();
        for (frame, own) in own.chunks_exact(135).enumerate() {
            let out = &mut out[135 * frame..][..135];
            if !pairs {
                own.iter().zip(out).for_each(|((q, v), o)| *o += v * one[*q].conj() * turn);
                continue;
            }
            // the second antenna sends each two symbols the other way round: −s2*, s1*
            for (own, o) in own.chunks_exact(2).zip(out.chunks_exact_mut(2)) {
                let ((q, a), (_, b)) = (own[0], own[1]);
                let (h1, h2) = (one[q] * turn.conj() * 0.5, two[q] * turn.conj() * 0.5);
                o[0] += (a * h1.conj() + b.conj() * h2) * 2.0;
                o[1] += (b * h1.conj() - a.conj() * h2) * 2.0;
            }
            out[134] += own[134].1 * (one[own[134].0] + two[own[134].0]).conj() * turn;
        }
    }
    out
}

/// The permutation of the columns of the second interleaver.
const COLUMNS: [usize; 30] = [0, 20, 10, 5, 15, 25, 3, 13, 23, 8, 18, 28, 1, 11, 21, 6, 16, 26, 4, 14, 24, 19, 9, 29, 12, 2, 7, 22, 27, 17];

/// Where bit `k` that is sent in a frame comes from.
fn before_interleaving(k: usize) -> usize {
    k % 9 * 30 + COLUMNS[k / 9]
}

/// A transport block out of the symbols of two frames, if its CRC agrees. The first bit of each pair is in the first.
fn block(frames: [&[Complex32]; 2]) -> Option<Vec<u8>> {
    let mut soft = vec![0f32; 2 * SENT];
    for (f, symbols) in frames.iter().enumerate() {
        for k in 0..SENT {
            let v = symbols[k / 2];
            // a one is sent as −1
            soft[2 * before_interleaving(k) + f] = -if k % 2 == 0 { v.re } else { v.im };
        }
    }
    let mut bits = viterbi(&soft, CODE, 8);
    let sent = conv_encode(&bits, CODE);
    let agree: f32 = sent.iter().zip(&soft).map(|(b, s)| if (*b == 1) == (*s > 0.0) { s.abs() } else { 0.0 }).sum();
    let all: f32 = soft.iter().map(|s| s.abs()).sum();
    let check: Vec<u8> = bits[BLOCK..BLOCK + 16].iter().rev().copied().collect();
    bits.truncate(BLOCK);
    // a word that says nothing passes any CRC, and one out of noise agrees with some four fifths of it
    (all > 0.0 && agree > 0.86 * all && bits.contains(&1) && crc16(&bits) == value_of(&check)).then_some(bits)
}

// ---------- the messages (TS 25.331, unaligned PER) ----------

/// The blocks that are put together: the master block, and system information 1 and 3.
const WANTED: [u32; 3] = [0, 1, 3];

/// Parts of blocks as they come, by the block's type.
#[derive(Default)]
struct Parts {
    /// How many there are, and those that came.
    of: HashMap<u32, (Option<u32>, HashMap<u32, Vec<u8>>)>,
}

impl Parts {
    /// One message of the broadcast channel; None when it doesn't read.
    fn add(&mut self, bits: &[u8]) -> Option<u16> {
        let mut r = Bits { b: bits, i: 0 };
        let time = r.take(11)? as u16;
        match r.take(4)? {
            0 => {}
            1 => self.first(&mut r, Some(222))?,
            2 => self.part(&mut r, Some(222), false)?,
            3 => self.part(&mut r, None, true)?,
            4 => {
                self.part(&mut r, None, true)?;
                self.first(&mut r, None)?;
            }
            5 => {
                self.part(&mut r, None, true)?;
                self.whole_ones(&mut r)?;
            }
            6 => {
                self.part(&mut r, None, true)?;
                self.whole_ones(&mut r)?;
                self.first(&mut r, None)?;
            }
            7 => self.whole_ones(&mut r)?,
            8 => {
                self.whole_ones(&mut r)?;
                self.first(&mut r, None)?;
            }
            9 => self.whole(&mut r, Some(226))?,
            10 => self.part(&mut r, Some(222), true)?,
            _ => return None,
        }
        Some(time)
    }

    fn data(r: &mut Bits, fixed: Option<usize>) -> Option<Vec<u8>> {
        let n = match fixed {
            Some(n) => n,
            None => r.take(8)? as usize + 1,
        };
        let v = r.b.get(r.i..r.i + n)?.to_vec();
        r.i += n;
        Some(v)
    }

    fn first(&mut self, r: &mut Bits, fixed: Option<usize>) -> Option<()> {
        let (kind, count) = (r.take(5)?, r.take(4)? + 1);
        let e = self.of.entry(kind).or_default();
        e.0 = Some(count);
        e.1.insert(0, Self::data(r, fixed)?);
        Some(())
    }

    fn part(&mut self, r: &mut Bits, fixed: Option<usize>, last: bool) -> Option<()> {
        let (kind, index) = (r.take(5)?, r.take(4)? + 1);
        let e = self.of.entry(kind).or_default();
        e.1.insert(index, Self::data(r, fixed)?);
        if last {
            e.0 = Some(index + 1);
        }
        Some(())
    }

    fn whole(&mut self, r: &mut Bits, fixed: Option<usize>) -> Option<()> {
        let kind = r.take(5)?;
        self.of.insert(kind, (Some(1), HashMap::from([(0, Self::data(r, fixed)?)])));
        Some(())
    }

    fn whole_ones(&mut self, r: &mut Bits) -> Option<()> {
        (0..r.take(4)? + 1).try_for_each(|_| self.whole(r, None))
    }

    /// A block, once all of it came.
    fn put_together(&self, kind: u32) -> Option<Vec<u8>> {
        let (count, parts) = self.of.get(&kind)?;
        (0..(*count)?).map(|k| parts.get(&k)).collect::<Option<Vec<_>>>().map(|p| p.into_iter().flatten().copied().collect())
    }

    fn complete(&self) -> bool {
        WANTED.iter().all(|&k| self.put_together(k).is_some())
    }
}

/// The network of a cell, out of its master block.
fn parse_mib(bits: &[u8]) -> Option<Plmn> {
    let mut r = Bits { b: bits, i: 4 };
    // GSM's kind of network, alone or beside an American one
    if !matches!(r.take(2)?, 0 | 2) {
        return None;
    }
    let mut digits = |n: u32| (0..n).map(|_| r.take(4).filter(|d| *d < 10).and_then(|d| char::from_digit(d, 10))).collect::<Option<String>>();
    let mcc = digits(3)?;
    let three = r.take(1)?;
    let mut digits = |n: u32| (0..n).map(|_| r.take(4).filter(|d| *d < 10).and_then(|d| char::from_digit(d, 10))).collect::<Option<String>>();
    Some(Plmn { mcc, mnc: digits(2 + three)? })
}

/// The location area and the routing area, out of system information 1.
fn parse_sib1(bits: &[u8]) -> Option<(u16, Option<u8>)> {
    let mut r = Bits { b: bits, i: 3 };
    let octets = |r: &mut Bits| (0..r.take(3)? + 1).map(|_| r.take(8).map(|v| v as u8)).collect::<Option<Vec<u8>>>();
    let common = octets(&mut r)?;
    let lac = u16::from_be_bytes([*common.first()?, *common.get(1)?]);
    let mut rac = None;
    for _ in 0..r.take(2)? + 1 {
        let (packets, american) = (r.take(1)? == 1, r.take(1)? == 1);
        if american {
            break;
        }
        let own = octets(&mut r)?;
        r.take(2)?;
        if packets {
            rac = own.first().copied();
        }
    }
    Some((lac, rac))
}

/// The cell's number, out of system information 3: its controller (12 bits) and its own number (16).
fn parse_sib3(bits: &[u8]) -> Option<u32> {
    Bits { b: bits, i: 2 }.take(28)
}

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    /// The middle of the carrier.
    pub freq_hz: f64,
    pub bands: Vec<&'static str>,
    /// The primary scrambling code of the strongest cell, 0 to 511, and of the others on the carrier.
    pub code: u16,
    pub others: Vec<u16>,
    /// The pilot's share of everything received on the carrier, dB.
    pub ec_io_db: f32,
    /// How far off the carrier was, which is the radio's clock: base stations keep 0.05 ppm.
    pub cfo_hz: f32,
    pub plmn: Option<Plmn>,
    pub lac: Option<u16>,
    pub rac: Option<u8>,
    /// 28 bits: the controller's number (12) and the cell's under it (16).
    pub cell_id: Option<u32>,
    pub rnc: Option<u16>,
    /// The cell's clock at the first block that was read, frames.
    pub sfn: Option<u16>,
    /// Blocks of the broadcast channel whose CRC agreed.
    pub blocks: u32,
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// Frames that are demodulated at a time.
const AT_ONCE: usize = 8;

fn read(iq: &[Complex32], fs: f64, offset_hz: f64, start_s: f64, stretch: f64, cell: &mut Cell) {
    let code = scrambling(cell.code);
    let frame_s = FRAME_S * stretch;
    let frames = ((iq.len() as f64 / fs - start_s) / frame_s - 0.01) as usize;
    let mut soft: Vec<Complex32> = Vec::new();
    let mut parts = Parts::default();
    // whether blocks begin in the frames with even numbers, counted from here
    let mut even: Option<bool> = None;
    let mut done = 0;
    for from in (0..frames).step_by(AT_ONCE) {
        let n = AT_ONCE.min(frames - from);
        let (t, margin) = (start_s + from as f64 * frame_s, 20e-6);
        let (y, begins) = band(iq, fs, offset_hz, (t - margin).max(0.0), n as f64 * frame_s + 4.0 * margin);
        soft.extend(broadcast(&y, &code, (t - begins) * RATE, stretch, n));
        while done + 2 <= soft.len() / 135 {
            let here = done;
            done += 1;
            if even.is_some_and(|e| e != (here % 2 == 0)) {
                continue;
            }
            let frame = |k: usize| &soft[135 * k..][..135];
            let Some(time) = block([frame(here), frame(here + 1)]).and_then(|b| parts.add(&b)) else { continue };
            cell.blocks += 1;
            even = Some(here % 2 == 0);
            cell.sfn.get_or_insert(2 * time);
        }
        if parts.complete() {
            break;
        }
    }
    cell.plmn = parts.put_together(0).and_then(|b| parse_mib(&b));
    if let Some((lac, rac)) = parts.put_together(1).and_then(|b| parse_sib1(&b)) {
        (cell.lac, cell.rac) = (Some(lac), rac);
    }
    cell.cell_id = parts.put_together(3).and_then(|b| parse_sib3(&b));
    cell.rnc = cell.cell_id.map(|c| (c >> 16) as u16);
    if cell.blocks > 0 {
        cell.constellation = crate::constellation::measure("qpsk", 2, &soft, &crate::constellation::square(4));
    }
}

/// The cells on a carrier around `offset_hz`.
fn carrier(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64) -> Option<Cell> {
    let (mut y, _) = band(iq, fs, offset_hz, 0.0, 0.085);
    let (at, mut cfo) = slots(&y)?;
    let hz = center_hz + offset_hz + cfo;
    // the raster is 200 kHz, with some channels between in America
    let near = |step: f64| (hz / step).round() * step;
    let true_hz = if (near(200e3) - hz).abs() < 60e3 { near(200e3) } else { near(100e3) };
    Mixer::new(cfo, RATE).process(&mut y);
    let stretch = |cfo: f64| 1.0 - (center_hz + offset_hz + cfo - true_hz) / true_hz;
    let more = finer(&sixteenths(&y, |i| A[i] as f32), at, stretch(cfo));
    Mixer::new(more, RATE).process(&mut y);
    cfo += more;
    let all = found(&y, stretch(cfo));
    let best = all.first()?.clone();
    let slots = (((y.len() as f64 - best.at) / SLOT as f64) as usize).saturating_sub(1).min(105);
    cfo += by_pilot(&mut y, &scrambling(best.code), &best, stretch(cfo), slots);
    let mut others: Vec<u16> = all[1..].iter().map(|f| f.code).collect();
    others.sort_unstable();
    let mut cell = Cell {
        freq_hz: true_hz,
        bands: bands(true_hz),
        code: best.code,
        others,
        ec_io_db: 10.0 * pilot(&y, &scrambling(best.code), best.at, stretch(cfo), slots).max(1e-4).log10(),
        cfo_hz: (center_hz + offset_hz + cfo - true_hz) as f32,
        plmn: None,
        lac: None,
        rac: None,
        cell_id: None,
        rnc: None,
        sfn: None,
        blocks: 0,
        constellation: None,
    };
    let frame = FRAME as f64 * stretch(cfo);
    read(iq, fs, offset_hz + cfo, best.at.rem_euclid(frame) / RATE, stretch(cfo), &mut cell);
    Some(cell)
}

/// The UMTS carriers between two offsets from the middle of a capture of 25 ms or more, each with its strongest cell and
/// the codes of the others. 80 ms find a cell and mostly its network, 1.3 s all that it says of itself. `taken`: where
/// other networks were found already.
pub fn cells(iq: &[Complex32], fs: f64, center_hz: f64, lo: f64, hi: f64, taken: &[(f64, f64)]) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    if fs < 1.9e6 {
        return out;
    }
    let inside = |o: f64| taken.iter().any(|(a, b)| (o - a).min(b - o) > -1.2e6);
    let likely: Vec<f64> = candidates(iq, fs, center_hz, lo, hi).into_iter().filter(|&o| !inside(o) && !bands(center_hz + o).is_empty()).collect();
    // each candidate also stands for those within 100 kHz
    let tries = 8 + 4 * ((hi - lo) / 5e6) as usize;
    for o in likely.into_iter().take(tries) {
        if out.iter().all(|c| (c.freq_hz - center_hz - o).abs() > 3.9e6) {
            out.extend(carrier(iq, fs, center_hz, o).filter(|c| !bands(c.freq_hz).is_empty()));
        }
    }
    out.sort_by(|a, b| a.freq_hz.total_cmp(&b.freq_hz));
    out
}

// ---------- synthesis (tests and the demo) ----------

pub mod synth {
    use super::*;
    use crate::turbo::bits_of;

    #[derive(Clone)]
    pub struct Tx {
        pub code: u16,
        pub plmn: (&'static str, &'static str),
        pub lac: u16,
        pub rac: u8,
        pub cell_id: u32,
        /// The cell's clock at the beginning, chips.
        pub time: u64,
        /// Whether it sends with two antennas.
        pub two: bool,
        /// How much goes to phones, with everything else at 0.31.
        pub load: f32,
    }

    /// The master block, system information 1 and 3 and one that nobody asks for.
    fn blocks(tx: &Tx) -> [(u32, Vec<u8>); 4] {
        let digits = |s: &str| s.bytes().flat_map(|c| bits_of((c - b'0') as u32, 4)).collect::<Vec<u8>>();
        let mut mib = [vec![0, 0, 1, 0, 0, 0], digits(tx.plmn.0), vec![(tx.plmn.1.len() == 3) as u8], digits(tx.plmn.1)].concat();
        mib.extend([0; 40]);
        let mut sib1 = [vec![0, 0, 0], bits_of(1, 3), bits_of(tx.lac as u32, 16), bits_of(1, 2)].concat();
        sib1.extend([vec![0, 0], bits_of(1, 3), bits_of(0x0101, 16), bits_of(1, 2)].concat());
        sib1.extend([vec![1, 0], bits_of(1, 3), bits_of((tx.rac as u32) << 8 | 1, 16), bits_of(1, 2)].concat());
        let filler = |n: usize| (0..n).map(|k| (k * k / 7 % 2) as u8);
        let mut sib3 = [vec![0, 0], bits_of(tx.cell_id, 28)].concat();
        sib3.extend(filler(230));
        [(0, mib), (1, sib1), (3, sib3), (11, filler(3 * 222 + 100).collect())]
    }

    /// The transport block of a time (in twos of frames).
    fn message(tx: &Tx, blocks: &[(u32, Vec<u8>); 4], time: u64) -> Vec<u8> {
        let kind = |b: usize| bits_of(blocks[b].0, 5);
        let mut out = bits_of((time % 2048) as u32, 11);
        let long = &blocks[3].1;
        let of_long = |k: usize| [kind(3), bits_of(k as u32 - 1, 4), long[222 * k..222 * (k + 1)].to_vec()].concat();
        out.extend(match time % 32 {
            // one whole: with the length said, among others
            t if t % 4 == 0 => [vec![0, 1, 1, 1], bits_of(0, 4), kind(0), bits_of(blocks[0].1.len() as u32 - 1, 8), blocks[0].1.clone()].concat(),
            1 => [vec![0, 1, 1, 1], bits_of(0, 4), kind(1), bits_of(blocks[1].1.len() as u32 - 1, 8), blocks[1].1.clone()].concat(),
            5 => [vec![0, 0, 0, 1], kind(2), bits_of(1, 4), blocks[2].1[..222].to_vec()].concat(),
            6 => [vec![0, 0, 1, 1], kind(2), bits_of(0, 4), bits_of(blocks[2].1.len() as u32 - 223, 8), blocks[2].1[222..].to_vec()].concat(),
            9 => [vec![0, 0, 0, 1], kind(3), bits_of(3, 4), long[..222].to_vec()].concat(),
            10 => [vec![0, 0, 1, 0], of_long(1)].concat(),
            11 => [vec![0, 0, 1, 0], of_long(2)].concat(),
            13 => [vec![0, 0, 1, 1], kind(3), bits_of(2, 4), bits_of(99, 8), long[666..].to_vec()].concat(),
            _ => vec![0; 4],
        });
        let _ = tx;
        out.resize(BLOCK, 0);
        out
    }

    /// The symbols of the broadcast channel in both frames of a block.
    fn coded(bits: &[u8]) -> [Vec<Complex32>; 2] {
        let mut b = bits.to_vec();
        b.extend(bits_of(crc16(bits), 16).into_iter().rev());
        b.extend([0; 8]);
        let c = conv_encode(&b, CODE);
        [0, 1].map(|f| {
            let sent: Vec<f32> = (0..SENT).map(|k| 1.0 - 2.0 * c[2 * before_interleaving(k) + f] as f32).collect();
            sent.chunks_exact(2).map(|v| Complex32::new(v[0], v[1])).collect()
        })
    }

    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// `n` chips from the cell's clock on, of power 1 when the load is 0.69, from each of its antennas (the second is
    /// silent where there is one).
    pub fn chips(tx: &Tx, n: usize, seed: u64) -> [Vec<Complex32>; 2] {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let blocks = blocks(tx);
        let code = scrambling(tx.code);
        let group: Vec<usize> = GROUPS[tx.code as usize / 8].bytes().map(|c| (c as char).to_digit(16).unwrap() as usize).collect();
        // of each channel, by its power: the pilot 0.1, the broadcast 0.08, the synchronisation codes 0.065 each
        let (pilot, bch, sch) = (0.05f32.sqrt(), 0.04f32.sqrt(), 0.0325f32.sqrt());
        // phones on other codes of 128 chips
        let phones = [5usize, 17, 38, 51, 66, 90, 111, 123];
        let phone = (tx.load / 2.0 / phones.len() as f32).sqrt();
        let ovsf = |code: usize, chip: usize| {
            // the bits of the code against those of the chip, mirrored
            let m = (code as u32).reverse_bits() >> 25;
            1.0 - 2.0 * ((m & (chip as u32 % 128)).count_ones() & 1) as f32
        };
        let mut out = [Vec::with_capacity(n), Vec::with_capacity(n)];
        let mut data = [Complex32::default(); 8];
        let mut held: Option<(u64, [Vec<Complex32>; 2])> = None;
        for t in tx.time..tx.time + n as u64 {
            let (chip, frame) = ((t % 38400) as usize, t / 38400);
            let (slot, symbol, c) = (chip / 2560, chip / 256, chip % 256);
            if held.as_ref().is_none_or(|h| h.0 != frame / 2) {
                held = Some((frame / 2, coded(&message(tx, &blocks, frame / 2))));
            }
            if chip % 128 == 0 || t == tx.time {
                data = std::array::from_fn(|_| {
                    let r = rng.next() >> 60;
                    Complex32::new(1.0 - 2.0 * (r & 1) as f32, 1.0 - (r & 2) as f32)
                });
            }
            let mut sums = [Complex32::default(); 2];
            let half = if c < 128 { 1.0 } else { -1.0 };
            let one = Complex32::new(1.0, 1.0);
            let share = if tx.two { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            sums[0] += one * pilot * share;
            for (k, code) in phones.iter().enumerate() {
                sums[0] += data[k] * phone * ovsf(*code, c);
            }
            if tx.two {
                sums[1] += one * pilot * share * second_pilot(symbol);
            }
            if symbol % 10 != 0 {
                let own = &held.as_ref().unwrap().1[(frame % 2) as usize];
                let k = symbol - slot - 1;
                sums[0] += own[k] * bch * half * share;
                if tx.two {
                    let other = match k {
                        134 => own[k],
                        k if k % 2 == 0 => -own[k + 1].conj(),
                        k => own[k - 1].conj(),
                    };
                    sums[1] += other * bch * half * share;
                }
            }
            for (a, sum) in sums.iter().enumerate() {
                let mut v = sum * code[chip] * std::f32::consts::FRAC_1_SQRT_2;
                if a == 0 && chip % 2560 < 256 {
                    let (b, i) = (c / 16, c % 16);
                    let first = (A[i] * PSC[b]) as f32;
                    let second = b_chip(i) * Z[b] as f32 * (1.0 - 2.0 * ((group[slot] & b).count_ones() & 1) as f32);
                    // −1 says that there is no second antenna
                    v += one * sch * (first + second) * if tx.two { 1.0 } else { -1.0 };
                }
                out[a].push(v);
            }
        }
        out
    }

    /// A root raised cosine of roll-off 0.22, at a time in chips.
    fn pulse(t: f64) -> f64 {
        use std::f64::consts::PI;
        let a = 0.22;
        if t.abs() < 1e-6 {
            return 1.0 - a + 4.0 * a / PI;
        }
        let x = 4.0 * a * t;
        if (x.abs() - 1.0).abs() < 1e-6 {
            return a / 2f64.sqrt() * ((1.0 + 2.0 / PI) * (PI / (4.0 * a)).sin() + (1.0 - 2.0 / PI) * (PI / (4.0 * a)).cos());
        }
        ((PI * t * (1.0 - a)).sin() + x * (PI * t * (1.0 + a)).cos()) / (PI * t * (1.0 - x * x))
    }

    const REACH: usize = 6;
    static PULSE: LazyLock<Vec<f32>> = LazyLock::new(|| (0..=2 * REACH * 64).map(|k| pulse(k as f64 / 64.0 - REACH as f64) as f32).collect());

    /// Chips on air: added to `out` at `fs`, `offset_hz` from its middle, as a radio hears them whose clock is `slow_ppm`
    /// slow on `carrier_hz`, by paths of a delay in chips and a gain. `chips` begin `REACH` before the first sample.
    #[allow(clippy::too_many_arguments)]
    pub fn on_air(out: &mut [Complex32], chips: &[Complex32], fs: f64, offset_hz: f64, carrier_hz: f64, slow_ppm: f64, paths: &[(f64, Complex32)]) {
        let per = 3.84e6 / fs * (1.0 + slow_ppm * 1e-6);
        let step = std::f64::consts::TAU * (offset_hz + carrier_hz * slow_ppm * 1e-6) / fs;
        for (i, o) in out.iter_mut().enumerate() {
            let mut sum = Complex32::default();
            for &(delay, gain) in paths {
                let t = i as f64 * per - delay + REACH as f64;
                let first = (t - REACH as f64).ceil().max(0.0) as usize;
                let one: Complex32 = (first..first + 2 * REACH)
                    .filter_map(|c| {
                        let at = ((t - c as f64 + REACH as f64) * 64.0).round();
                        (at >= 0.0).then(|| chips.get(c).copied().unwrap_or_default() * PULSE.get(at as usize).copied().unwrap_or(0.0))
                    })
                    .sum();
                sum += one * gain;
            }
            *o += sum * Complex32::from_polar(1.0, (step * i as f64 % std::f64::consts::TAU) as f32);
        }
    }

    /// The demo's cell on `freq_hz`, `seconds` from `t0` on, as heard at `fs` around `center_hz` by a radio `slow_ppm` slow.
    #[allow(clippy::too_many_arguments)]
    pub fn downlink(fs: f64, center_hz: f64, freq_hz: f64, slow_ppm: f64, t0: f64, seconds: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        // made-up numbers, one of the networks of the demo's LTE
        let tx = Tx { code: 274, plmn: ("260", "01"), lac: 33333, rac: 12, cell_id: 321 << 16 | 4660, time: (t0 * 3.84e6) as u64, two: false, load: 0.69 };
        let mut x = vec![Complex32::default(); (seconds * fs) as usize];
        let [c, _] = chips(&tx, chips_for(seconds), seed);
        on_air(&mut x, &c, fs, freq_hz - center_hz, freq_hz, slow_ppm, &[(0.0, Complex32::new(0.15, 0.0)), (3.7, Complex32::from_polar(0.05, 1.3))]);
        let mut g = crate::voice::Lcg(seed + 1);
        x.iter_mut().for_each(|v| *v += Complex32::new(g.next(), g.next()) * noise);
        x
    }

    /// The chips that `seconds` of air take.
    pub fn chips_for(seconds: f64) -> usize {
        (seconds * 3.84e6 * 1.0001) as usize + 4 * REACH
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Tx, chips, chips_for, on_air};
    use super::*;

    const ONE: Complex32 = Complex32::new(1.0, 0.0);

    fn tx() -> Tx {
        Tx { code: 137, plmn: ("001", "01"), lac: 4321, rac: 7, cell_id: 77 << 16 | 1234, time: 38400 * 3 + 12_345, two: false, load: 0.69 }
    }

    fn noise(x: &mut [Complex32], rms: f32, seed: u64) {
        let mut g = crate::voice::Lcg(seed);
        for v in x {
            let mut n = || (0..6).map(|_| g.next()).sum::<f32>() * 2f32.sqrt();
            *v += Complex32::new(n(), n()) * rms * std::f32::consts::FRAC_1_SQRT_2;
        }
    }

    /// The power of noise in a chip's width, `db` under a carrier of power 1 sampled at `fs`.
    fn under(db: f32, fs: f64) -> f32 {
        (10f32.powf(-db / 10.0) * (fs / 3.84e6) as f32).sqrt()
    }

    #[test]
    fn codes_as_the_standard_has_them() {
        // each code starts with the register's bits: x is 1 0 0 …, y all ones
        let c = scrambling(0);
        assert_eq!(c[0].re, 1.0);
        assert!(c[1..7].iter().all(|v| v.re == -1.0));
        // codes of different cells have nothing in common, nor has one with itself later
        let d = scrambling(1);
        let with = |a: &[Complex32], b: &[Complex32]| a.iter().zip(b).map(|(a, b)| a * b.conj()).sum::<Complex32>().norm() / 38400.0;
        assert!(with(&c, &d) < 0.03 && with(&c[1..], &c) < 0.03 && with(&c, &c) > 1.99);
        // no group looks like another one, or like itself, a few slots later
        let mut all: Vec<String> = GROUPS.iter().flat_map(|g| (0..15).map(move |s| format!("{}{}", &g[s..], &g[..s]))).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 64 * 15);
    }

    #[test]
    fn a_cell_says_who_it_is() {
        let (fs, tx) = (8e6, tx());
        let mut x = vec![Complex32::default(); (0.7 * fs) as usize];
        let [c, _] = chips(&tx, chips_for(0.7), 3);
        // two paths, a radio 8 ppm slow, 300 kHz beside the middle
        on_air(&mut x, &c, fs, 300e3, 2137.4e6, 8.0, &[(0.0, ONE * 0.8), (5.3, Complex32::from_polar(0.55, 2.0))]);
        noise(&mut x, under(3.0, fs), 5);
        let found = cells(&x, fs, 2137.1e6, -2.5e6, 2.9e6, &[]);
        assert_eq!(found.len(), 1);
        let c = &found[0];
        assert_eq!((c.freq_hz, c.code, c.others.len()), (2137.4e6, 137, 0));
        assert!((c.cfo_hz - 17_099.0).abs() < 30.0, "{}", c.cfo_hz);
        assert_eq!(c.plmn, Some(Plmn { mcc: "001".into(), mnc: "01".into() }));
        assert_eq!((c.lac, c.rac, c.cell_id, c.rnc), (Some(4321), Some(7), Some(77 << 16 | 1234), Some(77)));
        assert_eq!(c.bands, ["1", "4", "10"]);
        assert!(c.constellation.is_some() && (-14.0..-13.0).contains(&c.ec_io_db), "{}", c.ec_io_db);
    }

    /// A capture with some cells: each with its offset from the middle, its strength and the paths of its one or two
    /// antennas.
    fn capture(fs: f64, center_hz: f64, seconds: f64, slow_ppm: f64, cells: &[(&Tx, f64, f32)], noise_db: f32, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (seconds * fs) as usize];
        for (k, (tx, offset, db)) in cells.iter().enumerate() {
            let g = Complex32::from_polar(10f32.powf(db / 20.0), k as f32);
            let [one, two] = chips(tx, chips_for(seconds), seed + k as u64);
            on_air(&mut x, &one, fs, *offset, center_hz + offset, slow_ppm, &[(0.0, g)]);
            if tx.two {
                on_air(&mut x, &two, fs, *offset, center_hz + offset, slow_ppm, &[(0.2, g * Complex32::from_polar(0.9, 1.9))]);
            }
        }
        noise(&mut x, under(noise_db, fs), seed ^ 77);
        x
    }

    #[test]
    fn a_cell_with_two_antennas() {
        let tx = Tx { two: true, code: 511, plmn: ("001", "012"), ..tx() };
        let x = capture(8e6, 937e6, 0.7, -3.0, &[(&tx, 0.0, 0.0)], 0.0, 9);
        let c = &cells(&x, 8e6, 937e6, -2.5e6, 2.5e6, &[])[0];
        assert_eq!((c.code, c.freq_hz, c.cell_id, c.lac), (511, 937e6, Some(tx.cell_id), Some(4321)), "{c:?}");
        assert_eq!(c.plmn.as_ref().unwrap().mnc, "012");
    }

    #[test]
    fn neighbours_on_a_carrier_and_beside_it() {
        let (a, b, d) = (tx(), Tx { code: 300, time: 99_999, ..tx() }, Tx { code: 8, plmn: ("001", "02"), time: 1_234_567, ..tx() });
        // two carriers 5 MHz apart, one of them with two cells
        let x = capture(20e6, 2140e6, 0.08, 12.0, &[(&a, -2.6e6, 0.0), (&b, -2.6e6, -5.0), (&d, 2.4e6, -6.0)], 6.0, 21);
        let t = std::time::Instant::now();
        let found = cells(&x, 20e6, 2140e6, -8e6, 8e6, &[]);
        println!("{} ms", t.elapsed().as_millis());
        let who: Vec<_> = found.iter().map(|c| (c.freq_hz, c.code, c.others.clone())).collect();
        assert_eq!(who, [(2137.4e6, 137, vec![300]), (2142.4e6, 8, vec![])]);
        assert!(found[0].plmn.is_some(), "80 ms hold a master block of the first: {found:?}");
        // where another network is known, nothing is looked for
        assert_eq!(cells(&x, 20e6, 2140e6, -8e6, 8e6, &[(-6e6, 0.0)]).len(), 1);
    }

    #[test]
    fn a_radio_that_hears_only_the_middle() {
        let x = capture(9.6e6, 942.6e6, 0.75, 6.0, &[(&tx(), 100e3, 0.0)], 5.0, 4);
        let x = crate::filter::resample_poly(&x, 1, 4);
        let c = &cells(&x, 2.4e6, 942.6e6, -1.2e6, 1.2e6, &[])[0];
        assert_eq!((c.code, c.freq_hz, c.cell_id), (137, 942.7e6, Some(tx().cell_id)), "{c:?}");
    }

    #[test]
    fn nothing_out_of_noise() {
        let mut x = vec![Complex32::default(); 1_600_000];
        noise(&mut x, 1.0, 8);
        assert!(cells(&x, 20e6, 2140e6, -9e6, 9e6, &[]).is_empty());
        // nor where it is on no band
        let x = capture(8e6, 1000e6, 0.08, 0.0, &[(&tx(), 0.0, 0.0)], 5.0, 4);
        assert!(cells(&x, 8e6, 1000e6, -2.5e6, 2.5e6, &[]).is_empty());
    }

    #[test]
    fn the_demo_cell() {
        for (fs, seconds) in [(20e6, 0.08), (8e6, 1.3)] {
            let x = synth::downlink(fs, 942.6e6, 942.6e6, 12.0, 3.3, seconds, 0.02, 5);
            let c = &cells(&x, fs, 942.6e6, -2.25e6, 2.25e6, &[])[0];
            assert_eq!((c.code, c.freq_hz), (274, 942.6e6));
            assert!((c.cfo_hz - 11_311.0).abs() < 10.0, "{}", c.cfo_hz);
            assert_eq!(c.cell_id.is_some() && c.lac == Some(33333) && c.plmn.is_some(), seconds > 1.0, "{c:?}");
        }
    }

    #[test]
    #[ignore]
    fn how_it_does() {
        for seconds in [0.08, 1.3] {
            for db in [0.0, -3.0, -6.0, -8.0, -10.0, -12.0] {
                let (mut there, mut right, mut network, mut all, mut blocks, mut ms) = (0, 0, 0, 0, 0, 0);
                let of = if seconds > 1.0 { 4 } else { 20 };
                for k in 0..of {
                    let tx = Tx { code: (k * 37 % 512) as u16, time: k as u64 * 777_777, ..tx() };
                    let x = capture(8e6, 2137.4e6, seconds, k as f64 - 10.0, &[(&tx, 0.0, 0.0)], db, 100 + k as u64);
                    let t = std::time::Instant::now();
                    let found = cells(&x, 8e6, 2137.4e6, -2.4e6, 2.4e6, &[]);
                    ms += t.elapsed().as_millis();
                    there += found.len();
                    if let Some(c) = found.first() {
                        right += (c.code == tx.code) as usize;
                        network += c.plmn.is_some() as usize;
                        all += (c.cell_id == Some(tx.cell_id) && c.lac == Some(4321)) as usize;
                        blocks += c.blocks;
                    }
                }
                println!("{seconds} s, {db} dB: {there} found, {right} right, {network} with a network, {all} whole of {of}, {blocks} blocks, {} ms each", ms / of as u128);
            }
        }
    }
}
