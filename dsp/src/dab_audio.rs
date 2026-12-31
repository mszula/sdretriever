//! DAB audio: one station's sub-channel of the Main Service Channel, from the transmission frames to what the
//! browser decodes (WebCodecs): DAB+ access units (HE-AAC with 960-sample frames, ETSI TS 102 563) or MPEG-1/2
//! Layer II frames, plus the dynamic label ("now playing") and pictures (mot.rs) from the programme-associated data.
//! Written from ETSI
//! EN 300 401 V2.1.1: the four CIFs of a mode I frame on symbols 5–76 (clause 14), time de-interleaving over 16
//! CIFs (12), equal and unequal error protection (11.3, tables 8 and 15), the mother code's Viterbi decoder and
//! energy dispersal shared with the FIC (dab.rs); the DAB+ audio super frame: RS(120, 110) across 5 CIFs, the
//! fire code that marks where one starts, the AU table and each AU's CRC (TS 102 563 clause 5); PAD: F-PAD,
//! short and variable X-PAD with contents indicators, dynamic label segments, MSC data groups (EN 300 401 clause 7.4).
//!
//! The streaming `Receiver` follows the frame clock by the null symbol, as `dab::report` does for a capture.

use std::collections::VecDeque;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dab::{
    self, FIC_BITS, FRAME, Fic, K, N, NG, NNULL, NS, PI_TAIL, Service, SynthEnsemble, carriers, encode_step,
    fib_crc, fic_codeword, fic_puncturing, fibs, fine_timing, integer_offset, interleaving, label_text, prbs, prs,
    viterbi,
};
use crate::fm::Mixer;
use crate::mot::{Slide, SlideShow};

/// One CIF: 864 capacity units of 64 bits (mode I: 18 symbols of 3072 bits).
pub const CIF_BITS: usize = 864 * 64;

/// Bit reversal of 0..16: the CIFs a bit is delayed by in time interleaving (12).
const PI16: [usize; 16] = [0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15];

// ---------- sub-channels and their protection ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum Protection {
    /// Equal error protection: set A (8n kb/s) or B (`b`, 32n kb/s); `level` 0..=3 for 1..4.
    Eep { b: bool, level: u8 },
    /// Unequal error protection: the short form's index into table 8.
    Uep { index: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SubChannel {
    pub id: u8,
    /// First capacity unit in the CIF, and how many.
    pub start: u16,
    pub size: u16,
    pub protection: Protection,
}

/// Table 8: (size in CUs, protection level, bit rate in kb/s) of each short-form index.
const UEP_TABLE: [(u16, u8, u16); 64] = [
    (16, 5, 32), (21, 4, 32), (24, 3, 32), (29, 2, 32), (35, 1, 32), (24, 5, 48), (29, 4, 48), (35, 3, 48),
    (42, 2, 48), (52, 1, 48), (29, 5, 56), (35, 4, 56), (42, 3, 56), (52, 2, 56), (32, 5, 64), (42, 4, 64),
    (48, 3, 64), (58, 2, 64), (70, 1, 64), (40, 5, 80), (52, 4, 80), (58, 3, 80), (70, 2, 80), (84, 1, 80),
    (48, 5, 96), (58, 4, 96), (70, 3, 96), (84, 2, 96), (104, 1, 96), (58, 5, 112), (70, 4, 112), (84, 3, 112),
    (104, 2, 112), (64, 5, 128), (84, 4, 128), (96, 3, 128), (116, 2, 128), (140, 1, 128), (80, 5, 160),
    (104, 4, 160), (116, 3, 160), (140, 2, 160), (168, 1, 160), (96, 5, 192), (116, 4, 192), (140, 3, 192),
    (168, 2, 192), (208, 1, 192), (116, 5, 224), (140, 4, 224), (168, 3, 224), (208, 2, 224), (232, 1, 224),
    (128, 5, 256), (168, 4, 256), (192, 3, 256), (232, 2, 256), (280, 1, 256), (160, 5, 320), (208, 4, 320),
    (280, 2, 320), (192, 5, 384), (280, 3, 384), (416, 1, 384),
];

/// Table 15: for (bit rate, level) the four blocks' lengths L1..L4 (in 128 mother-code bits) and their
/// puncturing vectors PI1..PI4. The padding left over is 0, 4 or 8 bits (checked in the tests).
const UEP_PROFILES: [(u16, u8, [u16; 4], [u8; 4]); 64] = [
    (32, 5, [3, 4, 17, 0], [5, 3, 2, 0]),
    (32, 4, [3, 3, 18, 0], [11, 6, 5, 0]),
    (32, 3, [3, 4, 14, 3], [15, 9, 6, 8]),
    (32, 2, [3, 4, 14, 3], [22, 13, 8, 13]),
    (32, 1, [3, 5, 13, 3], [24, 17, 12, 17]),
    (48, 5, [4, 3, 26, 3], [5, 4, 2, 3]),
    (48, 4, [3, 4, 26, 3], [9, 6, 4, 6]),
    (48, 3, [3, 4, 26, 3], [15, 10, 6, 9]),
    (48, 2, [3, 4, 26, 3], [24, 14, 8, 15]),
    (48, 1, [3, 5, 25, 3], [24, 18, 13, 18]),
    (56, 5, [6, 10, 23, 3], [5, 4, 2, 3]),
    (56, 4, [6, 10, 23, 3], [9, 6, 4, 5]),
    (56, 3, [6, 12, 21, 3], [16, 7, 6, 9]),
    (56, 2, [6, 10, 23, 3], [23, 13, 8, 13]),
    (64, 5, [6, 9, 31, 2], [5, 3, 2, 3]),
    (64, 4, [6, 9, 33, 0], [11, 6, 5, 0]),
    (64, 3, [6, 12, 27, 3], [16, 8, 6, 9]),
    (64, 2, [6, 10, 29, 3], [23, 13, 8, 13]),
    (64, 1, [6, 11, 28, 3], [24, 18, 12, 18]),
    (80, 5, [6, 10, 41, 3], [6, 3, 2, 3]),
    (80, 4, [6, 10, 41, 3], [11, 6, 5, 6]),
    (80, 3, [6, 11, 40, 3], [16, 8, 6, 7]),
    (80, 2, [6, 10, 41, 3], [23, 13, 8, 13]),
    (80, 1, [6, 10, 41, 3], [24, 17, 12, 18]),
    (96, 5, [7, 9, 53, 3], [5, 4, 2, 4]),
    (96, 4, [7, 10, 52, 3], [9, 6, 4, 6]),
    (96, 3, [6, 12, 51, 3], [16, 9, 6, 10]),
    (96, 2, [6, 10, 53, 3], [22, 12, 9, 12]),
    (96, 1, [6, 13, 50, 3], [24, 18, 13, 19]),
    (112, 5, [14, 17, 50, 3], [5, 4, 2, 5]),
    (112, 4, [11, 21, 49, 3], [9, 6, 4, 8]),
    (112, 3, [11, 23, 47, 3], [16, 8, 6, 9]),
    (112, 2, [11, 21, 49, 3], [23, 12, 9, 14]),
    (128, 5, [12, 19, 62, 3], [5, 3, 2, 4]),
    (128, 4, [11, 21, 61, 3], [11, 6, 5, 7]),
    (128, 3, [11, 22, 60, 3], [16, 9, 6, 10]),
    (128, 2, [11, 21, 61, 3], [22, 12, 9, 14]),
    (128, 1, [11, 20, 62, 3], [24, 17, 13, 19]),
    (160, 5, [11, 19, 87, 3], [5, 4, 2, 4]),
    (160, 4, [11, 23, 83, 3], [11, 6, 5, 9]),
    (160, 3, [11, 24, 82, 3], [16, 8, 6, 11]),
    (160, 2, [11, 21, 85, 3], [22, 11, 9, 13]),
    (160, 1, [11, 22, 84, 3], [24, 18, 12, 19]),
    (192, 5, [11, 20, 110, 3], [6, 4, 2, 5]),
    (192, 4, [11, 22, 108, 3], [10, 6, 4, 9]),
    (192, 3, [11, 24, 106, 3], [16, 10, 6, 11]),
    (192, 2, [11, 20, 110, 3], [22, 13, 9, 13]),
    (192, 1, [11, 21, 109, 3], [24, 20, 13, 24]),
    (224, 5, [12, 22, 131, 3], [8, 6, 2, 6]),
    (224, 4, [12, 26, 127, 3], [12, 8, 4, 11]),
    (224, 3, [11, 20, 134, 3], [16, 10, 7, 9]),
    (224, 2, [11, 22, 132, 3], [24, 16, 10, 15]),
    (224, 1, [11, 24, 130, 3], [24, 20, 12, 20]),
    (256, 5, [11, 24, 154, 3], [6, 5, 2, 5]),
    (256, 4, [11, 24, 154, 3], [12, 9, 5, 10]),
    (256, 3, [11, 27, 151, 3], [16, 10, 7, 10]),
    (256, 2, [11, 22, 156, 3], [24, 14, 10, 13]),
    (256, 1, [11, 26, 152, 3], [24, 19, 14, 18]),
    (320, 5, [11, 26, 200, 3], [8, 5, 2, 6]),
    (320, 4, [11, 25, 201, 3], [13, 9, 5, 10]),
    (320, 2, [11, 26, 200, 3], [24, 17, 9, 17]),
    (384, 5, [11, 27, 247, 3], [8, 6, 2, 7]),
    (384, 3, [11, 24, 250, 3], [16, 9, 7, 10]),
    (384, 1, [12, 28, 245, 3], [24, 20, 14, 23]),
];

/// Puncturing vector PI_x (x = 1..=24, table 29): 32 bits of which 8 + x are sent. Each of its eight 4-bit groups
/// sends one bit more than the octave's base ("1000", "1100" or "1110") once x reaches its turn; the groups take
/// turns in the order 0, 4, 2, 6, 1, 5, 3, 7.
fn pi_vector(x: u8) -> u32 {
    let octave = ((x - 1) / 8) as usize;
    let up = (x as usize) - 8 * octave;
    let (base, more) = [(0b1000, 0b1100), (0b1100, 0b1110), (0b1110, 0b1111)][octave];
    let order = [0, 4, 2, 6, 1, 5, 3, 7];
    (0..8).fold(0u32, |v, g| v | (if order[..up].contains(&g) { more } else { base }) << (28 - 4 * g))
}

impl SubChannel {
    /// A short-form sub-channel (UEP, table 8).
    pub fn uep(id: u8, start: u16, index: u8) -> SubChannel {
        SubChannel { id, start, size: UEP_TABLE[index as usize & 63].0, protection: Protection::Uep { index } }
    }

    /// The sub-channel `bitrate_kbps` needs at `protection` (EEP), starting at `start`.
    pub fn sized(id: u8, start: u16, bitrate_kbps: u32, protection: Protection) -> Option<SubChannel> {
        let size = match protection {
            Protection::Eep { b: false, level } if bitrate_kbps % 8 == 0 => bitrate_kbps / 8 * [12, 8, 6, 4][level as usize],
            Protection::Eep { b: true, level } if bitrate_kbps % 32 == 0 => bitrate_kbps / 32 * [27, 21, 18, 15][level as usize],
            Protection::Uep { index } => UEP_TABLE[index as usize & 63].0 as u32,
            _ => return None,
        };
        Some(SubChannel { id, start, size: size as u16, protection })
    }

    /// Multiplier n of the EEP size and bit rate.
    fn eep_n(&self) -> Option<(bool, usize, u32)> {
        let Protection::Eep { b, level } = self.protection else { return None };
        let unit = if b { [27, 21, 18, 15] } else { [12, 8, 6, 4] }[level as usize & 3];
        let n = self.size as u32 / unit;
        (n > 0 && n * unit == self.size as u32).then_some((b, level as usize & 3, n))
    }

    pub fn bitrate_kbps(&self) -> Option<u32> {
        match self.protection {
            Protection::Uep { index } => Some(UEP_TABLE[index as usize & 63].2 as u32),
            Protection::Eep { .. } => self.eep_n().map(|(b, _, n)| if b { 32 * n } else { 8 * n }),
        }
    }

    /// The codeword's blocks: (how many 128-bit blocks of the mother code, puncturing vector).
    fn blocks(&self) -> Option<Vec<(u32, u8)>> {
        match self.protection {
            Protection::Uep { index } => {
                let (_, level, rate) = UEP_TABLE[index as usize & 63];
                let (_, _, l, pi) = UEP_PROFILES.iter().find(|p| p.0 == rate && p.1 == level)?;
                Some((0..4).filter(|&i| l[i] > 0).map(|i| (l[i] as u32, pi[i])).collect())
            }
            Protection::Eep { .. } => {
                let (b, level, n) = self.eep_n()?;
                Some(match (b, level) {
                    (false, 0) => vec![(6 * n - 3, 24), (3, 23)],
                    (false, 1) if n == 1 => vec![(5, 13), (1, 12)],
                    (false, 1) => vec![(2 * n - 3, 14), (4 * n + 3, 13)],
                    (false, 2) => vec![(6 * n - 3, 8), (3, 7)],
                    (false, _) => vec![(4 * n - 3, 3), (2 * n + 3, 2)],
                    (true, l) => vec![(24 * n - 3, [10, 6, 4, 2][l]), (3, [9, 5, 3, 1][l])],
                })
            }
        }
    }

    /// Which bits of one logical frame's mother codeword are sent, and how many information bits it carries.
    /// The sent bits (plus padding, UEP only) fill the sub-channel's `size` capacity units.
    pub fn puncturing(&self) -> Option<(Vec<bool>, usize)> {
        let blocks = self.blocks()?;
        let info = 32 * blocks.iter().map(|b| b.0 as usize).sum::<usize>();
        let mut keep = Vec::with_capacity(4 * (info + 6));
        for &(l, x) in &blocks {
            let v = pi_vector(x);
            for _ in 0..4 * l {
                keep.extend((0..32).map(|i| v >> (31 - i) & 1 == 1));
            }
        }
        keep.extend((0..24).map(|i| PI_TAIL >> (23 - i) & 1 == 1));
        let sent = keep.iter().filter(|&&k| k).count();
        (sent <= self.size as usize * 64).then_some((keep, info))
    }
}

// ---------- one sub-channel out of the CIFs ----------

/// Time de-interleaving, depuncturing, Viterbi and energy dispersal for one sub-channel.
pub struct SubDecoder {
    pub sub: SubChannel,
    keep: Vec<bool>,
    info_bits: usize,
    scramble: Vec<u8>,
    hist: VecDeque<Vec<f32>>,
}

impl SubDecoder {
    pub fn new(sub: SubChannel) -> Option<SubDecoder> {
        let (keep, info_bits) = sub.puncturing()?;
        if (sub.start as usize + sub.size as usize) * 64 > CIF_BITS {
            return None;
        }
        Some(SubDecoder { sub, keep, info_bits, scramble: prbs(info_bits), hist: VecDeque::new() })
    }

    /// After a gap: the CIFs held no longer follow on.
    pub fn reset(&mut self) {
        self.hist.clear();
    }

    /// Bytes of one logical frame (24 ms).
    pub fn bytes_per_cif(&self) -> usize {
        self.info_bits / 8
    }

    /// One CIF's soft bits in; the sub-channel's bytes out, of the logical frame 15 CIFs back, once 16 came.
    pub fn push(&mut self, cif: &[f32]) -> Option<Vec<u8>> {
        let (a, n) = (self.sub.start as usize * 64, self.sub.size as usize * 64);
        self.hist.push_back(cif[a..a + n].to_vec());
        if self.hist.len() > 16 {
            self.hist.pop_front();
        }
        if self.hist.len() < 16 {
            return None;
        }
        // bit i of the logical frame r - 15 went out in CIF r - 15 + PI16(i mod 16); hist[0] is CIF r - 15
        let mut mother = vec![0f32; self.keep.len()];
        let mut i = 0;
        for (m, &k) in mother.iter_mut().zip(&self.keep) {
            if k {
                *m = self.hist[PI16[i % 16]][i];
                i += 1;
            }
        }
        let bits = viterbi(&mother, self.info_bits);
        Some(bits.chunks_exact(8).zip(self.scramble.chunks_exact(8)).map(|(c, s)| c.iter().zip(s).fold(0u8, |v, (&b, &p)| v << 1 | (b ^ p))).collect())
    }
}

// ---------- DAB+ audio super frames ----------

/// GF(256) with x^8 + x^4 + x^3 + x^2 + 1, generator 2.
struct Gf {
    exp: [u8; 512],
    log: [u8; 256],
}

impl Gf {
    fn new() -> Gf {
        let (mut exp, mut log) = ([0u8; 512], [0u8; 256]);
        let mut x = 1u16;
        for i in 0..255 {
            exp[i] = x as u8;
            log[x as usize] = i as u8;
            x <<= 1;
            if x & 0x100 != 0 {
                x ^= 0x11D;
            }
        }
        for i in 255..512 {
            exp[i] = exp[i - 255];
        }
        Gf { exp, log }
    }

    fn mul(&self, a: u8, b: u8) -> u8 {
        if a == 0 || b == 0 { 0 } else { self.exp[self.log[a as usize] as usize + self.log[b as usize] as usize] }
    }

    fn div(&self, a: u8, b: u8) -> u8 {
        if a == 0 { 0 } else { self.exp[self.log[a as usize] as usize + 255 - self.log[b as usize] as usize] }
    }

    fn pow(&self, i: usize) -> u8 {
        self.exp[i % 255]
    }
}

const RS_N: usize = 120;
const RS_K: usize = 110;
const RS_T2: usize = RS_N - RS_K;

/// RS(120, 110), shortened from RS(255, 245): generator (x + α^0)…(x + α^9). Byte 0 is the highest power.
struct Rs {
    gf: Gf,
    poly: [u8; RS_T2 + 1],
}

impl Rs {
    fn new() -> Rs {
        let gf = Gf::new();
        let mut poly = [0u8; RS_T2 + 1];
        poly[0] = 1;
        for i in 0..RS_T2 {
            // multiply by (x + α^i); poly[j] is the coefficient of x^j
            let r = gf.pow(i);
            for j in (0..=i + 1).rev() {
                let lower = if j > 0 { poly[j - 1] } else { 0 };
                poly[j] = gf.mul(poly[j], r) ^ lower;
            }
        }
        Rs { gf, poly }
    }

    /// The 10 parity bytes of 110 data bytes.
    fn parity(&self, data: &[u8]) -> [u8; RS_T2] {
        let mut rem = [0u8; RS_T2];
        for &d in data {
            let f = d ^ rem[0];
            rem.copy_within(1.., 0);
            rem[RS_T2 - 1] = 0;
            for j in 0..RS_T2 {
                rem[j] ^= self.gf.mul(f, self.poly[RS_T2 - 1 - j]);
            }
        }
        rem
    }

    /// Corrects up to 5 bytes in place: Some(bytes fixed), None when beyond repair.
    fn correct(&self, cw: &mut [u8; RS_N]) -> Option<usize> {
        let gf = &self.gf;
        let mut s = [0u8; RS_T2];
        for (j, sj) in s.iter_mut().enumerate() {
            let a = gf.pow(j);
            *sj = cw.iter().fold(0u8, |acc, &b| gf.mul(acc, a) ^ b);
        }
        if s.iter().all(|&v| v == 0) {
            return Some(0);
        }
        // Berlekamp–Massey
        let (mut c, mut b) = ([0u8; RS_T2 + 1], [0u8; RS_T2 + 1]);
        c[0] = 1;
        b[0] = 1;
        let (mut l, mut m, mut bb) = (0usize, 1usize, 1u8);
        for n in 0..RS_T2 {
            let d = (1..=l).fold(s[n], |d, i| d ^ gf.mul(c[i], s[n - i]));
            if d == 0 {
                m += 1;
                continue;
            }
            let coef = gf.div(d, bb);
            let t = c;
            for i in 0..=RS_T2 - m {
                c[i + m] ^= gf.mul(coef, b[i]);
            }
            if 2 * l <= n {
                l = n + 1 - l;
                b = t;
                bb = d;
                m = 1;
            } else {
                m += 1;
            }
        }
        if l > RS_T2 / 2 {
            return None;
        }
        // Ω = S·Λ mod x^10
        let mut omega = [0u8; RS_T2];
        for i in 0..RS_T2 {
            for j in 0..=i.min(l) {
                omega[i] ^= gf.mul(c[j], s[i - j]);
            }
        }
        let eval = |p: &[u8], x: u8| p.iter().rev().fold(0u8, |acc, &v| gf.mul(acc, x) ^ v);
        let mut fixed = 0;
        for pos in 0..RS_N {
            // byte `pos` is the coefficient of x^(119 - pos): X = α^(119 - pos)
            let e = RS_N - 1 - pos;
            let xinv = gf.pow(255 - e % 255);
            if eval(&c[..=l], xinv) != 0 {
                continue;
            }
            let dl = (1..=l).step_by(2).fold(0u8, |acc, i| acc ^ gf.mul(c[i], gf.pow((255 - e % 255) * (i - 1))));
            if dl == 0 {
                return None;
            }
            let x = gf.pow(e);
            cw[pos] ^= gf.mul(x, gf.div(eval(&omega, xinv), dl));
            fixed += 1;
        }
        (fixed == l).then_some(fixed)
    }
}

/// CRC of the super frame header (x^16 + x^14 + x^13 + x^12 + x^11 + x^5 + x^3 + x^2 + x + 1, from zero).
fn fire_code(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x782F } else { crc << 1 };
        }
    }
    crc
}

/// What the super frame header says about the HE-AAC stream.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct AacFormat {
    /// 48 kHz output (else 32 kHz).
    pub rate_48k: bool,
    pub sbr: bool,
    pub stereo: bool,
    /// Parametric stereo: a mono core decoded into two channels.
    pub ps: bool,
}

impl AacFormat {
    fn from_header(b: u8) -> AacFormat {
        AacFormat { rate_48k: b & 0x40 != 0, sbr: b & 0x20 != 0, stereo: b & 0x10 != 0, ps: b & 0x08 != 0 }
    }

    fn header(&self) -> u8 {
        (self.rate_48k as u8) << 6 | (self.sbr as u8) << 5 | (self.stereo as u8) << 4 | (self.ps as u8) << 3
    }

    /// Access units in a 120 ms super frame.
    pub fn aus(&self) -> usize {
        match (self.rate_48k, self.sbr) {
            (false, true) => 2,
            (true, true) => 3,
            (false, false) => 4,
            (true, false) => 6,
        }
    }

    /// Where the first AU starts: after the header and the 12-bit starts of the others.
    fn first_au(&self) -> usize {
        match self.aus() {
            2 => 5,
            3 => 6,
            4 => 8,
            _ => 11,
        }
    }

    /// Output sample rate (SBR doubles the core's).
    pub fn sample_rate(&self) -> u32 {
        if self.rate_48k { 48_000 } else { 32_000 }
    }

    pub fn channels(&self) -> u32 {
        if self.stereo || (self.sbr && self.ps) { 2 } else { 1 }
    }

    /// The WebCodecs codec string.
    pub fn codec(&self) -> &'static str {
        match (self.sbr, self.ps) {
            (true, true) => "mp4a.40.29",
            (true, false) => "mp4a.40.5",
            _ => "mp4a.40.2",
        }
    }

    pub fn name(&self) -> &'static str {
        match (self.sbr, self.ps) {
            (true, true) => "HE-AAC v2",
            (true, false) => "HE-AAC",
            _ => "AAC-LC",
        }
    }

    pub fn asc(&self) -> Vec<u8> {
        aac_config(self.sample_rate() >> self.sbr as u32, self.sbr, self.stereo, self.ps)
    }
}

/// AudioSpecificConfig: AAC-LC at the core's rate with 960-sample frames, SBR and PS signalled the backward-compatible
/// way (sync extensions 0x2B7 and 0x548).
pub(crate) fn aac_config(core_hz: u32, sbr: bool, stereo: bool, ps: bool) -> Vec<u8> {
    let index = |hz: u32| match hz {
        48_000 => 3u8,
        32_000 => 5,
        24_000 => 6,
        16_000 => 8,
        _ => 9, // 12 kHz
    };
    let (ci, ch) = (index(core_hz), if stereo { 2u8 } else { 1 });
    let mut a = vec![0b0001_0000 | ci >> 1, (ci & 1) << 7 | ch << 3 | 0b100];
    if sbr {
        a.extend([0x56, 0xE5, 0x80 | index(2 * core_hz) << 3]);
        if ps {
            a[4] |= 0x05;
            a.extend([0x48, 0x80]);
        }
    }
    a
}

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct AudioStats {
    /// Super frames (DAB+) or frames (MP2) that came through, and those lost.
    pub ok: u32,
    pub lost: u32,
    /// Bytes Reed-Solomon put right.
    pub fixed: u32,
}

/// DAB+ access units from the sub-channel's logical frames: super frame sync by the fire code, RS, AU CRCs.
pub struct SuperframeDecoder {
    rs: Rs,
    /// RS codewords per super frame (bit rate / 8).
    s: usize,
    cifs: VecDeque<Vec<u8>>,
    synced: bool,
    misses: u32,
    pub format: Option<AacFormat>,
    pub stats: AudioStats,
}

impl SuperframeDecoder {
    pub fn new(bitrate_kbps: u32) -> SuperframeDecoder {
        SuperframeDecoder { rs: Rs::new(), s: (bitrate_kbps / 8) as usize, cifs: VecDeque::new(), synced: false, misses: 0, format: None, stats: AudioStats::default() }
    }

    pub fn reset(&mut self) {
        self.cifs.clear();
        self.synced = false;
    }

    /// One logical frame's bytes in; the AUs of a super frame out when it is complete (an empty AU: one lost to
    /// a CRC error, so the player can keep time with silence).
    pub fn push(&mut self, cif: Vec<u8>) -> Vec<Vec<u8>> {
        if self.s == 0 || cif.len() != 24 * self.s {
            return Vec::new();
        }
        self.cifs.push_back(cif);
        if self.cifs.len() < 5 {
            return Vec::new();
        }
        let sf: Vec<u8> = self.cifs.iter().flatten().copied().collect();
        match self.decode(sf) {
            Some(aus) => {
                self.cifs.clear();
                self.synced = true;
                self.misses = 0;
                self.stats.ok += 1;
                aus
            }
            None if self.synced && self.misses < 3 => {
                // keep the phase through a few bad ones: silence for the super frame
                self.cifs.clear();
                self.misses += 1;
                self.stats.lost += 1;
                vec![Vec::new(); self.format.map_or(0, |f| f.aus())]
            }
            None => {
                if self.synced {
                    self.stats.lost += 1;
                }
                self.synced = false;
                self.cifs.pop_front();
                Vec::new()
            }
        }
    }

    fn decode(&mut self, mut sf: Vec<u8>) -> Option<Vec<Vec<u8>>> {
        let s = self.s;
        let mut fixed = 0;
        for k in 0..s {
            let mut cw = [0u8; RS_N];
            for (j, v) in cw.iter_mut().enumerate() {
                *v = sf[k + s * j];
            }
            if let Some(n) = self.rs.correct(&mut cw) {
                fixed += n;
                for (j, &v) in cw.iter().enumerate().take(RS_K) {
                    sf[k + s * j] = v;
                }
            }
        }
        // an all-zero start would pass the fire code
        if (sf[3] == 0 && sf[4] == 0) || fire_code(&sf[2..11]) != u16::from_be_bytes([sf[0], sf[1]]) {
            return None;
        }
        self.stats.fixed += fixed as u32;
        let f = AacFormat::from_header(sf[2]);
        let n = f.aus();
        let mut starts = vec![f.first_au()];
        for i in 1..n {
            // 12-bit starts packed from byte 3
            let bit = 24 + 12 * (i - 1);
            let (b, o) = (bit / 8, bit % 8);
            let v = ((sf[b] as u16) << 8 | sf[b + 1] as u16) >> (4 - o) & 0xFFF;
            starts.push(v as usize);
        }
        starts.push(RS_K * s);
        if starts.windows(2).any(|w| w[0] + 2 >= w[1]) {
            return None;
        }
        self.format = Some(f);
        Some(
            starts
                .windows(2)
                .map(|w| {
                    let au = &sf[w[0]..w[1]];
                    let (data, crc) = au.split_at(au.len() - 2);
                    if fib_crc(data) == u16::from_be_bytes([crc[0], crc[1]]) { data.to_vec() } else { Vec::new() }
                })
                .collect(),
        )
    }
}

// ---------- MPEG Layer II ----------

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Mp2Format {
    pub sample_rate: u32,
    pub channels: u32,
    pub bitrate_kbps: u32,
}

/// Length and format of the Layer II frame whose header starts `b`.
pub(crate) fn mp2_header(b: &[u8]) -> Option<(usize, Mp2Format)> {
    if b.len() < 4 || b[0] != 0xFF || b[1] & 0xF6 != 0xF4 {
        return None; // not a Layer II sync (MPEG-1 0xFFFC/D, MPEG-2 half rate 0xFFF4/5)
    }
    let mpeg1 = b[1] & 0x08 != 0;
    let (bi, si) = ((b[2] >> 4) as usize, (b[2] >> 2 & 3) as usize);
    if bi == 0 || bi == 15 || si == 3 {
        return None;
    }
    let rates: [u32; 15] = if mpeg1 {
        [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384]
    } else {
        [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160]
    };
    let sr = if mpeg1 { [44_100, 48_000, 32_000][si] } else { [22_050, 24_000, 16_000][si] };
    let br = rates[bi];
    let len = (144_000 * br / sr) as usize + (b[2] >> 1 & 1) as usize;
    let channels = if b[3] >> 6 == 3 { 1 } else { 2 };
    Some((len, Mp2Format { sample_rate: sr, channels, bitrate_kbps: br }))
}

/// Layer II frames out of the sub-channel's bytes (one frame per CIF at 48 kHz, one per two at 24 kHz).
pub struct Mp2Framer {
    buf: Vec<u8>,
    pub format: Option<Mp2Format>,
    pub stats: AudioStats,
}

impl Mp2Framer {
    pub fn new() -> Mp2Framer {
        Mp2Framer { buf: Vec::new(), format: None, stats: AudioStats::default() }
    }

    pub fn reset(&mut self) {
        self.buf.clear();
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut i = 0;
        while i + 4 <= self.buf.len() {
            let Some((len, f)) = mp2_header(&self.buf[i..]) else {
                i += 1;
                continue;
            };
            if i + len > self.buf.len() {
                break;
            }
            // a new format, or the first frame: a sync pattern may sit in the audio, so wait for the next header
            if self.format != Some(f) {
                if self.buf.len() < i + len + 4 {
                    break;
                }
                if mp2_header(&self.buf[i + len..]).map(|h| h.1) != Some(f) {
                    i += 1;
                    continue;
                }
            }
            if i > 0 && self.format.is_some() {
                self.stats.lost += 1;
            }
            self.format = Some(f);
            self.stats.ok += 1;
            out.push(self.buf[i..i + len].to_vec());
            self.buf.drain(..i + len);
            i = 0;
        }
        if i > 0 {
            self.buf.drain(..i);
        }
        out
    }
}

impl Default for Mp2Framer {
    fn default() -> Self {
        Self::new()
    }
}

/// The PAD of an MP2 frame: (X-PAD in transmission order, F-PAD). ScF-CRC sits between them: 4 bytes at 48 kHz
/// from 56 kb/s a channel up, else 2.
pub fn mp2_pad<'a>(frame: &'a [u8], f: &Mp2Format) -> Option<(&'a [u8], [u8; 2])> {
    let scf = if f.sample_rate == 48_000 && f.bitrate_kbps / f.channels >= 56 { 4 } else { 2 };
    let n = frame.len();
    (n > scf + 6).then(|| (&frame[4..n - 2 - scf], [frame[n - 2], frame[n - 1]]))
}

/// The PAD of a DAB+ AU: a data stream element first in the AU, X-PAD then F-PAD.
pub fn aac_pad(au: &[u8]) -> Option<(&[u8], [u8; 2])> {
    if au.len() < 3 || au[0] >> 5 != 4 {
        return None;
    }
    let (mut at, mut len) = (2usize, au[1] as usize);
    if len == 255 {
        len += au[2] as usize;
        at = 3;
    }
    (len >= 2 && at + len <= au.len()).then(|| (&au[at..at + len - 2], [au[at + len - 2], au[at + len - 1]]))
}

// ---------- PAD: the dynamic label, and pictures ----------

/// Sizes of a variable X-PAD sub-field by its contents indicator's length code.
const XPAD_LENS: [usize; 8] = [4, 6, 8, 12, 16, 24, 32, 48];

#[derive(Default)]
pub struct PadDecoder {
    /// The application and size of the last sub-field, for X-PAD without contents indicators.
    last: Option<(u8, usize)>,
    /// The dynamic label data group being put together.
    group: Option<Vec<u8>>,
    toggle: Option<u8>,
    charset: u8,
    segments: [Option<Vec<u8>>; 8],
    last_segment: Option<usize>,
    /// The complete dynamic label, once one came.
    pub label: Option<String>,
    /// A data group length indicator being put together, and the length it told: of the next group to start.
    length: Vec<u8>,
    told: Option<usize>,
    /// MSC data groups being put together: the application type of their start (the next one continues it), and their
    /// length. One application may interrupt another.
    groups: Vec<(u8, usize, Vec<u8>)>,
    pub slides: SlideShow,
}

/// MSC data groups under way at once.
const PAD_GROUPS: usize = 4;

impl PadDecoder {
    /// One frame's PAD. `xpad`: the X-PAD bytes in the order they sit in the frame (the first byte last);
    /// `exact`: whether `xpad` is the X-PAD's whole length (DAB+) or may hold audio before it (MP2).
    pub fn push(&mut self, xpad: &[u8], exact: bool, fpad: [u8; 2]) {
        let x: Vec<u8> = xpad.iter().rev().copied().collect();
        if fpad[0] >> 6 != 0 {
            return;
        }
        let ci_flag = fpad[1] & 0x02 != 0;
        let mut fields: Vec<(u8, usize)> = Vec::new();
        let mut at = 0;
        match (fpad[0] >> 4 & 3, ci_flag) {
            (1, true) => {
                // short X-PAD: one indicator byte and three bytes of data
                if x.is_empty() {
                    return;
                }
                at = 1;
                if x[0] & 0x1F != 0 {
                    fields.push((x[0] & 0x1F, 3));
                }
            }
            (1, false) => fields.extend(self.last.map(|(app, _)| (app, 4))),
            (2, true) => {
                for i in 0..4 {
                    let Some(&c) = x.get(i) else { return };
                    at += 1;
                    if c & 0x1F == 0 {
                        break; // end marker
                    }
                    fields.push((c & 0x1F, XPAD_LENS[(c >> 5) as usize]));
                }
            }
            (2, false) => {
                // continuation of the last application: all of it when the length is known, else its sub-field size
                if let Some((app, len)) = self.last {
                    fields.push((app, if exact { x.len() } else { len }));
                }
            }
            _ => {
                self.last = None;
                return;
            }
        }
        for (app, len) in fields {
            let end = (at + len).min(x.len());
            if at >= end {
                break;
            }
            let data = x[at..end].to_vec();
            at = end;
            // X-PAD without indicators continues the last application: after a start, its continuation
            let starts = app == 2 || app > 3 && self.told.is_some() && self.groups.iter().all(|g| g.0 + 1 != app);
            self.last = Some((if starts { app + 1 } else { app }, len));
            match app {
                1 => {
                    if ci_flag {
                        self.length.clear();
                    }
                    self.length.extend(data);
                    self.length_done();
                }
                2 => {
                    self.group = Some(data);
                    self.group_done();
                }
                3 => {
                    if let Some(g) = &mut self.group {
                        g.extend(data);
                        self.group_done();
                    }
                }
                _ => {
                    if starts {
                        self.groups.retain(|g| g.0 != app);
                        if self.groups.len() == PAD_GROUPS {
                            self.groups.remove(0);
                        }
                        self.groups.push((app, self.told.take().unwrap(), Vec::new()));
                    }
                    let Some(i) = self.groups.iter().position(|g| g.0 == app - !starts as u8) else { continue };
                    let g = &mut self.groups[i];
                    g.2.extend(data);
                    if g.2.len() >= g.1 {
                        let (app, need, g) = self.groups.remove(i);
                        self.slides.push(app, &g[..need]);
                    }
                }
            }
        }
    }

    /// Takes in the data group length indicator once all of it came.
    fn length_done(&mut self) {
        let Some(&[a, b, c, d]) = self.length.first_chunk() else { return };
        self.length.clear();
        if fib_crc(&[a, b]) == u16::from_be_bytes([c, d]) {
            self.told = Some((u16::from_be_bytes([a, b]) & 0x3FFF) as usize);
        }
    }

    /// Takes in the data group once all of it came (prefix, characters, CRC).
    fn group_done(&mut self) {
        let Some(g) = &self.group else { return };
        if g.len() < 2 {
            return;
        }
        let field = if g[0] & 0x10 != 0 {
            match g[0] & 0x0F {
                1 => 0,                           // remove label
                2 => (g[1] & 0x0F) as usize + 1, // DL Plus
                _ => {
                    self.group = None;
                    return;
                }
            }
        } else {
            (g[0] & 0x0F) as usize + 1
        };
        let need = 2 + field + 2;
        if g.len() < need {
            return;
        }
        let g = self.group.take().unwrap();
        if fib_crc(&g[..need - 2]) != u16::from_be_bytes([g[need - 2], g[need - 1]]) {
            return;
        }
        if g[0] & 0x10 != 0 {
            if g[0] & 0x0F == 1 {
                self.label = Some(String::new());
                self.toggle = None;
            }
            return;
        }
        let toggle = g[0] >> 7;
        let (first, last) = (g[0] & 0x40 != 0, g[0] & 0x20 != 0);
        let seg = if first { 0 } else { (g[1] >> 4 & 7) as usize };
        if self.toggle != Some(toggle) {
            self.toggle = Some(toggle);
            self.segments = Default::default();
            self.last_segment = None;
        }
        if first {
            self.charset = g[1] >> 4;
        }
        self.segments[seg] = Some(g[2..2 + field].to_vec());
        if last {
            self.last_segment = Some(seg);
        }
        if let Some(n) = self.last_segment
            && self.segments[..=n].iter().all(|s| s.is_some())
        {
            let bytes: Vec<u8> = self.segments[..=n].iter().flatten().flatten().copied().collect();
            self.label = Some(label_text(self.charset, &bytes));
        }
    }
}

// ---------- the streaming receiver ----------

/// What is playing, for the browser's decoder.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Codec {
    /// "aac" or "mp2".
    pub kind: &'static str,
    /// WebCodecs codec string.
    pub codec: &'static str,
    pub name: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// AudioSpecificConfig (AAC only).
    pub description: Vec<u8>,
    /// Samples a frame gives at `sample_rate`, for silence in place of a lost one.
    pub frame_samples: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub synced: bool,
    pub frames: u64,
    /// Share of good FIBs over the last frames.
    pub fic_quality: f32,
    pub freq_offset_hz: f64,
    pub null_db: f32,
    pub ensemble_id: Option<String>,
    pub ensemble: Option<String>,
    pub ensemble_short: Option<String>,
    pub services: Vec<Service>,
    pub ews: bool,
    pub warnings: Vec<crate::dab_warnings::Warning>,
    /// The station asked for, and whether its sub-channel is found and being decoded.
    pub sid: Option<String>,
    pub decoding: bool,
    pub codec: Option<Codec>,
    pub audio: AudioStats,
    /// Dynamic label: what is on now, as the station puts it.
    pub label: Option<String>,
}

enum Audio {
    Aac(SuperframeDecoder),
    Mp2(Mp2Framer),
}

/// A DAB ensemble as a stream: frames found by their null symbol, the FIC read all the time, and one station's
/// audio decoded to encoded frames.
pub struct Receiver {
    fs_ok: bool,
    mixer: Mixer,
    buf: Vec<Complex32>,
    fft: Arc<dyn rustfft::Fft<f32>>,
    prs_ref: Vec<Complex32>,
    inter: Vec<i32>,
    fic_keep: Vec<bool>,
    fic_scramble: Vec<u8>,
    fic: Fic,
    /// Expected start of the next null symbol in `buf`.
    sync: Option<usize>,
    misses: u32,
    /// Whole-carrier offset once found (searched near it afterwards).
    shift: Option<i32>,
    /// The last frame was decoded and the next one follows it.
    follows: bool,
    frames: u64,
    fib_window: VecDeque<(u32, u32)>,
    freq_offset_hz: f64,
    null_db: f32,
    want: Option<u32>,
    sub: Option<SubDecoder>,
    audio: Option<Audio>,
    pad: PadDecoder,
    out: Vec<Vec<u8>>,
}

impl Receiver {
    /// `fs` must be 2.048 MS/s; `offset_hz`: the ensemble's centre minus the tuned frequency.
    pub fn new(fs: f64, offset_hz: f64) -> Receiver {
        Receiver {
            fs_ok: (fs - dab::FS).abs() < 1.0,
            mixer: Mixer::new(offset_hz, dab::FS),
            buf: Vec::new(),
            fft: rustfft::FftPlanner::<f32>::new().plan_fft_forward(N),
            prs_ref: (-768..=768).map(prs).collect(),
            inter: interleaving(),
            fic_keep: fic_puncturing(),
            fic_scramble: prbs(768),
            fic: Fic::default(),
            sync: None,
            misses: 0,
            shift: None,
            follows: false,
            frames: 0,
            fib_window: VecDeque::new(),
            freq_offset_hz: 0.0,
            null_db: 0.0,
            want: None,
            sub: None,
            audio: None,
            pad: PadDecoder::default(),
            out: Vec::new(),
        }
    }

    /// The station to play, by its SId (hex, as in the report); None stops decoding audio.
    pub fn select(&mut self, sid: Option<&str>) {
        let sid = sid.and_then(|s| u32::from_str_radix(s, 16).ok());
        if sid != self.want {
            self.want = sid;
            self.sub = None;
            self.audio = None;
            self.pad = PadDecoder::default();
        }
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        if !self.fs_ok {
            return;
        }
        let at = self.buf.len();
        self.buf.extend_from_slice(iq);
        self.mixer.process(&mut self.buf[at..]);
        loop {
            match self.sync {
                None => {
                    if !self.acquire() {
                        break;
                    }
                }
                Some(at) => {
                    if self.buf.len() < at + 64 + NNULL + 78 * NS + 128 {
                        break;
                    }
                    self.frame(at);
                }
            }
        }
    }

    /// Encoded audio frames since the last call (an empty one: lost, play silence for it).
    pub fn take_frames(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.out)
    }

    /// The station's pictures since the last call.
    pub fn take_slides(&mut self) -> Vec<Slide> {
        self.pad.slides.take()
    }

    pub fn status(&self) -> Status {
        let (n, ok) = self.fib_window.iter().fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        let codec = match &self.audio {
            Some(Audio::Aac(d)) => d.format.map(|f| Codec {
                kind: "aac",
                codec: f.codec(),
                name: f.name().to_string(),
                sample_rate: f.sample_rate(),
                channels: f.channels(),
                description: f.asc(),
                frame_samples: if f.sbr { 1920 } else { 960 },
            }),
            Some(Audio::Mp2(m)) => m.format.map(|f| Codec {
                kind: "mp2",
                codec: "mp3",
                name: "MPEG Layer II".to_string(),
                sample_rate: f.sample_rate,
                channels: f.channels,
                description: Vec::new(),
                frame_samples: 1152,
            }),
            None => None,
        };
        let audio = match &self.audio {
            Some(Audio::Aac(d)) => d.stats,
            Some(Audio::Mp2(m)) => m.stats,
            None => AudioStats::default(),
        };
        let (ensemble, ensemble_short) = self.fic.ensemble.clone().map_or((None, None), |(l, s)| (Some(l), s));
        Status {
            synced: self.sync.is_some(),
            frames: self.frames,
            fic_quality: if n > 0 { ok as f32 / n as f32 } else { 0.0 },
            freq_offset_hz: self.freq_offset_hz,
            null_db: self.null_db,
            ensemble_id: self.fic.ensemble_id.map(|e| format!("{e:04X}")),
            ensemble,
            ensemble_short,
            services: self.fic.service_list(),
            ews: self.fic.warnings.ews,
            warnings: self.fic.warnings.settled(),
            sid: self.want.map(|s| if s > 0xFFFF { format!("{s:08X}") } else { format!("{s:04X}") }),
            decoding: self.sub.is_some(),
            codec,
            audio,
            label: self.pad.label.clone(),
        }
    }

    /// Mean power over a null symbol's length from `i`, and the power around it (two symbols each side).
    fn dip(&self, i: usize) -> (f64, f64) {
        let p = |a: usize, b: usize| self.buf[a..b].iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / (b - a) as f64;
        let win = p(i, i + NNULL);
        let before = if i >= 2 * NS { p(i - 2 * NS, i) } else { f64::INFINITY };
        let after = p(i + NNULL, i + NNULL + 2 * NS);
        (win, before.min(after))
    }

    /// The position of least power over a null's length in `lo..=hi` (a running sum, one pass).
    fn quietest(&self, lo: usize, hi: usize) -> usize {
        let pw = |i: usize| self.buf[i].norm_sqr() as f64;
        let mut sum: f64 = (lo..lo + NNULL).map(pw).sum();
        let (mut best, mut at) = (sum, lo);
        for i in lo + 1..=hi {
            sum += pw(i + NNULL - 1) - pw(i - 1);
            if sum < best {
                best = sum;
                at = i;
            }
        }
        at
    }

    /// Looks for a null symbol over one frame's length; false when more samples are needed first.
    fn acquire(&mut self) -> bool {
        if self.buf.len() < 2 * NS + FRAME + NNULL + 2 * NS {
            return false;
        }
        let at = self.quietest(2 * NS, 2 * NS + FRAME);
        let (win, around) = self.dip(at);
        if win < 0.25 * around {
            self.sync = Some(at);
            self.misses = 0;
        } else {
            self.buf.drain(..FRAME);
            self.follows = false;
        }
        true
    }

    fn frame(&mut self, at: usize) {
        let null = self.quietest(at.saturating_sub(64).max(2 * NS), at + 64);
        let (win, around) = self.dip(null);
        if win > 0.25 * around {
            self.misses += 1;
            if self.misses >= 4 {
                // lost: start looking again from here
                self.sync = None;
                self.shift = None;
                self.follows = false;
                self.buf.drain(..null.saturating_sub(2 * NS));
                return;
            }
        } else {
            self.misses = 0;
            self.null_db = (-10.0 * (win / around.max(1e-30)).max(1e-6).log10()) as f32;
        }
        let (dt, frac) = fine_timing(&self.buf, null);
        let start = (null as isize + dt).max(0) as usize + NNULL;
        let raw = &self.buf[start..start + 76 * NS];
        // whole carriers from the phase reference symbol, the fractional offset out
        let mut seg = raw.to_vec();
        Mixer::new(frac, dab::FS).process(&mut seg);
        let prs_rx = carriers(&seg, 0, self.fft.as_ref());
        let shift = match self.shift {
            Some(s) => near_offset(&prs_rx, &self.prs_ref, s),
            None => integer_offset(&prs_rx, &self.prs_ref),
        };
        self.shift = Some(shift);
        self.freq_offset_hz = frac + shift as f64 * 1000.0;
        let mut seg = raw.to_vec();
        Mixer::new(self.freq_offset_hz, dab::FS).process(&mut seg);
        // soft bits of symbols 2..=76: bit n the real part of QPSK symbol n, bit n + K its imaginary part
        let mut prev = carriers(&seg, 0, self.fft.as_ref());
        let mut soft = Vec::with_capacity(75 * 2 * K);
        for l in 1..76 {
            let cur = carriers(&seg, l * NS, self.fft.as_ref());
            let d: Vec<Complex32> = self.inter.iter().map(|&k| cur[(k + 768) as usize] * prev[(k + 768) as usize].conj()).collect();
            let scale = d.iter().map(|v| v.norm()).sum::<f32>() / K as f32;
            let s = 1.0 / scale.max(1e-12);
            soft.extend(d.iter().map(|v| (v.re * s).clamp(-2.0, 2.0)));
            soft.extend(d.iter().map(|v| (v.im * s).clamp(-2.0, 2.0)));
            prev = cur;
        }
        let (fic, msc) = soft.split_at(3 * 2 * K);
        let (mut n, mut ok) = (0, 0);
        for cw in fic.chunks_exact(FIC_BITS) {
            let r = self.fic.codeword(cw, &self.fic_keep, &self.fic_scramble);
            n += r.0;
            ok += r.1;
        }
        self.fib_window.push_back((n, ok));
        if self.fib_window.len() > 10 {
            self.fib_window.pop_front();
        }
        self.frames += 1;
        self.start_audio();
        if !self.follows {
            if let Some(s) = &mut self.sub {
                s.reset();
            }
            match &mut self.audio {
                Some(Audio::Aac(d)) => d.reset(),
                Some(Audio::Mp2(m)) => m.reset(),
                None => {}
            }
        }
        self.follows = true;
        for cif in msc.chunks_exact(CIF_BITS) {
            self.cif(cif);
        }
        // the next frame: a frame on from this null; keep two symbols before it for the dip test
        let next = null + FRAME;
        let drop = next.saturating_sub(64 + 2 * NS);
        self.buf.drain(..drop);
        self.sync = Some(next - drop);
    }

    /// Sets up the wanted station's sub-channel once the FIC has described it.
    fn start_audio(&mut self) {
        let Some(sid) = self.want else { return };
        if self.sub.is_some() {
            return;
        }
        let Some(svc) = self.fic.services.get(&sid) else { return };
        let (Some(id), Some(kind)) = (svc.subchannel, svc.kind.clone()) else { return };
        let Some(&sub) = self.fic.subchannels.get(&id) else { return };
        let Some(dec) = SubDecoder::new(sub) else { return };
        let audio = match kind.as_str() {
            "dab+" => Audio::Aac(SuperframeDecoder::new(sub.bitrate_kbps().unwrap_or(0))),
            "dab" => Audio::Mp2(Mp2Framer::new()),
            _ => return,
        };
        self.sub = Some(dec);
        self.audio = Some(audio);
        self.follows = false;
    }

    fn cif(&mut self, cif: &[f32]) {
        let (Some(sub), Some(audio)) = (&mut self.sub, &mut self.audio) else { return };
        let Some(bytes) = sub.push(cif) else { return };
        let frames = match audio {
            Audio::Aac(d) => d.push(bytes),
            Audio::Mp2(m) => m.push(&bytes),
        };
        for f in frames {
            match audio {
                Audio::Aac(_) => {
                    if let Some((x, fpad)) = aac_pad(&f) {
                        self.pad.push(x, true, fpad);
                    }
                }
                Audio::Mp2(m) => {
                    if let Some(fmt) = m.format
                        && let Some((x, fpad)) = mp2_pad(&f, &fmt)
                    {
                        self.pad.push(x, false, fpad);
                    }
                }
            }
            self.out.push(f);
        }
    }
}

/// Whole-carrier offset searched only next to the last one (the oscillators drift slowly).
fn near_offset(prs_rx: &[Complex32], prs_ref: &[Complex32], last: i32) -> i32 {
    let score = |s: i32| -> f32 {
        let mut acc = Complex32::new(0.0, 0.0);
        for k in -760i32..760 {
            let (a, b) = (k + s, k + 1 + s);
            if a.abs() > 768 || b.abs() > 768 || k == 0 || k + 1 == 0 {
                continue;
            }
            let rx = prs_rx[(a + 768) as usize] * prs_rx[(b + 768) as usize].conj();
            let rf = prs_ref[(k + 768) as usize] * prs_ref[(k + 1 + 768) as usize].conj();
            acc += rx * rf.conj();
        }
        acc.norm()
    };
    (last - 2..=last + 2).max_by(|&a, &b| score(a).total_cmp(&score(b))).unwrap_or(last)
}

// ---------- transmitter (tests and the demo) ----------

/// The bytes of one sub-channel, a logical frame (24 ms) at a time.
pub trait CifSource {
    fn next_cif(&mut self) -> Vec<u8>;
}

/// Random bytes: a sub-channel nobody listens to.
pub struct RandomSource {
    n: usize,
    st: u64,
}

impl RandomSource {
    pub fn new(bytes: usize, seed: u64) -> RandomSource {
        RandomSource { n: bytes, st: seed | 1 }
    }
}

impl CifSource for RandomSource {
    fn next_cif(&mut self) -> Vec<u8> {
        (0..self.n)
            .map(|_| {
                self.st ^= self.st << 13;
                self.st ^= self.st >> 7;
                self.st ^= self.st << 17;
                (self.st >> 32) as u8
            })
            .collect()
    }
}

/// Fixed frames in turn, one a logical frame (MPEG Layer II at 48 kHz: 3 × bit rate bytes each).
pub struct FrameSource {
    frames: Vec<Vec<u8>>,
    at: usize,
}

impl FrameSource {
    pub fn new(frames: Vec<Vec<u8>>) -> FrameSource {
        FrameSource { frames, at: 0 }
    }
}

impl CifSource for FrameSource {
    fn next_cif(&mut self) -> Vec<u8> {
        let f = self.frames[self.at % self.frames.len()].clone();
        self.at += 1;
        f
    }
}

/// Access units for DAB+ super frames.
pub trait AuSource {
    /// The next access unit, at most `room` bytes.
    fn next_au(&mut self, room: usize) -> Vec<u8>;
    /// `au` made exactly `len` bytes long with filler a decoder skips (the last AU fills the super frame).
    fn pad(&mut self, au: Vec<u8>, len: usize) -> Vec<u8>;
}

/// DAB+ super frames: header, AU table, AU CRCs, fire code and RS parity, cut into five logical frames.
pub struct SuperframeSource {
    rs: Rs,
    s: usize,
    format: AacFormat,
    aus: Box<dyn AuSource>,
    queue: VecDeque<Vec<u8>>,
}

impl SuperframeSource {
    pub fn new(bitrate_kbps: u32, format: AacFormat, aus: Box<dyn AuSource>) -> SuperframeSource {
        SuperframeSource { rs: Rs::new(), s: (bitrate_kbps / 8) as usize, format, aus, queue: VecDeque::new() }
    }

    fn superframe(&mut self) -> Vec<u8> {
        let (s, n, first) = (self.s, self.format.aus(), self.format.first_au());
        let mut room = RS_K * s - first;
        let mut aus = Vec::with_capacity(n);
        for i in 0..n {
            // leave the AUs still to come a few bytes each
            let reserve = (n - 1 - i) * 12;
            let au = self.aus.next_au(room.saturating_sub(reserve + 2));
            room -= au.len() + 2;
            aus.push(au);
        }
        let last = aus.pop().unwrap_or_default();
        let len = last.len() + room;
        aus.push(self.aus.pad(last, len));
        let mut sf = vec![0u8; RS_N * s];
        sf[2] = self.format.header();
        let mut pos = first;
        for (i, au) in aus.iter().enumerate() {
            if i > 0 {
                let bit = 24 + 12 * (i - 1);
                let (b, v) = (bit / 8, pos as u16);
                if bit % 8 == 0 {
                    sf[b] = (v >> 4) as u8;
                    sf[b + 1] |= (v << 4) as u8;
                } else {
                    sf[b] |= (v >> 8) as u8 & 0x0F;
                    sf[b + 1] = v as u8;
                }
            }
            sf[pos..pos + au.len()].copy_from_slice(au);
            sf[pos + au.len()..pos + au.len() + 2].copy_from_slice(&fib_crc(au).to_be_bytes());
            pos += au.len() + 2;
        }
        let fc = fire_code(&sf[2..11]);
        sf[..2].copy_from_slice(&fc.to_be_bytes());
        for k in 0..s {
            let data: Vec<u8> = (0..RS_K).map(|j| sf[k + s * j]).collect();
            for (j, p) in self.rs.parity(&data).into_iter().enumerate() {
                sf[k + s * (RS_K + j)] = p;
            }
        }
        sf
    }
}

impl CifSource for SuperframeSource {
    fn next_cif(&mut self) -> Vec<u8> {
        if self.queue.is_empty() {
            let sf = self.superframe();
            self.queue.extend(sf.chunks(24 * self.s).map(|c| c.to_vec()));
        }
        self.queue.pop_front().unwrap_or_default()
    }
}

/// Where each station's sub-channel goes: one after another from CU 0, each the size its protection needs.
pub fn layout(e: &SynthEnsemble) -> Vec<SubChannel> {
    let mut start = 0u16;
    e.services
        .iter()
        .map(|s| {
            let sub = SubChannel::sized(s.subchannel, start, s.bitrate_kbps, s.protection).expect("a bit rate the protection allows");
            start += sub.size;
            sub
        })
        .collect()
}

struct TxSub {
    sub: SubChannel,
    keep: Vec<bool>,
    info: usize,
    scramble: Vec<u8>,
    src: Box<dyn CifSource>,
    /// Punctured codewords of the last 16 logical frames, the newest last.
    hist: VecDeque<Vec<u8>>,
}

/// An ensemble's transmission frames: the FIC from its FIGs, each station's sub-channel coded from its source,
/// time-interleaved and put in its place in the CIFs; capacity no station uses carries random bits.
pub struct Transmitter {
    figs: Vec<Vec<u8>>,
    fig_at: usize,
    subs: Vec<TxSub>,
    ifft: Arc<dyn rustfft::Fft<f32>>,
    inter: Vec<i32>,
    fic_keep: Vec<bool>,
    fic_scramble: Vec<u8>,
    st: u64,
}

impl Transmitter {
    /// `sources`: one per service of `e`, in order.
    pub fn new(e: &SynthEnsemble, sources: Vec<Box<dyn CifSource>>, seed: u64) -> Transmitter {
        let subs = layout(e)
            .into_iter()
            .zip(sources)
            .map(|(sub, src)| {
                let (keep, info) = sub.puncturing().expect("a protection with a profile");
                TxSub { sub, keep, info, scramble: prbs(info), src, hist: VecDeque::new() }
            })
            .collect();
        Transmitter {
            figs: dab::figs(e),
            fig_at: 0,
            subs,
            ifft: rustfft::FftPlanner::<f32>::new().plan_fft_inverse(N),
            inter: interleaving(),
            fic_keep: fic_puncturing(),
            fic_scramble: prbs(768),
            st: seed | 1,
        }
    }

    /// Random sources for every service of `e`.
    pub fn random(e: &SynthEnsemble, seed: u64) -> Transmitter {
        let sources = e
            .services
            .iter()
            .enumerate()
            .map(|(i, s)| Box::new(RandomSource::new(s.bitrate_kbps as usize * 3, seed ^ (i as u64 + 1) * 0x9E37)) as Box<dyn CifSource>)
            .collect();
        Transmitter::new(e, sources, seed)
    }

    fn bit(&mut self) -> u8 {
        self.st ^= self.st << 13;
        self.st ^= self.st >> 7;
        self.st ^= self.st << 17;
        (self.st >> 40) as u8 & 1
    }

    fn cif(&mut self) -> Vec<u8> {
        let mut bits: Vec<u8> = (0..CIF_BITS).map(|_| self.bit()).collect();
        for t in &mut self.subs {
            let mut bytes = t.src.next_cif();
            bytes.resize(t.info / 8, 0);
            let info: Vec<u8> = bytes.iter().flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1)).zip(&t.scramble).map(|(b, p)| b ^ p).collect();
            let mut s = 0usize;
            let mut mother = Vec::with_capacity(4 * (t.info + 6));
            for i in 0..t.info + 6 {
                let a = if i < t.info { info[i] as usize } else { 0 };
                mother.extend(encode_step(s, a));
                s = ((s << 1) | a) & 63;
            }
            let mut cw: Vec<u8> = mother.iter().zip(&t.keep).filter(|&(_, &k)| k).map(|(&b, _)| b).collect();
            let n = t.sub.size as usize * 64;
            cw.resize(n, 0);
            t.hist.push_back(cw);
            if t.hist.len() > 16 {
                t.hist.pop_front();
            }
            // CIF r carries bit i of the logical frame r - PI16(i mod 16)
            let (a, h) = (t.sub.start as usize * 64, t.hist.len());
            for i in 0..n {
                let d = PI16[i % 16];
                bits[a + i] = if d < h { t.hist[h - 1 - d][i] } else { 0 };
            }
        }
        bits
    }

    /// One transmission frame: the null symbol and 76 symbols (FRAME samples).
    pub fn frame(&mut self) -> Vec<Complex32> {
        let mut out = Vec::with_capacity(FRAME);
        out.extend(std::iter::repeat_n(Complex32::new(0.0, 0.0), NNULL));
        let fib12 = fibs(&self.figs, 12, self.fig_at);
        self.fig_at += 12 * 2; // roughly two FIGs a FIB; the exact count does not matter, they keep coming round
        let fic: Vec<u8> = fib12.chunks(3).flat_map(|g| fic_codeword(g, &self.fic_keep, &self.fic_scramble)).collect();
        let msc: Vec<u8> = (0..4).flat_map(|_| self.cif()).collect();
        let mut z: Vec<Complex32> = (-768..=768).map(prs).collect();
        let scale = 1.0 / (K as f32).sqrt();
        for l in 1..=76 {
            if l > 1 {
                let p = if l <= 4 { &fic[(l - 2) * 2 * K..(l - 1) * 2 * K] } else { &msc[(l - 5) * 2 * K..(l - 4) * 2 * K] };
                for (n, &k) in self.inter.iter().enumerate() {
                    let q = Complex32::new(1.0 - 2.0 * p[n] as f32, 1.0 - 2.0 * p[n + K] as f32) * std::f32::consts::FRAC_1_SQRT_2;
                    z[(k + 768) as usize] *= q;
                }
            }
            let mut buf = vec![Complex32::new(0.0, 0.0); N];
            for k in -768i32..=768 {
                buf[((k + N as i32) % N as i32) as usize] = z[(k + 768) as usize];
            }
            self.ifft.process(&mut buf);
            out.extend(buf[N - NG..].iter().map(|v| v * scale));
            out.extend(buf.iter().map(|v| v * scale));
        }
        out
    }
}

// ---------- PAD out (the demo's dynamic label and picture) ----------

/// Dynamic label data groups for `text` (UTF-8, charset 15): segments of up to 16 bytes, at most 8.
pub fn dls_groups(text: &str, toggle: bool) -> Vec<Vec<u8>> {
    let chunks: Vec<&[u8]> = text.as_bytes().chunks(16).take(8).collect();
    let last = chunks.len().saturating_sub(1);
    chunks
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut g = vec![(toggle as u8) << 7 | ((i == 0) as u8) << 6 | ((i == last) as u8) << 5 | (c.len() - 1) as u8, if i == 0 { 15 << 4 } else { (i as u8) << 4 }];
            g.extend_from_slice(c);
            let crc = fib_crc(&g);
            g.extend(crc.to_be_bytes());
            g
        })
        .collect()
}

/// The dynamic label and a picture, a variable X-PAD sub-field of 16 bytes at a time, as a DAB+ AU's data stream element.
pub struct LabelPad {
    chunks: Vec<(u8, [u8; 16])>,
    at: usize,
}

impl LabelPad {
    /// `image`: the picture's file; empty for none.
    pub fn new(text: &str, image: &[u8]) -> LabelPad {
        let pieces = |app: u8, g: &[u8]| -> Vec<(u8, [u8; 16])> {
            let piece = |(i, c): (usize, &[u8])| {
                let mut b = [0u8; 16];
                b[..c.len()].copy_from_slice(c);
                (app + (i > 0) as u8, b)
            };
            g.chunks(16).enumerate().map(piece).collect()
        };
        let label: Vec<_> = dls_groups(text, false).iter().flat_map(|g| pieces(2, g)).collect();
        let mut chunks = label.clone();
        // the label comes round again after each piece of the picture
        for g in if image.is_empty() { Vec::new() } else { crate::mot::picture(1, "demo", image) } {
            let length = (g.len() as u16).to_be_bytes();
            chunks.extend(pieces(1, &[length, fib_crc(&length).to_be_bytes()].concat()));
            chunks.extend(pieces(12, &g));
            chunks.extend(&label);
        }
        LabelPad { chunks, at: 0 }
    }

    /// The next DSE: X-PAD (contents indicator, end marker, 16 bytes) in reverse order, then the F-PAD; `extra`
    /// filler bytes in front, which the X-PAD's declared length leaves out (at most 490).
    pub fn dse(&mut self, extra: usize) -> Vec<u8> {
        let (app, data) = self.chunks[self.at % self.chunks.len().max(1)];
        self.at += 1;
        let mut xpad = vec![4 << 5 | app, 0];
        xpad.extend_from_slice(&data);
        let count = (extra + xpad.len() + 2).min(510);
        let mut d = vec![0x80];
        if count >= 255 {
            d.extend([255, (count - 255) as u8]);
        } else {
            d.push(count as u8);
        }
        d.extend(std::iter::repeat_n(0, count - xpad.len() - 2));
        d.extend(xpad.iter().rev());
        d.extend([0b0010_0000, 0x02]);
        d
    }

    /// The piece the last DSE carried goes out again next (its AU was rebuilt).
    pub fn again(&mut self) {
        self.at = self.at.saturating_sub(1);
    }

    /// A DSE exactly `len` bytes long (at least 22): the label's next piece and filler.
    pub fn dse_of(&mut self, len: usize) -> Vec<u8> {
        let extra = if len - 2 < 255 { len - 2 - 20 } else { len - 3 - 20 };
        self.dse(extra)
    }
}

/// A silent AAC-LC frame: one channel, no spectral data.
const SILENT_AU: [u8; 4] = [0x00, 0xC8, 0x00, 0x07];

/// Bytes of the DSE an AU starts with (0 when it has none).
fn dse_len(au: &[u8]) -> usize {
    if au.len() < 2 || au[0] >> 5 != 4 {
        return 0;
    }
    if au[1] == 255 { 3 + 255 + *au.get(2).unwrap_or(&0) as usize } else { 2 + au[1] as usize }
}

/// The demo's AAC clip (each AU after its length, u16 big-endian) as DAB+ AUs, each with a piece of the dynamic
/// label or the picture in front. An AU that does not fit the super frame becomes silence.
pub struct ClipAus {
    aus: Vec<Vec<u8>>,
    at: usize,
    pad: LabelPad,
    pub silent: u32,
}

impl ClipAus {
    pub fn new(clip: &[u8], label: &str, image: &[u8]) -> ClipAus {
        let mut aus = Vec::new();
        let mut i = 0;
        while i + 2 <= clip.len() {
            let n = u16::from_be_bytes([clip[i], clip[i + 1]]) as usize;
            if i + 2 + n > clip.len() {
                break;
            }
            aus.push(clip[i + 2..i + 2 + n].to_vec());
            i += 2 + n;
        }
        if aus.is_empty() {
            aus.push(SILENT_AU.to_vec());
        }
        ClipAus { aus, at: 0, pad: LabelPad::new(label, image), silent: 0 }
    }
}

impl AuSource for ClipAus {
    fn next_au(&mut self, room: usize) -> Vec<u8> {
        let a = self.aus[self.at % self.aus.len()].clone();
        self.at += 1;
        if a.len() + 22 <= room {
            [self.pad.dse(0), a].concat()
        } else if a.len() <= room {
            a
        } else {
            self.silent += 1;
            SILENT_AU.to_vec()
        }
    }

    fn pad(&mut self, au: Vec<u8>, len: usize) -> Vec<u8> {
        let had = dse_len(&au).min(au.len());
        if had > 0 {
            // the new DSE carries the same piece of the label: skipping one would lose it for good when the label
            // has as many pieces as a super frame has AUs
            self.pad.again();
        }
        let body = au[had..].to_vec();
        let need = len.saturating_sub(body.len());
        let dse = match need {
            0 => return au,
            1 => return [au, vec![0]].concat(),
            2..22 => [vec![0x80, (need - 2) as u8], vec![0; need - 2]].concat(),
            _ => {
                // at most 513 bytes of DSE: the rest after the AAC block, which a decoder stops reading before
                let d = self.pad.dse_of(need.min(513));
                return [d, body, vec![0; need.saturating_sub(513)]].concat();
            }
        };
        [dse, body].concat()
    }
}

/// The sources that make a demo ensemble play: DAB+ stations the AAC clip (AAC-LC, 32 kHz mono) with their own
/// label and `image`, MP2 stations the Layer II clip (96 kb/s frames, F-PAD cleared) when their bit rate matches.
pub fn demo_sources(e: &SynthEnsemble, aac: &[u8], mp2: &[u8], image: &[u8]) -> Vec<Box<dyn CifSource>> {
    let lc = AacFormat { rate_48k: false, sbr: false, stereo: false, ps: false };
    e.services
        .iter()
        .enumerate()
        .map(|(i, s)| -> Box<dyn CifSource> {
            let bytes = s.bitrate_kbps as usize * 3;
            if s.dab_plus {
                let label = format!("{}: Demo – Melodia testowa", s.label);
                Box::new(SuperframeSource::new(s.bitrate_kbps, lc, Box::new(ClipAus::new(aac, &label, image))))
            } else if !mp2.is_empty() && mp2.len() % bytes == 0 && mp2_header(mp2).is_some_and(|h| h.0 == bytes) {
                let frames = mp2
                    .chunks(bytes)
                    .map(|f| {
                        let mut f = f.to_vec();
                        f[bytes - 2..].fill(0);
                        f
                    })
                    .collect();
                Box::new(FrameSource::new(frames))
            } else {
                Box::new(RandomSource::new(bytes, i as u64 + 77))
            }
        })
        .collect()
}

/// A demo ensemble as an endless cs8 stream at 2.048 MS/s, for listening: `offset_hz` from the centre and
/// `freq_err_hz` off on top, at the level and noise of `dab::synth_capture`.
pub struct DemoStream {
    tx: Transmitter,
    pending: VecDeque<Complex32>,
    step: f64,
    phase: f64,
    st: u64,
}

impl DemoStream {
    pub fn new(e: &SynthEnsemble, offset_hz: f64, freq_err_hz: f64, aac: &[u8], mp2: &[u8], image: &[u8], seed: u64) -> DemoStream {
        DemoStream {
            tx: Transmitter::new(e, demo_sources(e, aac, mp2, image), seed),
            pending: VecDeque::new(),
            step: 2.0 * std::f64::consts::PI * (offset_hz + freq_err_hz) / dab::FS,
            phase: 0.0,
            st: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        }
    }

    /// The next `n` samples as cs8.
    pub fn next(&mut self, n: usize) -> Vec<u8> {
        while self.pending.len() < n {
            let f = self.tx.frame();
            self.pending.extend(f);
        }
        let mut out = Vec::with_capacity(2 * n);
        for v in self.pending.drain(..n) {
            let mut u = || {
                self.st ^= self.st << 13;
                self.st ^= self.st >> 7;
                self.st ^= self.st << 17;
                (self.st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
            };
            let noise = Complex32::new(u(), u()) * 0.04;
            let w = v * Complex32::from_polar(0.25, self.phase as f32) + noise;
            self.phase = (self.phase + self.step) % (2.0 * std::f64::consts::PI);
            out.push((w.re * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
            out.push((w.im * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dab::{EEP_3A, SynthService};

    #[test]
    fn puncturing_vectors_send_8_plus_x_bits() {
        for x in 1..=24 {
            assert_eq!(pi_vector(x).count_ones(), 8 + x as u32, "PI {x}");
        }
        assert_eq!(pi_vector(16), 0b1110_1110_1110_1110_1110_1110_1110_1110);
        assert_eq!(pi_vector(15), 0b1110_1110_1110_1110_1110_1110_1110_1100);
        assert_eq!(pi_vector(8), 0b1100_1100_1100_1100_1100_1100_1100_1100);
        assert_eq!(pi_vector(7), 0b1100_1100_1100_1100_1100_1100_1100_1000);
        assert_eq!(pi_vector(1), 0b1100_1000_1000_1000_1000_1000_1000_1000);
    }

    #[test]
    fn every_uep_profile_fills_its_subchannel() {
        for i in 0..64u8 {
            let sub = SubChannel::uep(1, 0, i);
            let (keep, info) = sub.puncturing().unwrap_or_else(|| panic!("index {i}"));
            let rate = sub.bitrate_kbps().unwrap() as usize;
            assert_eq!(info, 24 * rate, "index {i}: information bits of a 24 ms logical frame");
            let padding = sub.size as usize * 64 - keep.iter().filter(|&&k| k).count();
            assert!([0, 4, 8].contains(&padding), "index {i}: padding {padding}");
        }
    }

    #[test]
    fn eep_fills_its_subchannel_exactly() {
        for b in [false, true] {
            for level in 0..4 {
                for n in 1..=6u32 {
                    let rate = if b { 32 * n } else { 8 * n };
                    let sub = SubChannel::sized(1, 0, rate, Protection::Eep { b, level }).unwrap();
                    assert_eq!(sub.bitrate_kbps(), Some(rate));
                    let (keep, info) = sub.puncturing().unwrap();
                    assert_eq!(info, 24 * rate as usize);
                    assert_eq!(keep.iter().filter(|&&k| k).count(), sub.size as usize * 64, "{b} {level} {n}");
                }
            }
        }
    }

    #[test]
    fn reed_solomon_puts_five_bytes_right() {
        let rs = Rs::new();
        let data: Vec<u8> = (0..RS_K).map(|i| (i * 37 + 11) as u8).collect();
        let mut cw = [0u8; RS_N];
        cw[..RS_K].copy_from_slice(&data);
        cw[RS_K..].copy_from_slice(&rs.parity(&data));
        let mut clean = cw;
        assert_eq!(rs.correct(&mut clean), Some(0));
        let mut bad = cw;
        for (p, v) in [(0, 0x55), (17, 1), (64, 0xFF), (109, 0x80), (119, 0x3C)] {
            bad[p] ^= v;
        }
        assert_eq!(rs.correct(&mut bad), Some(5));
        assert_eq!(bad, cw);
        let mut worse = cw;
        for p in [1, 2, 3, 50, 60, 70, 80] {
            worse[p] ^= 0xA5;
        }
        assert_ne!(rs.correct(&mut worse), Some(0));
    }

    #[test]
    fn audio_specific_config_signals_960_samples_and_sbr() {
        let he2 = AacFormat { rate_48k: true, sbr: true, stereo: false, ps: true };
        // AAC-LC 24 kHz mono, frameLengthFlag; 0x2B7 SBR to 48 kHz; 0x548 PS
        assert_eq!(he2.asc(), vec![0x13, 0x0C, 0x56, 0xE5, 0x9D, 0x48, 0x80]);
        assert_eq!(he2.channels(), 2);
        let lc = AacFormat { rate_48k: false, sbr: false, stereo: true, ps: false };
        assert_eq!(lc.asc(), vec![0x12, 0x94]);
        assert_eq!(lc.aus(), 4);
    }

    /// Numbered AUs of varied length.
    struct Counting {
        n: u32,
    }

    impl AuSource for Counting {
        fn next_au(&mut self, room: usize) -> Vec<u8> {
            self.n += 1;
            let len = (20 + (self.n as usize * 37) % 90).min(room);
            let mut au: Vec<u8> = (0..len).map(|i| (i as u32 * 7 + self.n) as u8).collect();
            au[..4].copy_from_slice(&self.n.to_be_bytes());
            au
        }

        fn pad(&mut self, mut au: Vec<u8>, len: usize) -> Vec<u8> {
            au.resize(len, 0);
            au
        }
    }

    fn number(au: &[u8]) -> u32 {
        u32::from_be_bytes([au[0], au[1], au[2], au[3]])
    }

    #[test]
    fn super_frames_come_back_through_byte_errors() {
        let f = AacFormat { rate_48k: true, sbr: true, stereo: true, ps: false };
        let mut src = SuperframeSource::new(64, f, Box::new(Counting { n: 0 }));
        let mut dec = SuperframeDecoder::new(64);
        // start mid super frame: the decoder has to find where one begins
        for _ in 0..2 {
            src.next_cif();
        }
        let mut got = Vec::new();
        for c in 0..40 {
            let mut cif = src.next_cif();
            if c % 3 == 0 {
                for p in [5, 77, 150] {
                    cif[p] ^= 0x5A;
                }
            }
            got.extend(dec.push(cif));
        }
        assert_eq!(dec.format, Some(f));
        assert!(got.len() >= 3 * 6, "{}", got.len());
        assert!(got.iter().all(|a| !a.is_empty()));
        let first = number(&got[0]);
        for (i, au) in got.iter().enumerate() {
            assert_eq!(number(au), first + i as u32);
        }
        assert!(dec.stats.fixed > 0);
    }

    #[test]
    fn dynamic_label_comes_back_from_the_pad() {
        let text = "Teraz gra: Zespół Testowy – Melodia z eteru";
        let mut pad = LabelPad::new(text, &[]);
        let mut dec = PadDecoder::default();
        for i in 0..20 {
            let mut au = pad.dse(i % 3);
            au.extend([0x21, 0x10, 0x04, 0x60]); // stand-in for the AAC payload after the DSE
            let (x, fpad) = aac_pad(&au).unwrap();
            dec.push(x, true, fpad);
        }
        assert_eq!(dec.label.as_deref(), Some(text));
    }

    /// The start of a PNG and noise.
    fn picture(len: usize) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1A\n".to_vec();
        v.extend((8..len).map(|i| (i * i / 7) as u8));
        v
    }

    #[test]
    fn a_picture_comes_with_the_label() {
        let (text, image) = ("Now: a test", picture(2_000));
        let mut pad = LabelPad::new(text, &image);
        let mut dec = PadDecoder::default();
        for i in 0..2 * pad.chunks.len() {
            let au = pad.dse(i % 5);
            // some AUs are lost
            if i % 97 == 50 {
                continue;
            }
            let (x, fpad) = aac_pad(&au).unwrap();
            dec.push(x, true, fpad);
        }
        assert_eq!(dec.label.as_deref(), Some(text));
        let got = dec.slides.take();
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].mime, &got[0].image), ("image/png", &image));
    }

    /// Short X-PAD: four bytes a frame, an indicator only where a data group starts.
    #[test]
    fn a_picture_comes_four_bytes_at_a_time() {
        let image = picture(700);
        let mut dec = PadDecoder::default();
        let mut send = |app: u8, g: &[u8]| {
            let mut rest = g;
            let mut first = true;
            while !rest.is_empty() {
                let n = rest.len().min(if first { 3 } else { 4 });
                let mut x = if first { vec![app] } else { Vec::new() };
                x.extend(&rest[..n]);
                x.resize(4, 0);
                x.reverse();
                dec.push(&x, true, [0b0001_0000, (first as u8) << 1]);
                rest = &rest[n..];
                first = false;
            }
        };
        for g in crate::mot::picture(300, "p", &image) {
            let length = (g.len() as u16).to_be_bytes();
            send(1, &[length, fib_crc(&length).to_be_bytes()].concat());
            send(12, &g);
        }
        assert_eq!(dec.slides.take().iter().map(|s| &s.image).collect::<Vec<_>>(), [&image]);
    }

    #[test]
    fn the_demo_ensemble_plays_its_clips_with_labels() {
        let aac = include_bytes!("../tests/data/dab-aac.bin");
        let mp2 = include_bytes!("../tests/data/dab-mp2.bin");
        let e = dab::demo_ensemble();
        let mut demo = DemoStream::new(&e, 0.0, 2_700.0, aac, mp2, &picture(600), 3);
        let x = crate::filter::cs8_to_complex(&demo.next(36 * FRAME));
        for (sid, kind, min) in [("3211", "aac", 60), ("3212", "aac", 60), ("3214", "mp2", 60)] {
            let mut rx = Receiver::new(dab::FS, 0.0);
            rx.select(Some(sid));
            let mut got = Vec::new();
            for c in x.chunks(50_000) {
                rx.push(c);
                got.extend(rx.take_frames());
            }
            let st = rx.status();
            assert_eq!(rx.take_slides().iter().map(|s| s.image.clone()).collect::<Vec<_>>(), if kind == "aac" { vec![picture(600)] } else { vec![] }, "{sid}");
            assert_eq!(st.codec.as_ref().map(|c| c.kind), Some(kind), "{sid}");
            assert!(got.len() >= min && got.iter().all(|f| !f.is_empty()), "{sid}: {} frames, {:?}", got.len(), st.audio);
            if kind == "aac" {
                let c = st.codec.unwrap();
                assert_eq!((c.codec, c.sample_rate, c.channels, c.description), ("mp4a.40.2", 32_000, 1, vec![0x12, 0x8C]));
                let name = st.services.iter().find(|s| s.sid == sid).and_then(|s| s.label.clone()).unwrap();
                assert_eq!(st.label, Some(format!("{name}: Demo – Melodia testowa")));
                // the clip's AUs come through whole (PAD in front, filler only in the last of a super frame)
                assert!(got.iter().filter(|a| a.len() > 60).count() * 10 >= got.len() * 9);
            } else {
                assert!(got.iter().all(|f| f.len() == 288 && f[..2] == [0xFF, 0xFD]));
            }
        }
    }

    #[test]
    fn layer_ii_frames_are_found_in_the_byte_stream() {
        let frame = |n: u8| {
            let mut f = vec![0xFF, 0xFD, 0x84, 0xC4];
            f.resize(384, n); // 128 kb/s at 48 kHz, mono
            f
        };
        let bytes: Vec<u8> = [vec![0x12, 0xFF, 0xF0], frame(1), frame(2), frame(3)].concat();
        let mut m = Mp2Framer::new();
        let mut got = Vec::new();
        for c in bytes.chunks(100) {
            got.extend(m.push(c));
        }
        // the first waits for the second's header to confirm it; once the format is known, no more waiting
        assert_eq!(got.len(), 3);
        assert_eq!((got[0][10], got[2][10]), (1, 3));
        assert_eq!(m.format, Some(Mp2Format { sample_rate: 48_000, channels: 1, bitrate_kbps: 128 }));
    }

    fn ensemble() -> SynthEnsemble {
        let svc = |sid, label, subchannel, dab_plus, bitrate_kbps, protection| SynthService { sid, label, subchannel, dab_plus, bitrate_kbps, protection };
        SynthEnsemble {
            eid: 0x3301,
            label: "Test",
            services: vec![
                svc(0x3311, "Plus EEP-3A", 3, true, 72, EEP_3A),
                svc(0x3312, "Plus EEP-2B", 5, true, 64, Protection::Eep { b: true, level: 1 }),
                svc(0x3313, "MP2 UEP", 7, false, 128, Protection::Uep { index: 35 }),
            ],
            tii: Vec::new(),
            more: Vec::new(),
        }
    }

    fn sources(e: &SynthEnsemble) -> Vec<Box<dyn CifSource>> {
        let f = AacFormat { rate_48k: true, sbr: true, stereo: false, ps: true };
        let mp2: Vec<Vec<u8>> = (0..10u8)
            .map(|n| {
                let mut fr = vec![0xFF, 0xFD, 0x84, 0x04];
                fr.resize(384, n); // 128 kb/s, 48 kHz, stereo
                fr
            })
            .collect();
        vec![
            Box::new(SuperframeSource::new(e.services[0].bitrate_kbps, f, Box::new(Counting { n: 0 }))),
            Box::new(SuperframeSource::new(e.services[1].bitrate_kbps, f, Box::new(Counting { n: 1000 }))),
            Box::new(FrameSource::new(mp2)),
        ]
    }

    /// The transmitter's frames as received: offset, attenuated, with noise.
    fn received(e: &SynthEnsemble, frames: usize, freq_hz: f64, noise: f32) -> Vec<Complex32> {
        let mut tx = Transmitter::new(e, sources(e), 7);
        let x: Vec<Complex32> = (0..frames).flat_map(|_| tx.frame()).collect();
        let step = 2.0 * std::f64::consts::PI * freq_hz / dab::FS;
        let mut st = 99u64;
        let mut u = || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            (st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
        };
        // a ragged start, as a stream would begin
        x[12_345..].iter().enumerate().map(|(i, v)| v * Complex32::from_polar(0.25, (step * i as f64) as f32) + Complex32::new(u(), u()) * noise).collect()
    }

    #[test]
    fn plays_a_dab_plus_station_from_the_air() {
        let e = ensemble();
        let x = received(&e, 30, -4_200.0, 0.06);
        let mut rx = Receiver::new(dab::FS, 0.0);
        rx.select(Some("3311"));
        let mut got = Vec::new();
        for c in x.chunks(40_000) {
            rx.push(c);
            got.extend(rx.take_frames());
        }
        let st = rx.status();
        assert!(st.synced && st.fic_quality > 0.95, "{st:?}");
        assert!((st.freq_offset_hz + 4_200.0).abs() < 50.0, "{}", st.freq_offset_hz);
        let codec = st.codec.expect("codec");
        assert_eq!((codec.codec, codec.sample_rate, codec.channels), ("mp4a.40.29", 48_000, 2));
        // 30 frames = 120 CIFs: 15 to fill the de-interleaver, a super frame or so to sync, then 3 AUs each 5 CIFs
        assert!(got.len() >= 3 * 15, "{} AUs, {:?}", got.len(), st.audio);
        assert!(got.iter().all(|a| !a.is_empty()), "{:?}", st.audio);
        let first = number(&got[0]);
        for (i, au) in got.iter().enumerate() {
            assert_eq!(number(au), first + i as u32);
        }
    }

    #[test]
    fn comes_back_after_the_signal_drops_out() {
        let e = ensemble();
        let mut x = received(&e, 50, 800.0, 0.05);
        // half a second of noise only, as when the antenna is knocked
        let mut st = 5u64;
        for v in &mut x[20 * FRAME..20 * FRAME + 1_024_000] {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            *v = Complex32::new((st >> 40) as f32 / (1u64 << 24) as f32 - 0.5, (st >> 16 & 0xFFFFFF) as f32 / (1u64 << 24) as f32 - 0.5) * 0.05;
        }
        let mut rx = Receiver::new(dab::FS, 0.0);
        rx.select(Some("3311"));
        let mut got = Vec::new();
        for c in x.chunks(30_000) {
            rx.push(c);
            got.extend(rx.take_frames());
        }
        let good: Vec<u32> = got.iter().filter(|a| !a.is_empty()).map(|a| number(a)).collect();
        // two runs of consecutive AUs: before the gap and after the receiver found the frames again
        let breaks = good.windows(2).filter(|w| w[1] != w[0] + 1).count();
        assert!(breaks <= 1, "{good:?}");
        assert!(good.last().unwrap() - good[0] > 60 && good.len() > 45, "{good:?}");
        assert!(rx.status().synced);
    }

    #[test]
    fn plays_eep_b_and_uep_stations_too() {
        let e = ensemble();
        let x = received(&e, 26, 1_500.0, 0.05);
        for sid in ["3312", "3313"] {
            let mut rx = Receiver::new(dab::FS, 0.0);
            rx.select(Some(sid));
            let mut got = Vec::new();
            for c in x.chunks(65_536) {
                rx.push(c);
                got.extend(rx.take_frames());
            }
            let st = rx.status();
            assert!(got.len() >= 40, "{sid}: {} frames, {:?}", got.len(), st.audio);
            if sid == "3313" {
                assert_eq!(st.codec.as_ref().map(|c| c.kind), Some("mp2"));
                // the frames in turn: their filler byte counts 0..10
                let n: Vec<u8> = got.iter().map(|f| f[100]).collect();
                assert!(n.windows(2).all(|w| w[1] == (w[0] + 1) % 10), "{n:?}");
            } else {
                assert!(got.iter().all(|a| !a.is_empty()));
            }
        }
    }
}
