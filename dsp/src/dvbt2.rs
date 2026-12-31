//! DVB-T2 confirmed by its P1 symbol (ETSI EN 302 755 V1.4.1, clause 9.8): a 1K OFDM symbol "A" with
//! frequency-shifted copies of its first 542 and last 482 samples before and after it (C-A-B). Nothing else on air
//! has that structure, so finding it is the confirmation; its 384 carriers then carry S1 (SISO/MISO, T2-Lite) and
//! S2 (FFT size, guard interval group, mixed bit) as DBPSK, scrambled with a PRBS (1 + X^14 + X^15).
//!
//! Behind the P1 come the P2 symbols with the L1 signalling (clauses 7.2, 7.3 and 8.3.5): L1-pre in BPSK under a
//! 16K LDPC code of rate 1/4, then L1-post, which lists the PLPs with their modulation, code rate and FEC blocks per
//! frame. Both end in a CRC-32, which confirms what was read. MISO frames are read this far too: the second group of
//! transmitters inverts every other P2 pilot, which gives both channels, and the cells come out of their Alamouti
//! pairs.
//!
//! Works at the elementary rate of the channel: 64/7 MS/s for 8 MHz channels (T = 7/64 µs), 8 MS/s for 7 MHz.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dvb_fec::{self, put, take};
use crate::fm::Mixer;

/// Elementary rate of an 8 MHz channel (T = 7/64 µs).
pub const FS_8MHZ: f64 = 64e6 / 7.0;
/// Elementary rate of a 7 MHz channel (T = 1/8 µs).
pub const FS_7MHZ: f64 = 8e6;

const NA: usize = 1024;
const NC: usize = 542;
const NB: usize = 482;
pub(crate) const LEN: usize = NC + NA + NB;
/// How well a P1's carriers have to match the patterns of S1 and S2. Noise matches the best of them at 0.16 and hardly
/// ever at 0.35; a P1 3 dB under the noise, about where the correlation stops seeing it, still does at 0.6.
const MIN_QUALITY: f32 = 0.45;

/// Active carriers of P1, k in 0..853 with 426 at the centre (table 68).
const CARRIERS: [u16; 384] = [
    44, 45, 47, 51, 54, 59, 62, 64, 65, 66, 70, 75, 78, 80, 81, 82, 84, 85, 87, 88, 89, 90, 94, 96, 97, 98, 102, 107,
    110, 112, 113, 114, 116, 117, 119, 120, 121, 122, 124, 125, 127, 131, 132, 133, 135, 136, 137, 138, 142, 144, 145,
    146, 148, 149, 151, 152, 153, 154, 158, 160, 161, 162, 166, 171, 172, 173, 175, 179, 182, 187, 190, 192, 193, 194,
    198, 203, 206, 208, 209, 210, 212, 213, 215, 216, 217, 218, 222, 224, 225, 226, 230, 235, 238, 240, 241, 242, 244,
    245, 247, 248, 249, 250, 252, 253, 255, 259, 260, 261, 263, 264, 265, 266, 270, 272, 273, 274, 276, 277, 279, 280,
    281, 282, 286, 288, 289, 290, 294, 299, 300, 301, 303, 307, 310, 315, 318, 320, 321, 322, 326, 331, 334, 336, 337,
    338, 340, 341, 343, 344, 345, 346, 350, 352, 353, 354, 358, 363, 364, 365, 367, 371, 374, 379, 382, 384, 385, 386,
    390, 395, 396, 397, 399, 403, 406, 411, 412, 413, 415, 419, 420, 421, 423, 424, 425, 426, 428, 429, 431, 435, 438,
    443, 446, 448, 449, 450, 454, 459, 462, 464, 465, 466, 468, 469, 471, 472, 473, 474, 478, 480, 481, 482, 486, 491,
    494, 496, 497, 498, 500, 501, 503, 504, 505, 506, 508, 509, 511, 515, 516, 517, 519, 520, 521, 522, 526, 528, 529,
    530, 532, 533, 535, 536, 537, 538, 542, 544, 545, 546, 550, 555, 558, 560, 561, 562, 564, 565, 567, 568, 569, 570,
    572, 573, 575, 579, 580, 581, 583, 584, 585, 586, 588, 589, 591, 595, 598, 603, 604, 605, 607, 611, 612, 613, 615,
    616, 617, 618, 622, 624, 625, 626, 628, 629, 631, 632, 633, 634, 636, 637, 639, 643, 644, 645, 647, 648, 649, 650,
    654, 656, 657, 658, 660, 661, 663, 664, 665, 666, 670, 672, 673, 674, 678, 683, 684, 689, 692, 696, 698, 699, 701,
    702, 703, 704, 706, 707, 708, 712, 714, 715, 717, 718, 719, 720, 722, 723, 725, 726, 727, 729, 733, 734, 735, 736,
    738, 739, 740, 744, 746, 747, 748, 753, 756, 760, 762, 763, 765, 766, 767, 768, 770, 771, 772, 776, 778, 779, 780,
    785, 788, 792, 794, 795, 796, 801, 805, 806, 807, 809,
];

/// S1 and S2 modulation patterns (table 69), MSB of the first digit first.
const S1: [&str; 8] = [
    "124721741D482E7B", "47127421481D7B2E", "217412472E7B1D48", "742147127B2E481D", "1D482E7B12472174",
    "481D7B2E47127421", "2E7B1D4821741247", "7B2E481D74214712",
];
const S2: [&str; 16] = [
    "121D4748212E747B1D1248472E217B7412E247B721D174841DED48B82EDE7B8B",
    "4748121D747B212E48471D127B742E2147B712E2748421D148B81DED7B8B2EDE",
    "212E747B121D47482E217B741D12484721D1748412E247B72EDE7B8B1DED48B8",
    "747B212E4748121D7B742E2148471D12748421D147B712E27B8B2EDE48B81DED",
    "1D1248472E217B74121D4748212E747B1DED48B82EDE7B8B12E247B721D17484",
    "48471D127B742E214748121D747B212E48B81DED7B8B2EDE47B712E2748421D1",
    "2E217B741D124847212E747B121D47482EDE7B8B1DED48B821D1748412E247B7",
    "7B742E2148471D12747B212E4748121D7B8B2EDE48B81DED748421D147B712E2",
    "12E247B721D174841DED48B82EDE7B8B121D4748212E747B1D1248472E217B74",
    "47B712E2748421D148B81DED7B8B2EDE4748121D747B212E48471D127B742E21",
    "21D1748412E247B72EDE7B8B1DED48B8212E747B121D47482E217B741D124847",
    "748421D147B712E27B8B2EDE48B81DED747B212E4748121D7B742E2148471D12",
    "1DED48B82EDE7B8B12E247B721D174841D1248472E217B74121D4748212E747B",
    "48B81DED7B8B2EDE47B712E2748421D148471D127B742E214748121D747B212E",
    "2EDE7B8B1DED48B821D1748412E247B72E217B741D124847212E747B121D4748",
    "7B8B2EDE48B81DED748421D147B712E27B742E2148471D12747B212E4748121D",
];

fn hex_bits(h: &str) -> Vec<u8> {
    h.chars().flat_map(|c| {
        let v = c.to_digit(16).unwrap() as u8;
        (0..4).rev().map(move |i| v >> i & 1)
    })
    .collect()
}

/// The modulation sequence for S1, S2: CSS_S1, CSS_S2, CSS_S1.
fn mss_seq(s1: u8, s2: u8) -> Vec<u8> {
    let a = hex_bits(S1[s1 as usize]);
    let mut out = a.clone();
    out.extend(hex_bits(S2[s2 as usize]));
    out.extend(a);
    out
}

/// The scrambler: ±1 from the PRBS 1 + X^14 + X^15 started from 100111001000110 (0 → +1, 1 → -1).
fn scrambler() -> Vec<f32> {
    let mut r: [u8; 15] = [1, 0, 0, 1, 1, 1, 0, 0, 1, 0, 0, 0, 1, 1, 0];
    (0..384)
        .map(|_| {
            let out = r[13] ^ r[14];
            r.rotate_right(1);
            r[0] = out;
            if out == 0 { 1.0 } else { -1.0 }
        })
        .collect()
}

/// The values on the active carriers for S1, S2 (MSS_SCR).
fn carrier_values(s1: u8, s2: u8) -> Vec<f32> {
    let scr = scrambler();
    let mut prev = 1.0f32;
    mss_seq(s1, s2)
        .iter()
        .zip(&scr)
        .map(|(&b, s)| {
            prev = if b == 1 { -prev } else { prev };
            prev * s
        })
        .collect()
}

/// One P1 symbol, 2048 samples at the elementary rate (power about 1).
pub fn p1_symbol(s1: u8, s2: u8) -> Vec<Complex32> {
    let vals = carrier_values(s1, s2);
    let mut spec = vec![Complex32::new(0.0, 0.0); NA];
    for (&k, &v) in CARRIERS.iter().zip(&vals) {
        let bin = (k as i32 - 426).rem_euclid(NA as i32) as usize;
        spec[bin] = Complex32::new(v, 0.0);
    }
    rustfft::FftPlanner::<f32>::new().plan_fft_inverse(NA).process(&mut spec);
    let a: Vec<Complex32> = spec.iter().map(|v| v / (384f32).sqrt()).collect();
    let shift = |t: usize| Complex32::from_polar(1.0, 2.0 * std::f32::consts::PI * t as f32 / NA as f32);
    let mut out = Vec::with_capacity(LEN);
    out.extend((0..NC).map(|t| a[t] * shift(t)));
    out.extend_from_slice(&a);
    out.extend((NC + NA..LEN).map(|t| a[t - NA] * shift(t)));
    out
}

// ---------- receiver ----------

#[derive(Clone, Debug, Serialize)]
pub struct P1 {
    /// Start in the capture, µs.
    pub at_us: f64,
    pub s1: u8,
    pub s2: u8,
    /// How cleanly the carriers matched the patterns, 0..1.
    pub quality: f32,
    pub freq_offset_hz: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub p1: Vec<P1>,
    /// "T2-SISO", "T2-MISO", "T2-Lite SISO", "T2-Lite MISO", "FEF" (non-T2 part), or None if S1 is reserved.
    pub preamble: Option<String>,
    /// FFT size of the data symbols ("32K") and the guard intervals S2 allows.
    pub fft: Option<String>,
    pub guards: Option<String>,
    /// All preambles of the super-frame are of the same type (S2 bit 4 = 0).
    pub mixed: bool,
    /// Distance between P1 symbols, ms (the T2-frame length when there are no FEF parts).
    pub frame_ms: Option<f32>,
    pub bandwidth_mhz: f32,
    pub seconds: f32,
    /// The L1 signalling of the first T2-frame that decoded.
    pub l1: Option<L1>,
    /// The PLPs and the transport stream, when they were decoded.
    pub data: Option<crate::dvbt2_data::Data>,
}

fn describe(s1: u8, s2: u8) -> (Option<String>, Option<String>, Option<String>) {
    let lite = s1 == 3 || s1 == 4;
    let pre = match s1 {
        0 => Some("T2-SISO"),
        1 => Some("T2-MISO"),
        2 => Some("FEF"),
        3 => Some("T2-Lite SISO"),
        4 => Some("T2-Lite MISO"),
        _ => None,
    };
    if !matches!(s1, 0 | 1 | 3 | 4) {
        return (pre.map(String::from), None, None);
    }
    // the guard intervals S2 leaves open, one of which is used; "any" is every one the FFT size allows
    let (fft, gi) = match (s2 >> 1, lite) {
        (0, _) => ("2K", "1/32, 1/16, 1/8, 1/4"),
        (1, _) => ("8K", "1/32, 1/16, 1/8, 1/4"),
        (2, _) => ("4K", "1/32, 1/16, 1/8, 1/4"),
        (3, false) => ("1K", "1/16, 1/8, 1/4"),
        (3, true) => ("16K", "1/128, 19/256, 19/128"),
        (4, false) => ("16K", "1/128, 1/32, 1/16, 19/256, 1/8, 19/128, 1/4"),
        (4, true) => ("16K", "1/32, 1/16, 1/8, 1/4"),
        (5, false) => ("32K", "1/32, 1/16, 1/8"),
        (6, _) => ("8K", "1/128, 19/256, 19/128"),
        (7, false) => ("32K", "1/128, 19/256, 19/128"),
        _ => return (pre.map(String::from), None, None),
    };
    (pre.map(String::from), Some(fft.into()), Some(gi.into()))
}

/// P1 symbols in a capture at the channel's elementary rate (`fs`), the channel `offset_hz` from the centre.
/// None when the rate does not fit or there is not one P1.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    report_with_data(iq, fs, offset_hz, 0)
}

/// [`report`], and the PLPs decoded until every service has its name or `max_blocks` FEC blocks have been tried.
pub fn report_with_data(iq: &[Complex32], fs: f64, offset_hz: f64, max_blocks: usize) -> Option<Report> {
    let bandwidth_mhz = if (fs - FS_8MHZ).abs() < 10.0 {
        8.0
    } else if (fs - FS_7MHZ).abs() < 10.0 {
        7.0
    } else {
        return None;
    };
    if iq.len() < 2 * LEN {
        return None;
    }
    let mut x = iq.to_vec();
    if offset_hz != 0.0 {
        Mixer::new(offset_hz, fs).process(&mut x);
    }
    let (found, p1s): (Vec<usize>, Vec<P1>) = find_p1(&x, fs).into_iter().unzip();
    if p1s.is_empty() {
        return None;
    }
    // what most P1s said (an echo or a weak one may disagree)
    let mode = |f: &dyn Fn(&P1) -> u8| -> u8 {
        let mut counts = [0u32; 16];
        for p in &p1s {
            counts[f(p) as usize] += 1;
        }
        (0..16u8).max_by_key(|&v| counts[v as usize]).unwrap()
    };
    let (s1, s2) = (mode(&|p| p.s1), mode(&|p| p.s2));
    let (preamble, fft_name, guards) = describe(s1, s2);
    let gaps: Vec<f64> = p1s.windows(2).map(|w| w[1].at_us - w[0].at_us).collect();
    let frame_ms = (!gaps.is_empty()).then(|| {
        let mut g = gaps.clone();
        g.sort_by(f64::total_cmp);
        (g[g.len() / 2] / 1e3) as f32
    });
    // the L1 signalling of the first frames whose P2 symbols are in the capture, two tries at most
    let mut l1 = None;
    let mut tries = 0;
    for (p, &at) in p1s.iter().zip(&found) {
        let Some(n) = fft_size(p.s1, p.s2) else { continue };
        if at + LEN + np2_of(n) * (n + n / 4) + n > x.len() {
            continue;
        }
        if let Some(r) = read_l1(&x, fs, p, at) {
            l1 = Some(r);
            break;
        }
        tries += 1;
        if tries == 2 {
            break;
        }
    }
    let data = (max_blocks > 0 && l1.is_some()).then(|| {
        let frames: Vec<(usize, &P1)> = found.iter().copied().zip(&p1s).collect();
        crate::dvbt2_data::read(&x, fs, &frames, max_blocks)
    });
    let seconds = (iq.len() as f64 / fs) as f32;
    Some(Report { p1: p1s, preamble, fft: fft_name, guards, mixed: s2 & 1 == 1, frame_ms, bandwidth_mhz, seconds, l1, data: data.flatten() })
}


/// The P1 symbols in `x` (at the channel's elementary rate `fs`, mixed to the channel centre), with the samples where
/// they start.
pub fn find_p1(x: &[Complex32], fs: f64) -> Vec<(usize, P1)> {
    if x.len() < 2 * LEN {
        return Vec::new();
    }
    let n = x.len();
    // x shifted down by one 1K carrier (f_SH): C and B then match A sample for sample
    let xs: Vec<Complex32> = x.iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, -2.0 * std::f32::consts::PI * (i % NA) as f32 / NA as f32)).collect();
    // running sums: C against A (lag 542), A against B (lag 482), and the power
    let prefix = |f: &dyn Fn(usize) -> Complex32, len: usize| -> Vec<Complex32> {
        let mut c = vec![Complex32::new(0.0, 0.0); len + 1];
        for k in 0..len {
            c[k + 1] = c[k] + f(k);
        }
        c
    };
    let span = n - LEN;
    let p1c = prefix(&|k| x[k + NC] * xs[k].conj(), span + NC);
    let p2c = prefix(&|k| xs[k + NB] * x[k].conj(), span + NC + NA);
    let mut pow = vec![0f64; n + 1];
    for (k, v) in x.iter().enumerate() {
        pow[k + 1] = pow[k] + v.norm_sqr() as f64;
    }
    let metric = |s: usize| -> (f32, Complex32, Complex32) {
        let c1 = p1c[s + NC] - p1c[s];
        let c2 = p2c[s + NC + NA] - p2c[s + NC + NA - NB];
        let e = ((pow[s + LEN] - pow[s]) / LEN as f64) as f32;
        ((c1.norm() + c2.norm()) / (e * (NC + NB) as f32).max(1e-12), c1, c2)
    };
    // peaks of the correlation, at least 10 000 T apart (the closest two P1 may be, clause 8.4)
    let mut found: Vec<(usize, f32, Complex32, Complex32)> = Vec::new();
    let mut s = 0;
    while s < span {
        let (m, c1, c2) = metric(s);
        if m > 0.35 {
            // the top of this peak within a P1's length
            let (mut bs, mut bm, mut b1, mut b2) = (s, m, c1, c2);
            for t in s..(s + LEN).min(span) {
                let (mt, t1, t2) = metric(t);
                if mt > bm {
                    (bs, bm, b1, b2) = (t, mt, t1, t2);
                }
            }
            found.push((bs, bm, b1, b2));
            s = bs + 10_000;
        } else {
            s += 1;
        }
    }
    if found.is_empty() {
        return Vec::new();
    }
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(NA);
    let scr = scrambler();
    let s1_bits: Vec<Vec<u8>> = S1.iter().map(|h| hex_bits(h)).collect();
    let s2_bits: Vec<Vec<u8>> = S2.iter().map(|h| hex_bits(h)).collect();
    let mut p1s = Vec::new();
    let mut real = Vec::new();
    for &(at, _, c1, c2) in &found {
        // fractional offset: the C-A and A-B lags add up to 1024 samples, where the f_SH terms cancel
        let frac = (c1 * c2).arg() as f64 / (2.0 * std::f64::consts::PI * NA as f64) * fs;
        let mut a = x[at + NC..at + NC + NA].to_vec();
        Mixer::new(frac, fs).process(&mut a);
        fft.process(&mut a);
        // whole carriers: where the 384 active carriers hold the energy
        let bin = |k: u16, sh: i32| (k as i32 - 426 + sh).rem_euclid(NA as i32) as usize;
        let shift = (-48..=48)
            .max_by(|&p, &q| {
                let e = |sh| CARRIERS.iter().map(|&k| a[bin(k, sh)].norm_sqr()).sum::<f32>();
                e(p).total_cmp(&e(q))
            })
            .unwrap_or(0);
        // descramble, then the sign of each step from one active carrier to the next is a sequence bit
        let u: Vec<Complex32> = CARRIERS.iter().zip(&scr).map(|(&k, &sc)| a[bin(k, shift)] * sc).collect();
        // a P1 spreads its energy evenly over its 384 carriers; a lone carrier, or analogue TV's vision carrier,
        // passes the correlation too, but piles it into a few
        let (e2, e4) = u.iter().fold((0f64, 0f64), |(a, b), v| (a + v.norm_sqr() as f64, b + (v.norm_sqr() as f64).powi(2)));
        let spread = e2 * e2 / (384.0 * e4).max(1e-30) > 0.25;
        let mut soft = vec![0f32; 384];
        for i in 1..384 {
            soft[i] = (u[i] * u[i - 1].conj()).re;
        }
        let norm: f32 = soft.iter().map(|v| v.abs()).sum::<f32>().max(1e-12);
        let corr = |bits: &[u8], from: usize, skip_first: bool| -> f32 {
            bits.iter().enumerate().filter(|(j, _)| !(skip_first && *j == 0)).map(|(j, &b)| soft[from + j] * (1.0 - 2.0 * b as f32)).sum()
        };
        let (s1, c_s1) = (0..8u8)
            .map(|v| (v, corr(&s1_bits[v as usize], 0, true) + corr(&s1_bits[v as usize], 320, false)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let (s2, c_s2) = (0..16u8).map(|v| (v, corr(&s2_bits[v as usize], 64, false))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        // a signal that repeats itself by chance passes the correlation, and then some S1 and S2 always fit best
        let quality = (c_s1 + c_s2) / norm;
        real.push(spread && quality >= MIN_QUALITY);
        p1s.push(P1 { at_us: at as f64 / fs * 1e6, s1, s2, quality, freq_offset_hz: frac + shift as f64 * fs / NA as f64 });
    }
    found.into_iter().zip(p1s).zip(real).filter(|&(_, ok)| ok).map(|((f, p), _)| (f.0, p)).collect()
}

// ---------- transmitter (tests and the demo) ----------

/// cs8 at `fs` (an elementary rate): OFDM-like noise with a P1 every `frame_ms`, the channel `offset_hz` from the
/// centre plus `freq_err_hz`, starting `t0` seconds into the frame.
pub fn synth_capture(s1: u8, s2: u8, fs: f64, frame_ms: f64, offset_hz: f64, freq_err_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let n = (fs * seconds) as usize;
    let frame = (frame_ms * 1e-3 * fs) as usize;
    let p1 = p1_symbol(s1, s2);
    let mut st = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut u = || {
        st ^= st << 13;
        st ^= st >> 7;
        st ^= st << 17;
        (st >> 11) as f32 / (1u64 << 53) as f32 - 0.5
    };
    let skip = ((t0 * fs) as usize) % frame;
    let step = 2.0 * std::f64::consts::PI * (offset_hz + freq_err_hz) / fs;
    let mut out = Vec::with_capacity(2 * n);
    for i in 0..n {
        let pos = (i + skip) % frame;
        // the data symbols: Gaussian-ish noise with the P1's power (uniform sums do well enough)
        let data = Complex32::new(u() + u() + u(), u() + u() + u());
        let s = if pos < LEN { p1[pos] } else { data * 1.41 };
        let v = s * Complex32::from_polar(0.18, (step * i as f64) as f32) + Complex32::new(u(), u()) * 0.04;
        out.push((v.re * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        out.push((v.im * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
    }
    out
}

// ---------- P2 symbols and the L1 signalling (clauses 7.2, 7.3, 8.3.5, 8.5 and 9.2) ----------

/// Cells of L1-pre in a T2-frame.
pub(crate) const D_PRE: usize = 1840;

/// Guard interval fractions in the order of the GUARD_INTERVAL field (table 22).
pub(crate) const GUARDS: [(usize, usize, &str); 7] =
    [(1, 32, "1/32"), (1, 16, "1/16"), (1, 8, "1/8"), (1, 4, "1/4"), (1, 128, "1/128"), (19, 128, "19/128"), (19, 256, "19/256")];

fn is_lite(s1: u8) -> bool {
    s1 == 3 || s1 == 4
}

/// A T2-frame sent by two groups of transmitters (clause 9.1).
pub(crate) fn is_miso(s1: u8) -> bool {
    s1 == 1 || s1 == 4
}

/// FFT size of a T2-frame from its P1 (table 19(a)). None for FEF parts and reserved values.
pub(crate) fn fft_size(s1: u8, s2: u8) -> Option<usize> {
    if !matches!(s1, 0 | 1 | 3 | 4) {
        return None;
    }
    match (s2 >> 1, is_lite(s1)) {
        (0, _) => Some(2048),
        (1, _) | (6, _) => Some(8192),
        (2, _) => Some(4096),
        (3, false) => Some(1024),
        (3, true) | (4, _) => Some(16384),
        (5, false) | (7, false) => Some(32768),
        _ => None,
    }
}

/// The GUARD_INTERVAL values a P1 leaves open (table 19(a) with table 67).
fn guard_codes(s1: u8, s2: u8) -> &'static [u8] {
    match (s2 >> 1, is_lite(s1)) {
        (0, _) | (1, _) | (2, _) | (4, true) => &[0, 1, 2, 3],
        (3, false) => &[1, 2, 3],
        (4, false) => &[4, 0, 1, 6, 2, 5, 3],
        (5, false) => &[0, 1, 2],
        (3, true) | (6, _) | (7, false) => &[4, 6, 5],
        _ => &[],
    }
}

/// P2 symbols per frame (table 51).
pub(crate) fn np2_of(fft: usize) -> usize {
    (16384 / fft).max(1)
}

pub(crate) fn guard_len(fft: usize, code: u8) -> usize {
    let (n, d, _) = GUARDS[code as usize];
    fft * n / d
}

/// The first chips of the frame-level PN sequence (table 56), one per symbol: enough for the P2 symbols.
const PN_P2: u16 = 0x4DC2;

fn pn_chip(l: usize) -> u8 {
    (PN_P2 >> (15 - l) & 1) as u8
}

/// The symbol-level PRBS w_k of the pilots (figure 49: x^11 + x^2 + 1, taps after stages 9 and 11, all ones at the
/// start).
pub(crate) fn pilot_prbs(n: usize) -> Vec<u8> {
    let mut r = [1u8; 11];
    (0..n)
        .map(|_| {
            let out = r[10];
            let fb = r[10] ^ r[8];
            r.rotate_right(1);
            r[0] = fb;
            out
        })
        .collect()
}

/// Where the cells of a P2 symbol go.
struct P2Layout {
    fft: usize,
    kmax: usize,
    /// Carrier k sits k - kc carriers from the centre.
    kc: usize,
    np2: usize,
    /// Spacing of the P2 pilots.
    step: usize,
    /// The data carriers in increasing order.
    data: Vec<usize>,
    /// The pilots and their value in P2 symbol 0 (the PN sequence flips the sign in the others).
    pilots: Vec<(usize, f32)>,
    /// MISO: the second group of transmitters inverts the pilots marked here (clause 9.2.8).
    two: Option<Vec<bool>>,
}

/// The carriers reserved for tone reservation in the P2 symbols, and in a frame closing symbol (table H.1).
pub(crate) fn tr_p2(fft: usize) -> &'static [u16] {
    match fft {
        1024 => &TR_P2_1K,
        2048 => &TR_P2_2K,
        4096 => &TR_P2_4K,
        8192 => &TR_P2_8K,
        16384 => &TR_P2_16K,
        _ => &TR_P2_32K,
    }
}

/// Kmax in normal carrier mode, and Kext (table 66).
pub(crate) fn carriers(fft: usize) -> Option<(usize, usize)> {
    Some(match fft {
        1024 => (852, 0),
        2048 => (1704, 0),
        4096 => (3408, 0),
        8192 => (6816, 48),
        16384 => (13632, 144),
        32768 => (27264, 288),
        _ => return None,
    })
}

/// The cells of the P2 symbols that PLPs may use: what the L1 signalling leaves.
pub(crate) fn p2_free(pre: &L1Pre) -> Option<usize> {
    let lay = p2_layout(fft_size(pre.s1, pre.s2)?, pre.bwt_ext, is_miso(pre.s1))?;
    Some(lay.np2 * lay.data.len().checked_sub((D_PRE + pre.post_size as usize) / lay.np2)?)
}

fn p2_layout(fft: usize, extended: bool, miso: bool) -> Option<P2Layout> {
    let (kmax, kext) = carriers(fft)?;
    let (np2, tr) = (np2_of(fft), tr_p2(fft));
    if extended && kext == 0 {
        return None;
    }
    let (kmax, shift) = if extended { (kmax + 2 * kext, kext) } else { (kmax, 0) };
    // 32K SISO has a P2 pilot on every 6th carrier, the other modes on every 3rd (clause 9.2.6); A_P2 from table 63
    let (step, ap2) = if fft == 32768 && !miso { (6, 37f32.sqrt() / 5.0) } else { (3, 31f32.sqrt() / 5.0) };
    let mut reserved = vec![false; kmax + 1];
    for &t in tr {
        reserved[t as usize + shift] = true;
    }
    let mut pilot = vec![false; kmax + 1];
    for (k, p) in pilot.iter_mut().enumerate() {
        *p = k % step == 0 || (extended && (k < kext || k + kext > kmax));
    }
    if miso {
        // MISO adds P2 pilots next to the band's edges, and next to tone reservation cells that have none
        // (clause 9.2.8)
        for k in [shift + 1, shift + 2, kmax - shift - 2, kmax - shift - 1] {
            pilot[k] = true;
        }
        for k in 0..=kmax {
            if reserved[k] {
                if k % 3 == 1 && k < kmax && !reserved[k + 1] {
                    pilot[k + 1] = true;
                }
                if k % 3 == 2 && !reserved[k - 1] {
                    pilot[k - 1] = true;
                }
            }
        }
    }
    let w = pilot_prbs(kmax + kext + 1);
    let (mut data, mut pilots, mut two) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..=kmax {
        if pilot[k] {
            // w_(k + Kext) in normal mode and w_k in extended mode: the same physical carrier either way
            pilots.push((k, if w[k + kext - shift] == 0 { ap2 } else { -ap2 }));
            // the second group inverts the pilots on odd multiples of 3 (Kext is a multiple of 6)
            two.push(k % 3 == 0 && k / 3 % 2 == 1);
        } else if !reserved[k] {
            data.push(k);
        }
    }
    Some(P2Layout { fft, kmax, kc: kmax / 2, np2, step, data, pilots, two: miso.then_some(two) })
}

/// The frequency interleaver's permutation for `ndata` cells (clause 8.5): H in 32K, else H0, or H1 for odd
/// symbols.
pub(crate) fn freq_permutation(fft: usize, ndata: usize, odd: bool) -> Vec<usize> {
    freq_permutation_with(fft, ndata, odd, 0)
}

/// The same with `offset` over every address: ATSC 3.0 moves the permutation on from symbol to symbol that way.
pub(crate) fn freq_permutation_with(fft: usize, ndata: usize, odd: bool, offset: usize) -> Vec<usize> {
    let (taps, perm): (&[usize], [&[usize]; 2]) = match fft {
        1024 => (&[0, 4], [&[4, 3, 2, 1, 0, 5, 6, 7, 8], &[3, 2, 5, 0, 1, 4, 7, 8, 6]]),
        2048 => (&[0, 3], [&[0, 7, 5, 1, 8, 2, 6, 9, 3, 4], &[3, 2, 7, 0, 1, 5, 8, 4, 9, 6]]),
        4096 => (&[0, 2], [&[7, 10, 5, 8, 1, 2, 4, 9, 0, 3, 6], &[6, 2, 7, 10, 8, 0, 3, 4, 1, 9, 5]]),
        8192 => (&[0, 1, 4, 6], [&[5, 11, 3, 0, 10, 8, 6, 9, 2, 4, 1, 7], &[8, 10, 7, 6, 0, 5, 2, 1, 3, 9, 4, 11]]),
        16384 => (
            &[0, 1, 4, 5, 9, 11],
            [&[8, 4, 3, 2, 0, 11, 1, 5, 12, 10, 6, 7, 9], &[7, 9, 5, 3, 11, 1, 4, 0, 2, 12, 10, 8, 6]],
        ),
        _ => (&[0, 1, 2, 12], [&[6, 5, 0, 10, 8, 1, 11, 12, 2, 9, 4, 3, 13, 7]; 2]),
    };
    let nr = fft.trailing_zeros() as usize;
    // R' has nr - 1 bits; the tables list where each of them, from the top one down, goes in R
    let perm = perm[(odd && fft != 32768) as usize];
    let w = nr - 1;
    let mut h = Vec::with_capacity(ndata);
    let mut rp = 0usize;
    for i in 0..fft {
        rp = match i {
            0 | 1 => 0,
            2 => 1,
            _ => {
                let fb = taps.iter().fold(0, |a, &t| a ^ (rp >> t & 1));
                rp >> 1 | fb << (w - 1)
            }
        };
        let mut r = 0;
        for (j, &to) in perm.iter().enumerate() {
            r |= (rp >> (w - 1 - j) & 1) << to;
        }
        let hv = ((i % 2) << (nr - 1) | r) ^ offset;
        if hv < ndata {
            h.push(hv);
        }
    }
    h
}

/// Cells of P2 symbol `l` in the frame builder's order, from `a` in carrier order.
pub(crate) fn deinterleave<T: Copy + Default>(a: &[T], h: &[usize], fft: usize, l: usize) -> Vec<T> {
    let mut x = vec![T::default(); a.len()];
    if fft == 32768 && l % 2 == 0 {
        for (p, &hp) in h.iter().enumerate() {
            x[p] = a[hp];
        }
    } else {
        for (p, &hp) in h.iter().enumerate() {
            x[hp] = a[p];
        }
    }
    x
}

pub(crate) fn interleave<T: Copy + Default>(x: &[T], h: &[usize], fft: usize, l: usize) -> Vec<T> {
    let mut a = vec![T::default(); x.len()];
    if fft == 32768 && l % 2 == 0 {
        for (p, &hp) in h.iter().enumerate() {
            a[hp] = x[p];
        }
    } else {
        for (p, &hp) in h.iter().enumerate() {
            a[p] = x[hp];
        }
    }
    a
}

/// Order in which bit groups of L1-pre are padded (table 40) and parity groups punctured (table 42).
const PAD_PRE: [u8; 9] = [7, 3, 6, 5, 2, 4, 1, 8, 0];
const PUNC_PRE: [u8; 36] = [
    27, 13, 29, 32, 5, 0, 11, 21, 33, 20, 25, 28, 18, 35, 8, 3, 9, 31, 22, 24, 7, 14, 17, 4, 2, 26, 16, 34, 19, 10, 12,
    23, 1, 6, 30, 15,
];
/// The same for L1-post, for BPSK and QPSK, 16-QAM and 64-QAM (tables 41 and 43).
const PAD_POST: [[u8; 20]; 3] = [
    [18, 17, 16, 15, 14, 13, 12, 11, 4, 10, 9, 8, 3, 2, 7, 6, 5, 1, 19, 0],
    [18, 17, 16, 15, 14, 13, 12, 11, 4, 10, 9, 8, 7, 3, 2, 1, 6, 5, 19, 0],
    [18, 17, 16, 4, 15, 14, 13, 12, 3, 11, 10, 9, 2, 8, 7, 1, 6, 5, 19, 0],
];
const PUNC_POST: [[u8; 25]; 3] = [
    [6, 4, 18, 9, 13, 8, 15, 20, 5, 17, 2, 24, 10, 22, 12, 3, 16, 23, 1, 14, 0, 21, 19, 7, 11],
    [6, 4, 13, 9, 18, 8, 15, 20, 5, 17, 2, 22, 24, 7, 12, 1, 16, 23, 14, 0, 21, 10, 19, 11, 3],
    [6, 15, 13, 10, 3, 17, 21, 8, 5, 19, 2, 23, 16, 24, 7, 18, 1, 12, 20, 0, 4, 14, 9, 11, 22],
];
/// Bit to sub-stream demultiplexing of rate 1/2 (table 13(a)): QPSK, 16-QAM, 64-QAM.
const DEMUX_QPSK: [usize; 2] = [0, 1];
const DEMUX_16: [usize; 8] = [7, 1, 4, 2, 5, 3, 6, 0];
const DEMUX_64: [usize; 12] = [11, 7, 3, 10, 6, 2, 9, 5, 1, 8, 4, 0];

/// One shortened and punctured block of L1 signalling (clause 7.3.2): the padded (known zero) bits of the
/// codeword, and the codeword position of each bit sent, in the order sent.
struct L1Block {
    code: &'static dvb_fec::Code,
    known: Vec<usize>,
    sent: Vec<usize>,
    ksig: usize,
}

impl L1Block {
    fn new(code: &'static dvb_fec::Code, ksig: usize, npunc: usize, pad_order: &[u8], punc_order: &[u8]) -> Option<L1Block> {
        let (kbch, k, m) = (code.kbch, code.k, code.n - code.k);
        if ksig == 0 || ksig > kbch || npunc > m {
            return None;
        }
        let ngroup = k / 360;
        let glen = |g: usize| if g == ngroup - 1 { 360 - (k - kbch) } else { 360 };
        let mut pad = vec![false; kbch];
        let npad = if ksig <= 360 { ngroup - 1 } else { (kbch - ksig) / 360 };
        for &g in &pad_order[..npad] {
            let g = g as usize;
            pad[g * 360..g * 360 + glen(g)].fill(true);
        }
        let (g, extra) =
            if npad == ngroup - 1 { (pad_order[ngroup - 1] as usize, 360 - ksig) } else { (pad_order[npad] as usize, kbch - ksig - 360 * npad) };
        if extra > glen(g) {
            return None;
        }
        // the last part of the group
        pad[g * 360 + glen(g) - extra..g * 360 + glen(g)].fill(true);
        let mut sent: Vec<usize> = (0..kbch).filter(|&i| !pad[i]).collect();
        if sent.len() != ksig {
            return None;
        }
        let known = (0..kbch).filter(|&i| pad[i]).collect();
        sent.extend(kbch..k);
        // parity group j holds the parity bits j, j + Q, j + 2Q, ...; whole groups first, then the first bits of one
        let q = m / 360;
        let mut punct = vec![false; m];
        let groups = npunc / 360;
        for &j in &punc_order[..groups] {
            for p in (j as usize..m).step_by(q) {
                punct[p] = true;
            }
        }
        if groups < q {
            for p in (punc_order[groups] as usize..m).step_by(q).take(npunc - 360 * groups) {
                punct[p] = true;
            }
        }
        sent.extend((0..m).filter(|&p| !punct[p]).map(|p| k + p));
        Some(L1Block { code, known, sent, ksig })
    }

    fn encode(&self, info: &[u8]) -> Vec<u8> {
        let mut word = vec![0u8; self.code.kbch];
        for (&p, &b) in self.sent[..self.ksig].iter().zip(info) {
            word[p] = b;
        }
        let parity = dvb_fec::bch_parity_short(&word);
        word.extend(parity);
        let cw = self.code.encode(&word);
        self.sent.iter().map(|&p| cw[p]).collect()
    }

    /// The information bits from one log-likelihood ratio per bit sent (positive for 0).
    fn decode(&self, llr_sent: &[f32]) -> Vec<u8> {
        let mut llr = vec![0f32; self.code.n];
        for &i in &self.known {
            llr[i] = f32::INFINITY;
        }
        for (&p, &v) in self.sent.iter().zip(llr_sent) {
            llr[p] = v.clamp(-60.0, 60.0);
        }
        self.code.decoder().decode(&mut llr, 60);
        self.sent[..self.ksig].iter().map(|&p| (llr[p] < 0.0) as u8).collect()
    }
}

fn pre_block() -> L1Block {
    L1Block::new(&dvb_fec::SHORT_1_4, 200, 11_488, &PAD_PRE, &PUNC_PRE).expect("L1-pre code")
}

/// How the L1-post signalling is coded (clause 7.3.1.2).
#[derive(Debug)]
struct PostPlan {
    blocks: usize,
    /// Information bits in each block, the whole including the CRC and the padding.
    ksig: usize,
    kpost: usize,
    npunc: usize,
    /// Bits per cell and bits sent per block.
    eta: usize,
    npost: usize,
}

fn post_plan(info_size: usize, l1_mod: u8, np2: usize) -> Option<PostPlan> {
    let eta = *[1usize, 2, 4, 6].get(l1_mod as usize)?;
    let kbch = dvb_fec::SHORT_1_2.kbch;
    let k_ex_pad = info_size + 32;
    let blocks = k_ex_pad.div_ceil(kbch);
    let kpost = k_ex_pad.div_ceil(blocks) * blocks;
    let ksig = kpost / blocks;
    let mult = if np2 == 1 { 2 * eta } else { np2 * eta };
    let npunc_temp = (mult - 1).max(6 * (kbch - ksig) / 5);
    let npost_temp = (ksig + 168 + 9000).checked_sub(npunc_temp)?;
    let npost = npost_temp.div_ceil(mult) * mult;
    let npunc = npunc_temp.checked_sub(npost - npost_temp)?;
    Some(PostPlan { blocks, ksig, kpost, npunc, eta, npost })
}

/// For cell q and its bit i, the position of that bit in the block as coded (after puncturing, before the bit
/// interleaver): `order[q * eta + i]` (clauses 7.3.2.7 and 7.3.3.1).
fn post_bit_order(npost: usize, eta: usize) -> Vec<usize> {
    let demux: &[usize] = match eta {
        2 => &DEMUX_QPSK,
        4 => &DEMUX_16,
        6 => &DEMUX_64,
        _ => &[0],
    };
    let nsub = demux.len();
    // 16- and 64-QAM: written column-wise into 2·eta columns, read row-wise
    let (nc, interleaved) = (2 * eta, eta >= 4);
    let nr = npost / nc;
    let mut order = vec![0usize; npost];
    for di in 0..npost {
        let u = if interleaved { (di % nc) * nr + di / nc } else { di };
        let (d, e) = (di / nsub, demux[di % nsub]);
        let (q, i) = if eta >= 4 { (2 * d + e / eta, e % eta) } else { (d, e) };
        order[q * eta + i] = u;
    }
    order
}

/// Normalisation of the constellations (table 15).
pub(crate) fn qam_norm(eta: usize) -> f32 {
    match eta {
        2 => 2f32.sqrt(),
        4 => 10f32.sqrt(),
        6 => 42f32.sqrt(),
        8 => 170f32.sqrt(),
        _ => 1.0,
    }
}

/// One axis of a constellation from its bits, the sign first and then the Gray-coded magnitude (table 14).
fn pam_level(bits: &[u8]) -> f32 {
    let m = bits.len() - 1;
    let g = bits[1..].iter().fold(0usize, |a, &b| a << 1 | b as usize);
    let (mut idx, mut s) = (g, g >> 1);
    while s > 0 {
        idx ^= s;
        s >>= 1;
    }
    let mag = ((1usize << (m + 1)) - 1 - 2 * idx) as f32;
    if bits[0] == 1 { -mag } else { mag }
}

/// A cell from its eta bits: even bits on the real axis, odd ones on the imaginary.
pub(crate) fn map_cell(y: &[u8]) -> Complex32 {
    if y.len() == 1 {
        return Complex32::new(1.0 - 2.0 * y[0] as f32, 0.0);
    }
    let re: Vec<u8> = y.iter().step_by(2).copied().collect();
    let im: Vec<u8> = y.iter().skip(1).step_by(2).copied().collect();
    Complex32::new(pam_level(&re), pam_level(&im)) / qam_norm(y.len())
}

/// LLRs (positive for 0) of a cell's eta bits: `z` equalised, `w` its signal-to-noise ratio (|H|²/σ²). The real and
/// imaginary axes carry their bits apart, so each is a PAM of its own.
pub(crate) fn demap_cell(z: Complex32, w: f32, eta: usize, out: &mut [f32]) {
    if eta == 1 {
        out[0] = 4.0 * w * z.re;
        return;
    }
    let half = eta / 2;
    let norm = qam_norm(eta);
    let levels: Vec<(u8, f32)> = (0..1u8 << half)
        .map(|p| {
            let bits: Vec<u8> = (0..half).map(|j| p >> (half - 1 - j) & 1).collect();
            (p, pam_level(&bits) / norm)
        })
        .collect();
    let mut metric = [0f32; 16];
    for (axis, v) in [(0usize, z.re), (1, z.im)] {
        for (m, &(_, lv)) in metric.iter_mut().zip(&levels) {
            *m = -w * (v - lv) * (v - lv);
        }
        for j in 0..half {
            // log-sum-exp over the levels with the bit at 0 and at 1
            let (mut m0, mut m1) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
            for (&m, &(p, _)) in metric.iter().zip(&levels) {
                if p >> (half - 1 - j) & 1 == 0 { m0 = m0.max(m) } else { m1 = m1.max(m) }
            }
            let (mut s0, mut s1) = (0f32, 0f32);
            for (&m, &(p, _)) in metric.iter().zip(&levels) {
                if p >> (half - 1 - j) & 1 == 0 { s0 += (m - m0).exp() } else { s1 += (m - m1).exp() }
            }
            out[2 * j + axis] = m0 - m1 + s0.ln() - s1.ln();
        }
    }
}

/// L1-pre signalling (clause 7.2.2), field by field.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct L1Pre {
    pub stream_type: u8,
    pub bwt_ext: bool,
    pub s1: u8,
    pub s2: u8,
    pub repetition: bool,
    pub guard: u8,
    pub papr: u8,
    pub l1_mod: u8,
    pub l1_cod: u8,
    pub l1_fec: u8,
    pub post_size: u32,
    pub post_info_size: u32,
    pub pilot_pattern: u8,
    pub tx_id: u8,
    pub cell_id: u16,
    pub network_id: u16,
    pub t2_system_id: u16,
    pub num_t2_frames: u8,
    pub num_data_symbols: u16,
    pub regen: u8,
    pub post_extension: bool,
    pub num_rf: u8,
    pub current_rf: u8,
    pub version: u8,
    pub post_scrambled: bool,
    pub base_lite: bool,
    pub reserved: u8,
}

impl L1Pre {
    /// The 200 bits sent, CRC included.
    fn bits(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(200);
        for (v, w) in [
            (self.stream_type as u64, 8),
            (self.bwt_ext as u64, 1),
            (self.s1 as u64, 3),
            (self.s2 as u64, 4),
            (self.repetition as u64, 1),
            (self.guard as u64, 3),
            (self.papr as u64, 4),
            (self.l1_mod as u64, 4),
            (self.l1_cod as u64, 2),
            (self.l1_fec as u64, 2),
            (self.post_size as u64, 18),
            (self.post_info_size as u64, 18),
            (self.pilot_pattern as u64, 4),
            (self.tx_id as u64, 8),
            (self.cell_id as u64, 16),
            (self.network_id as u64, 16),
            (self.t2_system_id as u64, 16),
            (self.num_t2_frames as u64, 8),
            (self.num_data_symbols as u64, 12),
            (self.regen as u64, 3),
            (self.post_extension as u64, 1),
            (self.num_rf as u64, 3),
            (self.current_rf as u64, 3),
            (self.version as u64, 4),
            (self.post_scrambled as u64, 1),
            (self.base_lite as u64, 1),
            (self.reserved as u64, 4),
        ] {
            put(&mut b, v, w);
        }
        let crc = dvb_fec::crc32_bits(&b);
        put(&mut b, crc as u64, 32);
        b
    }

    /// None unless the CRC holds.
    fn parse(b: &[u8]) -> Option<L1Pre> {
        if b.len() < 200 || dvb_fec::crc32_bits(&b[..168]) != take(b, &mut 168, 32) as u32 {
            return None;
        }
        let mut at = 0;
        let mut t = |w: usize| take(b, &mut at, w);
        Some(L1Pre {
            stream_type: t(8) as u8,
            bwt_ext: t(1) == 1,
            s1: t(3) as u8,
            s2: t(4) as u8,
            repetition: t(1) == 1,
            guard: t(3) as u8,
            papr: t(4) as u8,
            l1_mod: t(4) as u8,
            l1_cod: t(2) as u8,
            l1_fec: t(2) as u8,
            post_size: t(18) as u32,
            post_info_size: t(18) as u32,
            pilot_pattern: t(4) as u8,
            tx_id: t(8) as u8,
            cell_id: t(16) as u16,
            network_id: t(16) as u16,
            t2_system_id: t(16) as u16,
            num_t2_frames: t(8) as u8,
            num_data_symbols: t(12) as u16,
            regen: t(3) as u8,
            post_extension: t(1) == 1,
            num_rf: t(3) as u8,
            current_rf: t(3) as u8,
            version: t(4) as u8,
            post_scrambled: t(1) == 1,
            base_lite: t(1) == 1,
            reserved: t(4) as u8,
        })
    }
}

/// One PLP of the L1-post signalling: its configuration and, for the current T2-frame, where it starts and how many
/// FEC blocks it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlpConfig {
    pub id: u8,
    pub kind: u8,
    pub payload: u8,
    pub ff: bool,
    pub first_rf: u8,
    pub first_frame: u8,
    pub group: u8,
    pub cod: u8,
    pub modulation: u8,
    pub rotation: bool,
    pub fec: u8,
    pub blocks_max: u16,
    pub frame_interval: u8,
    pub til_length: u8,
    pub til_type: bool,
    pub in_band_a: bool,
    pub in_band_b: bool,
    pub mode: u8,
    pub static_flag: bool,
    pub static_padding: bool,
    pub start: u32,
    pub blocks: u16,
}

/// The configurable part of L1-post and its dynamic part for the current T2-frame (clauses 7.2.3.1 and 7.2.3.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct L1Post {
    pub sub_slices: u16,
    pub num_aux: u8,
    /// FREQUENCY of each RF channel of the T2 system, by RF_IDX, Hz.
    pub rf: Vec<(u8, u32)>,
    /// FEF_TYPE, FEF_LENGTH, FEF_INTERVAL when S2 says there are FEF parts.
    pub fef: Option<(u8, u32, u8)>,
    pub plps: Vec<PlpConfig>,
    pub frame_idx: u8,
    pub sub_slice_interval: u32,
    pub type2_start: u32,
    pub change_counter: u8,
    pub start_rf: u8,
}

impl L1Post {
    /// The fields sent (without the CRC); `s2` tells whether the FEF fields are there.
    fn bits(&self, s2: u8) -> Vec<u8> {
        let mut b = Vec::new();
        put(&mut b, self.sub_slices as u64, 15);
        put(&mut b, self.plps.len() as u64, 8);
        put(&mut b, 0, 4 + 8);
        for &(idx, f) in &self.rf {
            put(&mut b, idx as u64, 3);
            put(&mut b, f as u64, 32);
        }
        if s2 & 1 == 1 {
            let (t, len, int) = self.fef.unwrap_or_default();
            put(&mut b, t as u64, 4);
            put(&mut b, len as u64, 22);
            put(&mut b, int as u64, 8);
        }
        for p in &self.plps {
            for (v, w) in [
                (p.id as u64, 8),
                (p.kind as u64, 3),
                (p.payload as u64, 5),
                (p.ff as u64, 1),
                (p.first_rf as u64, 3),
                (p.first_frame as u64, 8),
                (p.group as u64, 8),
                (p.cod as u64, 3),
                (p.modulation as u64, 3),
                (p.rotation as u64, 1),
                (p.fec as u64, 2),
                (p.blocks_max as u64, 10),
                (p.frame_interval as u64, 8),
                (p.til_length as u64, 8),
                (p.til_type as u64, 1),
                (p.in_band_a as u64, 1),
                (p.in_band_b as u64, 1),
                (0, 11),
                (p.mode as u64, 2),
                (p.static_flag as u64, 1),
                (p.static_padding as u64, 1),
            ] {
                put(&mut b, v, w);
            }
        }
        put(&mut b, 0, 2 + 30);
        // the dynamic part
        put(&mut b, self.frame_idx as u64, 8);
        put(&mut b, self.sub_slice_interval as u64, 22);
        put(&mut b, self.type2_start as u64, 22);
        put(&mut b, self.change_counter as u64, 8);
        put(&mut b, self.start_rf as u64, 3);
        put(&mut b, 0, 8);
        for p in &self.plps {
            put(&mut b, p.id as u64, 8);
            put(&mut b, p.start as u64, 22);
            put(&mut b, p.blocks as u64, 10);
            put(&mut b, 0, 8);
        }
        put(&mut b, 0, 8);
        b
    }

    fn parse(b: &[u8], num_rf: u8, s2: u8) -> Option<L1Post> {
        let mut at = 0;
        let mut t = |w: usize| take(b, &mut at, w);
        let sub_slices = t(15) as u16;
        let num_plp = t(8) as usize;
        let num_aux = t(4) as u8;
        t(8);
        let rf = (0..num_rf).map(|_| (t(3) as u8, t(32) as u32)).collect();
        let fef = (s2 & 1 == 1).then(|| (t(4) as u8, t(22) as u32, t(8) as u8));
        let mut plps: Vec<PlpConfig> = (0..num_plp)
            .map(|_| {
                let mut p = PlpConfig {
                    id: t(8) as u8,
                    kind: t(3) as u8,
                    payload: t(5) as u8,
                    ff: t(1) == 1,
                    first_rf: t(3) as u8,
                    first_frame: t(8) as u8,
                    group: t(8) as u8,
                    cod: t(3) as u8,
                    modulation: t(3) as u8,
                    rotation: t(1) == 1,
                    fec: t(2) as u8,
                    blocks_max: t(10) as u16,
                    frame_interval: t(8) as u8,
                    til_length: t(8) as u8,
                    til_type: t(1) == 1,
                    in_band_a: t(1) == 1,
                    in_band_b: t(1) == 1,
                    ..Default::default()
                };
                t(11);
                p.mode = t(2) as u8;
                p.static_flag = t(1) == 1;
                p.static_padding = t(1) == 1;
                p
            })
            .collect();
        t(2 + 30);
        t(32 * num_aux as usize);
        let frame_idx = t(8) as u8;
        let sub_slice_interval = t(22) as u32;
        let type2_start = t(22) as u32;
        let change_counter = t(8) as u8;
        let start_rf = t(3) as u8;
        t(8);
        for _ in 0..num_plp {
            let (id, start, blocks) = (t(8) as u8, t(22) as u32, t(10) as u16);
            t(8);
            if let Some(p) = plps.iter_mut().find(|p| p.id == id) {
                p.start = start;
                p.blocks = blocks;
            }
        }
        Some(L1Post { sub_slices, num_aux, rf, fef, plps, frame_idx, sub_slice_interval, type2_start, change_counter, start_rf })
    }
}

/// The L1-post bits as coded: the fields, the CRC and the padding, `kpost` in all.
fn post_payload(post: &L1Post, pre: &L1Pre, plan: &PostPlan) -> Vec<u8> {
    let mut b = post.bits(pre.s2);
    let crc = dvb_fec::crc32_bits(&b);
    put(&mut b, crc as u64, 32);
    b.resize(plan.kpost, 0);
    b
}

/// Sets L1_POST_INFO_SIZE and L1_POST_SIZE of `pre` for `post`.
pub fn fill_sizes(pre: &mut L1Pre, post: &L1Post) {
    let np2 = fft_size(pre.s1, pre.s2).and_then(|f| p2_layout(f, pre.bwt_ext, is_miso(pre.s1))).map_or(1, |l| l.np2);
    pre.post_info_size = post.bits(pre.s2).len() as u32;
    if let Some(plan) = post_plan(pre.post_info_size as usize, pre.l1_mod, np2) {
        pre.post_size = (plan.blocks * plan.npost / plan.eta) as u32;
    }
}

/// What the L1 signalling of a T2-frame says, for people.
#[derive(Clone, Debug, Serialize)]
pub struct L1 {
    /// Input streams: "TS", "GS" (generic streams) or "TS+GS".
    pub streams: Option<&'static str>,
    pub guard: &'static str,
    /// Extended carrier mode.
    pub extended: bool,
    /// Scattered pilot pattern, "PP1".."PP8".
    pub pilots: String,
    pub cell_id: u16,
    pub network_id: u16,
    pub t2_system_id: u16,
    /// T2-frames in a super-frame and data symbols in a frame.
    pub frames: u8,
    pub data_symbols: u16,
    pub frame_ms: f32,
    /// The version of the standard the signal follows, "1.1.1" to "1.3.1".
    pub version: Option<&'static str>,
    /// Constellation of the L1-post signalling.
    pub l1_modulation: &'static str,
    /// Whether L1-post decoded too; without it there are no PLPs or frequencies.
    pub post: bool,
    /// RF channels of the T2 system from L1-post, Hz.
    pub frequencies_hz: Vec<f64>,
    pub plps: Vec<Plp>,
    /// Modulation error ratio of the L1-pre cells.
    pub mer_db: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Plp {
    pub id: u8,
    /// "common", "1" or "2" (data PLP type).
    pub kind: &'static str,
    /// "TS", "GSE", "GFPS" or "GCS".
    pub payload: Option<&'static str>,
    pub modulation: Option<&'static str>,
    pub code_rate: Option<&'static str>,
    pub rotated: bool,
    /// "16K" or "64K" LDPC.
    pub fec: Option<&'static str>,
    /// FEC blocks in the current T2-frame.
    pub blocks: u16,
    /// The PLP is in every `frame_interval`th T2-frame.
    pub frame_interval: u8,
    /// High efficiency mode (no sync byte or CRC-8 per packet).
    pub hem: bool,
    /// What the blocks carry, Mbit/s.
    pub bitrate_mbps: Option<f32>,
}

/// BCH information bits of a data FEC block (tables 6(a), 6(b) and I.1), by PLP_FEC_TYPE and PLP_COD.
pub(crate) fn kbch(fec: u8, cod: u8) -> Option<usize> {
    let v = match (fec, cod) {
        (0, 0) => 7032,
        (0, 1) => 9552,
        (0, 2) => 10632,
        (0, 3) => 11712,
        (0, 4) => 12432,
        (0, 5) => 13152,
        (0, 6) => 5232,
        (0, 7) => 6312,
        (1, 0) => 32208,
        (1, 1) => 38688,
        (1, 2) => 43040,
        (1, 3) => 48408,
        (1, 4) => 51648,
        (1, 5) => 53840,
        _ => return None,
    };
    Some(v)
}

fn describe_l1(pre: &L1Pre, post: Option<&L1Post>, fs: f64, mer_db: f32) -> L1 {
    let fft = fft_size(pre.s1, pre.s2).unwrap_or(32768);
    let np2 = np2_of(fft);
    let lf = np2 + pre.num_data_symbols as usize;
    let tg = if (pre.guard as usize) < GUARDS.len() { guard_len(fft, pre.guard) } else { 0 };
    let frame_s = (LEN + lf * (fft + tg)) as f64 / fs;
    let plps = post
        .map(|p| {
            p.plps
                .iter()
                .map(|c| {
                    let k = kbch(c.fec, c.cod);
                    let hem = c.mode == 2;
                    // the data field of each block after the 80-bit base-band header; HEM drops each packet's sync byte
                    let bitrate_mbps = k.map(|k| {
                        let bits = c.blocks as f64 * (k - 80) as f64 * if hem && c.payload == 3 { 188.0 / 187.0 } else { 1.0 };
                        (bits / (frame_s * c.frame_interval.max(1) as f64) / 1e6) as f32
                    });
                    Plp {
                        id: c.id,
                        kind: match c.kind {
                            0 => "common",
                            1 => "1",
                            _ => "2",
                        },
                        payload: ["GFPS", "GCS", "GSE", "TS"].get(c.payload as usize).copied(),
                        modulation: ["QPSK", "16-QAM", "64-QAM", "256-QAM"].get(c.modulation as usize).copied(),
                        code_rate: ["1/2", "3/5", "2/3", "3/4", "4/5", "5/6", "1/3", "2/5"].get(c.cod as usize).copied(),
                        rotated: c.rotation,
                        fec: ["16K", "64K"].get(c.fec as usize).copied(),
                        blocks: c.blocks,
                        frame_interval: c.frame_interval,
                        hem,
                        bitrate_mbps,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    L1 {
        streams: ["TS", "GS", "TS+GS"].get(pre.stream_type as usize).copied(),
        guard: GUARDS.get(pre.guard as usize).map_or("?", |g| g.2),
        extended: pre.bwt_ext,
        pilots: format!("PP{}", pre.pilot_pattern + 1),
        cell_id: pre.cell_id,
        network_id: pre.network_id,
        t2_system_id: pre.t2_system_id,
        frames: pre.num_t2_frames,
        data_symbols: pre.num_data_symbols,
        frame_ms: (frame_s * 1e3) as f32,
        version: ["1.1.1", "1.2.1", "1.3.1"].get(pre.version as usize).copied(),
        l1_modulation: ["BPSK", "QPSK", "16-QAM", "64-QAM"].get(pre.l1_mod as usize).copied().unwrap_or("?"),
        post: post.is_some(),
        frequencies_hz: post.map(|p| p.rf.iter().map(|&(_, f)| f as f64).collect()).unwrap_or_default(),
        plps,
        mer_db,
    }
}

/// The equalised data cells of the P2 symbols, each with its weight (|H|²), in the frame builder's order.
type Cells = Vec<Vec<(Complex32, f32)>>;

fn p2_cells(x: &[Complex32], fs: f64, lay: &P2Layout, start: usize, tg: usize, freq_hz: f64) -> Option<(Cells, i64)> {
    let n = lay.fft;
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(n);
    // start a quarter of the guard interval early, clear of echoes that arrive late
    let back = tg / 4;
    let tau = 2.0 * std::f64::consts::PI;
    let bin = |k: usize, d: i64| (k as i64 - lay.kc as i64 + d).rem_euclid(n as i64) as usize;
    let mut whole: Option<i64> = None;
    let mut out = Vec::with_capacity(lay.np2);
    // the pilots that carry one channel each: all of them in SISO; in MISO those on even multiples of 3 carry the sum
    // of the two groups' channels and those on odd multiples their difference
    let groups: Vec<Vec<(usize, f32)>> = match &lay.two {
        None => vec![lay.pilots.clone()],
        Some(two) => [false, true]
            .iter()
            .map(|&t| lay.pilots.iter().zip(two).filter(|(p, i)| p.0 % 3 == 0 && **i == t).map(|(&p, _)| p).collect())
            .collect(),
    };
    let ap2 = lay.pilots[0].1.abs();
    for l in 0..lay.np2 {
        let s = start + l * (n + tg) + tg - back;
        if s + n > x.len() {
            return None;
        }
        let mut y: Vec<Complex32> =
            (0..n).map(|i| x[s + i] * Complex32::from_polar(1.0, (-tau * freq_hz * (s + i) as f64 / fs) as f32)).collect();
        fft.process(&mut y);
        let sign = if pn_chip(l) == 1 { -1.0 } else { 1.0 };
        // whole carriers of frequency error the P1 left: where neighbouring pilots of one channel agree best
        let agree = |d: i64| -> (Complex32, f32) {
            let (mut c, mut e) = (Complex32::default(), 0f32);
            for w in groups.iter().flat_map(|g| g.windows(2)) {
                let (a, b) = (y[bin(w[0].0, d)] * w[0].1, y[bin(w[1].0, d)] * w[1].1);
                c += b * a.conj();
                e += a.norm() * b.norm();
            }
            (c, e)
        };
        let d = *whole.get_or_insert_with(|| (-4i64..=4).max_by(|&a, &b| agree(a).0.norm().total_cmp(&agree(b).0.norm())).unwrap_or(0));
        // no P2 pilots there (noise, or the wrong window): nothing to read
        if l == 0 {
            let (c, e) = agree(d);
            if c.norm() < 0.2 * e {
                return None;
            }
        }
        // undo the turn the early start gives each carrier, then estimate the channels on the pilots
        let at = |k: usize| y[bin(k, d)] * Complex32::from_polar(1.0, (tau * back as f64 * (k as f64 - lay.kc as f64) / n as f64) as f32);
        let grids: Vec<Vec<(usize, Complex32)>> = groups
            .iter()
            .map(|g| g.iter().filter(|p| p.0 % lay.step == 0).map(|&(k, v)| (k, at(k) / (v * sign))).collect())
            .collect();
        let gap = lay.step * grids.len();
        // what timing error is left turns the channel steadily from carrier to carrier: take it out to interpolate
        let turn: Complex32 = grids.iter().flat_map(|g| g.windows(2).map(|w| w[1].1 * w[0].1.conj())).sum();
        let slope = turn.arg() / gap as f32;
        let smooth: Vec<(usize, Vec<Complex32>, f32)> = grids
            .iter()
            .map(|g| {
                let (s, residual) = smooth_grid(g, gap, slope);
                (g.first().map_or(0, |p| p.0), s, residual)
            })
            .collect();
        // the noise: what smoothing took away from the pilots, scaled back from their boosted amplitude
        let noise = (smooth.iter().map(|s| s.2).sum::<f32>() / smooth.len() as f32 * ap2 * ap2).max(1e-12);
        let ch = |i: usize, k: usize| {
            let (first, s, _) = &smooth[i];
            s.get(k.saturating_sub(*first).min(s.len().saturating_sub(1))).copied().unwrap_or_default()
                * Complex32::from_polar(1.0, slope * k as f32)
        };
        // each cell equalised, with its signal-to-noise ratio as weight
        let cells: Vec<(Complex32, f32)> = if lay.two.is_none() {
            lay.data
                .iter()
                .map(|&k| {
                    let h = ch(0, k);
                    let w = h.norm_sqr();
                    (if w > 0.0 { at(k) / h } else { Complex32::default() }, w / noise)
                })
                .collect()
        } else {
            // the two groups' channels from their sum and difference
            let h = |k: usize| {
                let (a, b) = (ch(0, k), ch(1, k));
                ((a + b) * 0.5, (a - b) * 0.5)
            };
            lay.data.chunks_exact(2).flat_map(|p| alamouti(at(p[0]), at(p[1]), h(p[0]), h(p[1]), noise)).collect()
        };
        let h = freq_permutation(n, lay.data.len(), l % 2 == 1);
        out.push(deinterleave(&cells, &h, n, l));
    }
    Some((out, whole.unwrap_or(0)))
}

/// The channel at every carrier from 0 to (m - 1)·step, from its estimates on the m pilots at multiples of `step`:
/// through the impulse response, keeping only the taps that stand out of the noise, which takes most of the noise out
/// of the estimates. The estimates are mirrored at the band edges first, so that the band looks periodic and its
/// edges spread no energy over all the taps.
pub(crate) fn smooth_channel(reg: &[Complex32], step: usize) -> Vec<Complex32> {
    let m = reg.len();
    if m < 8 {
        return (0..(m.max(1) - 1) * step + 1).map(|k| reg.get(k / step).copied().unwrap_or_default()).collect();
    }
    let l = 2 * m - 2;
    let mut cir: Vec<Complex32> = reg.iter().copied().chain(reg[1..m - 1].iter().rev().copied()).collect();
    // the plans are kept: planning an FFT whose length is not a power of two costs more than running it
    thread_local! {
        static PLANNER: std::cell::RefCell<rustfft::FftPlanner<f32>> = std::cell::RefCell::new(rustfft::FftPlanner::new());
    }
    let (inverse, forward) = PLANNER.with(|p| {
        let mut p = p.borrow_mut();
        (p.plan_fft_inverse(l), p.plan_fft_forward(l * step))
    });
    inverse.process(&mut cir);
    let power: Vec<f32> = cir.iter().map(|v| v.norm_sqr()).collect();
    let mut sorted = power.clone();
    // most taps hold only noise, so the median tells its level; a noise tap passes 10 times the median once in a
    // thousand
    let keep = *sorted.select_nth_unstable_by(l / 2, f32::total_cmp).1 * 10.0;
    let mut full = vec![Complex32::default(); l * step];
    for (i, (&v, &p)) in cir.iter().zip(&power).enumerate() {
        if p > keep {
            full[if i < l / 2 { i } else { i + l * (step - 1) }] = v / l as f32;
        }
    }
    forward.process(&mut full);
    full.truncate((m - 1) * step + 1);
    full
}

/// The channel smoothed from its estimates `hp` on every `step`th carrier, with the turn `slope` per carrier taken out:
/// its values from the first of them on, and the mean squared residual of the estimates.
pub(crate) fn smooth_grid(hp: &[(usize, Complex32)], step: usize, slope: f32) -> (Vec<Complex32>, f32) {
    let flat: Vec<Complex32> = hp.iter().map(|&(k, h)| h * Complex32::from_polar(1.0, -slope * k as f32)).collect();
    let smooth = smooth_channel(&flat, step);
    let residual = flat.iter().enumerate().map(|(j, &v)| (v - smooth[j * step]).norm_sqr()).sum::<f32>() / flat.len().max(1) as f32;
    (smooth, residual)
}

/// A pair of cells of a MISO symbol (clause 9.1): the first group of transmitters sent (a, b) on two neighbouring
/// data carriers, the second (−b*, a*). `h` and `g` are the two groups' channels at the two carriers, `noise` the
/// noise power. a and b, each with its signal-to-noise ratio.
pub(crate) fn alamouti(yp: Complex32, yq: Complex32, h: (Complex32, Complex32), g: (Complex32, Complex32), noise: f32) -> [(Complex32, f32); 2] {
    // [yp, yq*] = [[h1, −h2], [g2*, g1*]] · [a, b*]
    let det = h.0 * g.0.conj() + h.1 * g.1.conj();
    let d2 = det.norm_sqr();
    if d2 <= 0.0 {
        return [(Complex32::default(), 0.0); 2];
    }
    let a = (g.0.conj() * yp + h.1 * yq.conj()) / det;
    let b = ((h.0 * yq.conj() - g.1.conj() * yp) / det).conj();
    let wa = d2 / ((g.0.norm_sqr() + h.1.norm_sqr()) * noise);
    let wb = d2 / ((g.1.norm_sqr() + h.0.norm_sqr()) * noise);
    [(a, wa), (b, wb)]
}

/// The cells two groups of MISO transmitters send for `a` (clause 9.1): the first group sends `a` itself.
pub(crate) fn alamouti_two(a: &[Complex32]) -> Vec<Complex32> {
    a.chunks_exact(2).flat_map(|p| [-p[1].conj(), p[0].conj()]).collect()
}

/// Decodes L1-pre, then L1-post, from the cells of the P2 symbols.
fn decode_l1(cells: &[Vec<(Complex32, f32)>], np2: usize) -> Option<(L1Pre, Option<L1Post>, f32)> {
    let cell = |i: usize, base: usize| cells[i % np2].get(base + i / np2).copied();
    let pre_cells: Vec<(Complex32, f32)> = (0..D_PRE).map(|i| cell(i, 0)).collect::<Option<_>>()?;
    let block = pre_block();
    let llr: Vec<f32> = pre_cells.iter().map(|&(z, w)| 4.0 * w * z.re).collect();
    let bits = block.decode(&llr);
    let pre = L1Pre::parse(&bits)?;
    // the MER of the L1-pre cells against what was sent
    let sent = block.encode(&bits);
    let (mut sig, mut err) = (0f32, 0f32);
    for (&(z, w), &b) in pre_cells.iter().zip(&sent) {
        let s = 1.0 - 2.0 * b as f32;
        sig += w;
        err += w * (z - Complex32::new(s, 0.0)).norm_sqr();
    }
    let mer_db = 10.0 * (sig / err.max(1e-12)).log10();
    let post = (|| {
        let plan = post_plan(pre.post_info_size as usize, pre.l1_mod, np2)?;
        let per_block = plan.npost / plan.eta;
        if plan.blocks * per_block != pre.post_size as usize {
            return None;
        }
        let order = post_bit_order(plan.npost, plan.eta);
        let t = match plan.eta {
            4 => 1,
            6 => 2,
            _ => 0,
        };
        let block = L1Block::new(&dvb_fec::SHORT_1_2, plan.ksig, plan.npunc, &PAD_POST[t], &PUNC_POST[t])?;
        let mut info = Vec::with_capacity(plan.kpost);
        let mut soft = vec![0f32; plan.eta];
        for b in 0..plan.blocks {
            let mut llr = vec![0f32; plan.npost];
            for q in 0..per_block {
                let (z, w) = cell(b * per_block + q, D_PRE / np2)?;
                demap_cell(z, w, plan.eta, &mut soft);
                for (i, &v) in soft.iter().enumerate() {
                    llr[order[q * plan.eta + i]] = v;
                }
            }
            let mut bits = block.decode(&llr);
            if pre.post_scrambled {
                for (bit, s) in bits.iter_mut().zip(dvb_fec::bb_scrambling(plan.ksig)) {
                    *bit ^= s;
                }
            }
            info.extend(bits);
        }
        let n = pre.post_info_size as usize;
        if dvb_fec::crc32_bits(&info[..n]) != take(&info, &mut { n }, 32) as u32 {
            return None;
        }
        L1Post::parse(&info[..n], pre.num_rf, pre.s2)
    })();
    Some((pre, post, mer_db))
}

/// Where the symbols of one T2-frame are, how it is tuned and what its L1 signalling says.
pub(crate) struct Lock {
    /// The sample where the guard interval of the first P2 symbol starts, and the guard interval in samples.
    pub start: usize,
    pub tg: usize,
    pub fft: usize,
    pub freq_hz: f64,
    /// Whole carriers of frequency error the P1 left.
    pub whole: i64,
    pub pre: L1Pre,
    pub post: Option<L1Post>,
    pub mer_db: f32,
    /// The cells of the P2 symbols in the frame builder's order.
    pub p2: Cells,
}

/// The L1 signalling of the T2-frame whose P1 starts `at` samples into `x` (mixed to the channel centre).
fn read_l1(x: &[Complex32], fs: f64, p1: &P1, at: usize) -> Option<L1> {
    lock_l1(x, fs, p1, at).map(|k| describe_l1(&k.pre, k.post.as_ref(), fs, k.mer_db))
}

/// Reads the L1 signalling of the T2-frame whose P1 starts `at` samples into `x`, keeping what it took.
pub(crate) fn lock_l1(x: &[Complex32], fs: f64, p1: &P1, at: usize) -> Option<Lock> {
    let n = fft_size(p1.s1, p1.s2)?;
    let start = at + LEN;
    // the guard intervals the P1 allows, the one whose cyclic prefixes match best over the first symbols first
    let mut ranked: Vec<(f32, u8, Complex32)> = guard_codes(p1.s1, p1.s2)
        .iter()
        .filter_map(|&g| {
            let tg = guard_len(n, g);
            let (mut c, mut e) = (Complex32::default(), 0f32);
            for l in 0..6 {
                let s = start + l * (n + tg);
                if s + tg + n > x.len() {
                    break;
                }
                for i in s..s + tg {
                    c += x[i] * x[i + n].conj();
                    e += 0.5 * (x[i].norm_sqr() + x[i + n].norm_sqr());
                }
            }
            (e > 0.0).then(|| (c.norm() / e, g, c))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
    let spacing = fs / n as f64;
    for &(_, g, c) in &ranked {
        // the fraction of a carrier from the prefixes, the whole carriers from the P1
        let f_cp = -(c.arg() as f64) / (2.0 * std::f64::consts::PI) * spacing;
        let freq = f_cp + ((p1.freq_offset_hz - f_cp) / spacing).round() * spacing;
        let miso = is_miso(p1.s1);
        for extended in [false, true] {
            let Some(lay) = p2_layout(n, extended, miso) else { continue };
            let tg = guard_len(n, g);
            let Some((cells, whole)) = p2_cells(x, fs, &lay, start, tg, freq) else { continue };
            if let Some((pre, post, mer_db)) = decode_l1(&cells, lay.np2) {
                let lock = Lock { start, tg, fft: n, freq_hz: freq, whole, pre, post, mer_db, p2: cells };
                // the decoded pre says which mode and guard it is; read again if a neighbour of them decoded
                if lock.pre.bwt_ext == extended && lock.pre.guard == g {
                    return Some(lock);
                }
                let lay2 = p2_layout(n, lock.pre.bwt_ext, miso)?;
                let tg2 = guard_len(n, lock.pre.guard.min(6));
                let again = p2_cells(x, fs, &lay2, start, tg2, freq)
                    .and_then(|(c, w)| decode_l1(&c, lay2.np2).map(|(pre, post, mer_db)| (c, w, pre, post, mer_db)));
                return Some(match again {
                    Some((p2, whole, pre, post, mer_db)) => {
                        Lock { start, tg: tg2, fft: n, freq_hz: freq, whole, pre, post, mer_db, p2 }
                    }
                    None => lock,
                });
            }
        }
    }
    None
}

// ---------- the transmitter of whole T2-frames (tests and the demo) ----------

/// One T2-frame at the elementary rate: the P1, the P2 symbols with `pre` and `post`, then the data symbols with the
/// PLPs of `post` carrying `src`'s transport stream. Where the PLPs do not fit the frame, or take a form the receiver
/// does not decode, the cells are random QPSK (a receiver of L1 needs only the cyclic prefixes). A MISO frame comes
/// from both groups of transmitters, as a receiver between them hears it. Call `fill_sizes` on `pre` first.
pub fn synth_frame(pre: &L1Pre, post: &L1Post, src: &mut crate::dvbt2_data::Source, seed: u64) -> Vec<Complex32> {
    let (mut one, two) = frame_groups(pre, post, src, seed);
    if let Some(two) = two {
        hear_group_two(&mut one, &two, guard_len(fft_size(pre.s1, pre.s2).unwrap_or(2048), pre.guard));
    }
    one
}

/// The second group of MISO transmitters as the synthetic signals have a receiver hear it: weaker than the first and
/// a fifth of the guard interval later.
fn hear_group_two(one: &mut [Complex32], two: &[Complex32], tg: usize) {
    let (g, delay) = (Complex32::from_polar(0.7, 1.1), tg / 5);
    for (v, &t) in one.iter_mut().skip(delay).zip(two) {
        *v += t * g;
    }
}

/// What the first group of transmitters sends of one T2-frame, and in MISO what the second group sends.
fn frame_groups(pre: &L1Pre, post: &L1Post, src: &mut crate::dvbt2_data::Source, seed: u64) -> (Vec<Complex32>, Option<Vec<Complex32>>) {
    let n = fft_size(pre.s1, pre.s2).expect("a T2 FFT size");
    let lay = p2_layout(n, pre.bwt_ext, is_miso(pre.s1)).expect("carrier mode");
    let tg = guard_len(n, pre.guard);
    let np2 = lay.np2;
    let mut rng = crate::ofdm::synth::Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut qpsk = || Complex32::new(if rng.next() < 0.5 { 1.0 } else { -1.0 }, if rng.next() < 0.5 { 1.0 } else { -1.0 }) / 2f32.sqrt();
    // L1-pre and L1-post as cells
    let pre_bits = pre_block().encode(&pre.bits());
    let pre_cells: Vec<Complex32> = pre_bits.iter().map(|&b| map_cell(&[b])).collect();
    let mut post_cells = Vec::new();
    if let Some(plan) = post_plan(pre.post_info_size as usize, pre.l1_mod, np2) {
        let t = match plan.eta {
            4 => 1,
            6 => 2,
            _ => 0,
        };
        let block = L1Block::new(&dvb_fec::SHORT_1_2, plan.ksig, plan.npunc, &PAD_POST[t], &PUNC_POST[t]).expect("L1-post code");
        let order = post_bit_order(plan.npost, plan.eta);
        let payload = post_payload(post, pre, &plan);
        for chunk in payload.chunks(plan.ksig) {
            let mut bits = chunk.to_vec();
            if pre.post_scrambled {
                for (bit, s) in bits.iter_mut().zip(dvb_fec::bb_scrambling(plan.ksig)) {
                    *bit ^= s;
                }
            }
            let coded = block.encode(&bits);
            for q in 0..plan.npost / plan.eta {
                let y: Vec<u8> = (0..plan.eta).map(|i| coded[order[q * plan.eta + i]]).collect();
                post_cells.push(map_cell(&y));
            }
        }
    }
    let ndata = lay.data.len();
    let mut x: Vec<Vec<Complex32>> = (0..np2).map(|_| (0..ndata).map(|_| qpsk()).collect()).collect();
    for (i, &c) in pre_cells.iter().enumerate() {
        x[i % np2][i / np2] = c;
    }
    for (i, &c) in post_cells.iter().enumerate() {
        x[i % np2][D_PRE / np2 + i / np2] = c;
    }
    // the PLPs take the rest of the P2 symbols, one after the other, then the data symbols
    let l1 = (D_PRE + pre.post_size as usize) / np2;
    let data = crate::dvbt2_data::synth_symbols(pre, post, src, p2_free(pre).unwrap_or(0));
    if let Some((p2, _)) = &data {
        for (i, &c) in p2.iter().enumerate() {
            x[i / (ndata - l1)][l1 + i % (ndata - l1)] = c;
        }
    }
    let ifft = rustfft::FftPlanner::<f32>::new().plan_fft_inverse(n);
    let bin = |k: usize| (k as i64 - lay.kc as i64).rem_euclid(n as i64) as usize;
    let miso = lay.two.is_some();
    let mut out = p1_symbol(pre.s1, pre.s2);
    let mut out2 = miso.then(|| out.clone());
    // each symbol at unit power, the second group scaled as the first
    let symbol = |spec: &mut Vec<Complex32>, spec2: Option<&mut Vec<Complex32>>, out: &mut Vec<Complex32>, out2: &mut Option<Vec<Complex32>>| {
        let p = spec.iter().map(|v| v.norm_sqr()).sum::<f32>().sqrt().max(1e-12);
        for (sp, o) in [Some((spec, &mut *out)), spec2.zip(out2.as_mut())].into_iter().flatten() {
            ifft.process(sp);
            o.extend(sp[n - tg..].iter().map(|v| v / p));
            o.extend(sp.iter().map(|v| v / p));
        }
    };
    for (l, xl) in x.iter().enumerate() {
        let h = crate::dvbt2_data::permutation(n, ndata, l % 2 == 1);
        let a = interleave(xl, &h, n, l);
        let sign = if pn_chip(l) == 1 { -1.0 } else { 1.0 };
        let mut spec = vec![Complex32::default(); n];
        for (&k, &v) in lay.data.iter().zip(&a) {
            spec[bin(k)] = v;
        }
        for &(k, v) in &lay.pilots {
            spec[bin(k)] = Complex32::new(v * sign, 0.0);
        }
        let mut spec2 = lay.two.as_ref().map(|two| {
            let mut sp = vec![Complex32::default(); n];
            for (&k, v) in lay.data.iter().zip(alamouti_two(&a)) {
                sp[bin(k)] = v;
            }
            for (&(k, v), &t) in lay.pilots.iter().zip(two) {
                sp[bin(k)] = Complex32::new(if t { -v * sign } else { v * sign }, 0.0);
            }
            sp
        });
        symbol(&mut spec, spec2.as_mut(), &mut out, &mut out2);
    }
    match data {
        Some((_, spectra)) => {
            for sp in spectra {
                let mut spec = vec![Complex32::default(); n];
                for (k, v) in sp.into_iter().enumerate() {
                    spec[bin(k)] = v;
                }
                symbol(&mut spec, None, &mut out, &mut out2);
            }
        }
        None => {
            // random cells, from each group its own
            for _ in 0..pre.num_data_symbols {
                let mut specs: Vec<Vec<Complex32>> = (0..1 + miso as usize)
                    .map(|_| {
                        let mut spec = vec![Complex32::default(); n];
                        for k in 0..=lay.kmax {
                            spec[bin(k)] = qpsk();
                        }
                        spec
                    })
                    .collect();
                let mut first = specs.remove(0);
                symbol(&mut first, specs.first_mut(), &mut out, &mut out2);
            }
        }
    }
    (out, out2)
}

/// T2-frames from `t0` seconds after the first began, for `seconds`, FRAME_IDX counting up. Call `fill_sizes` on `pre`
/// first.
pub fn synth_frames(pre: &L1Pre, post: &L1Post, t0: f64, seconds: f64, fs: f64, seed: u64) -> Vec<Complex32> {
    let n = fft_size(pre.s1, pre.s2).expect("a T2 FFT size");
    let frame = (LEN + (np2_of(n) + pre.num_data_symbols as usize) * (n + guard_len(n, pre.guard))) as u64;
    let start = (t0 * fs).max(0.0) as u64;
    let (mut f, skip) = (start / frame, (start % frame) as usize);
    let total = (seconds * fs) as usize;
    let mut out = Vec::with_capacity(total + frame as usize);
    let mut post = post.clone();
    let mut src = crate::dvbt2_data::Source::new(seed);
    let mut two = Vec::new();
    while out.len() < total + skip {
        post.frame_idx = (f % pre.num_t2_frames.max(1) as u64) as u8;
        let (a, b) = frame_groups(pre, &post, &mut src, seed.wrapping_add(f));
        out.extend(a);
        two.extend(b.unwrap_or_default());
        f += 1;
    }
    if !two.is_empty() {
        hear_group_two(&mut out, &two, guard_len(n, pre.guard));
    }
    out.drain(..skip);
    out.truncate(total);
    out
}

/// A T2 multiplex as a cs8 capture: T2-frames from `pre` and `post`, `offset_hz` from the centre with `freq_err_hz`
/// of tuning error and about 20 dB above the noise, from `t0` seconds on (the demo).
#[allow(clippy::too_many_arguments)]
pub fn synth_multiplex(pre: &L1Pre, post: &L1Post, fs: f64, offset_hz: f64, freq_err_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<u8> {
    let x = synth_frames(pre, post, t0, seconds, fs, seed);
    let mut rng = crate::ofdm::synth::Rng(seed ^ 0x7e57);
    let step = 2.0 * std::f64::consts::PI * (offset_hz + freq_err_hz) / fs;
    let mut out = Vec::with_capacity(2 * x.len());
    for (i, &s) in x.iter().enumerate() {
        let v = s * Complex32::from_polar(0.18, (step * i as f64) as f32) + Complex32::new(rng.gauss(), rng.gauss()) * 0.0127;
        out.push((v.re * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
        out.push((v.im * 127.0).round().clamp(-127.0, 127.0) as i8 as u8);
    }
    out
}

/// The demo's programmes on air: a light T2 multiplex (32K extended, guard interval 1/32, PP4, a T2-frame every 74 ms,
/// one PLP of ten blocks of rotated 16-QAM at 1/2) whose first television services carry real HEVC video and E-AC-3
/// sound, as an endless cs8 stream at the elementary rate, centred on the channel, with a few kilohertz of tuning
/// error and noise 20 dB down.
pub struct LiveDemo {
    pre: L1Pre,
    post: L1Post,
    src: crate::dvbt2_data::Source,
    frame: u64,
    buf: Vec<Complex32>,
    /// The tuning error's turn so far, and its step a sample.
    turn: rustfft::num_complex::Complex64,
    step: rustfft::num_complex::Complex64,
    /// Noise made once and gone through again from random places: Gaussian noise for each sample costs more than the
    /// rest of the transmitter.
    noise: Vec<Complex32>,
    rng: crate::ofdm::synth::Rng,
    seed: u64,
}

impl LiveDemo {
    /// `clips`: the access units of each programme's video, played at `fps` in a loop; `sounds`: the AC-3 or E-AC-3
    /// sync frames of each programme's sound, looped too. `variant` 1 is the demo's second multiplex, which has a
    /// second PLP with the programme for small screens (`Mux::example(1)`).
    pub fn new(freq_hz: u32, variant: u8, clips: Vec<Vec<Vec<u8>>>, fps: f64, sounds: Vec<Vec<Vec<u8>>>, seed: u64) -> LiveDemo {
        let (mut pre, mut post) = example_l1(freq_hz);
        (pre.guard, pre.num_data_symbols) = (0, 19);
        let p = &mut post.plps[0];
        (p.modulation, p.cod, p.blocks, p.blocks_max, p.til_length) = (1, 0, 10, 10, 1);
        if variant == 1 {
            let mut second = post.plps[0].clone();
            // its cells follow the first PLP's ten 16-QAM blocks of 16 200
            (second.id, second.blocks, second.blocks_max, second.start) = (1, 4, 4, 10 * 16_200);
            post.plps.push(second);
        }
        fill_sizes(&mut pre, &post);
        let n = fft_size(pre.s1, pre.s2).expect("a T2 FFT size");
        let frame_s = (LEN + (np2_of(n) + pre.num_data_symbols as usize) * (n + guard_len(n, pre.guard))) as f64 / FS_8MHZ;
        let mut src = crate::dvbt2_data::Source::new(seed);
        for p in &post.plps {
            let kbch = crate::dvb_fec::NORMAL[p.cod as usize].kbch;
            // high efficiency mode: a packet takes 187 bytes of a base-band frame's data field
            let packets_per_s = p.blocks as f64 * (kbch - 80) as f64 / (8.0 * 187.0) / frame_s;
            let mut mux = crate::mpeg_ts::synth::Mux::example(p.id);
            // a radio station has its sound alone
            let pids: Vec<(Option<u16>, Option<u16>)> =
                mux.services.iter().map(|s| (s.streams.first().filter(|_| s.kind == 0x1F).map(|v| v.1), s.streams.last().map(|v| v.1))).collect();
            // the first PLP's programmes play the clips and their sounds in turn, the second one's the second clip
            for (i, (video, audio)) in pids.into_iter().enumerate() {
                let k = i + p.id as usize;
                if let (Some(video), Some(clip)) = (video, clips.get(k % clips.len().max(1))) {
                    mux.feed(video, clip.clone(), fps, packets_per_s);
                }
                let (Some(pid), Some(frames)) = (audio, sounds.get(k % sounds.len().max(1))) else { continue };
                let Some(info) = frames.first().and_then(|f| crate::eac3::info(f)) else { continue };
                mux.feed_sound(pid, frames.clone(), info.rate as f64 / (info.blocks * crate::eac3::BLOCK) as f64, packets_per_s);
            }
            if p.id == 0 {
                crate::tv_text::synth::teletext(&mut mux, 0x0101, 0x113, packets_per_s);
            }
            src.set_mux(p.id, mux);
        }
        let mut rng = crate::ofdm::synth::Rng(seed ^ 0x7e57);
        let noise = (0..1 << 16).map(|_| Complex32::new(rng.gauss(), rng.gauss()) * 0.0127).collect();
        let step = rustfft::num_complex::Complex64::from_polar(1.0, 2.0 * std::f64::consts::PI * 3_500.0 / FS_8MHZ);
        LiveDemo { pre, post, src, frame: 0, buf: Vec::new(), turn: 1.0.into(), step, noise, rng, seed }
    }

    /// Subtitles as pictures for the first programme.
    pub fn subtitles(&mut self, shown: Vec<crate::dvb_subtitles::synth::Region>) {
        if let Some(mux) = self.src.mux(0) {
            let rate = mux.rate();
            crate::tv_text::synth::pictures(mux, 0x0101, 0x114, rate, shown);
        }
    }

    /// The next `samples` of the stream.
    pub fn next(&mut self, samples: usize) -> Vec<u8> {
        while self.buf.len() < samples {
            self.post.frame_idx = (self.frame % self.pre.num_t2_frames.max(1) as u64) as u8;
            let (one, _) = frame_groups(&self.pre, &self.post, &mut self.src, self.seed.wrapping_add(self.frame));
            self.buf.extend(one);
            self.frame += 1;
        }
        let mut out = Vec::with_capacity(2 * samples);
        let mut k = (self.rng.next() * self.noise.len() as f64) as usize;
        for s in self.buf.drain(..samples) {
            self.turn *= self.step;
            let t = Complex32::new(self.turn.re as f32, self.turn.im as f32);
            let v = s * t * 0.18 + self.noise[k];
            k = (k + 1) & (self.noise.len() - 1);
            // ties to even: one instruction in WebAssembly, where rounding half away from zero is a call
            out.push((v.re * 127.0).round_ties_even().clamp(-127.0, 127.0) as i8 as u8);
            out.push((v.im * 127.0).round_ties_even().clamp(-127.0, 127.0) as i8 as u8);
        }
        self.turn /= self.turn.norm();
        out
    }
}

/// A T2 multiplex made up for the demo and the tests: 32K extended, guard interval 1/16, PP4, one 256-QAM PLP at 2/3.
pub fn example_l1(freq_hz: u32) -> (L1Pre, L1Post) {
    let mut pre = L1Pre {
        stream_type: 0,
        bwt_ext: true,
        s1: 0,
        s2: 0b1010,
        guard: 1,
        l1_mod: 2,
        pilot_pattern: 3,
        cell_id: 0x0A01,
        network_id: 0x3E80,
        t2_system_id: 0x8001,
        num_t2_frames: 2,
        num_data_symbols: 59,
        num_rf: 1,
        version: 2,
        ..Default::default()
    };
    let post = L1Post {
        rf: vec![(0, freq_hz)],
        plps: vec![PlpConfig {
            id: 0,
            kind: 1,
            payload: 3,
            cod: 2,
            modulation: 3,
            rotation: true,
            fec: 1,
            blocks_max: 188,
            frame_interval: 1,
            til_length: 3,
            mode: 1,
            blocks: 188,
            ..Default::default()
        }],
        ..Default::default()
    };
    fill_sizes(&mut pre, &post);
    (pre, post)
}

/// Carriers reserved in the P2 symbols, normal carrier mode (table H.1).
const TR_P2_1K: [u16; 10] = [
    116, 130, 134, 157, 182, 256, 346, 478, 479, 532,
];
const TR_P2_2K: [u16; 18] = [
    113, 124, 262, 467, 479, 727, 803, 862, 910, 946, 980, 1201, 1322, 1342, 1396, 1397, 1562, 1565,
];
const TR_P2_4K: [u16; 36] = [
    104, 116, 119, 163, 170, 173, 664, 886, 1064, 1151, 1196, 1264, 1531, 1736, 1951, 1960, 2069, 2098, 2311, 2366,
    2473, 2552, 2584, 2585, 2645, 2774, 2846, 2882, 3004, 3034, 3107, 3127, 3148, 3191, 3283, 3289,
];
const TR_P2_8K: [u16; 72] = [
    106, 109, 110, 112, 115, 118, 133, 142, 163, 184, 206, 247, 445, 461, 503, 565, 602, 656, 766, 800, 922, 1094, 1108,
    1199, 1258, 1726, 1793, 1939, 2128, 2714, 3185, 3365, 3541, 3655, 3770, 3863, 4066, 4190, 4282, 4565, 4628, 4727,
    4882, 4885, 5143, 5192, 5210, 5257, 5261, 5459, 5651, 5809, 5830, 5986, 6020, 6076, 6253, 6269, 6410, 6436, 6467,
    6475, 6509, 6556, 6611, 6674, 6685, 6689, 6691, 6695, 6698, 6701,
];
const TR_P2_16K: [u16; 144] = [
    104, 106, 107, 109, 110, 112, 113, 115, 116, 118, 119, 121, 122, 125, 128, 131, 134, 137, 140, 143, 161, 223, 230,
    398, 482, 497, 733, 809, 850, 922, 962, 1196, 1256, 1262, 1559, 1691, 1801, 1819, 1937, 2005, 2095, 2308, 2383,
    2408, 2425, 2428, 2479, 2579, 2893, 2902, 3086, 3554, 4085, 4127, 4139, 4151, 4163, 4373, 4400, 4576, 4609, 4952,
    4961, 5444, 5756, 5800, 6094, 6208, 6658, 6673, 6799, 7208, 7682, 8101, 8135, 8230, 8692, 8788, 8933, 9323, 9449,
    9478, 9868, 10192, 10261, 10430, 10630, 10685, 10828, 10915, 10930, 10942, 11053, 11185, 11324, 11369, 11468, 11507,
    11542, 11561, 11794, 11912, 11974, 11978, 12085, 12179, 12193, 12269, 12311, 12758, 12767, 12866, 12938, 12962,
    12971, 13099, 13102, 13105, 13120, 13150, 13280, 13282, 13309, 13312, 13321, 13381, 13402, 13448, 13456, 13462,
    13463, 13466, 13478, 13492, 13495, 13498, 13501, 13502, 13504, 13507, 13510, 13513, 13514, 13516,
];
const TR_P2_32K: [u16; 288] = [
    104, 106, 107, 109, 110, 112, 113, 115, 118, 121, 124, 127, 130, 133, 136, 139, 142, 145, 148, 151, 154, 157, 160,
    163, 166, 169, 172, 175, 178, 181, 184, 187, 190, 193, 196, 199, 202, 205, 208, 211, 404, 452, 455, 467, 509, 539,
    568, 650, 749, 1001, 1087, 1286, 1637, 1823, 1835, 1841, 1889, 1898, 1901, 2111, 2225, 2252, 2279, 2309, 2315, 2428,
    2452, 2497, 2519, 3109, 3154, 3160, 3170, 3193, 3214, 3298, 3331, 3346, 3388, 3397, 3404, 3416, 3466, 3491, 3500,
    3572, 4181, 4411, 4594, 4970, 5042, 5069, 5081, 5086, 5095, 5104, 5320, 5465, 5491, 6193, 6541, 6778, 6853, 6928,
    6934, 7030, 7198, 7351, 7712, 7826, 7922, 8194, 8347, 8350, 8435, 8518, 8671, 8861, 8887, 9199, 9980, 10031, 10240,
    10519, 10537, 10573, 10589, 11078, 11278, 11324, 11489, 11642, 12034, 12107, 12184, 12295, 12635, 12643, 12941,
    12995, 13001, 13133, 13172, 13246, 13514, 13522, 13939, 14362, 14720, 14926, 15338, 15524, 15565, 15662, 15775,
    16358, 16613, 16688, 16760, 17003, 17267, 17596, 17705, 18157, 18272, 18715, 18994, 19249, 19348, 20221, 20855,
    21400, 21412, 21418, 21430, 21478, 21559, 21983, 21986, 22331, 22367, 22370, 22402, 22447, 22535, 22567, 22571,
    22660, 22780, 22802, 22844, 22888, 22907, 23021, 23057, 23086, 23213, 23240, 23263, 23333, 23369, 23453, 23594,
    24143, 24176, 24319, 24325, 24565, 24587, 24641, 24965, 25067, 25094, 25142, 25331, 25379, 25465, 25553, 25589,
    25594, 25655, 25664, 25807, 25823, 25873, 25925, 25948, 26002, 26008, 26102, 26138, 26141, 26377, 26468, 26498,
    26510, 26512, 26578, 26579, 26588, 26594, 26597, 26608, 26627, 26642, 26767, 26776, 26800, 26876, 26882, 26900,
    26917, 26927, 26951, 26957, 26960, 26974, 26986, 27010, 27013, 27038, 27044, 27053, 27059, 27061, 27074, 27076,
    27083, 27086, 27092, 27094, 27098, 27103, 27110, 27115, 27118, 27119, 27125, 27128, 27130, 27133, 27134, 27140,
    27143, 27145, 27146, 27148, 27149,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn carrier_values_match_the_standards_example() {
        // S1 = 000, S2 = 0000: c44 = -1, c45 = 1, c47 = -1, c51 = -1, ..., c171 = 1; c172 = -1, c173 = -1,
        // c175 = -1, ..., c683 = 1; c684 = 1, ..., c805 = 1, c806 = 1, c807 = 1, c809 = 1
        let v = carrier_values(0, 0);
        let at = |k: u16| v[CARRIERS.iter().position(|&c| c == k).unwrap()];
        let want = [(44, -1.0), (45, 1.0), (47, -1.0), (51, -1.0), (171, 1.0), (172, -1.0), (173, -1.0), (175, -1.0), (683, 1.0), (684, 1.0), (805, 1.0), (806, 1.0), (807, 1.0), (809, 1.0)];
        for (k, w) in want {
            assert_eq!(at(k), w, "carrier {k}");
        }
    }

    #[test]
    fn finds_p1_and_reads_s1_s2() {
        // T2-SISO, 32K with 1/128..19/128 (S2 = 111x), mixed bit 0
        let x = cs8_to_complex(&synth_capture(0, 0b1110, FS_8MHZ, 210.0, 0.0, 27_000.0, 0.05, 0.5, 1));
        let r = report(&x, FS_8MHZ, 0.0).expect("P1");
        assert_eq!(r.p1.len(), 2, "{r:?}");
        assert_eq!(r.preamble.as_deref(), Some("T2-SISO"));
        assert_eq!(r.fft.as_deref(), Some("32K"));
        assert!(!r.mixed);
        assert!((r.frame_ms.unwrap() - 210.0).abs() < 0.1, "{:?}", r.frame_ms);
        assert!((r.p1[0].freq_offset_hz - 27_000.0).abs() < 300.0, "{}", r.p1[0].freq_offset_hz);
        assert!(r.p1.iter().all(|p| p.quality > 0.8), "{r:?}");
        // noise where the P2 symbols should be: nothing to read
        assert!(r.l1.is_none());
    }

    #[test]
    fn every_s1_s2_comes_back() {
        for s1 in [1u8, 3, 4] {
            for s2 in [1u8, 6, 9, 15] {
                let x = cs8_to_complex(&synth_capture(s1, s2, FS_7MHZ, 100.0, 0.0, -4_000.0, 0.0, 0.12, s2 as u64));
                let r = report(&x, FS_7MHZ, 0.0).expect("P1");
                assert_eq!((r.p1[0].s1, r.p1[0].s2), (s1, s2));
            }
        }
    }

    #[test]
    fn p2_symbols_have_as_many_cells_as_table_47_says() {
        let table = [(1024, 558, 546), (2048, 1118, 1098), (4096, 2236, 2198), (8192, 4472, 4398), (16384, 8944, 8814), (32768, 22432, 17612)];
        for (fft, siso, miso) in table {
            for (m, cells) in [(false, siso), (true, miso)] {
                assert_eq!(p2_layout(fft, false, m).unwrap().data.len(), cells, "{fft} MISO {m}");
                if fft >= 8192 {
                    assert_eq!(p2_layout(fft, true, m).unwrap().data.len(), cells, "{fft} MISO {m} extended");
                }
            }
        }
    }

    #[test]
    fn frequency_interleaver_permutes_the_cells() {
        for fft in [1024, 2048, 4096, 8192, 16384, 32768] {
            let ndata = p2_layout(fft, false, false).unwrap().data.len();
            for odd in [false, true] {
                let mut h = freq_permutation(fft, ndata, odd);
                assert_eq!(h.len(), ndata, "{fft}");
                h.sort_unstable();
                assert!(h.iter().enumerate().all(|(i, &v)| i == v), "{fft}");
            }
        }
        let x: Vec<u32> = (0..22432).collect();
        let h = freq_permutation(32768, x.len(), false);
        for l in 0..2 {
            assert_eq!(deinterleave(&interleave(&x, &h, 32768, l), &h, 32768, l), x);
        }
    }

    /// A made-up T2 system with two PLPs, two RF channels and FEF parts, for the field-by-field tests.
    fn rich_l1() -> (L1Pre, L1Post) {
        let (mut pre, mut post) = example_l1(578_000_000);
        pre.s2 = 0b0101;
        pre.num_rf = 2;
        pre.post_scrambled = true;
        post.rf = vec![(0, 578_000_000), (1, 602_000_000)];
        post.fef = Some((0, 12_345, 3));
        let mut second = post.plps[0].clone();
        (second.id, second.kind, second.modulation, second.cod, second.fec, second.blocks, second.frame_interval) = (7, 2, 1, 4, 0, 17, 2);
        second.start = 123_456;
        post.plps.push(second);
        post.frame_idx = 1;
        post.change_counter = 9;
        fill_sizes(&mut pre, &post);
        (pre, post)
    }

    #[test]
    fn l1_fields_come_back() {
        let (pre, post) = rich_l1();
        assert_eq!(L1Pre::parse(&pre.bits()), Some(pre.clone()));
        let mut bad = pre.bits();
        bad[77] ^= 1;
        assert_eq!(L1Pre::parse(&bad), None, "the CRC catches a flipped bit");
        assert_eq!(L1Post::parse(&post.bits(pre.s2), pre.num_rf, pre.s2), Some(post));
    }

    #[test]
    fn l1_post_in_two_ldpc_blocks_comes_back() {
        // more PLPs than one 16K block of L1-post holds
        let (mut pre, mut post) = example_l1(578_000_000);
        post.plps = (0..60u8).map(|i| PlpConfig { id: i, ..post.plps[0].clone() }).collect();
        fill_sizes(&mut pre, &post);
        let plan = post_plan(pre.post_info_size as usize, 1, 1).unwrap();
        assert_eq!(plan.blocks, 2);
        let block = L1Block::new(&dvb_fec::SHORT_1_2, plan.ksig, plan.npunc, &PAD_POST[0], &PUNC_POST[0]).unwrap();
        let payload = post_payload(&post, &pre, &plan);
        let mut info = Vec::new();
        for chunk in payload.chunks(plan.ksig) {
            let coded = block.encode(chunk);
            assert_eq!(coded.len(), plan.npost);
            info.extend(block.decode(&coded.iter().map(|&b| if b == 0 { 8.0 } else { -8.0 }).collect::<Vec<_>>()));
        }
        let n = pre.post_info_size as usize;
        assert_eq!(dvb_fec::crc32_bits(&info[..n]), take(&info, &mut { n }, 32) as u32);
        assert_eq!(L1Post::parse(&info[..n], pre.num_rf, pre.s2), Some(post));
    }

    /// T2-frames through a channel: an echo, then the frequency error, clock drift and noise.
    fn channel(x: &[Complex32], fs: f64, cfo_hz: f64, ppm: f64, snr_db: f32, echo: (usize, f32), seed: u64) -> Vec<Complex32> {
        let mut y = x.to_vec();
        for i in echo.0..y.len() {
            y[i] += x[i - echo.0] * Complex32::from_polar(echo.1, 2.0);
        }
        let noise = (0.5 * 10f32.powf(-snr_db / 10.0)).sqrt();
        crate::dvbt::synth::received(&y, fs, cfo_hz, ppm, noise, seed)
    }

    #[test]
    fn reads_l1_through_noise_offset_drift_and_echo() {
        // (S1, S2, guard, L1-post constellation, data symbols, extended, frequency error, ppm, SNR, echo)
        let cases: [(u8, u8, u8, u8, u16, bool, f64, f64, f32, (usize, f32)); 5] = [
            (0, 0b1010, 1, 2, 3, true, 3_000.0, 2.0, 14.0, (300, 0.4)),
            (0, 0b0010, 2, 1, 6, false, -8_000.0, -3.0, 9.0, (100, 0.5)),
            (0, 0b0110, 3, 3, 24, false, 500.0, 1.0, 20.0, (20, 0.3)),
            (3, 0b0110, 0, 0, 4, true, -1_500.0, 0.0, 6.0, (0, 0.0)),
            (0, 0b0101, 2, 2, 12, false, 12_000.0, -1.5, 16.0, (60, 0.6)),
        ];
        for (i, &(s1, s2, guard, l1_mod, symbols, extended, cfo, ppm, snr, echo)) in cases.iter().enumerate() {
            let (mut pre, mut post) = if s2 & 1 == 1 { rich_l1() } else { example_l1(578_000_000) };
            (pre.s1, pre.s2, pre.guard, pre.l1_mod, pre.num_data_symbols, pre.bwt_ext, pre.base_lite) = (s1, s2, guard, l1_mod, symbols, extended, is_lite(s1));
            if is_lite(s1) {
                post.plps[0].fec = 0;
                post.plps[0].cod = 6;
            }
            fill_sizes(&mut pre, &post);
            let fs = FS_8MHZ;
            let frame = (2048 + (np2_of(fft_size(s1, s2).unwrap()) + symbols as usize) * (fft_size(s1, s2).unwrap() + guard_len(fft_size(s1, s2).unwrap(), guard))) as f64 / fs;
            let x = channel(&synth_frames(&pre, &post, 0.3 * frame, 2.6 * frame, fs, i as u64), fs, cfo, ppm, snr, echo, i as u64);
            let r = report(&x, fs, 0.0).unwrap_or_else(|| panic!("case {i}: no P1"));
            let l1 = r.l1.as_ref().unwrap_or_else(|| panic!("case {i}: no L1 in {r:?}"));
            assert_eq!((l1.cell_id, l1.network_id, l1.t2_system_id), (pre.cell_id, pre.network_id, pre.t2_system_id), "case {i}");
            assert_eq!((l1.extended, l1.guard, l1.data_symbols), (extended, GUARDS[guard as usize].2, symbols), "case {i}");
            assert!(l1.post, "case {i}: L1-post");
            assert_eq!(l1.plps.len(), post.plps.len(), "case {i}");
            assert_eq!(l1.frequencies_hz.len(), post.rf.len(), "case {i}");
            let p = &l1.plps[0];
            assert_eq!((p.blocks, p.payload, p.fec), (post.plps[0].blocks, Some("TS"), Some(if is_lite(s1) { "16K" } else { "64K" })), "case {i}");
            assert!((l1.frame_ms as f64 - frame * 1e3).abs() < 0.01, "case {i}: {} ms", l1.frame_ms);
            assert!(l1.mer_db > snr - 4.0, "case {i}: MER {} at {snr} dB", l1.mer_db);
        }
    }

    #[test]
    fn reads_miso_l1_from_two_groups_of_transmitters() {
        // (S1, S2, guard, L1-post constellation, data symbols, extended, frequency error, ppm, SNR, echo)
        let cases: [(u8, u8, u8, u8, u16, bool, f64, f64, f32, (usize, f32)); 4] = [
            (1, 0b0110, 2, 1, 8, false, 2_000.0, 1.5, 14.0, (40, 0.3)),
            (1, 0b1010, 1, 2, 3, true, -5_000.0, -2.0, 16.0, (0, 0.0)),
            (4, 0b0110, 0, 0, 4, true, 700.0, 0.0, 8.0, (0, 0.0)),
            (1, 0b0010, 3, 3, 24, false, 9_000.0, 0.5, 20.0, (10, 0.4)),
        ];
        for (i, &(s1, s2, guard, l1_mod, symbols, extended, cfo, ppm, snr, echo)) in cases.iter().enumerate() {
            let (mut pre, mut post) = example_l1(578_000_000);
            (pre.s1, pre.s2, pre.guard, pre.l1_mod, pre.num_data_symbols, pre.bwt_ext, pre.base_lite) = (s1, s2, guard, l1_mod, symbols, extended, is_lite(s1));
            if is_lite(s1) {
                post.plps[0].fec = 0;
                post.plps[0].cod = 6;
            }
            fill_sizes(&mut pre, &post);
            let fs = FS_8MHZ;
            let n = fft_size(s1, s2).unwrap();
            let frame = (2048 + (np2_of(n) + symbols as usize) * (n + guard_len(n, guard))) as f64 / fs;
            let x = channel(&synth_frames(&pre, &post, 0.4 * frame, 2.6 * frame, fs, 30 + i as u64), fs, cfo, ppm, snr, echo, i as u64);
            let r = report(&x, fs, 0.0).unwrap_or_else(|| panic!("case {i}: no P1"));
            assert_eq!(r.preamble.as_deref(), Some(if is_lite(s1) { "T2-Lite MISO" } else { "T2-MISO" }), "case {i}");
            let l1 = r.l1.as_ref().unwrap_or_else(|| panic!("case {i}: no L1 in {r:?}"));
            assert_eq!((l1.cell_id, l1.network_id, l1.t2_system_id), (pre.cell_id, pre.network_id, pre.t2_system_id), "case {i}");
            assert_eq!((l1.extended, l1.guard, l1.data_symbols), (extended, GUARDS[guard as usize].2, symbols), "case {i}");
            assert!(l1.post && l1.plps.len() == 1, "case {i}: L1-post");
            assert!(l1.mer_db > snr - 4.0, "case {i}: MER {} at {snr} dB", l1.mer_db);
            // the PLPs of MISO frames are not decoded
            assert!(r.data.is_none(), "case {i}");
        }
    }

    #[test]
    fn alamouti_pairs_come_back() {
        let (a, b) = (Complex32::new(0.7, -0.3), Complex32::new(-0.2, 0.9));
        let two = alamouti_two(&[a, b]);
        let (h, g) = ((Complex32::new(0.9, 0.2), Complex32::new(-0.3, 0.5)), (Complex32::new(0.8, 0.3), Complex32::new(-0.2, 0.6)));
        let yp = h.0 * a + h.1 * two[0];
        let yq = g.0 * b + g.1 * two[1];
        let [(x, wx), (y, wy)] = alamouti(yp, yq, h, g, 0.01);
        assert!((x - a).norm() < 1e-5 && (y - b).norm() < 1e-5, "{x} {y}");
        assert!(wx > 50.0 && wy > 50.0);
    }

    #[test]
    fn bitrate_follows_from_the_blocks() {
        let (pre, post) = example_l1(578_000_000);
        let l1 = describe_l1(&pre, Some(&post), FS_8MHZ, 20.0);
        // 188 blocks of 43 040 - 80 bits a frame of 2048 + 60 · (32 768 + 2048) samples
        let want = 188.0 * 42_960.0 / ((2048.0 + 60.0 * 34_816.0) / FS_8MHZ) / 1e6;
        assert!((l1.plps[0].bitrate_mbps.unwrap() as f64 - want).abs() < 0.01, "{:?} vs {want}", l1.plps[0].bitrate_mbps);
        assert_eq!(l1.plps[0].modulation, Some("256-QAM"));
        assert_eq!(l1.plps[0].code_rate, Some("2/3"));
        assert_eq!(l1.pilots, "PP4");
    }

    #[test]
    fn plain_ofdm_noise_has_no_p1() {
        let x = cs8_to_complex(&synth_capture(0, 0, FS_8MHZ, 1e9, 0.0, 0.0, 0.01, 0.2, 7));
        // the frame is longer than the capture and t0 skips the first P1: noise only
        assert!(report(&x, FS_8MHZ, 0.0).is_none());
    }

    #[test]
    fn a_repetition_without_s1_and_s2_is_no_p1() {
        // noise that repeats itself just as a P1 does, over weaker noise; the same with a P1's carriers is one
        let noise = |n: usize, seed: u64| cs8_to_complex(&synth_capture(0, 0, FS_8MHZ, 1e9, 0.0, 0.0, 0.01, n as f64 / FS_8MHZ, seed));
        for seed in 1..=20 {
            let mut x = noise(60_000, seed);
            let a = noise(NA, 100 + seed);
            let shift = |t: usize| Complex32::from_polar(1.0, 2.0 * std::f32::consts::PI * (t % NA) as f32 / NA as f32);
            for (t, v) in x[20_000..20_000 + LEN].iter_mut().enumerate() {
                *v = *v * 0.1 + if t < NC { a[t] * shift(t) } else if t < NC + NA { a[t - NC] } else { a[t - NA] * shift(t) };
            }
            assert!(find_p1(&x, FS_8MHZ).is_empty(), "seed {seed}");
            let level = (a.iter().map(|v| v.norm_sqr()).sum::<f32>() / NA as f32).sqrt();
            let p = p1_symbol(0, 10);
            let own = (p.iter().map(|v| v.norm_sqr()).sum::<f32>() / LEN as f32).sqrt();
            for (v, c) in x[20_000..].iter_mut().zip(&p) {
                *v = c * (level / own);
            }
            assert_eq!(find_p1(&x, FS_8MHZ).len(), 1, "seed {seed}");
        }
    }
}
