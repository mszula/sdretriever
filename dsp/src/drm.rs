//! DRM, Digital Radio Mondiale (ETSI ES 201 980), as broadcast on the long, medium and short wave bands: robustness
//! modes A to D, an OFDM signal 4.5 to 20 kHz wide in place of an AM channel or beside one.
//!
//! The receiver finds the three continuous pilot tones that every mode sends 750, 2250 and 3000 Hz above the
//! reference frequency, the mode and the symbols by the guard interval, and the frames by the time references in their
//! first symbol. Then it reads the FAC of every transmission frame (channel and service parameters, CRC-8) and the SDC
//! of every super frame (CRC-16), whose data entities give the services' labels and how their audio is coded. The MSC,
//! the audio itself, is for a receiver that listens (drm_live.rs).
//!
//! Works on 48 kHz, where every mode's symbol is a whole number of samples; `report` brings a capture there.

use crate::dab::{encode_step, fib_crc, prbs, viterbi};
use crate::drm_msc::{Interleaver, Msc};
use crate::filter::{ComplexDecimator, convolve_same, lowpass, resample_poly};
use crate::fm::Mixer;
use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;
use std::f32::consts::{PI, SQRT_2};

/// The rate everything is done at.
pub const FS: f64 = 48_000.0;
/// The pilot tones above the reference frequency, Hz (8.4.2.1).
const TONES: [f64; 3] = [750.0, 2250.0, 3000.0];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub enum Mode {
    A,
    B,
    C,
    D,
}

pub(crate) struct Spec {
    /// Samples of the useful part and of the guard interval at 48 kHz (table 47), and symbols in a frame.
    pub(crate) nu: usize,
    pub(crate) ng: usize,
    pub(crate) symbols: usize,
    /// Gain references sit on k = k0 + x·(s mod y) + x·y·p (tables 58 and 60).
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) k0: i32,
    /// Frequency references with their phase in 1024ths of a cycle (tables 51 and 52), and those whose phase turns
    /// half a cycle in odd symbols (mode D).
    pub(crate) freq: [(i32, i64); 3],
    pub(crate) flip: &'static [i32],
    /// Time references, in the first symbol of a frame (tables 53 to 56).
    time: &'static [(i32, i64)],
    /// The tables the gain references' phases come from (8.4.4.3).
    w: &'static [&'static [i64]],
    z: &'static [&'static [i64]],
    q: i64,
    /// FAC cells: a symbol and its carriers, in the order they are filled (tables 62 to 65).
    fac: &'static [(usize, &'static [i32])],
    /// Lowest and highest carrier for each spectrum occupancy (table 49), and the gain references boosted there
    /// (table 59).
    pub(crate) band: [Option<(i32, i32)>; 6],
    pub(crate) boost: [&'static [i32]; 6],
    /// Carriers never used (table 50).
    pub(crate) unused: &'static [i32],
    /// Symbols at the start of a super frame that carry the SDC.
    sdc_symbols: usize,
}

static SPEC_A: Spec = Spec {
    nu: 1152,
    ng: 128,
    symbols: 15,
    x: 4,
    y: 5,
    k0: 2,
    freq: [(18, 205), (54, 836), (72, 215)],
    flip: &[],
    time: &[
        (17, 973), (18, 205), (19, 717), (21, 264), (28, 357), (29, 357), (32, 952), (33, 440), (39, 856), (40, 88),
        (41, 88), (53, 68), (54, 836), (55, 836), (56, 836), (60, 1008), (61, 1008), (63, 752), (71, 215), (72, 215),
        (73, 727),
    ],
    w: &[&[228, 341, 455], &[455, 569, 683], &[683, 796, 910], &[910, 0, 114], &[114, 228, 341]],
    z: &[&[0, 81, 248], &[18, 106, 106], &[122, 116, 31], &[129, 129, 39], &[33, 32, 111]],
    q: 36,
    fac: &[
        (2, &[26, 46, 66, 86]),
        (3, &[10, 30, 50, 70, 90]),
        (4, &[14, 22, 34, 62, 74, 94]),
        (5, &[26, 38, 58, 66, 78]),
        (6, &[22, 30, 42, 62, 70, 82]),
        (7, &[26, 34, 46, 66, 74, 86]),
        (8, &[10, 30, 38, 50, 58, 70, 78, 90]),
        (9, &[14, 22, 34, 42, 62, 74, 82, 94]),
        (10, &[26, 38, 46, 66, 86]),
        (11, &[10, 30, 50, 70, 90]),
        (12, &[14, 34, 74, 94]),
        (13, &[38, 58, 78]),
    ],
    band: [Some((2, 102)), Some((2, 114)), Some((-102, 102)), Some((-114, 114)), Some((-98, 314)), Some((-110, 350))],
    boost: [&[2, 6, 98, 102], &[2, 6, 110, 114], &[-102, -98, 98, 102], &[-114, -110, 110, 114], &[-98, -94, 310, 314], &[
        -110, -106, 346, 350,
    ]],
    unused: &[-1, 0, 1],
    sdc_symbols: 2,
};

static SPEC_B: Spec = Spec {
    nu: 1024,
    ng: 256,
    symbols: 15,
    x: 2,
    y: 3,
    k0: 1,
    freq: [(16, 331), (48, 651), (64, 555)],
    flip: &[],
    time: &[
        (14, 304), (16, 331), (18, 108), (20, 620), (24, 192), (26, 704), (32, 44), (36, 432), (42, 588), (44, 844),
        (48, 651), (49, 651), (50, 651), (54, 460), (56, 460), (62, 944), (64, 555), (66, 940), (68, 428),
    ],
    w: &[&[512, 0, 512, 0, 512], &[0, 512, 0, 512, 0], &[512, 0, 512, 0, 512]],
    z: &[&[0, 57, 164, 64, 12], &[168, 255, 161, 106, 118], &[25, 232, 132, 233, 38]],
    q: 12,
    fac: &[
        (2, &[13, 25, 43, 55, 67]),
        (3, &[15, 27, 45, 57, 69]),
        (4, &[17, 29, 47, 59, 71]),
        (5, &[19, 31, 49, 61, 73]),
        (6, &[9, 21, 33, 51, 63, 75]),
        (7, &[11, 23, 35, 53, 65, 77]),
        (8, &[13, 25, 37, 55, 67, 79]),
        (9, &[15, 27, 39, 57, 69, 81]),
        (10, &[17, 29, 41, 59, 71, 83]),
        (11, &[19, 31, 43, 61, 73]),
        (12, &[21, 33, 45, 63, 75]),
        (13, &[23, 35, 47, 65, 77]),
    ],
    band: [Some((1, 91)), Some((1, 103)), Some((-91, 91)), Some((-103, 103)), Some((-87, 279)), Some((-99, 311))],
    boost: [&[1, 3, 89, 91], &[1, 3, 101, 103], &[-91, -89, 89, 91], &[-103, -101, 101, 103], &[-87, -85, 277, 279], &[
        -99, -97, 309, 311,
    ]],
    unused: &[0],
    sdc_symbols: 2,
};

static SPEC_C: Spec = Spec {
    nu: 704,
    ng: 256,
    symbols: 20,
    x: 2,
    y: 2,
    k0: 1,
    freq: [(11, 214), (33, 392), (44, 242)],
    flip: &[],
    time: &[
        (8, 722), (10, 466), (11, 214), (12, 214), (14, 479), (16, 516), (18, 260), (22, 577), (24, 662), (28, 3),
        (30, 771), (32, 392), (33, 392), (36, 37), (38, 37), (42, 474), (44, 242), (45, 242), (46, 754),
    ],
    w: &[&[465, 372, 279, 186, 93, 0, 931, 838, 745, 652], &[931, 838, 745, 652, 559, 465, 372, 279, 186, 93]],
    z: &[&[0, 76, 29, 76, 9, 190, 161, 248, 33, 108], &[179, 178, 83, 253, 127, 105, 101, 198, 250, 145]],
    q: 12,
    fac: &[
        (3, &[9, 21, 45, 57]),
        (4, &[23, 35, 47]),
        (5, &[13, 25, 37, 49]),
        (6, &[15, 27, 39, 51]),
        (7, &[5, 17, 29, 41, 53]),
        (8, &[7, 19, 31, 43, 55]),
        (9, &[9, 21, 45, 57]),
        (10, &[23, 35, 47]),
        (11, &[13, 25, 37, 49]),
        (12, &[15, 27, 39, 51]),
        (13, &[5, 17, 29, 41, 53]),
        (14, &[7, 19, 31, 43, 55]),
        (15, &[9, 21, 45, 57]),
        (16, &[23, 35, 47]),
        (17, &[13, 25, 37, 49]),
        (18, &[15, 27, 39, 51]),
    ],
    band: [None, None, None, Some((-69, 69)), None, Some((-67, 213))],
    boost: [&[], &[], &[], &[-69, -67, 67, 69], &[], &[-67, -65, 211, 213]],
    unused: &[0],
    sdc_symbols: 3,
};

static SPEC_D: Spec = Spec {
    nu: 448,
    ng: 352,
    symbols: 24,
    x: 1,
    y: 3,
    k0: 1,
    freq: [(7, 788), (21, 1014), (28, 332)],
    flip: &[7, 21],
    time: &[
        (5, 636), (6, 124), (7, 788), (8, 788), (9, 200), (11, 688), (12, 152), (14, 920), (15, 920), (17, 644),
        (18, 388), (20, 652), (21, 1014), (23, 176), (24, 176), (26, 752), (27, 496), (28, 332), (29, 432), (30, 964),
        (32, 452),
    ],
    w: &[&[366, 439, 512, 585, 658, 731, 805, 878], &[731, 805, 878, 951, 0, 73, 146, 219], &[
        73, 146, 219, 293, 366, 439, 512, 585,
    ]],
    z: &[&[0, 240, 17, 60, 220, 38, 151, 101], &[110, 7, 78, 82, 175, 150, 106, 25], &[165, 7, 252, 124, 253, 177, 197, 142]],
    q: 14,
    fac: &[
        (3, &[9, 18, 27]),
        (4, &[10, 19]),
        (5, &[11, 20, 29]),
        (6, &[12, 30]),
        (7, &[13, 22, 31]),
        (8, &[5, 14, 23, 32]),
        (9, &[6, 15, 24, 33]),
        (10, &[16, 25, 34]),
        (11, &[8, 17, 26, 35]),
        (12, &[9, 18, 27, 36]),
        (13, &[10, 19, 37]),
        (14, &[11, 20, 29]),
        (15, &[12, 30]),
        (16, &[13, 22, 31]),
        (17, &[5, 14, 23, 32]),
        (18, &[6, 15, 24, 33]),
        (19, &[16, 25, 34]),
        (20, &[8, 17, 26, 35]),
        (21, &[9, 18, 27, 36]),
        (22, &[10, 19, 37]),
    ],
    band: [None, None, None, Some((-44, 44)), None, Some((-43, 135))],
    boost: [&[], &[], &[], &[-44, -43, 43, 44], &[], &[-43, -42, 134, 135]],
    unused: &[0],
    sdc_symbols: 3,
};

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::A, Mode::B, Mode::C, Mode::D];

    pub(crate) fn spec(self) -> &'static Spec {
        match self {
            Mode::A => &SPEC_A,
            Mode::B => &SPEC_B,
            Mode::C => &SPEC_C,
            Mode::D => &SPEC_D,
        }
    }
}

/// What a cell of a frame carries.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Cell {
    Off,
    Pilot(Complex32),
    Fac,
    Sdc,
    Msc,
}

fn turn(phase: i64) -> Complex32 {
    Complex32::from_polar(1.0, 2.0 * PI * phase.rem_euclid(1024) as f32 / 1024.0)
}

impl Spec {
    /// The pilot on carrier k of symbol s, if there is one; `boost` the carriers where gain references are boosted.
    pub(crate) fn pilot(&self, s: usize, k: i32, boost: &[i32]) -> Option<Complex32> {
        // frequency and time references take precedence over gain references on the same cell
        if let Some(&(_, p)) = self.freq.iter().find(|f| f.0 == k) {
            let half = if self.flip.contains(&k) && s % 2 == 1 { 512 } else { 0 };
            return Some(turn(p + half) * SQRT_2);
        }
        if s == 0
            && let Some(&(_, p)) = self.time.iter().find(|t| t.0 == k)
        {
            return Some(turn(p) * SQRT_2);
        }
        let n = s as i32 % self.y;
        let d = k - self.k0 - n * self.x;
        if d.rem_euclid(self.x * self.y) != 0 {
            return None;
        }
        let p = (d / (self.x * self.y)) as i64;
        let (n, m) = (n as usize, s / self.y as usize);
        let phase = 4 * self.z[n][m] + p * self.w[n][m] + p * p * (1 + s as i64) * self.q;
        Some(turn(phase) * if boost.contains(&k) { 2.0 } else { SQRT_2 })
    }

    /// What carrier k of symbol s carries in the frame at `place` in its super frame (0 for the first).
    pub(crate) fn cell(&self, occupancy: usize, place: usize, s: usize, k: i32) -> Cell {
        let Some((lo, hi)) = self.band[occupancy] else { return Cell::Off };
        if k < lo || k > hi || self.unused.contains(&k) {
            return Cell::Off;
        }
        if let Some(p) = self.pilot(s, k, self.boost[occupancy]) {
            return Cell::Pilot(p);
        }
        if self.fac.iter().any(|(t, ks)| *t == s && ks.contains(&k)) {
            return Cell::Fac;
        }
        if place == 0 && s < self.sdc_symbols {
            return Cell::Sdc;
        }
        Cell::Msc
    }

    /// The SDC's cells of a super frame in the order they are filled: carriers up within a symbol, then symbols.
    pub(crate) fn sdc_cells(&self, occupancy: usize) -> Vec<(usize, i32)> {
        let Some((lo, hi)) = self.band[occupancy] else { return Vec::new() };
        (0..self.sdc_symbols).flat_map(|s| (lo..=hi).filter(move |&k| self.cell(occupancy, 0, s, k) == Cell::Sdc).map(move |k| (s, k))).collect()
    }

    /// How many cells of a super frame the MSC has.
    pub(crate) fn msc_cells(&self, occupancy: usize) -> usize {
        let Some((lo, hi)) = self.band[occupancy] else { return 0 };
        let all = (0..3).flat_map(|place| (0..self.symbols).flat_map(move |s| (lo..=hi).map(move |k| (place, s, k))));
        all.filter(|&(place, s, k)| self.cell(occupancy, place, s, k) == Cell::Msc).count()
    }

    pub(crate) fn fac_cells(&self) -> Vec<(usize, i32)> {
        self.fac.iter().flat_map(|&(s, ks)| ks.iter().map(move |&k| (s, k))).collect()
    }

    /// The carriers every spectrum occupancy of the mode has, where all FAC cells lie, and the gain references there
    /// that no occupancy boosts: the pilots to read the FAC by before the occupancy is known.
    pub(crate) fn core(&self) -> (i32, i32) {
        let (lo, hi) = self.band.iter().flatten().fold((i32::MIN, i32::MAX), |(a, b), &(l, h)| (a.max(l), b.min(h)));
        (lo, hi)
    }

    pub(crate) fn core_pilot(&self, s: usize, k: i32) -> Option<Complex32> {
        let (lo, hi) = self.core();
        if k < lo || k > hi || self.boost.iter().any(|b| b.contains(&k)) {
            return None;
        }
        self.pilot(s, k, &[])
    }
}

// ----------------------------------------------------------------------------------------------------------------
// Coding (clause 7)

/// Which of the mother code's outputs b0 to b3 are sent, step by step through a period (table 27), as bit masks. The
/// other two outputs (b4, b5) are used by none of the rates the FAC and the SDC use.
const R_1_3: &[u8] = &[0b0111];
const R_1_2: &[u8] = &[0b0011];
const R_3_5: &[u8] = &[0b0011, 0b0001, 0b0011];
const R_2_3: &[u8] = &[0b0011, 0b0001];

/// The masks of the six tail steps after a part whose punctured length falls r short of the cells (table 28).
pub(crate) fn tail(r: usize) -> [u8; 6] {
    const B2: [[u8; 6]; 12] = [
        [0, 0, 0, 0, 0, 0],
        [1, 0, 0, 0, 0, 0],
        [1, 0, 0, 1, 0, 0],
        [1, 1, 0, 1, 0, 0],
        [1, 1, 0, 1, 1, 0],
        [1, 1, 1, 1, 1, 0],
        [1, 1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1, 1],
        [1, 1, 1, 1, 1, 1],
    ];
    const B3: [[u8; 6]; 12] = [
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [0, 0, 0, 0, 0, 0],
        [1, 0, 0, 0, 0, 0],
        [1, 0, 0, 1, 0, 0],
        [1, 1, 0, 1, 0, 0],
        [1, 1, 0, 1, 0, 1],
        [1, 1, 1, 1, 0, 1],
    ];
    std::array::from_fn(|c| 0b0011 | B2[r][c] << 2 | B3[r][c] << 3)
}

/// The mask of step t of a part of `info` steps: the rate's pattern, then the tail's when it has its own.
fn mask(t: usize, info: usize, rate: &[u8], tail: Option<[u8; 6]>) -> u8 {
    match tail {
        Some(m) if t >= info => m[t - info],
        _ => rate[t % rate.len()],
    }
}

/// `bits` and six zeros through the mother code (7.3.2), punctured.
fn encode(bits: &[u8], rate: &[u8], tail: Option<[u8; 6]>) -> Vec<u8> {
    let mut s = 0usize;
    let mut out = Vec::new();
    for (t, &a) in bits.iter().chain(&[0u8; 6]).enumerate() {
        let o = encode_step(s, a as usize);
        let m = mask(t, bits.len(), rate, tail);
        out.extend((0..4).filter(|b| m >> b & 1 == 1).map(|b| o[b]));
        s = ((s << 1) | a as usize) & 63;
    }
    out
}

/// Soft values of a punctured part back in the mother code's places, zero where nothing was sent; None when there
/// are too few of them.
fn depuncture(soft: &[f32], info: usize, rate: &[u8], tail: Option<[u8; 6]>) -> Option<Vec<f32>> {
    let mut out = vec![0f32; 4 * (info + 6)];
    let mut i = 0;
    for t in 0..info + 6 {
        let m = mask(t, info, rate, tail);
        for b in 0..4 {
            if m >> b & 1 == 1 {
                out[4 * t + b] = *soft.get(i)?;
                i += 1;
            }
        }
    }
    Some(out)
}

/// The bit interleaver's permutation (7.3.3): output i is input Π(i).
pub(crate) fn permutation(xin: usize, t: usize) -> Vec<usize> {
    let s = xin.next_power_of_two();
    let q = s / 4 - 1;
    let mut p = vec![0; xin];
    let mut cur = 0;
    for v in p.iter_mut().skip(1) {
        cur = (t * cur + q) % s;
        while cur >= xin {
            cur = (t * cur + q) % s;
        }
        *v = cur;
    }
    p
}

fn interleave(v: &[u8], t: usize) -> Vec<u8> {
    permutation(v.len(), t).into_iter().map(|p| v[p]).collect()
}

fn deinterleave(y: &[f32], t: usize) -> Vec<f32> {
    let mut v = vec![0f32; y.len()];
    for (i, p) in permutation(y.len(), t).into_iter().enumerate() {
        v[p] = y[i];
    }
    v
}

/// CRC-8 (x^8 + x^4 + x^3 + x^2 + 1) over bits, from all ones, complemented (annex D).
pub(crate) fn crc8(bits: &[u8]) -> u8 {
    let mut c: u8 = 0xFF;
    for &b in bits {
        let fb = (c >> 7) ^ b;
        c <<= 1;
        if fb == 1 {
            c ^= 0x1D;
        }
    }
    !c
}

pub(crate) fn push_bits(out: &mut Vec<u8>, v: u64, n: usize) {
    out.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
}

pub(crate) fn take(bits: &[u8]) -> u64 {
    bits.iter().fold(0, |a, &b| a << 1 | b as u64)
}

pub(crate) fn bytes(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| take(c) as u8).collect()
}

/// QPSK (figure 30): a 1 on the negative side.
fn qpsk(i0: u8, q0: u8) -> Complex32 {
    Complex32::new(1.0 - 2.0 * i0 as f32, 1.0 - 2.0 * q0 as f32) / SQRT_2
}

/// 16-QAM (figure 29): set partitioning, the levels' bits i0 and i1 picking 3 − 2·i0 − 4·i1 on each axis.
fn qam16(i0: u8, i1: u8, q0: u8, q1: u8) -> Complex32 {
    let l = |a: u8, b: u8| 3.0 - 2.0 * a as f32 - 4.0 * b as f32;
    Complex32::new(l(i0, i1), l(q0, q1)) / 10f32.sqrt()
}

/// Bits in an SDC block: its cells, 4-QAM or 16-QAM at rate 1/2 (clause 7.2.1).
fn sdc_bits(cells: usize, sixteen: bool) -> usize {
    let f = |ry: usize| (2 * cells - 12) / ry;
    if sixteen { f(3) + 2 * f(3) } else { f(2) }
}

/// Bytes in the SDC's data field: what remains of its bits after the AFS index and the CRC (table 21).
fn sdc_bytes(cells: usize, sixteen: bool) -> usize {
    (sdc_bits(cells, sixteen) - 20) / 8
}

// ----------------------------------------------------------------------------------------------------------------
// The multiplex (clause 6)

/// One service in the FAC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ServiceParams {
    pub id: u32,
    pub short_id: u8,
    pub audio_ca: bool,
    pub language: u8,
    pub data: bool,
    pub descriptor: u8,
    pub data_ca: bool,
}

/// An FAC block (6.3).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fac {
    pub identity: u8,
    pub occupancy: u8,
    pub short_interleaving: bool,
    pub msc_mode: u8,
    pub sdc_mode: u8,
    pub services: u8,
    pub service: ServiceParams,
}

impl Fac {
    /// The channel parameters, the same in every block until the station changes its multiplex.
    pub(crate) fn key(&self) -> (u8, u8, u8, bool, u8) {
        (self.occupancy, self.msc_mode, self.sdc_mode, self.short_interleaving, self.services)
    }

    /// The frame's place in its super frame.
    pub(crate) fn place(&self) -> usize {
        if self.identity == 3 { 0 } else { self.identity as usize }
    }

    fn bits(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(72);
        push_bits(&mut b, 0, 1);
        push_bits(&mut b, self.identity as u64, 2);
        push_bits(&mut b, 0, 1);
        push_bits(&mut b, self.occupancy as u64, 3);
        push_bits(&mut b, self.short_interleaving as u64, 1);
        push_bits(&mut b, self.msc_mode as u64, 2);
        push_bits(&mut b, self.sdc_mode as u64, 1);
        push_bits(&mut b, self.services as u64, 4);
        push_bits(&mut b, 0, 5);
        let s = &self.service;
        push_bits(&mut b, s.id as u64, 24);
        push_bits(&mut b, s.short_id as u64, 2);
        push_bits(&mut b, s.audio_ca as u64, 1);
        push_bits(&mut b, s.language as u64, 4);
        push_bits(&mut b, s.data as u64, 1);
        push_bits(&mut b, s.descriptor as u64, 5);
        push_bits(&mut b, s.data_ca as u64, 1);
        push_bits(&mut b, 0, 6);
        let crc = crc8(&b);
        push_bits(&mut b, crc as u64, 8);
        b
    }

    /// The 72 bits of a block whose CRC holds, in robustness modes A to D.
    fn parse(b: &[u8]) -> Option<Self> {
        if b.len() != 72 || crc8(&b[..64]) as u64 != take(&b[64..72]) || b[3] != 0 {
            return None;
        }
        Some(Fac {
            identity: take(&b[1..3]) as u8,
            occupancy: take(&b[4..7]) as u8,
            short_interleaving: b[7] == 1,
            msc_mode: take(&b[8..10]) as u8,
            sdc_mode: b[10],
            services: take(&b[11..15]) as u8,
            service: ServiceParams {
                id: take(&b[20..44]) as u32,
                short_id: take(&b[44..46]) as u8,
                audio_ca: b[46] == 1,
                language: take(&b[47..51]) as u8,
                data: b[51] == 1,
                descriptor: take(&b[52..57]) as u8,
                data_ca: b[57] == 1,
            },
        })
        .filter(|f| f.occupancy <= 5)
    }
}

/// Audio and data services the FAC's number of services stands for (6.3.3).
pub(crate) fn service_counts(code: u8) -> Option<(u8, u8)> {
    Some(match code {
        0 => (4, 0),
        1..=3 => (0, code),
        4..=7 => (1, code - 4),
        8..=10 => (2, code - 8),
        12 | 13 => (3, code - 12),
        15 => (0, 4),
        _ => return None,
    })
}

fn services_code(audio: u8, data: u8) -> u8 {
    (0..16).find(|&c| service_counts(c) == Some((audio, data))).unwrap_or(4)
}

/// ISO 639-1 codes of the FAC's languages (table 18).
pub(crate) fn language(code: u8) -> Option<&'static str> {
    const L: [&str; 14] = ["ar", "bn", "zh", "nl", "en", "fr", "de", "hi", "ja", "jv", "ko", "pt", "ru", "es"];
    (1..=14).contains(&code).then(|| L[code as usize - 1])
}

/// How an audio service is coded, and where in the multiplex it is (SDC data entity 9).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AudioInfo {
    pub stream: u8,
    pub coding: u8,
    pub sbr: bool,
    pub audio_mode: u8,
    pub rate: u8,
    /// The stream ends with a text message.
    pub text: bool,
    /// What the decoder has to know beforehand (xHE-AAC).
    pub config: Vec<u8>,
}

impl AudioInfo {
    pub(crate) fn codec(&self) -> Option<&'static str> {
        match (self.coding, self.sbr, self.audio_mode) {
            (0, false, _) => Some("AAC"),
            (0, true, 1) => Some("HE-AAC v2"),
            (0, true, _) => Some("HE-AAC"),
            (3, _, _) => Some("xHE-AAC"),
            _ => None,
        }
    }

    pub(crate) fn stereo(&self) -> Option<bool> {
        match self.audio_mode {
            0 => Some(false),
            1 | 2 => Some(true),
            _ => None,
        }
    }

    pub(crate) fn sample_rate(&self) -> Option<u32> {
        match (self.coding, self.rate) {
            (0, 1) => Some(12_000),
            (0, 3) => Some(24_000),
            (0, 5) => Some(48_000),
            (3, r) => Some([9_600, 12_000, 16_000, 19_200, 24_000, 32_000, 38_400, 48_000][r as usize & 7]),
            _ => None,
        }
    }
}

/// How the multiplex is divided (SDC data entity 0).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Multiplex {
    /// The protection levels of its two parts.
    pub protection: (u8, u8),
    /// Bytes of each stream in the part with the higher protection and in the other.
    pub streams: Vec<(usize, usize)>,
}

/// What the SDC's data entities say (6.4.3): the multiplex, and labels and audio coding by short Id.
#[derive(Default, Debug, PartialEq)]
pub(crate) struct Described {
    pub multiplex: Option<Multiplex>,
    pub labels: [Option<String>; 4],
    pub audio: [Option<AudioInfo>; 4],
}

impl Described {
    pub(crate) fn read(data: &[u8]) -> Self {
        let mut out = Described::default();
        let bit = |i: usize| data[i / 8] >> (7 - i % 8) & 1;
        let field = |at: usize, n: usize| (at..at + n).fold(0u32, |a, i| a << 1 | bit(i) as u32);
        let total = data.len() * 8;
        let mut at = 0;
        while at + 16 <= total {
            let (len, next, kind) = (field(at, 7) as usize, bit(at + 7) == 1, field(at + 8, 4));
            if len == 0 && kind == 0 {
                break; // padding
            }
            let body = at + 12;
            if body + 4 + 8 * len > total {
                break;
            }
            let short = field(body, 2) as usize;
            let rest: Vec<u8> = (0..len).map(|i| field(body + 4 + 8 * i, 8) as u8).collect();
            match kind {
                // of the multiplex and the coding, the version flag marks what will be after a change (6.4.2)
                0 | 9 if next => {}
                0 => {
                    let streams = rest.chunks_exact(3).map(|c| {
                        let v = (c[0] as usize) << 16 | (c[1] as usize) << 8 | c[2] as usize;
                        (v >> 12, v & 0xFFF)
                    });
                    let protection = (field(body, 2) as u8, field(body + 2, 2) as u8);
                    out.multiplex = Some(Multiplex { protection, streams: streams.collect() });
                }
                1 if len > 0 => {
                    // a first byte from 0x01 to 0x0F is the text control field (6.7.2), not a character
                    let text = if rest[0] < 0x10 { &rest[1..] } else { &rest[..] };
                    let label = String::from_utf8_lossy(text).trim().to_string();
                    if !label.is_empty() {
                        out.labels[short] = Some(label);
                    }
                }
                9 if len >= 2 => {
                    let v = field(body + 4, 16);
                    out.audio[short] = Some(AudioInfo {
                        stream: field(body + 2, 2) as u8,
                        coding: (v >> 14 & 3) as u8,
                        sbr: v >> 13 & 1 == 1,
                        audio_mode: (v >> 11 & 3) as u8,
                        rate: (v >> 8 & 7) as u8,
                        text: v >> 7 & 1 == 1,
                        config: rest[2..].to_vec(),
                    });
                }
                _ => {}
            }
            at = body + 4 + 8 * len;
        }
        out
    }

    /// Takes in what a later block says.
    pub(crate) fn update(&mut self, later: Described) {
        self.multiplex = later.multiplex.or(self.multiplex.take());
        for (a, b) in self.labels.iter_mut().zip(later.labels) {
            *a = b.or(a.take());
        }
        for (a, b) in self.audio.iter_mut().zip(later.audio) {
            *a = b.or(a.take());
        }
    }

    /// A service as the FAC and this give it.
    pub(crate) fn service(&self, p: &ServiceParams) -> Service {
        let audio = self.audio[p.short_id as usize].as_ref().filter(|_| !p.data);
        Service {
            id: p.id,
            short_id: p.short_id,
            label: self.labels[p.short_id as usize].clone(),
            audio: !p.data,
            language: language(p.language),
            descriptor: p.descriptor,
            scrambled: p.audio_ca || p.data_ca,
            codec: audio.and_then(|a| a.codec()),
            stereo: audio.and_then(|a| a.stereo()),
            sample_rate: audio.and_then(|a| a.sample_rate()),
        }
    }
}

// ----------------------------------------------------------------------------------------------------------------
// What the receiver reports

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Service {
    /// The service identifier, 24 bits (annex T).
    pub id: u32,
    pub short_id: u8,
    pub label: Option<String>,
    pub audio: bool,
    /// The language of its audience, ISO 639-1, when the FAC names one of its fourteen.
    pub language: Option<&'static str>,
    /// Programme type of an audio service (table 19, RDS's list), application of a data service.
    pub descriptor: u8,
    /// Conditional access: not for every receiver.
    pub scrambled: bool,
    pub codec: Option<&'static str>,
    pub stereo: Option<bool>,
    pub sample_rate: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub mode: Mode,
    /// Spectrum occupancy (0 to 5) and the channel it makes, Hz (table 48).
    pub occupancy: u8,
    pub bandwidth_hz: u32,
    /// The reference frequency (carrier 0, a whole kHz on air) against the centre of the capture, Hz.
    pub reference_offset_hz: f64,
    pub msc: &'static str,
    pub sdc: &'static str,
    /// Time interleaving of the MSC: 2 s, or 400 ms.
    pub long_interleaving: bool,
    pub audio_services: u8,
    pub data_services: u8,
    pub services: Vec<Service>,
    /// FAC blocks whose CRC held, of those the capture held whole.
    pub fac_ok: u32,
    pub fac_total: u32,
    pub sdc_ok: u32,
    pub sdc_total: u32,
    /// The FAC's cells, QPSK, and how far they lie from where they belong.
    pub constellation: Option<crate::constellation::Constellation>,
}

pub(crate) const BANDWIDTH_HZ: [u32; 6] = [4_500, 5_000, 9_000, 10_000, 18_000, 20_000];

// ----------------------------------------------------------------------------------------------------------------
// The receiver

/// A DRM signal near `offset_hz` in a capture at `fs`: its reference within about 20 kHz of there.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    if (iq.len() as f64) < 0.5 * fs || fs < FS {
        return None;
    }
    let x = to_rate(iq, fs, offset_hz, FS);
    read(&x).map(|mut r| {
        r.reference_offset_hz += offset_hz;
        r
    })
}

/// A DRM signal anywhere in a target `width_hz` wide about `offset_hz`. The sweep's bins are tens of kHz wide, so on the
/// short waves a target holds several broadcasters, and the strongest of them is seldom the one in DRM.
pub fn find(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64) -> Option<Report> {
    const STEP: f64 = 30e3;
    if (iq.len() as f64) < 0.5 * fs || fs < FS {
        return None;
    }
    // the pilots show in a second and a half
    let short = &iq[..iq.len().min((1.5 * fs) as usize)];
    let n = (width_hz / STEP).ceil().max(1.0) as usize;
    let mut found: Vec<(f32, f64)> = (0..n)
        .map(|i| offset_hz + (i as f64 - 0.5 * (n - 1) as f64) * STEP)
        .filter(|o| o.abs() < 0.5 * fs - 0.5 * STEP)
        .filter_map(|o| reference(&to_rate(short, fs, o, FS)).map(|(f, _, _, score)| (score, o + f)))
        .filter(|(_, f)| (f - offset_hz).abs() <= 0.5 * width_hz)
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    // an AM station's sidebands may stand out like the pilots, and then the CRCs say no
    let mut tried: Vec<f64> = Vec::new();
    for (_, f) in found {
        if tried.len() < 3 && tried.iter().all(|t| (t - f).abs() > 100.0) {
            if let Some(r) = report(iq, fs, f).filter(|r| (r.reference_offset_hz - f).abs() < 100.0) {
                return Some(r);
            }
            tried.push(f);
        }
    }
    None
}

/// The signal at `offset_hz` at `out`: a whole step down that leaves a rate of which `out` is a simple fraction, then the
/// rest of the way.
pub(crate) fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64, out: f64) -> Vec<Complex32> {
    let whole = (fs - fs.round()).abs() < 1e-6;
    let most = ((fs / (2.0 * out)).floor() as usize).max(1);
    let dec = (1..=most).rev().find(|&d| whole && (fs.round() as u64).is_multiple_of(d as u64)).unwrap_or(most);
    let f1 = fs / dec as f64;
    let mut mixer = Mixer::new(offset_hz, fs);
    let mut decim = ComplexDecimator::new(lowpass(8 * dec + 1, 0.5 * f1, fs), dec);
    let mut y = Vec::with_capacity(iq.len() / dec + 1);
    let mut buf = Vec::with_capacity(1 << 16);
    for chunk in iq.chunks(1 << 16) {
        buf.clear();
        buf.extend_from_slice(chunk);
        mixer.process(&mut buf);
        decim.process(&buf, &mut y);
    }
    resample_poly(&y, out.round() as usize, f1.round() as usize)
}

/// Where a signal is and how its frames lie.
pub(crate) struct Found {
    pub mode: Mode,
    /// The reference frequency from the middle, Hz, as the pilots show it, and what the guard interval adds to it.
    pub f_ref: f64,
    pub cfo: f64,
    /// How far the signal reaches below and above it, Hz.
    pub lo: f64,
    pub hi: f64,
    /// The sample at which the first whole symbol begins, and which symbol begins a frame.
    pub start: usize,
    pub first: usize,
}

/// The filter for a signal from `lo` to `hi` that keeps out what is beside it (an AM station next to it): it would dilute
/// the guard interval's repetition, and leak into the carriers.
pub(crate) fn band(lo: f64, hi: f64) -> Vec<f32> {
    lowpass(481, 0.5 * (hi - lo) + 300.0, FS)
}

/// A DRM signal in `x` at 48 kHz, its reference frequency within about 20 kHz of the middle, and its symbols.
fn locate(x: &[Complex32]) -> Option<(Found, Vec<Vec<Complex32>>)> {
    let (f_ref, lo, hi, _) = reference(x)?;
    let mut y = x.to_vec();
    let mid = 0.5 * (lo + hi);
    Mixer::new(f_ref + mid, FS).process(&mut y);
    let mut y = convolve_same(&y, &band(lo, hi));
    Mixer::new(-mid, FS).process(&mut y);
    let (mode, start, cfo) = mode_and_timing(&y)?;
    Mixer::new(cfo, FS).process(&mut y);
    let ys = symbols(&y, mode.spec(), start);
    let first = frame_start(mode.spec(), &ys)?;
    Some((Found { mode, f_ref, cfo, lo, hi, start, first }, ys))
}

pub(crate) fn find_frames(x: &[Complex32]) -> Option<Found> {
    locate(x).map(|l| l.0)
}

/// Reads a DRM signal in `x` at 48 kHz, its reference frequency within about 20 kHz of the middle.
pub fn read(x: &[Complex32]) -> Option<Report> {
    let (Found { mode, f_ref, cfo, first: s0, .. }, ys) = locate(x)?;
    let sp = mode.spec();
    let ns = sp.symbols as i64;
    let frames = -1..=(ys.len() as i64 / ns);
    let index = |f: i64, s: usize| -> Option<usize> {
        let j = s0 as i64 + f * ns + s as i64;
        (j >= 0 && (j as usize) < ys.len()).then_some(j as usize)
    };

    // every whole FAC block, by the pilots that are the same in every spectrum occupancy
    let core = sp.core();
    let h = channel(sp, &ys, s0, core, &|s, k| sp.core_pilot(s, k));
    let fac_cells = sp.fac_cells();
    let mut facs: Vec<(i64, Fac)> = Vec::new();
    let mut points: Vec<(i64, Vec<Complex32>)> = Vec::new();
    let mut fac_total = 0u32;
    for f in frames.clone() {
        let Some(js) = fac_cells.iter().map(|&(s, k)| index(f, s).map(|j| (j, k))).collect::<Option<Vec<_>>>() else { continue };
        fac_total += 1;
        let cells = equalise(&ys, &h, sp.nu, core.0, &js);
        let Some(fac) = decode_fac(&cells) else { continue };
        facs.push((f, fac));
        points.push((f, cells.iter().map(|c| c.0).collect()));
    }
    // the channel parameters most blocks agree on; a block on its own may be one of the 256 noises whose CRC-8 holds,
    // and stands only if an SDC block with its CRC-16 bears it out
    let agree = |a: &Fac| facs.iter().filter(|(_, b)| a.key() == b.key()).count();
    let &(_, best) = facs.iter().max_by_key(|(_, f)| agree(f))?;
    facs.retain(|(_, f)| f.key() == best.key());
    let &(f_a, first) = facs.first()?;
    let occupancy = first.occupancy as usize;
    sp.band[occupancy]?;
    let place = |f: i64| (f - f_a + first.place() as i64).rem_euclid(3);

    // the SDC at the start of each super frame, by all the pilots of the occupancy the FAC gives
    let band = sp.band[occupancy]?;
    let h = channel(sp, &ys, s0, band, &|s, k| sp.pilot(s, k, sp.boost[occupancy]));
    let sdc = sp.sdc_cells(occupancy);
    let sixteen = first.sdc_mode == 0;
    let (mut sdc_total, mut sdc_ok) = (0u32, 0u32);
    let mut described = Described::default();
    for f in frames.filter(|&f| place(f) == 0) {
        let Some(js) = sdc.iter().map(|&(s, k)| index(f, s).map(|j| (j, k))).collect::<Option<Vec<_>>>() else { continue };
        sdc_total += 1;
        let cells = equalise(&ys, &h, sp.nu, band.0, &js);
        if let Some(data) = decode_sdc(&cells, sixteen) {
            sdc_ok += 1;
            described.update(Described::read(&data));
        }
    }

    if facs.len() < 2 && sdc_ok == 0 {
        return None;
    }
    // the FAC's QPSK, from the blocks that stood
    let kept: Vec<Complex32> = points.iter().filter(|(f, _)| facs.iter().any(|(g, _)| g == f)).flat_map(|(_, p)| p.iter().copied()).collect();
    let constellation = crate::constellation::measure("qpsk", 2, &kept, &crate::constellation::phases(4, std::f32::consts::FRAC_PI_4));
    let mut services: Vec<Service> = Vec::new();
    for (_, fac) in &facs {
        let p = fac.service;
        if services.iter().any(|s| s.short_id == p.short_id) {
            continue;
        }
        services.push(described.service(&p));
    }
    services.sort_by_key(|s| s.short_id);
    let (audio_services, data_services) = service_counts(first.services).unwrap_or((0, 0));
    Some(Report {
        mode,
        occupancy: first.occupancy,
        bandwidth_hz: BANDWIDTH_HZ[occupancy],
        reference_offset_hz: f_ref + cfo,
        msc: if first.msc_mode == 3 { "16-QAM" } else { "64-QAM" },
        sdc: if sixteen { "16-QAM" } else { "4-QAM" },
        long_interleaving: !first.short_interleaving,
        audio_services,
        data_services,
        services,
        fac_ok: facs.len() as u32,
        fac_total,
        sdc_ok,
        sdc_total,
        constellation,
    })
}

/// The reference frequency, Hz from the middle of `x`: where the three continuous pilots stand out of the spectrum
/// 750, 2250 and 3000 Hz above it, each well over what is around it. With it, how far below and above it the signal
/// reaches, Hz: whether it covers the half channel below the reference, and the channel above the first. The last is how
/// many times the weakest of the pilots is over what is around it.
fn reference(x: &[Complex32]) -> Option<(f64, f64, f64, f32)> {
    const N: usize = 16384;
    if x.len() < 2 * N {
        return None;
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let mut psd = vec![0f32; N];
    let mut buf = vec![Complex32::default(); N];
    for at in (0..=x.len() - N).step_by(N / 2) {
        for ((b, v), w) in buf.iter_mut().zip(&x[at..at + N]).zip(&win) {
            *b = v * *w;
        }
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + N / 2) % N] += v.norm_sqr();
        }
    }
    let df = FS / N as f64;
    // what is around each bin: the mean of ±48 bins, leaving out the 7 in the middle
    let mut sum = vec![0f64; N + 1];
    for (i, &p) in psd.iter().enumerate() {
        sum[i + 1] = sum[i] + p as f64;
    }
    let around = |i: usize| ((sum[i + 49] - sum[i - 48] - sum[i + 4] + sum[i - 3]) / 90.0) as f32;
    let peak = |i: usize| (i - 1..=i + 1).max_by(|&a, &b| psd[a].total_cmp(&psd[b])).unwrap_or(i);
    let offs = TONES.map(|t| (t / df).round() as usize);
    let edge = (1_000.0 / df) as usize;
    // a tone stands out of the data around it by 9 to 13 dB in mode A (and more in the others); three random bins
    // that far over their neighbourhood at exactly these distances are as good as never seen
    let mut best: Option<(f32, usize)> = None;
    for b in edge..N - offs[2] - edge {
        let score = offs.iter().map(|&o| psd[peak(b + o)] / around(b + o).max(1e-30)).fold(f32::MAX, f32::min);
        if score >= 4.0 && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, b));
        }
    }
    let (score, b) = best?;
    // DRM is flat across its channel: where the spectrum keeps the level it has just above the reference, it is there
    let median = |from: f64, to: f64| {
        let i0 = b as isize + (from / df) as isize;
        let i1 = b as isize + (to / df) as isize;
        let mut v: Vec<f32> = (i0.max(0)..i1.min(N as isize)).map(|i| psd[i as usize]).collect();
        if v.is_empty() {
            return 0.0;
        }
        let m = v.len() / 2;
        *v.select_nth_unstable_by(m, f32::total_cmp).1
    };
    let core = median(300.0, 4_200.0);
    let lo = if median(-4_200.0, -300.0) > 0.25 * core { -5_000.0 } else { -300.0 };
    let hi = if median(5_500.0, 14_000.0) > 0.25 * core { 15_000.0 } else { 5_000.0 };
    // each tone's place between bins from the parabola through its peak, and what they say together
    let mut f = 0.0;
    for (&o, t) in offs.iter().zip(TONES) {
        let i = peak(b + o);
        let (l, c, r) = (psd[i - 1].max(1e-30).ln(), psd[i].max(1e-30).ln(), psd[i + 1].max(1e-30).ln());
        let d = if l - 2.0 * c + r < 0.0 { (0.5 * (l - r) / (l - 2.0 * c + r)).clamp(-0.5, 0.5) } else { 0.0 };
        f += (i as f64 + d as f64 - (N / 2) as f64) * df - t;
    }
    Some((f / 3.0, lo, hi, score))
}

/// The robustness mode whose guard interval repeats the end of its symbols best, where its symbols start (in
/// [0, symbol length)), and the frequency error the repetition turns by.
fn mode_and_timing(y: &[Complex32]) -> Option<(Mode, usize, f64)> {
    let mut best: Option<(f32, Mode, usize, f64)> = None;
    for mode in Mode::ALL {
        let sp = mode.spec();
        let (nu, ng) = (sp.nu, sp.ng);
        let n = nu + ng;
        if y.len() < 4 * n {
            continue;
        }
        let m = y.len() - nu;
        let mut c = vec![Complex32::default(); m + 1];
        let mut e = vec![0f32; m + 1];
        for i in 0..m {
            c[i + 1] = c[i] + y[i] * y[i + nu].conj();
            e[i + 1] = e[i] + 0.5 * (y[i].norm_sqr() + y[i + nu].norm_sqr());
        }
        let mut acc = vec![Complex32::default(); n];
        let mut en = vec![0f32; n];
        for i in 0..m - ng {
            acc[i % n] += c[i + ng] - c[i];
            en[i % n] += e[i + ng] - e[i];
        }
        // a steady tone (an AM carrier beside the DRM) repeats at every lag and adds the same to every phase
        let mean = acc.iter().sum::<Complex32>() / n as f32;
        let (at, v) = (0..n).map(|i| (i, (acc[i] - mean).norm() / en[i].max(1e-30))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        let cfo = -((acc[at] - mean).arg() as f64) * FS / (2.0 * std::f64::consts::PI * nu as f64);
        if best.is_none_or(|b| v > b.0) {
            best = Some((v, mode, at, cfo));
        }
    }
    let (v, mode, at, cfo) = best?;
    (v >= 0.2).then_some((mode, at, cfo))
}

/// How far into the guard interval each symbol's FFT begins, of its length: room for a late timing or a drifting
/// clock, made good by turning each carrier back.
const BACK: usize = 8;

/// The carriers of every whole symbol from `start` on, indexed by k mod Nu.
fn symbols(y: &[Complex32], sp: &Spec, start: usize) -> Vec<Vec<Complex32>> {
    let (nu, ng) = (sp.nu, sp.ng);
    let back = ng / BACK;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nu);
    let undo: Vec<Complex32> = (0..nu).map(|i| Complex32::from_polar(1.0, 2.0 * PI * (i * back) as f32 / nu as f32)).collect();
    let mut out = Vec::new();
    let mut at = start + ng - back;
    while at + nu <= y.len() {
        let mut b = y[at..at + nu].to_vec();
        fft.process(&mut b);
        for (v, u) in b.iter_mut().zip(&undo) {
            *v *= u;
        }
        out.push(b);
        at += nu + ng;
    }
    out
}

/// Which of the first symbols begins a frame: where neighbouring time references keep the phase differences they
/// are sent with, over every frame of the capture.
fn frame_start(sp: &Spec, ys: &[Vec<Complex32>]) -> Option<usize> {
    let bin = |k: i32| k.rem_euclid(sp.nu as i32) as usize;
    let pairs: Vec<_> = sp.time.windows(2).filter(|w| w[1].0 - w[0].0 <= 2).map(|w| (w[0], w[1])).collect();
    let mut acc = vec![0f32; sp.symbols];
    let mut count = vec![0f32; sp.symbols];
    for (j, y) in ys.iter().enumerate() {
        let (mut num, mut den) = (0f32, 0f32);
        for &((k1, p1), (k2, p2)) in &pairs {
            let d = y[bin(k1)] * y[bin(k2)].conj();
            num += (d * (turn(p1) * turn(p2).conj()).conj()).re;
            den += d.norm();
        }
        acc[j % sp.symbols] += num / den.max(1e-30);
        count[j % sp.symbols] += 1.0;
    }
    let score: Vec<f32> = acc.iter().zip(&count).map(|(a, c)| a / c.max(1.0)).collect();
    let (at, &v) = score.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let second = score.iter().enumerate().filter(|&(i, _)| i != at).map(|(_, &s)| s).fold(f32::MIN, f32::max);
    (v >= 0.4 && v - second >= 0.2).then_some(at)
}

/// The channel on carriers lo..=hi of every symbol: on the gain references' carriers through time (each comes back
/// every y symbols), then across carriers. `pilot` says which cells are pilots and what they carry.
fn channel(sp: &Spec, ys: &[Vec<Complex32>], s0: usize, (lo, hi): (i32, i32), pilot: &dyn Fn(usize, i32) -> Option<Complex32>) -> Vec<Vec<Complex32>> {
    let bin = |k: i32| k.rem_euclid(sp.nu as i32) as usize;
    let place = |j: usize| (j as i64 - s0 as i64).rem_euclid(sp.symbols as i64) as usize;
    let mut grid: Vec<(i32, Vec<Complex32>)> = Vec::new();
    let mut k = lo + (sp.k0 - lo).rem_euclid(sp.x);
    while k <= hi {
        let n = ((k - sp.k0) / sp.x).rem_euclid(sp.y);
        let pts: Vec<(i32, Complex32)> = (0..ys.len())
            .filter(|&j| place(j) as i32 % sp.y == n)
            .filter_map(|j| pilot(place(j), k).map(|r| (j as i32, ys[j][bin(k)] / r)))
            .collect();
        if !pts.is_empty() {
            grid.push((k, (0..ys.len()).map(|j| between(&pts, j as f32)).collect()));
        }
        k += sp.x;
    }
    if grid.is_empty() {
        return vec![vec![Complex32::default(); (hi - lo + 1) as usize]; ys.len()];
    }
    (0..ys.len())
        .map(|j| {
            let pts: Vec<(i32, Complex32)> = grid.iter().map(|(k, h)| (*k, h[j])).collect();
            (lo..=hi).map(|k| between(&pts, k as f32)).collect()
        })
        .collect()
}

/// Linear interpolation through points sorted by place, the nearest end beyond them.
fn between(pts: &[(i32, Complex32)], at: f32) -> Complex32 {
    let i = pts.partition_point(|p| p.0 as f32 <= at);
    if i == 0 {
        return pts[0].1;
    }
    if i == pts.len() {
        return pts[i - 1].1;
    }
    let ((a, ha), (b, hb)) = (pts[i - 1], pts[i]);
    let t = (at - a as f32) / (b - a) as f32;
    ha * (1.0 - t) + hb * t
}

/// Cells (symbol, carrier) equalised, with how much each is worth (its channel's power, the mean as 1).
fn equalise(ys: &[Vec<Complex32>], h: &[Vec<Complex32>], nu: usize, lo: i32, js: &[(usize, i32)]) -> Vec<(Complex32, f32)> {
    let raw: Vec<(Complex32, f32)> = js
        .iter()
        .map(|&(j, k)| {
            let c = h[j][(k - lo) as usize];
            let y = ys[j][k.rem_euclid(nu as i32) as usize];
            if c.norm_sqr() > 0.0 { (y / c, c.norm_sqr()) } else { (Complex32::default(), 0.0) }
        })
        .collect();
    let mean = raw.iter().map(|c| c.1).sum::<f32>() / raw.len().max(1) as f32;
    raw.into_iter().map(|(z, w)| (z, w / mean.max(1e-30))).collect()
}

pub(crate) fn decode_fac(cells: &[(Complex32, f32)]) -> Option<Fac> {
    let soft: Vec<f32> = cells.iter().flat_map(|&(z, w)| [z.re * w, z.im * w]).collect();
    let v = deinterleave(&soft, 21);
    let d = depuncture(&v, 72, R_3_5, None)?;
    let mut bits = viterbi(&d, 72);
    for (b, p) in bits.iter_mut().zip(prbs(72)) {
        *b ^= p;
    }
    Fac::parse(&bits)
}

/// The FAC block's cells as they were sent.
fn fac_points(fac: &Fac) -> Vec<Complex32> {
    let mut bits = fac.bits();
    for (b, p) in bits.iter_mut().zip(prbs(72)) {
        *b ^= p;
    }
    let y = interleave(&encode(&bits, R_3_5, None), 21);
    y.chunks(2).map(|c| qpsk(c[0], c[1])).collect()
}

/// The data field of an SDC block whose CRC holds.
pub(crate) fn decode_sdc(cells: &[(Complex32, f32)], sixteen: bool) -> Option<Vec<u8>> {
    let n = cells.len();
    if n < 20 {
        return None;
    }
    let total = sdc_bits(n, sixteen);
    let mut bits = if sixteen {
        // level 0 first, where neighbouring points differ; then level 1, knowing level 0's bits
        let f = (2 * n - 12) / 3;
        let r = 2 * n - 12 - 3 * f;
        let k = 10f32.sqrt();
        let axes: Vec<(f32, f32)> = cells.iter().flat_map(|&(z, w)| [(z.re * k, w), (z.im * k, w)]).collect();
        let d2 = |u: f32, p: f32| (u - p) * (u - p);
        let soft0: Vec<f32> = axes.iter().map(|&(u, w)| w * (d2(u, 1.0).min(d2(u, -3.0)) - d2(u, 3.0).min(d2(u, -1.0)))).collect();
        let x0 = viterbi(&depuncture(&deinterleave(&soft0, 13), f, R_1_3, Some(tail(r)))?, f);
        let known = interleave(&encode(&x0, R_1_3, Some(tail(r))), 13);
        let soft1: Vec<f32> = axes
            .iter()
            .zip(&known)
            .map(|(&(u, w), &b0)| {
                let (p0, p1) = if b0 == 0 { (3.0, -1.0) } else { (1.0, -3.0) };
                w * (d2(u, p1) - d2(u, p0))
            })
            .collect();
        let x1 = viterbi(&depuncture(&deinterleave(&soft1, 21), 2 * f, R_2_3, Some(tail(r)))?, 2 * f);
        [x0, x1].concat()
    } else {
        let soft: Vec<f32> = cells.iter().flat_map(|&(z, w)| [z.re * w, z.im * w]).collect();
        viterbi(&depuncture(&deinterleave(&soft, 21), total, R_1_2, Some(tail(0)))?, total)
    };
    for (b, p) in bits.iter_mut().zip(prbs(total)) {
        *b ^= p;
    }
    let m = sdc_bytes(n, sixteen);
    let afs = take(&bits[..4]) as u8;
    let data = bytes(&bits[4..4 + 8 * m]);
    let crc = take(&bits[4 + 8 * m..20 + 8 * m]) as u16;
    (fib_crc(&[&[afs][..], &data].concat()) == crc).then_some(data)
}

// ----------------------------------------------------------------------------------------------------------------
// A transmitter, for the tests and the demo

#[derive(Clone, Default)]
pub struct SynthService {
    pub id: u32,
    pub label: &'static str,
    pub audio: bool,
    pub language: u8,
    pub descriptor: u8,
    /// What it has in the MSC; without it noise takes the place of all services.
    pub stream: Option<Stream>,
}

/// How a service's sound is coded and what it sends: the bytes of each multiplex frame, again and again.
#[derive(Clone)]
pub struct Stream {
    pub(crate) info: AudioInfo,
    /// How many of the bytes have the higher protection.
    pub(crate) strong: usize,
    pub(crate) frames: Vec<Vec<u8>>,
}

#[derive(Clone)]
pub struct Station {
    pub mode: Mode,
    pub occupancy: u8,
    pub msc_16qam: bool,
    pub sdc_16qam: bool,
    pub short_interleaving: bool,
    /// The protection levels of the multiplex's two parts.
    pub protection: (u8, u8),
    pub services: Vec<SynthService>,
}

pub(crate) struct Rng(pub u64);

impl Rng {
    pub(crate) fn bit(&mut self) -> u8 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u8 & 1
    }

    /// 0 to `n` - 1.
    #[cfg(test)]
    pub(crate) fn below(&mut self, n: usize) -> usize {
        self.bit();
        (self.0 >> 20) as usize % n
    }
}

impl Station {
    fn fac(&self, frame: usize) -> Fac {
        let audio = self.services.iter().filter(|s| s.audio).count() as u8;
        let i = frame % self.services.len();
        let s = &self.services[i];
        Fac {
            identity: (frame % 3) as u8,
            occupancy: self.occupancy,
            short_interleaving: self.short_interleaving,
            msc_mode: if self.msc_16qam { 3 } else { 0 },
            sdc_mode: if self.sdc_16qam { 0 } else { 1 },
            services: services_code(audio, self.services.len() as u8 - audio),
            service: ServiceParams {
                id: s.id,
                short_id: i as u8,
                audio_ca: false,
                language: s.language,
                data: !s.audio,
                descriptor: s.descriptor,
                data_ca: false,
            },
        }
    }

    /// Bytes of each service in the two parts of the multiplex.
    fn streams(&self) -> Vec<(usize, usize)> {
        let of = |s: &Stream| (s.strong, s.frames[0].len() - s.strong);
        self.services.iter().map(|s| s.stream.as_ref().map_or((0, 20), of)).collect()
    }

    /// The SDC's data entities, each whole in bytes: the multiplex, a label for every service, how every audio
    /// service is coded.
    fn entities(&self) -> Vec<Vec<u8>> {
        let entity = |kind: u64, first: u64, body: &[u8]| {
            let mut b = Vec::new();
            push_bits(&mut b, body.len() as u64, 7);
            push_bits(&mut b, 0, 1);
            push_bits(&mut b, kind, 4);
            push_bits(&mut b, first, 4);
            for &v in body {
                push_bits(&mut b, v as u64, 8);
            }
            bytes(&b)
        };
        let streams = self.streams().iter().flat_map(|(a, b)| (((a << 12) | b) as u32).to_be_bytes()[1..].to_vec()).collect::<Vec<u8>>();
        let mut out = vec![entity(0, (self.protection.0 << 2 | self.protection.1) as u64, &streams)];
        for (i, s) in self.services.iter().enumerate() {
            out.push(entity(1, (i as u64) << 2, s.label.as_bytes()));
            if s.audio {
                // AAC with SBR, parametric stereo, 24 kHz, when nothing else is known
                let mut v = vec![0b0010_1011, 0];
                if let Some(Stream { info, .. }) = &s.stream {
                    v = vec![info.coding << 6 | (info.sbr as u8) << 5 | info.audio_mode << 3 | info.rate, (info.text as u8) << 7];
                    v.extend(&info.config);
                }
                out.push(entity(9, (i as u64) << 2 | i as u64, &v));
            }
        }
        out
    }

    /// The data field of the SDC in super frame `n`: as many entities as fit, each block going on where the last
    /// stopped, as a broadcaster cycles through what does not fit in one.
    fn sdc_data(&self, len: usize, n: usize) -> Vec<u8> {
        let all: Vec<Vec<u8>> = self.entities().into_iter().filter(|e| e.len() <= len).collect();
        let mut at = 0;
        let mut out = Vec::new();
        for _ in 0..=n {
            out.clear();
            let first = at;
            while out.len() + all[at % all.len()].len() <= len {
                out.extend(&all[at % all.len()]);
                at += 1;
                if at - first == all.len() {
                    break;
                }
            }
        }
        out.resize(len, 0);
        out
    }

    fn sdc_points(&self, super_frame: usize) -> Vec<Complex32> {
        let sp = self.mode.spec();
        let n = sp.sdc_cells(self.occupancy as usize).len();
        let total = sdc_bits(n, self.sdc_16qam);
        let m = sdc_bytes(n, self.sdc_16qam);
        let data = self.sdc_data(m, super_frame);
        let mut u = Vec::with_capacity(total);
        push_bits(&mut u, 0, 4);
        for &v in &data {
            push_bits(&mut u, v as u64, 8);
        }
        push_bits(&mut u, fib_crc(&[&[0u8][..], &data].concat()) as u64, 16);
        u.resize(total, 0);
        for (b, p) in u.iter_mut().zip(prbs(total)) {
            *b ^= p;
        }
        if self.sdc_16qam {
            let f = (2 * n - 12) / 3;
            let r = 2 * n - 12 - 3 * f;
            let y0 = interleave(&encode(&u[..f], R_1_3, Some(tail(r))), 13);
            let y1 = interleave(&encode(&u[f..], R_2_3, Some(tail(r))), 21);
            (0..n).map(|i| qam16(y0[2 * i], y1[2 * i], y0[2 * i + 1], y1[2 * i + 1])).collect()
        } else {
            let y = interleave(&encode(&u, R_1_2, Some(tail(0))), 21);
            y.chunks(2).map(|c| qpsk(c[0], c[1])).collect()
        }
    }

    /// `seconds` of the station at 48 kHz, its reference frequency at 0 Hz, starting `skip` symbols into a super
    /// frame.
    pub fn baseband(&self, seconds: f64, skip: usize, seed: u64) -> Vec<Complex32> {
        let n = (seconds * FS) as usize;
        let mut tx = Transmitter::new(self.clone(), seed);
        for _ in 0..skip {
            tx.symbol();
        }
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let symbol = tx.symbol();
            if symbol.is_empty() {
                break;
            }
            out.extend(symbol);
        }
        out.truncate(n);
        out
    }
}

/// A station that is on the air, symbol after symbol.
pub struct Transmitter {
    station: Station,
    coder: Option<(Msc, Interleaver)>,
    symbols: usize,
    fac: Vec<Complex32>,
    sdc: Vec<Complex32>,
    /// Cells of the MSC up to the end of the super frame, the next one last.
    msc: Vec<Complex32>,
    fac_order: Vec<(usize, i32)>,
    sdc_order: Vec<(usize, i32)>,
    ifft: std::sync::Arc<dyn rustfft::Fft<f32>>,
    rng: Rng,
}

impl Transmitter {
    pub fn new(station: Station, seed: u64) -> Transmitter {
        let sp = station.mode.spec();
        let so = station.occupancy as usize;
        let strong = station.streams().iter().map(|s| s.0).sum();
        let coded = station.services.iter().any(|s| s.stream.is_some());
        let coder = coded.then(|| Msc::new(sp.msc_cells(so) / 3, station.msc_16qam, station.protection, strong)).flatten();
        Transmitter {
            coder: coder.map(|m| (Interleaver::new(m.cells, !station.short_interleaving), m)).map(|(i, m)| (m, i)),
            symbols: 0,
            fac: Vec::new(),
            sdc: Vec::new(),
            msc: Vec::new(),
            fac_order: sp.fac_cells(),
            sdc_order: sp.sdc_cells(so),
            ifft: FftPlanner::<f32>::new().plan_fft_inverse(sp.nu),
            rng: Rng(seed | 1),
            station,
        }
    }

    /// The bits of multiplex frame `n`: part A of every service, then part B of every service.
    fn multiplex(&mut self, n: usize) -> Vec<u8> {
        let mut parts: [Vec<u8>; 2] = [Vec::new(), Vec::new()];
        for (s, (a, b)) in self.station.services.iter().zip(self.station.streams()) {
            let noise: Vec<u8> = (0..a + b).map(|_| (0..8).fold(0, |v, _| v << 1 | self.rng.bit())).collect();
            let frame = s.stream.as_ref().map_or(&noise, |s| &s.frames[n % s.frames.len()]);
            parts[0].extend(&frame[..a]);
            parts[1].extend(&frame[a..]);
        }
        parts.concat().iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect()
    }

    /// The cells of the MSC in super frame `n`.
    fn cells(&mut self, n: usize) -> Vec<Complex32> {
        let mut out = Vec::new();
        for i in 0..3 {
            let bits = self.multiplex(3 * n + i);
            if let Some((msc, interleaver)) = &mut self.coder {
                out.extend(interleaver.push(msc.encode(&bits)));
            }
        }
        // the last cell or two of a super frame carry nothing; noise when nobody sends anything
        let all = self.station.mode.spec().msc_cells(self.station.occupancy as usize);
        let rng = &mut self.rng;
        while out.len() < all {
            out.push(if self.station.msc_16qam {
                qam16(rng.bit(), rng.bit(), rng.bit(), rng.bit())
            } else {
                let mut l = || 7.0 - 2.0 * rng.bit() as f32 - 4.0 * rng.bit() as f32 - 8.0 * rng.bit() as f32;
                Complex32::new(l(), l()) / 42f32.sqrt()
            });
        }
        out.reverse();
        out
    }

    /// The next symbol at 48 kHz with its guard interval; nothing for a channel that the mode doesn't have.
    pub fn symbol(&mut self) -> Vec<Complex32> {
        let sp = self.station.mode.spec();
        let so = self.station.occupancy as usize;
        let Some((lo, hi)) = sp.band[so] else { return Vec::new() };
        let (frame, s) = (self.symbols / sp.symbols, self.symbols % sp.symbols);
        self.symbols += 1;
        if s == 0 {
            self.fac = fac_points(&self.station.fac(frame));
            if frame % 3 == 0 {
                self.sdc = self.station.sdc_points(frame / 3);
                self.msc = self.cells(frame / 3);
            }
        }
        let mut x = vec![Complex32::default(); sp.nu];
        for k in lo..=hi {
            let at = |order: &[(usize, i32)]| order.iter().position(|&c| c == (s, k)).unwrap_or(0);
            x[k.rem_euclid(sp.nu as i32) as usize] = match sp.cell(so, frame % 3, s, k) {
                Cell::Off => continue,
                Cell::Pilot(p) => p,
                Cell::Fac => self.fac[at(&self.fac_order)],
                Cell::Sdc => self.sdc[at(&self.sdc_order)],
                Cell::Msc => self.msc.pop().unwrap_or_default(),
            };
        }
        self.ifft.process(&mut x);
        let scale = 1.0 / (sp.nu as f32).sqrt();
        x[sp.nu - sp.ng..].iter().chain(&x).map(|v| v * scale).collect()
    }
}

/// The demo's station: a made-up broadcaster on short wave with a programme and a data service. It plays `stream`.
pub fn demo(stream: Option<Stream>) -> Station {
    Station {
        mode: Mode::B,
        occupancy: 3,
        msc_16qam: false,
        sdc_16qam: true,
        short_interleaving: false,
        protection: (0, 0),
        services: vec![
            SynthService { id: 0xD0_0001, label: "Demo World", audio: true, language: 5, descriptor: 10, stream },
            SynthService { id: 0xD0_0002, label: "Demo Text", ..Default::default() },
        ],
    }
}

/// `seconds` of the demo station as a cs8 capture at `fs`, its reference frequency `offset_hz` from the centre, in noise.
pub fn synth_capture(fs: f64, offset_hz: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let mut x = vec![Complex32::default(); (fs * seconds) as usize];
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    // noise of 3 steps of the converter, made of sums of coin flips (near enough to Gaussian)
    for v in x.iter_mut() {
        let mut g = || (0..12).map(|_| rng.bit() as f32).sum::<f32>() - 6.0;
        *v = Complex32::new(g(), g()) * 3.0;
    }
    // coded as what the demo plays, of which a capture reads nothing
    let stream = Stream { info: crate::drm_aac::STREAM, strong: 0, frames: vec![vec![0; 850]] };
    add(&mut x, fs, offset_hz, &demo(Some(stream)), 22.0, seed);
    x.iter().flat_map(|v| [v.re.round().clamp(-127.0, 127.0) as i8 as u8, v.im.round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// Adds `station` to `x` (a capture at `fs`), its reference frequency `offset_hz` from the centre, `db` above the
/// capture's power.
pub fn add(x: &mut [Complex32], fs: f64, offset_hz: f64, station: &Station, db: f32, seed: u64) {
    let seconds = x.len() as f64 / fs + 0.1;
    let base = station.baseband(seconds, 7, seed);
    let up = resample_poly(&base, fs.round() as usize, FS as usize);
    let p_x = x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len().max(1) as f32;
    let p_s = up.iter().map(|v| v.norm_sqr()).sum::<f32>() / up.len().max(1) as f32;
    let g = (p_x.max(1e-12) / p_s.max(1e-30) * 10f32.powf(db / 10.0)).sqrt();
    let mut shifted = up;
    Mixer::new(-offset_hz, fs).process(&mut shifted);
    for (v, s) in x.iter_mut().zip(shifted) {
        *v += s * g;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    struct Noise(u64);
    impl Noise {
        fn uniform(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        fn gauss(&mut self) -> f32 {
            ((-2.0 * self.uniform().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.uniform()).cos()) as f32
        }
    }

    /// The air between: an echo, a clock `ppm` fast, a frequency error and noise.
    pub(crate) fn air(x: &[Complex32], cfo: f64, ppm: f64, echo: (usize, f32), snr_db: f32, seed: u64) -> Vec<Complex32> {
        let e: Vec<Complex32> = (0..x.len()).map(|i| x[i] + if i >= echo.0 { x[i - echo.0] * echo.1 } else { Complex32::default() }).collect();
        let r = 1.0 + ppm * 1e-6;
        let n = ((e.len() - 2) as f64 / r) as usize;
        let mut y: Vec<Complex32> = (0..n)
            .map(|i| {
                let t = i as f64 * r;
                let a = t as usize;
                let f = (t - a as f64) as f32;
                e[a] * (1.0 - f) + e[a + 1] * f
            })
            .collect();
        Mixer::new(-cfo, FS).process(&mut y);
        let p = y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len() as f32;
        let sigma = (p / 10f32.powf(snr_db / 10.0) / 2.0).sqrt();
        let mut g = Noise(seed);
        for v in &mut y {
            *v += Complex32::new(g.gauss(), g.gauss()) * sigma;
        }
        y
    }

    pub(crate) fn station(mode: Mode, occupancy: u8, sdc_16qam: bool) -> Station {
        Station {
            mode,
            occupancy,
            msc_16qam: false,
            sdc_16qam,
            short_interleaving: false,
            protection: (0, 1),
            services: vec![
                SynthService { id: 0x4A_1234, label: "Fictive Radio", audio: true, language: 7, descriptor: 3, stream: None },
                SynthService { id: 0x4A_1235, label: "Fictive Data", descriptor: 2, ..Default::default() },
            ],
        }
    }

    #[test]
    fn the_prbs_starts_as_table_26_says() {
        assert_eq!(prbs(16), [0, 0, 0, 0, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 0]);
    }

    #[test]
    fn frames_have_the_cells_the_tables_count() {
        let sdc: [(Mode, [usize; 6]); 4] = [
            (Mode::A, [167, 190, 359, 405, 754, 846]),
            (Mode::B, [130, 150, 282, 322, 588, 662]),
            (Mode::C, [0, 0, 0, 288, 0, 607]),
            (Mode::D, [0, 0, 0, 152, 0, 332]),
        ];
        // table 21: bytes in the SDC's data field, 16-QAM and 4-QAM
        let bytes: [(Mode, [(usize, usize); 6]); 4] = [
            (Mode::A, [(37, 17), (43, 20), (85, 41), (97, 47), (184, 91), (207, 102)]),
            (Mode::B, [(28, 13), (33, 15), (66, 32), (76, 37), (143, 70), (161, 79)]),
            (Mode::C, [(0, 0), (0, 0), (0, 0), (68, 32), (0, 0), (147, 72)]),
            (Mode::D, [(0, 0), (0, 0), (0, 0), (33, 15), (0, 0), (78, 38)]),
        ];
        for ((mode, counts), (_, lens)) in sdc.iter().zip(&bytes) {
            let sp = mode.spec();
            assert_eq!(sp.fac_cells().len(), 65, "{mode:?}");
            for (so, (&n, &(b16, b4))) in counts.iter().zip(lens).enumerate() {
                if sp.band[so].is_none() {
                    continue;
                }
                let cells = sp.sdc_cells(so);
                assert_eq!(cells.len(), n, "{mode:?} occupancy {so}");
                assert_eq!((sdc_bytes(n, true), sdc_bytes(n, false)), (b16, b4), "{mode:?} occupancy {so}");
                // FAC cells never fall on a pilot, whatever the occupancy
                for &(s, k) in &sp.fac_cells() {
                    assert_eq!(sp.cell(so, 1, s, k), Cell::Fac, "{mode:?} {so} {s} {k}");
                }
            }
        }
    }

    #[test]
    fn the_interleaver_is_a_permutation_and_the_code_comes_back() {
        for (n, t) in [(130, 21), (2 * 322, 13), (2 * 846, 21)] {
            let mut p = permutation(n, t);
            assert_eq!(p[0], 0);
            p.sort();
            assert!(p.iter().enumerate().all(|(i, &v)| i == v), "{n}");
        }
        let bits: Vec<u8> = (0..72).map(|i| ((i * 37 + 5) % 7 < 3) as u8).collect();
        let coded = encode(&bits, R_3_5, None);
        assert_eq!(coded.len(), 130);
        let soft: Vec<f32> = coded.iter().map(|&b| 1.0 - 2.0 * b as f32).collect();
        assert_eq!(viterbi(&depuncture(&soft, 72, R_3_5, None).unwrap(), 72), bits);
        for r in 0..12 {
            let coded = encode(&bits, R_2_3, Some(tail(r)));
            assert_eq!(coded.len(), 108 + 12 + r);
            let soft: Vec<f32> = coded.iter().map(|&b| 1.0 - 2.0 * b as f32).collect();
            assert_eq!(viterbi(&depuncture(&soft, 72, R_2_3, Some(tail(r))).unwrap(), 72), bits);
        }
    }

    #[test]
    fn fac_and_sdc_blocks_come_back_without_noise() {
        let st = station(Mode::A, 3, true);
        let fac = st.fac(4);
        let cells: Vec<(Complex32, f32)> = fac_points(&fac).into_iter().map(|z| (z, 1.0)).collect();
        assert_eq!(decode_fac(&cells), Some(fac));
        for sixteen in [false, true] {
            let st = station(Mode::B, 5, sixteen);
            let n = Mode::B.spec().sdc_cells(5).len();
            let cells: Vec<(Complex32, f32)> = st.sdc_points(0).into_iter().map(|z| (z, 1.0)).collect();
            let data = decode_sdc(&cells, sixteen).expect("SDC");
            assert_eq!(data, st.sdc_data(sdc_bytes(n, sixteen), 0));
            let d = Described::read(&data);
            assert_eq!(d.labels[0].as_deref(), Some("Fictive Radio"));
            assert_eq!(d.labels[1].as_deref(), Some("Fictive Data"));
            assert_eq!(d.audio[0].as_ref().and_then(|a| a.codec()), Some("HE-AAC v2"));
        }
    }

    fn check(r: &Report, mode: Mode, occupancy: u8, sdc_16qam: bool) {
        assert_eq!(r.mode, mode);
        assert_eq!(r.occupancy, occupancy);
        assert_eq!(r.sdc, if sdc_16qam { "16-QAM" } else { "4-QAM" });
        assert_eq!((r.audio_services, r.data_services), (1, 1));
        assert!(r.fac_ok >= 2, "{r:?}");
        assert!(r.sdc_ok >= 1, "{r:?}");
        let radio = r.services.iter().find(|s| s.short_id == 0).expect("service 0");
        assert_eq!(radio.id, 0x4A_1234);
        assert_eq!(radio.label.as_deref(), Some("Fictive Radio"));
        assert_eq!(radio.language, Some("de"));
        assert_eq!(radio.codec, Some("HE-AAC v2"));
        assert_eq!(radio.sample_rate, Some(24_000));
        assert!(radio.audio && !radio.scrambled);
    }

    #[test]
    fn reads_every_mode_through_an_echo_drift_and_noise() {
        // mode, occupancy, 16-QAM SDC, symbols into the super frame, where the reference sits, SNR; a narrow
        // channel's SDC holds only part of what the station says, so it takes two super frames
        let cases = [
            (Mode::A, 3, false, 0, -4_000.0, 16.0),
            (Mode::A, 5, true, 31, -9_000.0, 20.0),
            (Mode::B, 0, true, 17, 2_000.0, 14.0),
            (Mode::B, 3, true, 40, -5_000.0, 18.0),
            (Mode::C, 3, false, 5, 1_000.0, 14.0),
            (Mode::C, 5, true, 50, -8_000.0, 20.0),
            (Mode::D, 3, false, 11, 0.0, 14.0),
            (Mode::D, 5, false, 70, -6_000.0, 16.0),
        ];
        for (i, &(mode, so, sixteen, skip, at, snr)) in cases.iter().enumerate() {
            let st = station(mode, so, sixteen);
            let base = st.baseband(2.6, skip, 7 + i as u64);
            let x = air(&base, at + 13.7, 25.0, (24, 0.4), snr, 99 + i as u64);
            let r = read(&x).unwrap_or_else(|| panic!("case {i}: nothing read"));
            check(&r, mode, so, sixteen);
            assert!((r.reference_offset_hz - (at + 13.7)).abs() < 1.0, "case {i}: {}", r.reference_offset_hz);
            let mer = r.constellation.as_ref().map_or(0.0, |c| c.mer_db);
            assert!(mer > snr - 6.0, "case {i}: MER {mer}");
        }
    }

    #[test]
    fn reads_a_capture_at_a_radio_rate() {
        let fs = 912_000.0;
        let mut g = Noise(5);
        let mut x: Vec<Complex32> = (0..(2.6 * fs) as usize).map(|_| Complex32::new(g.gauss(), g.gauss()) * 0.01).collect();
        let st = station(Mode::B, 3, false);
        add(&mut x, fs, -31_000.0, &st, 20.0, 3);
        let r = report(&x, fs, -30_000.0).expect("DRM");
        check(&r, Mode::B, 3, false);
        assert!((r.reference_offset_hz + 31_000.0).abs() < 2.0, "{}", r.reference_offset_hz);
    }

    #[test]
    fn reads_beside_a_stronger_am_station() {
        let st = station(Mode::B, 3, false);
        let base = st.baseband(2.6, 3, 1);
        let p = base.iter().map(|v| v.norm_sqr()).sum::<f32>() / base.len() as f32;
        let mut x = air(&base, -3_000.0, 10.0, (0, 0.0), 25.0, 4);
        // 15 dB stronger, its carrier 9 kHz above the DRM's reference, a tone and its harmonics on it
        let a = (p * 10f32.powf(1.5)).sqrt();
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f32 / FS as f32;
            let audio = 0.4 * (2.0 * PI * 523.0 * t).sin() + 0.2 * (2.0 * PI * 1_046.0 * t).sin() + 0.1 * (2.0 * PI * 3_100.0 * t).sin();
            *v += Complex32::from_polar(a * (1.0 + audio), 2.0 * PI * 6_000.0 * t);
        }
        let r = read(&x).expect("DRM beside AM");
        check(&r, Mode::B, 3, false);
    }

    /// A sweep's target of 250 kHz on the short waves: two AM stations 14 dB over the DRM one, which is at its edge.
    #[test]
    fn finds_the_station_in_a_target_with_others() {
        let fs = 912e3;
        let mut x: Vec<Complex32> = crate::filter::cs8_to_complex(&synth_capture(fs, 82e3, 1.6, 9));
        let p = (x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32).sqrt();
        for (at, seed) in [(-15e3, 3), (-105e3, 4)] {
            let am = crate::filter::cs8_to_complex(&crate::am::synth_station(fs, at, 1.6, true, 0.1, seed));
            let q = (am.iter().map(|v| v.norm_sqr()).sum::<f32>() / am.len() as f32).sqrt();
            for (a, b) in x.iter_mut().zip(am) {
                *a += b * (5.0 * p / q);
            }
        }
        assert!(report(&x, fs, -15e3).is_none());
        let r = find(&x, fs, 0.0, 250e3).expect("DRM");
        assert!((r.reference_offset_hz - 82e3).abs() < 5.0, "{}", r.reference_offset_hz);
        assert!(find(&x, fs, -90e3, 60e3).is_none(), "the AM stations alone");
    }

    #[test]
    fn noise_and_a_carrier_are_not_drm() {
        let mut g = Noise(11);
        let mut x: Vec<Complex32> = (0..(1.5 * FS) as usize).map(|_| Complex32::new(g.gauss(), g.gauss())).collect();
        assert!(read(&x).is_none());
        // an AM station: a carrier and a voice-like hum
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f32 / FS as f32;
            *v += Complex32::from_polar(20.0 * (1.0 + 0.5 * (2.0 * PI * 400.0 * t).sin()), 2.0 * PI * 1_000.0 * t);
        }
        assert!(read(&x).is_none());
    }
}
