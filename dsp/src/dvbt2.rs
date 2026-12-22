//! DVB-T2 confirmed by its P1 symbol (ETSI EN 302 755 V1.4.1, clause 9.8): a 1K OFDM symbol "A" with
//! frequency-shifted copies of its first 542 and last 482 samples before and after it (C-A-B). Nothing else on air
//! has that structure, so finding it is the confirmation; its 384 carriers then carry S1 (SISO/MISO, T2-Lite) and
//! S2 (FFT size, guard interval group, mixed bit) as DBPSK, scrambled with a PRBS (1 + X^14 + X^15).
//!
//! Works at the elementary rate of the channel: 64/7 MS/s for 8 MHz channels (T = 7/64 µs), 8 MS/s for 7 MHz.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::fm::Mixer;

/// Elementary rate of an 8 MHz channel (T = 7/64 µs).
pub const FS_8MHZ: f64 = 64e6 / 7.0;
/// Elementary rate of a 7 MHz channel (T = 1/8 µs).
pub const FS_7MHZ: f64 = 8e6;

const NA: usize = 1024;
const NC: usize = 542;
const NB: usize = 482;
const LEN: usize = NC + NA + NB;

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
        (4, _) => ("16K", "1/32, 1/16, 1/8, 1/4"),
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
        return None;
    }
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(NA);
    let scr = scrambler();
    let s1_bits: Vec<Vec<u8>> = S1.iter().map(|h| hex_bits(h)).collect();
    let s2_bits: Vec<Vec<u8>> = S2.iter().map(|h| hex_bits(h)).collect();
    let mut p1s = Vec::new();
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
        p1s.push(P1 { at_us: at as f64 / fs * 1e6, s1, s2, quality: (c_s1 + c_s2) / norm, freq_offset_hz: frac + shift as f64 * fs / NA as f64 });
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
    let (preamble, fft_size, guards) = describe(s1, s2);
    let gaps: Vec<f64> = p1s.windows(2).map(|w| w[1].at_us - w[0].at_us).collect();
    let frame_ms = (!gaps.is_empty()).then(|| {
        let mut g = gaps.clone();
        g.sort_by(f64::total_cmp);
        (g[g.len() / 2] / 1e3) as f32
    });
    Some(Report { p1: p1s, preamble, fft: fft_size, guards, mixed: s2 & 1 == 1, frame_ms, bandwidth_mhz, seconds: (iq.len() as f64 / fs) as f32 })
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
        // T2-SISO, 32K with 1/128..19/128 (S2 = 111x), mixed bit 0: as Polish multiplexes broadcast
        let x = cs8_to_complex(&synth_capture(0, 0b1110, FS_8MHZ, 210.0, 0.0, 27_000.0, 0.05, 0.5, 1));
        let r = report(&x, FS_8MHZ, 0.0).expect("P1");
        assert_eq!(r.p1.len(), 2, "{r:?}");
        assert_eq!(r.preamble.as_deref(), Some("T2-SISO"));
        assert_eq!(r.fft.as_deref(), Some("32K"));
        assert!(!r.mixed);
        assert!((r.frame_ms.unwrap() - 210.0).abs() < 0.1, "{:?}", r.frame_ms);
        assert!((r.p1[0].freq_offset_hz - 27_000.0).abs() < 300.0, "{}", r.p1[0].freq_offset_hz);
        assert!(r.p1.iter().all(|p| p.quality > 0.8), "{r:?}");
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
    fn plain_ofdm_noise_has_no_p1() {
        let x = cs8_to_complex(&synth_capture(0, 0, FS_8MHZ, 1e9, 0.0, 0.0, 0.01, 0.2, 7));
        // the frame is longer than the capture and t0 skips the first P1: noise only
        assert!(report(&x, FS_8MHZ, 0.0).is_none());
    }
}
