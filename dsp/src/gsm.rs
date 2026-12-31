//! GSM: a cell's identity from its broadcast carrier (BCCH), which a base station keeps on air without a break.
//! The frequency correction burst (FCCH, a plain tone 67.7 kHz above the carrier) gives the frequency error and a
//! rough time; the synchronisation burst (SCH) one frame later gives the base station identity code (BSIC) and
//! the frame number; four normal bursts in frames 2–5 of each 51-frame multiframe carry a 23-byte System
//! Information message. SI3 and SI4 name the network (MCC, MNC) and the location area (LAC), SI3 the cell (CI),
//! SI2 the neighbours' channels. Where SI4 says the cell has a channel for Cell Broadcast (CBCH), its messages to
//! everybody are read too (cbs.rs): four blocks in four multiframes in a row, two such places in every eight. Paging,
//! calls and what is sent to one phone are not.
//!
//! GMSK after "derotation" by (−j)^k is close to ±1 per bit (3GPP TS 45.004 precodes the bits differentially so
//! the product telescopes), with the neighbours' interference in quadrature; a 3-tap channel from the training
//! sequence and a 4-state Viterbi equaliser take care of the rest. Coding per TS 45.003: convolutional code
//! (K = 5), CRC-10 for the SCH, Fire code and block interleaving over four bursts for the BCCH. Constants and bit
//! orders as osmocom/gr-gsm use them; the training sequences carry their own check (see the tests).

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::cbs::Page;
use crate::filter::{convolve_same, lowpass};
use crate::fm::Mixer;

pub const SYMBOL_RATE: f64 = 1_625_000.0 / 6.0;
const SPS: usize = 4;
/// Four samples a symbol: 1 083 333 S/s.
pub const FS_G: f64 = SYMBOL_RATE * SPS as f64;
/// One TDMA frame (8 timeslots of 156.25 symbols) in samples.
const FRAME: usize = 1250 * SPS;
const BURST: usize = 148;

/// The SCH's extended training sequence, 64 bits, first bit in the top.
const SCH_TRAINING: u64 = 0xB962_040F_2D45_761B;
/// Normal-burst training sequences (TSC 0–7); the BCCH uses TSC = BCC.
const TSC: [&str; 8] = [
    "00100101110000100010010111",
    "00101101110111100010110111",
    "01000011101110100100001110",
    "01000111101101000100011110",
    "00011010111001000001101011",
    "01001110101100000100111010",
    "10100111110110001010011111",
    "11101111000100101110111100",
];

fn tsc_bits(i: usize) -> Vec<u8> {
    TSC[i & 7].bytes().map(|c| c - b'0').collect()
}

fn sch_training_bits() -> Vec<u8> {
    (0..64).map(|k| ((SCH_TRAINING >> (63 - k)) & 1) as u8).collect()
}

// ---------- channel coding (TS 45.003) ----------

/// CRC over bits, the way osmocom computes it: register starts at 0, each bit enters at the top.
fn crc_bits(data: &[u8], n: u32, poly: u64) -> u64 {
    let mask = (1u64 << n) - 1;
    let top = 1u64 << (n - 1);
    let mut crc = 0u64;
    for &b in data {
        crc ^= ((b & 1) as u64) << (n - 1);
        crc = if crc & top != 0 { ((crc << 1) ^ poly) & mask } else { (crc << 1) & mask };
    }
    crc
}

/// Parity bits (first bit in the top) as stored after the data: the CRC inverted.
fn parity(data: &[u8], n: u32, poly: u64) -> Vec<u8> {
    let p = crc_bits(data, n, poly) ^ ((1u64 << n) - 1);
    (0..n).map(|i| ((p >> (n - 1 - i)) & 1) as u8).collect()
}

const FIRE_POLY: u64 = 0x00_0482_0009; // (x^23 + 1)(x^17 + x^3 + 1)
const SCH_POLY: u64 = 0x175; // x^10 + x^8 + x^6 + x^5 + x^4 + x^2 + 1

/// Rate 1/2, K = 5: G0 = 1 + D³ + D⁴, G1 = 1 + D + D³ + D⁴. The input must end in four zeros.
fn conv_encode(u: &[u8]) -> Vec<u8> {
    let at = |k: isize| if k >= 0 { u[k as usize] } else { 0 };
    let mut c = Vec::with_capacity(2 * u.len());
    for k in 0..u.len() as isize {
        c.push(at(k) ^ at(k - 3) ^ at(k - 4));
        c.push(at(k) ^ at(k - 1) ^ at(k - 3) ^ at(k - 4));
    }
    c
}

/// Viterbi for that code: soft input (positive means 0), starting and ending in state 0. Returns the bits.
fn conv_decode(soft: &[f32]) -> Vec<u8> {
    let n = soft.len() / 2;
    let mut metric = [f32::NEG_INFINITY; 16];
    metric[0] = 0.0;
    let mut from = vec![[0u8; 16]; n];
    for k in 0..n {
        let (s0, s1) = (soft[2 * k], soft[2 * k + 1]);
        let mut next = [f32::NEG_INFINITY; 16];
        for st in 0..16usize {
            if metric[st] == f32::NEG_INFINITY {
                continue;
            }
            // state bits: u(k-1) in bit 0 … u(k-4) in bit 3
            let (u1, u3, u4) = ((st & 1) as u8, ((st >> 2) & 1) as u8, ((st >> 3) & 1) as u8);
            for u in 0..2u8 {
                let c0 = u ^ u3 ^ u4;
                let c1 = u ^ u1 ^ u3 ^ u4;
                let m = metric[st] + if c0 == 0 { s0 } else { -s0 } + if c1 == 0 { s1 } else { -s1 };
                let ns = ((st << 1) | u as usize) & 15;
                if m > next[ns] {
                    next[ns] = m;
                    from[k][ns] = st as u8;
                }
            }
        }
        metric = next;
    }
    let mut st = 0usize;
    let mut out = vec![0u8; n];
    for k in (0..n).rev() {
        out[k] = (st & 1) as u8;
        st = from[k][st] as usize;
    }
    out
}

/// Block interleaving of a 456-bit xCCH code word over four bursts of 114 bits (osmocom's gsm0503_xcch_*).
fn xcch_interleave(c: &[u8]) -> Vec<u8> {
    let mut i = vec![0u8; 456];
    for k in 0..456 {
        i[(k & 3) * 114 + 2 * ((49 * k) % 57) + ((k & 7) >> 2)] = c[k];
    }
    i
}

fn xcch_deinterleave(i: &[f32]) -> Vec<f32> {
    (0..456).map(|k| i[(k & 3) * 114 + 2 * ((49 * k) % 57) + ((k & 7) >> 2)]).collect()
}

/// A 23-byte L2 frame into its 456 coded bits (bits taken LSB first from each byte).
fn xcch_encode(l2: &[u8; 23]) -> Vec<u8> {
    let mut u: Vec<u8> = (0..184).map(|i| (l2[i / 8] >> (i % 8)) & 1).collect();
    let p = parity(&u, 40, FIRE_POLY);
    u.extend(p);
    u.extend([0, 0, 0, 0]);
    conv_encode(&u)
}

/// 456 soft bits (deinterleaved) to the L2 frame, if the Fire code holds.
fn xcch_decode(soft: &[f32]) -> Option<[u8; 23]> {
    let u = conv_decode(soft);
    if parity(&u[..184], 40, FIRE_POLY) != u[184..224] {
        return None;
    }
    let mut l2 = [0u8; 23];
    for i in 0..184 {
        l2[i / 8] |= u[i] << (i % 8);
    }
    Some(l2)
}

/// SCH contents: base station identity (network and base colour codes) and the frame number's parts.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sch {
    ncc: u8,
    bcc: u8,
    t1: u32,
    t2: u32,
    t3: u32,
}

impl Sch {
    fn frame_number(&self) -> u32 {
        51 * 26 * self.t1 + 51 * ((self.t3 + 26 - self.t2) % 26) + self.t3
    }

    fn of(ncc: u8, bcc: u8, fn_: u32) -> Self {
        Sch { ncc, bcc, t1: fn_ / (26 * 51), t2: fn_ % 26, t3: fn_ % 51 }
    }

    /// The 25 information bits in gr-gsm's order (TS 44.018 §9.1.30).
    fn bits(&self) -> Vec<u8> {
        let mut d = [0u8; 25];
        let t3p = (self.t3 - 1) / 10;
        let b = |v: u32, i: u32| ((v >> i) & 1) as u8;
        (d[7], d[6], d[5]) = (b(self.ncc as u32, 2), b(self.ncc as u32, 1), b(self.ncc as u32, 0));
        (d[4], d[3], d[2]) = (b(self.bcc as u32, 2), b(self.bcc as u32, 1), b(self.bcc as u32, 0));
        (d[1], d[0]) = (b(self.t1, 10), b(self.t1, 9));
        for (i, bit) in (1..=8).rev().enumerate() {
            d[15 - i] = b(self.t1, bit);
        }
        d[23] = b(self.t1, 0);
        (d[22], d[21], d[20], d[19], d[18]) = (b(self.t2, 4), b(self.t2, 3), b(self.t2, 2), b(self.t2, 1), b(self.t2, 0));
        (d[17], d[16], d[24]) = (b(t3p, 2), b(t3p, 1), b(t3p, 0));
        d.to_vec()
    }

    fn from_bits(d: &[u8]) -> Self {
        let v = |i: usize, s: u32| (d[i] as u32) << s;
        let ncc = (v(7, 2) | v(6, 1) | v(5, 0)) as u8;
        let bcc = (v(4, 2) | v(3, 1) | v(2, 0)) as u8;
        let t1 = v(1, 10) | v(0, 9) | v(15, 8) | v(14, 7) | v(13, 6) | v(12, 5) | v(11, 4) | v(10, 3) | v(9, 2) | v(8, 1) | v(23, 0);
        let t2 = v(22, 4) | v(21, 3) | v(20, 2) | v(19, 1) | v(18, 0);
        let t3p = v(17, 2) | v(16, 1) | v(24, 0);
        Sch { ncc, bcc, t1, t2, t3: 10 * t3p + 1 }
    }
}

/// The SCH's 78 coded bits.
fn sch_encode(s: &Sch) -> Vec<u8> {
    let mut u = s.bits();
    let p = parity(&u, 10, SCH_POLY);
    u.extend(p);
    u.extend([0, 0, 0, 0]);
    conv_encode(&u)
}

fn sch_decode(soft: &[f32]) -> Option<Sch> {
    let u = conv_decode(soft);
    (parity(&u[..25], 10, SCH_POLY) == u[25..35]).then(|| Sch::from_bits(&u[..25]))
}

// ---------- modulation ----------

/// erf to ~1e-7 (Abramowitz & Stegun 7.1.26).
pub(crate) fn erf(x: f64) -> f64 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0 - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t + 0.254_829_592) * t * (-x * x).exp();
    if x >= 0.0 { y } else { -y }
}

/// GMSK's frequency pulse (BT = 0.3) at four samples a symbol, summing to 1 (a quarter turn a symbol).
fn gmsk_pulse() -> Vec<f64> {
    let bt = 0.3;
    let k = 2.0 * std::f64::consts::PI * bt / (2f64.ln()).sqrt();
    let q = |x: f64| 0.5 * (1.0 - erf(x / 2f64.sqrt()));
    let g: Vec<f64> = (-12..=12)
        .map(|m| {
            let t = m as f64 / SPS as f64;
            q(k * (t - 0.5)) - q(k * (t + 0.5))
        })
        .collect();
    let s: f64 = g.iter().sum();
    g.iter().map(|v| v / s).collect()
}

/// Bits to GMSK at 4 samples a symbol, with GSM's differential precoding; bit k is centred on sample 4k.
pub fn gmsk(bits: &[u8]) -> Vec<Complex32> {
    let g = gmsk_pulse();
    let half = g.len() / 2;
    let n = bits.len() * SPS;
    let mut f = vec![0f64; n + g.len()];
    let mut prev = 1u8;
    for (i, &b) in bits.iter().enumerate() {
        let a = if b ^ prev == 0 { 1.0 } else { -1.0 };
        prev = b;
        for (m, &gv) in g.iter().enumerate() {
            f[i * SPS + m] += a * gv;
        }
    }
    let mut phase = 0f64;
    (0..n)
        .map(|i| {
            phase += std::f64::consts::FRAC_PI_2 * f[i + half];
            Complex32::from_polar(1.0, phase as f32)
        })
        .collect()
}

// ---------- receiver ----------

/// Derotation and three-tap channel: y_k = h₋₁·s_{k+1} + h₀·s_k + h₁·s_{k−1}, s = ±1.
struct Equalized {
    soft: Vec<f32>,
    /// Training fit: power of the modelled part over the residual, dB.
    snr_db: f32,
}

fn solve3(a: [[Complex32; 3]; 3], b: [Complex32; 3]) -> Option<[Complex32; 3]> {
    // Gaussian elimination with partial pivoting
    let mut m = [[Complex32::default(); 4]; 3];
    for i in 0..3 {
        for j in 0..3 {
            m[i][j] = a[i][j];
        }
        m[i][3] = b[i];
    }
    for c in 0..3 {
        let p = (c..3).max_by(|&x, &y| m[x][c].norm().total_cmp(&m[y][c].norm()))?;
        m.swap(c, p);
        if m[c][c].norm() < 1e-12 {
            return None;
        }
        for r in 0..3 {
            if r != c {
                let f = m[r][c] / m[c][c];
                for k in c..4 {
                    let v = m[c][k];
                    m[r][k] -= f * v;
                }
            }
        }
    }
    Some([m[0][3] / m[0][0], m[1][3] / m[1][1], m[2][3] / m[2][2]])
}

/// One burst starting at sample `at`: derotate, fit the channel on the known bits (`known`: (index, bit)), then a
/// 4-state Viterbi over s = ±1. Soft output per bit, positive for 0.
fn equalize(x: &[Complex32], at: usize, rot: Complex32, known: &[(usize, u8)]) -> Option<Equalized> {
    if at + SPS * (BURST + 1) >= x.len() {
        return None;
    }
    let mut r = Complex32::new(1.0, 0.0);
    let y: Vec<Complex32> = (0..BURST)
        .map(|k| {
            let v = x[at + SPS * k] * r;
            r *= rot;
            v
        })
        .collect();
    let mut sym = vec![None; BURST];
    for &(i, b) in known {
        sym[i] = Some(if b == 0 { 1.0f32 } else { -1.0 });
    }
    // least squares over the training symbols whose neighbours are known too
    let mut a = [[Complex32::default(); 3]; 3];
    let mut bv = [Complex32::default(); 3];
    let mut rows = 0;
    for k in 1..BURST - 1 {
        let (Some(p), Some(c), Some(m)) = (sym[k + 1], sym[k], sym[k - 1]) else { continue };
        let v = [p, c, m];
        for i in 0..3 {
            for j in 0..3 {
                a[i][j] += Complex32::new(v[i] * v[j], 0.0);
            }
            bv[i] += y[k] * v[i];
        }
        rows += 1;
    }
    if rows < 8 {
        return None;
    }
    let h = solve3(a, bv)?;
    let (mut sig, mut err) = (0f32, 0f32);
    for k in 1..BURST - 1 {
        let (Some(p), Some(c), Some(m)) = (sym[k + 1], sym[k], sym[k - 1]) else { continue };
        let e = h[0] * p + h[1] * c + h[2] * m;
        sig += e.norm_sqr();
        err += (y[k] - e).norm_sqr();
    }
    // Viterbi: state (s_k, s_{k-1}); at step k guess s_{k+1}, explaining y_k
    let val = |b: usize| if b == 0 { 1.0f32 } else { -1.0 };
    let mut metric = [f32::INFINITY; 4];
    // the first tail bits are zeros: s_0 = s_{-1} = +1
    metric[0] = 0.0;
    let mut from = vec![[0u8; 4]; BURST];
    for k in 0..BURST - 1 {
        let mut next = [f32::INFINITY; 4];
        for st in 0..4usize {
            if !metric[st].is_finite() {
                continue;
            }
            let (c, m) = (val(st & 1), val(st >> 1));
            for nb in 0..2usize {
                if let Some(kv) = sym[k + 1] {
                    if (kv > 0.0) != (nb == 0) {
                        continue;
                    }
                }
                let e = h[0] * val(nb) + h[1] * c + h[2] * m;
                let cost = metric[st] + (y[k] - e).norm_sqr();
                let ns = nb | ((st & 1) << 1);
                if cost < next[ns] {
                    next[ns] = cost;
                    from[k + 1][ns] = st as u8;
                }
            }
        }
        metric = next;
    }
    let mut st = (0..4).min_by(|&a, &b| metric[a].total_cmp(&metric[b]))?;
    let mut s = vec![1.0f32; BURST];
    for k in (1..BURST).rev() {
        s[k] = val(st & 1);
        st = from[k][st] as usize;
    }
    s[0] = val(st & 1);
    // soft values: what is left of y_k after the decided neighbours, projected on the main tap
    let h0 = h[1].norm().max(1e-9);
    let soft = (0..BURST)
        .map(|k| {
            let mut v = y[k];
            if k + 1 < BURST {
                v -= h[0] * s[k + 1];
            }
            if k > 0 {
                v -= h[2] * s[k - 1];
            }
            (v * h[1].conj()).re / h0
        })
        .collect();
    Some(Equalized { soft, snr_db: 10.0 * (sig / err.max(1e-12)).log10() })
}

/// Index → bit of the SCH's training (bits 42–105) and tails, for the equaliser.
fn sch_known() -> Vec<(usize, u8)> {
    let mut k: Vec<(usize, u8)> = (0..3).chain(145..148).map(|i| (i, 0)).collect();
    k.extend(sch_training_bits().into_iter().enumerate().map(|(i, b)| (42 + i, b)));
    k
}

fn normal_known(tsc: usize) -> Vec<(usize, u8)> {
    let mut k: Vec<(usize, u8)> = (0..3).chain(145..148).map(|i| (i, 0)).collect();
    k.extend(tsc_bits(tsc).into_iter().enumerate().map(|(i, b)| (61 + i, b)));
    k
}

/// Where the training sequence fits best within ±`span` samples of `around`: (start, |correlation| per symbol).
fn align(x: &[Complex32], around: usize, span: usize, rot: Complex32, first: usize, bits: &[u8]) -> Option<(usize, f32)> {
    let lo = around.saturating_sub(span);
    let mut best: Option<(usize, f32)> = None;
    for at in lo..=around + span {
        if at + SPS * BURST >= x.len() {
            break;
        }
        let mut r = Complex32::new(1.0, 0.0);
        // rot^first without a loop of first steps
        for _ in 0..first {
            r *= rot;
        }
        let mut acc = Complex32::default();
        for (i, &b) in bits.iter().enumerate() {
            let v = x[at + SPS * (first + i)] * r;
            acc += if b == 0 { v } else { -v };
            r *= rot;
        }
        let c = acc.norm() / bits.len() as f32;
        if best.is_none_or(|(_, b)| c > b) {
            best = Some((at, c));
        }
    }
    best
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// Carrier, Hz from the capture's centre (measured on the FCCH).
    pub freq_offset_hz: f64,
    pub fcch: u32,
    pub sch_ok: u32,
    pub ncc: Option<u8>,
    pub bcc: Option<u8>,
    pub frame_number: Option<u32>,
    pub bcch_ok: u32,
    pub bcch_tried: u32,
    pub mcc: Option<String>,
    pub mnc: Option<String>,
    pub lac: Option<u16>,
    pub cell_id: Option<u16>,
    /// Neighbours' channels from SI2 (when listed as a bitmap), and the cell's own from SI1.
    pub neighbours: Vec<u16>,
    pub cell_channels: Vec<u16>,
    /// How much better than it is the cell asks phones to take it for when they choose one (SI3), dB.
    pub reselect_offset_db: Option<u8>,
    /// System Information types read (1, 2, 3, 4, 13, "2ter"…).
    pub system_info: Vec<String>,
    /// The cell has a channel for Cell Broadcast on this carrier, the blocks of it that were read, and the pages whole.
    pub broadcast_channel: bool,
    pub broadcast_blocks: u32,
    pub broadcasts: Vec<Page>,
    /// Equaliser's training fit on the SCH, dB.
    pub snr_db: f32,
    pub seconds: f64,
    /// The GMSK of the synchronisation bursts that decoded, for the card.
    #[serde(skip)]
    pub eye: Option<crate::constellation::Eye>,
}

/// To complex baseband at 4 samples a symbol: the carrier to zero, ±120 kHz, then to FS_G (a plain decimating
/// filter when the rate is a whole multiple, as SDRetriever's GSM captures are, else linear interpolation).
fn to_gsm_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let k = (fs / FS_G).round();
    if k >= 1.0 && (fs / FS_G - k).abs() < 1e-6 {
        let mut out = Vec::with_capacity(x.len() / k as usize + 1);
        crate::filter::ComplexDecimator::new(lowpass(24 * k as usize + 1, 120_000.0, fs), k as usize).process(&x, &mut out);
        return out;
    }
    let x = convolve_same(&x, &lowpass(((fs / 30_000.0) as usize) | 1, 120_000.0, fs));
    let step = fs / FS_G;
    let n = ((x.len() - 1) as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 * step;
            let k = t as usize;
            let f = (t - k as f64) as f32;
            x[k] * (1.0 - f) + x[k + 1] * f
        })
        .collect()
}

/// The frequency over bursts that start at `starts` (samples of `to_gsm_rate`), at 4 samples a symbol, for the eye. It
/// is taken from the capture again through a wider low-pass than the decoder's, which would narrow its swings.
fn burst_frequency(iq: &[Complex32], fs: f64, offset_hz: f64, starts: &[usize]) -> Vec<Vec<f32>> {
    let k = (fs / FS_G).round();
    // where a sample of to_gsm_rate came from: its decimator lags by half its 24·k + 1 taps
    let (step, lag) = if k >= 1.0 && (fs / FS_G - k).abs() < 1e-6 { (k, 12.0 * k) } else { (fs / FS_G, 0.0) };
    let taps = lowpass(((fs / 15_000.0) as usize).max(16) | 1, 170_000.0, fs);
    let half = taps.len() / 2;
    let n = 148 * SPS;
    starts
        .iter()
        .filter_map(|&s0| {
            let first = s0 as f64 * step - lag;
            let a = (first.floor() as i64 - half as i64 - 1).max(0) as usize;
            let b = (first + n as f64 * step).ceil() as usize + half + 2;
            if first < (half + 1) as f64 || b > iq.len() {
                return None;
            }
            let mut x = iq[a..b].to_vec();
            Mixer::new(offset_hz, fs).process(&mut x);
            // the low-pass's output only where it is needed
            let at = |j: usize| -> Complex32 { taps.iter().zip(&x[j - half..=j + half]).map(|(c, v)| *v * *c).sum() };
            let y: Vec<Complex32> = (0..n)
                .map(|i| {
                    let t = first - a as f64 + i as f64 * step;
                    let j = t as usize;
                    let f = (t - j as f64) as f32;
                    at(j) * (1.0 - f) + at(j + 1) * f
                })
                .collect();
            Some(crate::constellation::frequency(&y))
        })
        .collect()
}

/// FCCH bursts: stretches where the phase turns steadily by ±π/8 a sample (67.7 kHz at 4 samples a symbol), give
/// or take ±25 kHz of tuning error. Returns (rough start sample, frequency error Hz, sign of the tone).
fn find_fcch(x: &[Complex32]) -> Vec<(usize, f64, f32)> {
    const W: usize = 512;
    const STEP: usize = 16;
    let tol = 2.0 * std::f64::consts::PI * 25_000.0 / FS_G;
    let z: Vec<Complex32> = x.windows(2).map(|w| {
        let v = w[1] * w[0].conj();
        let n = v.norm();
        if n > 0.0 { v / n } else { v }
    }).collect();
    if z.len() < W {
        return Vec::new();
    }
    // (best window's start, its error, sign, coherence, last hit): one entry per run of hits; the window lying
    // wholly inside the burst (592 samples) turns most steadily, the ones half outside are pulled towards zero
    let mut hits: Vec<(usize, f64, f32, f32, usize, u32)> = Vec::new();
    let mut i = 0;
    while i + W <= z.len() {
        let s: Complex32 = z[i..i + W].iter().sum();
        let coh = s.norm() / W as f32;
        let ang = s.arg() as f64;
        let sign = if ang >= 0.0 { 1.0 } else { -1.0 };
        let err = ang - sign * std::f64::consts::FRAC_PI_8;
        if coh > 0.8 && err.abs() < tol {
            match hits.last_mut() {
                Some(h) if i - h.4 <= 2 * STEP && h.2 == sign as f32 => {
                    h.4 = i;
                    h.5 += 1;
                    if coh > h.3 {
                        (h.0, h.1, h.3) = (i, err, coh);
                    }
                }
                _ => hits.push((i, err, sign as f32, coh, i, 1)),
            }
        }
        i += STEP;
    }
    // a burst keeps a 512-sample window steady over ~80 samples of slide (5 steps); noise and other signals
    // manage a step or two now and then
    hits.into_iter()
        .filter(|h| h.5 >= 4)
        .map(|(at, err, sign, _, _, _)| (at, err * FS_G / (2.0 * std::f64::consts::PI), sign))
        .collect()
}

/// A block of 456 bits in four normal bursts, a frame apart, the first around sample `first`.
fn four_bursts(x: &[Complex32], first: i64, tsc: usize, rot: Complex32) -> Option<[u8; 23]> {
    let (known, training) = (normal_known(tsc), tsc_bits(tsc));
    let mut ib = vec![0f32; 456];
    for b in 0..4 {
        let around = usize::try_from(first).ok()? + b * FRAME;
        let (at, _) = align(x, around, 6, rot, 61, &training)?;
        let eq = equalize(x, at, rot, &known)?;
        // e(B, 0..56) are bits 3..59, e(B, 59..115) bits 88..144 (57 and 58 are the stealing flags)
        for j in 0..57 {
            ib[b * 114 + j] = eq.soft[3 + j];
            ib[b * 114 + 57 + j] = eq.soft[88 + j];
        }
    }
    xcch_decode(&xcch_deinterleave(&ib))
}

/// Where Cell Broadcast is: the timeslot, the first of its four frames in a multiframe of 51, and the training
/// sequence. From SI4's CBCH Channel Description (TS 44.018 10.5.2.5; TS 45.002 for the frames).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cbch {
    slot: u8,
    frame: u8,
    tsc: u8,
}

fn cbch(si4: &[u8; 23]) -> Option<Cbch> {
    // after the location area, cell selection (2 octets) and random access (3): an optional element, 0x64
    let &[0x64, kind, b, _, ..] = &si4[13..] else { return None };
    // one that hops is on other carriers most of the time
    if b & 0x10 != 0 {
        return None;
    }
    let frame = match kind >> 3 {
        0b00100..=0b00111 => 32, // with the BCCH, in place of the third SDCCH/4
        0b01000..=0b01111 => 8,  // in place of the third SDCCH/8
        _ => return None,
    };
    Some(Cbch { slot: kind & 7, frame, tsc: b >> 5 })
}

/// The pages whose four blocks came, from blocks with the number of their multiframe (TS 44.012, 3.3): an octet of
/// type, then 22 of the page's 88.
fn pages(blocks: &[(u32, [u8; 23])]) -> Vec<Page> {
    let mut out: Vec<Page> = Vec::new();
    for (first, _) in blocks.iter().filter(|(m, _)| m % 4 == 0) {
        let mut all = Vec::with_capacity(88);
        for k in 0..4 {
            let Some((_, b)) = blocks.iter().find(|(m, b)| *m == first + k && b[0] & 0x0F == k as u8) else { break };
            all.extend_from_slice(&b[1..]);
            // the last block says so
            if b[0] & 0x10 != 0 {
                out.extend(crate::cbs::page(&all).filter(|p| !out.contains(p)));
                break;
            }
        }
    }
    out
}

/// A GSM broadcast carrier `offset_hz` from the centre of `iq` (at `fs` ≥ 1 MS/s, ideally over a second): its
/// identity and the System Information it sends.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let x0 = to_gsm_rate(iq, fs, offset_hz);
    let fcch = find_fcch(&x0);
    if fcch.is_empty() {
        return None;
    }
    // frequency error: the median over the bursts; the tone's side tells which way the phase turns
    let mut errs: Vec<f64> = fcch.iter().map(|f| f.1).collect();
    errs.sort_by(f64::total_cmp);
    let err = errs[errs.len() / 2];
    let sign = if fcch.iter().filter(|f| f.2 > 0.0).count() * 2 >= fcch.len() { 1.0 } else { -1.0 };
    let mut x = x0;
    Mixer::new(err, FS_G).process(&mut x);
    let rot = Complex32::new(0.0, -sign);
    let mut r = Report { freq_offset_hz: offset_hz + err, fcch: fcch.len() as u32, seconds: x.len() as f64 / FS_G, ..Default::default() };
    let sch_bits = sch_training_bits();
    let known_sch = sch_known();
    let mut found: Vec<(usize, Sch, f32)> = Vec::new();
    for &(at, _, sg) in &fcch {
        if sg != sign as f32 {
            continue;
        }
        // the SCH is the next frame's timeslot 0; the FCCH hit is within ~80 samples of its burst's start
        let Some((s0, _)) = align(&x, at + FRAME, 120, rot, 42, &sch_bits) else { continue };
        let Some(eq) = equalize(&x, s0, rot, &known_sch) else { continue };
        let coded: Vec<f32> = eq.soft[3..42].iter().chain(&eq.soft[106..145]).copied().collect();
        // a 10-bit CRC lets one in a thousand random words through: the training must fit too
        if eq.snr_db < 3.0 {
            continue;
        }
        let Some(sch) = sch_decode(&coded) else { continue };
        found.push((s0, sch, eq.snr_db));
    }
    // one base station: the identity most SCHs agree on, and only if at least two do
    let bsic = |s: &Sch| (s.ncc, s.bcc);
    let Some(best) = found.iter().map(|f| bsic(&f.1)).max_by_key(|b| found.iter().filter(|f| bsic(&f.1) == *b).count()) else {
        return Some(r);
    };
    found.retain(|f| bsic(&f.1) == best);
    if found.len() < 2 {
        return Some(r);
    }
    r.sch_ok = found.len() as u32;
    (r.ncc, r.bcc) = (Some(best.0), Some(best.1));
    r.frame_number = Some(found[0].1.frame_number());
    r.snr_db = found.iter().map(|f| f.2).sum::<f32>() / found.len() as f32;
    let starts: Vec<usize> = found.iter().map(|f| f.0).take(16).collect();
    let bursts = burst_frequency(iq, fs, offset_hz + err, &starts);
    let bursts: Vec<&[f32]> = bursts.iter().map(Vec::as_slice).collect();
    r.eye = crate::constellation::eye("gmsk", &bursts, SPS as f64, 0.3, Some(FS_G / std::f64::consts::TAU));
    let mut multiframes: Vec<(usize, Sch)> = Vec::new();
    for &(s0, sch, _) in &found {
        // the multiframe's start: the SCH is in frame t3 of 51
        let mf = s0 as i64 - sch.t3 as i64 * FRAME as i64;
        if mf >= 0 && !multiframes.iter().any(|(m, _)| (*m as i64 - mf).abs() < 1000) {
            multiframes.push((mf as usize, sch));
        }
    }
    // BCCH: timeslot 0 of frames 2–5 in each multiframe
    let mut place = None;
    for &(mf, sch) in &multiframes {
        r.bcch_tried += 1;
        let Some(l2) = four_bursts(&x, (mf + 2 * FRAME) as i64, sch.bcc as usize, rot) else { continue };
        r.bcch_ok += 1;
        read_system_info(&l2, &mut r);
        if l2[1] & 0x0F == 6 && l2[2] == 0x1C {
            place = cbch(&l2);
        }
    }
    if let Some(p) = place {
        r.broadcast_channel = true;
        let mut blocks: Vec<(u32, [u8; 23])> = Vec::new();
        for &(s0, sch, _) in &found {
            let number = sch.frame_number() / 51;
            if blocks.iter().any(|b| b.0 == number) {
                continue;
            }
            let first = s0 as i64 + (p.frame as i64 - sch.t3 as i64) * FRAME as i64 + p.slot as i64 * FRAME as i64 / 8;
            let Some(b) = four_bursts(&x, first, p.tsc as usize, rot) else { continue };
            // the link protocol's number for Cell Broadcast: the frames of a phone's own channel have another. The
            // highest bit is to be ignored.
            if b[0] & 0x60 == 0x20 {
                blocks.push((number, b));
            }
        }
        r.broadcast_blocks = blocks.len() as u32;
        r.broadcasts = pages(&blocks);
    }
    r.system_info.sort();
    r.system_info.dedup();
    Some(r)
}

/// MCC and MNC from the three BCD octets of a location area identity.
fn plmn(b: &[u8]) -> (String, String) {
    let d = |v: u8| if v < 10 { char::from(b'0' + v) } else { '?' };
    let mcc: String = [b[0] & 15, b[0] >> 4, b[1] & 15].into_iter().map(d).collect();
    let mut mnc: String = [b[2] & 15, b[2] >> 4].into_iter().map(d).collect();
    if b[1] >> 4 != 0xF {
        mnc.push(d(b[1] >> 4));
    }
    (mcc, mnc)
}

/// Channels from a 16-octet cell channel or neighbour cell description, in any of its formats (3GPP TS 44.018,
/// 10.5.2.1b and 10.5.2.13): a bit map of channels 1–124, a bit map from any first channel, or one of the range
/// formats, which networks on 1800 MHz and the railways' channels (955–974) have to use.
fn channel_list(b: &[u8]) -> Vec<u16> {
    if b.len() < 16 {
        return Vec::new();
    }
    let bits = |at: usize, n: usize| (at..at + n).fold(0i32, |v, i| v << 1 | (b[i / 8] >> (7 - i % 8) & 1) as i32);
    let mut out: Vec<u16> = match (b[0] >> 6, b[0] >> 1 & 7) {
        (0, _) => bitmap0(b),
        (2, f) => match f {
            0..=3 => {
                let mut v = range(&bits, 6, 1024, 16);
                if b[0] & 4 != 0 {
                    v.push(0);
                }
                v
            }
            7 => {
                let first = bits(7, 10);
                (0..=111).filter(|&n| n == 0 || bits(16 + n as usize, 1) == 1).map(|n| ((first + n) % 1024) as u16).collect()
            }
            _ => {
                let first = bits(7, 10);
                let (r, n) = [(512, 17), (256, 21), (128, 28)][f as usize - 4];
                let mut v: Vec<u16> = range(&bits, 17, r, n).into_iter().map(|k| ((first + k as i32) % 1024) as u16).collect();
                v.push(first as u16);
                v
            }
        },
        _ => Vec::new(),
    };
    out.sort_unstable();
    out.dedup();
    out
}

/// The numbers of a range format: a binary tree stored as differences W(1), W(2)…, each level one bit shorter than
/// the one above. A number is its own W plus its parents', the left branch half a range lower (TS 44.018 annex J).
/// The list ends at the first zero.
fn range(bits: &dyn Fn(usize, usize) -> i32, mut at: usize, r: i32, count: usize) -> Vec<u16> {
    // a mod n, with n in the place of 0
    let smod = |a: i32, n: i32| (a - 1).rem_euclid(n) + 1;
    let mut w = vec![0i32; count + 1];
    for (i, v) in w.iter_mut().enumerate().skip(1) {
        let len = (r.ilog2() - i.ilog2()) as usize;
        *v = bits(at, len);
        at += len;
    }
    (1..=count)
        .take_while(|&i| w[i] != 0)
        .map(|i| {
            let (mut i, mut n) = (i, w[i]);
            while i > 1 {
                let g = 1usize << i.ilog2();
                let left = 2 * i < 3 * g;
                i -= if left { g / 2 } else { g };
                n = smod(n + w[i] - if left { r / g as i32 } else { 0 }, 2 * r / g as i32 - 1);
            }
            n as u16
        })
        .collect()
}

/// Channels 1–124 from the bit map 0 format.
fn bitmap0(b: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    for bit in 0..4 {
        if b[0] >> bit & 1 != 0 {
            out.push(121 + bit as u16);
        }
    }
    for o in 1..16 {
        for bit in 0..8 {
            if b[o] >> bit & 1 != 0 {
                out.push(((15 - o) * 8 + bit + 1) as u16);
            }
        }
    }
    out.sort_unstable();
    out
}

fn read_system_info(l2: &[u8; 23], r: &mut Report) {
    // octet 1: L2 pseudo length; 2: protocol discriminator (RR, 6); 3: message type
    if l2[1] & 0x0F != 0x06 {
        return;
    }
    let name = match l2[2] {
        0x19 => "1",
        0x1A => "2",
        0x1B => "3",
        0x1C => "4",
        0x02 => "2bis",
        0x03 => "2ter",
        0x07 => "2quater",
        0x00 => "13",
        _ => return,
    };
    r.system_info.push(name.to_string());
    match l2[2] {
        0x1B => {
            r.cell_id = Some(u16::from_be_bytes([l2[3], l2[4]]));
            let (mcc, mnc) = plmn(&l2[5..8]);
            (r.mcc, r.mnc) = (Some(mcc), Some(mnc));
            r.lac = Some(u16::from_be_bytes([l2[8], l2[9]]));
            // the rest octets begin with it, if there is one (TS 44.018 10.5.2.34); after a penalty time of 31 it counts
            // against the cell (TS 45.008 6.4)
            r.reselect_offset_db = (l2[19] & 0x80 != 0 && l2[20] & 0x1F != 31).then_some((l2[19] & 0x3F) * 2);
        }
        0x1C => {
            let (mcc, mnc) = plmn(&l2[3..6]);
            (r.mcc, r.mnc) = (Some(mcc), Some(mnc));
            r.lac = Some(u16::from_be_bytes([l2[6], l2[7]]));
        }
        // SI2bis and 2ter carry the neighbours that did not fit in SI2
        0x1A | 0x02 | 0x03 => {
            r.neighbours.extend(channel_list(&l2[3..19]));
            r.neighbours.sort_unstable();
            r.neighbours.dedup();
        }
        0x19 => r.cell_channels = channel_list(&l2[3..19]),
        _ => {}
    }
}

/// The GSM channel number (ARFCN) of a downlink frequency, in the 900 (with the railways' extension below it), 1800,
/// 850 and 1900 MHz bands (3GPP TS 45.005, 2).
pub fn arfcn(freq_hz: f64) -> Option<u16> {
    let f = freq_hz / 1e6;
    let ch = |base: f64, first: i32| {
        let n = ((f - base) / 0.2).round();
        ((f - base - n * 0.2).abs() < 0.03).then_some((n as i32 + first) as u16)
    };
    match f {
        _ if (935.2..=959.8).contains(&f) => ch(935.2, 1),
        // E-GSM 975–1023 (925.2–934.8 MHz) and channel 0 at 935.0
        _ if (925.2..=934.8).contains(&f) => ch(925.2, 975),
        // R-GSM and ER-GSM 940–974 (918.2–925.0 MHz): the railways' own, GSM-R
        _ if (918.2..925.1).contains(&f) => ch(918.2, 940),
        _ if (934.9..935.1).contains(&f) => Some(0),
        _ if (1805.2..=1879.8).contains(&f) => ch(1805.2, 512),
        _ if (869.2..=893.8).contains(&f) => ch(869.2, 128),
        _ if (1930.2..=1989.8).contains(&f) => ch(1930.2, 512),
        _ => None,
    }
}

// ---------- synthesis (tests and the demo) ----------

#[derive(Clone, Debug)]
pub struct SynthCell {
    pub ncc: u8,
    pub bcc: u8,
    pub mcc: &'static str,
    pub mnc: &'static str,
    pub lac: u16,
    pub cell_id: u16,
    pub arfcn: u16,
    pub neighbours: Vec<u16>,
    pub reselect_offset_db: Option<u8>,
    /// Where Cell Broadcast is, and the pages it sends in turns.
    broadcast: Option<(Cbch, Vec<[u8; 88]>)>,
}

pub fn demo_cell() -> SynthCell {
    let pages = vec![crate::cbs::synth(50, 0x0010, 0x01, 0x11, "SDRetriever demo area")];
    SynthCell {
        ncc: 2,
        bcc: 5,
        mcc: "260",
        mnc: "03",
        lac: 0x1F4A,
        cell_id: 0x2B67,
        arfcn: 89,
        neighbours: vec![3, 17, 42, 89, 101],
        reselect_offset_db: None,
        broadcast: Some((Cbch { slot: 0, frame: 32, tsc: 5 }, pages)),
    }
}

/// A railway's cell (GSM-R): a channel below the public band, its neighbours a bit map from the first of them.
pub fn demo_railway_cell() -> SynthCell {
    SynthCell { ncc: 1, bcc: 3, mcc: "260", mnc: "35", lac: 0x0A11, cell_id: 0x0C35, arfcn: 957, neighbours: vec![955, 957, 961, 966, 971], reselect_offset_db: None, broadcast: None }
}

fn plmn_octets(mcc: &str, mnc: &str) -> [u8; 3] {
    let d: Vec<u8> = mcc.bytes().map(|c| c - b'0').collect();
    let n: Vec<u8> = mnc.bytes().map(|c| c - b'0').collect();
    let n3 = if n.len() == 3 { n[2] } else { 0xF };
    [d[1] << 4 | d[0], n3 << 4 | d[2], n[1] << 4 | n[0]]
}

fn bitmap0_octets(chs: &[u16]) -> [u8; 16] {
    let mut b = [0u8; 16];
    for &c in chs {
        match c {
            121..=124 => b[0] |= 1 << (c - 121),
            1..=120 => {
                let o = 15 - (c as usize - 1) / 8;
                b[o] |= 1 << ((c - 1) % 8);
            }
            _ => {}
        }
    }
    b
}

/// The variable bit map: the first channel, then a bit for each of the 111 after it.
fn variable_bitmap_octets(chs: &[u16]) -> [u8; 16] {
    let mut b = [0u8; 16];
    let first = *chs.iter().min().expect("a channel");
    b[0] = 0x8E | (first >> 9) as u8;
    b[1] = (first >> 1) as u8;
    b[2] = ((first & 1) << 7) as u8;
    for n in chs.iter().map(|c| c - first).filter(|&n| n > 0) {
        b[(16 + n as usize) / 8] |= 0x80 >> (n % 8);
    }
    b
}

fn channel_octets(chs: &[u16]) -> [u8; 16] {
    if chs.iter().all(|c| (1..=124).contains(c)) { bitmap0_octets(chs) } else { variable_bitmap_octets(chs) }
}

/// The cell's SI1–SI4 as L2 frames (unused octets padded with 0x2B).
fn system_info(cell: &SynthCell) -> [[u8; 23]; 4] {
    let mut out = [[0x2Bu8; 23]; 4];
    let lai = {
        let p = plmn_octets(cell.mcc, cell.mnc);
        [p[0], p[1], p[2], (cell.lac >> 8) as u8, cell.lac as u8]
    };
    // SI1: cell channel description
    out[0][..3].copy_from_slice(&[0x55, 0x06, 0x19]);
    out[0][3..19].copy_from_slice(&channel_octets(&[cell.arfcn]));
    // SI2: neighbour cell description, NCC permitted
    out[1][..3].copy_from_slice(&[0x59, 0x06, 0x1A]);
    out[1][3..19].copy_from_slice(&channel_octets(&cell.neighbours));
    out[1][19] = 0xFF;
    // SI3: cell identity, location area
    out[2][..3].copy_from_slice(&[0x49, 0x06, 0x1B]);
    out[2][3..5].copy_from_slice(&cell.cell_id.to_be_bytes());
    out[2][5..10].copy_from_slice(&lai);
    if let Some(db) = cell.reselect_offset_db {
        out[2][19..21].copy_from_slice(&[0x80 | db / 2, 0]);
    }
    // SI4: location area
    out[3][..3].copy_from_slice(&[0x31, 0x06, 0x1C]);
    out[3][3..8].copy_from_slice(&lai);
    if let Some((p, _)) = &cell.broadcast {
        let kind = if p.frame == 32 { 0b00110 } else { 0b01010 };
        out[3][13..17].copy_from_slice(&[0x64, kind << 3 | p.slot, p.tsc << 5 | (cell.arfcn >> 8) as u8, cell.arfcn as u8]);
    }
    out
}

/// Cell Broadcast's block of a multiframe: the pages in turns in the first four of eight, nothing in the others.
fn broadcast_block(pages: &[[u8; 88]], multiframe: u32) -> [u8; 23] {
    let mut b = [0x2B; 23];
    let k = multiframe as usize % 8;
    if k >= 4 {
        b[0] = 0x2F;
    } else {
        b[0] = 0x20 | k as u8 | if k == 3 { 0x10 } else { 0 };
        b[1..].copy_from_slice(&pages[multiframe as usize / 8 % pages.len()][22 * k..][..22]);
    }
    b
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }

    fn bit(&mut self) -> u8 {
        (self.next() > 0.0) as u8
    }
}

/// Timeslot 0 of frame `fn_` and random traffic-like bursts elsewhere, as one frame's 1250 bits (guard bits 1).
fn frame_bits(cell: &SynthCell, fn_: u32, si: &[Vec<u8>; 4], g: &mut Lcg) -> Vec<u8> {
    let normal = |data: &[u8], tsc: usize| -> Vec<u8> {
        let mut b = vec![0, 0, 0];
        b.extend_from_slice(&data[..57]);
        b.push(1);
        b.extend(tsc_bits(tsc));
        b.push(1);
        b.extend_from_slice(&data[57..114]);
        b.extend([0, 0, 0]);
        b
    };
    let t3 = fn_ % 51;
    let mut bits = Vec::with_capacity(1250);
    for ts in 0..8 {
        let start = (ts as f64 * 156.25) as usize;
        let end = ((ts + 1) as f64 * 156.25) as usize;
        let burst: Vec<u8> = if ts == 0 && t3 % 10 == 0 && t3 != 50 {
            vec![0; BURST]
        } else if ts == 0 && t3 % 10 == 1 && t3 <= 41 {
            let c = sch_encode(&Sch::of(cell.ncc, cell.bcc, fn_));
            let mut b = vec![0, 0, 0];
            b.extend_from_slice(&c[..39]);
            b.extend(sch_training_bits());
            b.extend_from_slice(&c[39..]);
            b.extend([0, 0, 0]);
            b
        } else if ts == 0 && (2..=5).contains(&t3) {
            // BCCH norm: SI by TC = (FN div 51) mod 8; TC 0 SI1, 1 SI2, 2 and 6 SI3, 3 and 7 SI4, 4–5 SI1–SI2 again
            let tc = (fn_ / 51) % 8;
            let which = match tc {
                0 | 4 => 0,
                1 | 5 => 1,
                2 | 6 => 2,
                _ => 3,
            };
            normal(&si[which][(t3 - 2) as usize * 114..(t3 - 1) as usize * 114], cell.bcc as usize)
        } else if let Some((p, pages)) = cell.broadcast.as_ref().filter(|(p, _)| ts == p.slot as usize && (p.frame as u32..p.frame as u32 + 4).contains(&t3)) {
            let block = xcch_interleave(&xcch_encode(&broadcast_block(pages, fn_ / 51)));
            normal(&block[(t3 as usize - p.frame as usize) * 114..][..114], p.tsc as usize)
        } else {
            let data: Vec<u8> = (0..114).map(|_| g.bit()).collect();
            normal(&data, cell.bcc as usize)
        };
        bits.extend(burst);
        bits.extend(std::iter::repeat_n(1, end - start - BURST));
    }
    bits
}

/// `seconds` of the cell's broadcast carrier from frame `fn0`, as cs8 at `fs` with the carrier `offset_hz` from the
/// centre, `ppm` of clock error (frequency and timing), in noise.
pub fn synth_capture(cell: &SynthCell, fn0: u32, seconds: f64, fs: f64, offset_hz: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    let si: [Vec<u8>; 4] = system_info(cell).map(|l2| xcch_interleave(&xcch_encode(&l2)));
    let frames = (seconds * SYMBOL_RATE / 1250.0).ceil() as u32 + 1;
    let mut bits = Vec::new();
    for f in 0..frames {
        bits.extend(frame_bits(cell, fn0 + f, &si, &mut g));
    }
    let base = gmsk(&bits);
    // to `fs`: the transmitter's clock runs `ppm` fast
    let step = FS_G * (1.0 + ppm * 1e-6) / fs;
    let n = (seconds * fs) as usize;
    let carrier = offset_hz + ppm * 1e-6 * 950e6;
    (0..n)
        .map(|i| {
            let t = i as f64 * step;
            let k = t as usize;
            let f = (t - k as f64) as f32;
            let v = if k + 1 < base.len() { base[k] * (1.0 - f) + base[k + 1] * f } else { Complex32::default() };
            let ph = 2.0 * std::f64::consts::PI * carrier * i as f64 / fs;
            v * Complex32::from_polar(0.4, ph as f32) + Complex32::new(noise * g.next(), noise * g.next())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn training_sequences_have_their_cyclic_extension() {
        // each TSC is 16 bits with 5 repeated before and after: a wrong bit from memory would break this
        for i in 0..8 {
            let t = tsc_bits(i);
            assert_eq!(t[0..5], t[16..21], "TSC {i}");
            assert_eq!(t[21..26], t[5..10], "TSC {i}");
        }
        assert_eq!(sch_training_bits().len(), 64);
    }

    #[test]
    fn codes_round_trip() {
        let mut l2 = [0u8; 23];
        for (i, v) in l2.iter_mut().enumerate() {
            *v = (i * 37 + 11) as u8;
        }
        let c = xcch_encode(&l2);
        assert_eq!(c.len(), 456);
        let soft: Vec<f32> = c.iter().map(|&b| if b == 0 { 1.0 } else { -1.0 }).collect();
        assert_eq!(xcch_decode(&soft), Some(l2));
        // a few wrong bits are corrected
        let mut bad = soft.clone();
        for k in [5, 60, 200, 333, 410] {
            bad[k] = -bad[k];
        }
        assert_eq!(xcch_decode(&bad), Some(l2));
        // through the interleaver and back
        let i = xcch_interleave(&c);
        let back = xcch_deinterleave(&i.iter().map(|&b| if b == 0 { 1.0 } else { -1.0 }).collect::<Vec<f32>>());
        assert_eq!(back, soft);
        // SCH: identity and frame number survive coding
        let s = Sch::of(5, 3, 2_715_647 - 2_715_647 % 51 + 21);
        let soft: Vec<f32> = sch_encode(&s).iter().map(|&b| if b == 0 { 1.0 } else { -1.0 }).collect();
        let d = sch_decode(&soft).unwrap();
        assert_eq!((d.ncc, d.bcc, d.frame_number()), (5, 3, s.frame_number()));
        assert_eq!(s.frame_number(), 2_715_647 - 2_715_647 % 51 + 21);
    }

    #[test]
    fn channels_and_plmn() {
        assert_eq!(arfcn(935.2e6 + 88.0 * 0.2e6), Some(89));
        assert_eq!(arfcn(952.8e6), Some(89));
        assert_eq!(arfcn(925.2e6), Some(975));
        assert_eq!(arfcn(1805.2e6), Some(512));
        assert_eq!(arfcn(1000e6), None);
        // the railways' extension meets E-GSM at 925.2 MHz
        assert_eq!((arfcn(921.2e6), arfcn(925.0e6), arfcn(918.2e6), arfcn(917.8e6)), (Some(955), Some(974), Some(940), None));
        let p = plmn_octets("260", "03");
        assert_eq!(plmn(&p), ("260".to_string(), "03".to_string()));
        let p = plmn_octets("310", "260");
        assert_eq!(plmn(&p), ("310".to_string(), "260".to_string()));
        let chs = vec![1, 8, 9, 64, 120, 121, 124];
        assert_eq!(bitmap0(&bitmap0_octets(&chs)), chs);
    }

    #[test]
    fn channel_lists_in_every_format() {
        let chs = vec![955, 957, 961, 966, 971, 1023, 40];
        // the variable bit map wraps from 1023 to 0
        let mut b = variable_bitmap_octets(&chs[..6]);
        let n = (1024 + 40 - 955) as usize;
        b[(16 + n) / 8] |= 0x80 >> (n % 8);
        assert_eq!(channel_list(&b), vec![40, 955, 957, 961, 966, 971, 1023]);

        // the range formats against the formulas written out in TS 44.018 (10.5.2.13.3 and 10.5.2.13.6)
        let smod = |a: i32, n: i32| (a - 1).rem_euclid(n) + 1;
        let put = |b: &mut [u8; 16], at: &mut usize, v: i32, n: usize| {
            for k in (0..n).rev() {
                b[*at / 8] |= ((v >> k & 1) as u8) << (7 - *at % 8);
                *at += 1;
            }
        };
        let mut g = Lcg(5);
        for _ in 0..200 {
            let mut any = |n: usize| 1 + ((g.next() + 0.5) * ((1 << n) - 1) as f32) as i32 % ((1 << n) - 1);
            let w: Vec<i32> = [10, 9, 9, 8, 8, 8].iter().map(|&n| any(n)).collect();
            let mut b = [0u8; 16];
            b[0] = 0x84; // range 1024, channel 0 in the list
            let mut at = 6;
            for (v, n) in w.iter().zip([10, 9, 9, 8, 8, 8]) {
                put(&mut b, &mut at, *v, n);
            }
            let mut want = vec![
                0,
                w[0],
                smod(w[0] - 512 + w[1], 1023),
                smod(w[0] + w[2], 1023),
                smod(w[0] - 512 + smod(w[1] - 256 + w[3], 511), 1023),
                smod(w[0] + smod(w[2] - 256 + w[4], 511), 1023),
                smod(w[0] - 512 + smod(w[1] + w[5], 511), 1023),
            ];
            want.sort_unstable();
            want.dedup();
            assert_eq!(channel_list(&b).into_iter().map(i32::from).collect::<Vec<_>>(), want);

            let first = 950;
            let w: Vec<i32> = [7, 6, 6, 5].iter().map(|&n| any(n)).collect();
            let mut b = [0u8; 16];
            b[0] = 0x8C; // range 128
            let mut at = 7;
            put(&mut b, &mut at, first, 10);
            for (v, n) in w.iter().zip([7, 6, 6, 5]) {
                put(&mut b, &mut at, *v, n);
            }
            let mut want: Vec<i32> = [0, w[0], smod(w[0] - 64 + w[1], 127), smod(w[0] + w[2], 127), smod(w[0] - 64 + smod(w[1] - 32 + w[3], 63), 127)]
                .iter()
                .map(|n| (first + n) % 1024)
                .collect();
            want.sort_unstable();
            want.dedup();
            assert_eq!(channel_list(&b).into_iter().map(i32::from).collect::<Vec<_>>(), want);
        }
    }

    #[test]
    fn a_railway_cell_names_its_neighbours() {
        let cell = demo_railway_cell();
        let fs = 13e6 / 6.0;
        let x = synth_capture(&cell, 1_234_567 - 1_234_567 % 51 - 3, 2.0, fs, -300e3, 5.0, 0.1, 3);
        let r = report(&x, fs, -300e3).expect("FCCH");
        assert_eq!((r.mcc.as_deref(), r.mnc.as_deref()), (Some("260"), Some("35")));
        assert_eq!((r.neighbours, r.cell_channels), (cell.neighbours, vec![957]));
    }

    #[test]
    fn a_cell_that_holds_on_to_phones() {
        let fs = 13e6 / 6.0;
        for db in [None, Some(0), Some(20), Some(126)] {
            let cell = SynthCell { neighbours: vec![], reselect_offset_db: db, ..demo_cell() };
            let r = report(&synth_capture(&cell, 1_234_567 - 1_234_567 % 51 - 3, 2.0, fs, 100e3, 5.0, 0.1, 9), fs, 100e3).expect("FCCH");
            assert!(r.system_info.iter().any(|s| s == "2") && r.neighbours.is_empty(), "{r:?}");
            assert_eq!(r.reselect_offset_db, db);
        }
        // a penalty time of 31 turns it round
        let mut si3 = system_info(&SynthCell { reselect_offset_db: Some(20), ..demo_cell() })[2];
        si3[20] = 31;
        let mut r = Report::default();
        read_system_info(&si3, &mut r);
        assert_eq!((r.lac, r.reselect_offset_db), (Some(0x1F4A), None));
    }

    #[test]
    fn a_cell_from_its_broadcast_carrier() {
        let cell = demo_cell();
        let fs = 13e6 / 6.0;
        // 1.2 s from a frame number near a multiframe boundary, 250 kHz off centre, a 10 ppm clock error
        for (ppm, noise) in [(0.0, 0.05), (10.0, 0.2)] {
            let x = synth_capture(&cell, 1_234_567 - 1_234_567 % 51 - 3, 2.0, fs, 250e3, ppm, noise, 7);
            let r = report(&x, fs, 250e3).expect("FCCH");
            assert!(r.sch_ok >= 5, "ppm {ppm}: {r:?}");
            assert_eq!((r.ncc, r.bcc), (Some(2), Some(5)));
            assert!(r.bcch_ok >= 4, "ppm {ppm}: {r:?}");
            assert_eq!((r.mcc.as_deref(), r.mnc.as_deref()), (Some("260"), Some("03")));
            assert_eq!((r.lac, r.cell_id), (Some(0x1F4A), Some(0x2B67)));
            assert_eq!(r.neighbours, cell.neighbours);
            assert_eq!(r.cell_channels, vec![89]);
            // eight multiframes and a half, from the end of one that a page starts after
            assert!(r.broadcast_channel && r.broadcast_blocks >= 7, "ppm {ppm}: {r:?}");
            let p = &r.broadcasts[0];
            assert_eq!((r.broadcasts.len(), p.id, p.kind, p.language.as_deref(), p.text.as_str()), (1, 50, "info", Some("en"), "SDRetriever demo area"));
            assert!(r.system_info.iter().any(|s| s == "3") && r.system_info.iter().any(|s| s == "2"));
            assert!((r.freq_offset_hz - 250e3 - ppm * 950.0).abs() < 300.0, "{}", r.freq_offset_hz);
            // GMSK turns a quarter a symbol: a deviation of a quarter of the symbol rate
            let e = r.eye.as_ref().expect("eye");
            assert_eq!(e.modulation, "gmsk");
            assert!((e.deviation_hz.unwrap() as f64 / (SYMBOL_RATE / 4.0) - 1.0).abs() < 0.02, "{e:?}");
            assert!(e.error < if noise < 0.1 { 0.05 } else { 0.15 }, "noise {noise}: {}", e.error);
        }
    }

    /// On a timeslot of its own with its own training sequence, two pages of a warning in turns.
    #[test]
    fn a_warning_on_another_timeslot() {
        let two = ["This is a test of the public warning system. ", "No action is needed."];
        let pages = (0..2).map(|k| crate::cbs::synth(0x111C, 0x5120, 0x01, (k as u8 + 1) << 4 | 2, two[k])).collect();
        let cell = SynthCell { broadcast: Some((Cbch { slot: 2, frame: 8, tsc: 3 }, pages)), ..demo_cell() };
        let x = synth_capture(&cell, 51 * 8 * 100 - 5, 3.9, 13e6 / 6.0, 250e3, 5.0, 0.2, 7);
        let r = report(&x, 13e6 / 6.0, 250e3).expect("FCCH");
        let read: Vec<(&str, u8, u8, &str)> = r.broadcasts.iter().map(|p| (p.kind, p.page, p.of, p.text.as_str())).collect();
        assert_eq!(read, [("test", 1, 2, two[0].trim()), ("test", 2, 2, two[1])], "{r:?}");
    }

    #[test]
    fn cell_broadcast_in_si4() {
        let mut si4 = system_info(&demo_cell())[3];
        assert_eq!(cbch(&si4), Some(Cbch { slot: 0, frame: 32, tsc: 5 }));
        // one that hops, a traffic channel, none
        for (at, v) in [(15, si4[15] | 0x10), (14, 0x09), (13, 0x2B)] {
            let had = std::mem::replace(&mut si4[at], v);
            assert_eq!(cbch(&si4), None);
            si4[at] = had;
        }
        // three blocks of four, and one of a schedule in the place of the first
        let block = |k: u32| (k, broadcast_block(&[crate::cbs::synth(50, 1, 1, 0x11, "Area 7")], k));
        assert_eq!(pages(&[block(0), block(1), block(2), block(3)]).len(), 1);
        assert_eq!(pages(&[block(0), block(1), block(3)]), []);
        let mut schedule = block(0);
        schedule.1[0] = 0x28;
        assert_eq!(pages(&[schedule, block(1), block(2), block(3)]), []);
    }

    #[test]
    fn noise_is_no_cell() {
        let mut g = Lcg(1);
        let x: Vec<Complex32> = (0..2_000_000).map(|_| Complex32::new(0.2 * g.next(), 0.2 * g.next())).collect();
        assert!(report(&x, 2e6, 0.0).is_none_or(|r| r.sch_ok == 0));
    }
}
