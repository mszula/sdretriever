//! 5G NR cells from what every cell broadcasts: the synchronisation block (PSS, SSS and the MIB on the PBCH) and
//! SIB1 (operators, tracking area, cell identity). A block sits anywhere in its carrier on a raster of its own, so
//! the search goes over that raster in the spectrum of the whole capture; the MIB then says where the control
//! channel for system information is (CORESET 0), a DCI found there where SIB1 is, and its CRC decides.
//! TS 38.211 (physical channels), 38.212 (coding), 38.213 §4.1 and §13 (where to look), 38.214 §5.1 (SIB1's
//! blocks), 38.104 §5.4.3 (raster), 38.331 (the messages). Below 7 GHz, normal cyclic prefix.

use std::f64::consts::PI;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::ldpc::Ldpc;
use crate::lte_cell::{Plmn, gold};
use crate::polar::Polar;
use crate::turbo::{crc, crc16, value_of};

/// Points per symbol of the synchronisation block (240 subcarriers) and its cyclic prefix; a block never touches
/// the longer prefix every half a millisecond.
const N: usize = 256;
const CP: usize = 18;
const SI_RNTI: u32 = 0xFFFF;
/// Crystal error searched, both ways.
const PPM: f64 = 12e-6;

fn crc24c(bits: &[u8]) -> u32 {
    crc(bits, 0xB2_B117, 24)
}

/// Downlink bands below 7.2 GHz with their block's subcarrier spacing (38.104 tables 5.2-1 and 5.4.3.3-1), MHz.
#[rustfmt::skip]
const BANDS: [(&str, f64, f64, &[u8]); 41] = [
    ("n105", 612.0, 652.0, &[15]), ("n71", 617.0, 652.0, &[15]), ("n29", 717.0, 728.0, &[15]), ("n85", 728.0, 746.0, &[15]),
    ("n12", 729.0, 746.0, &[15]), ("n67", 738.0, 758.0, &[15]), ("n13", 746.0, 756.0, &[15]), ("n14", 758.0, 768.0, &[15]),
    ("n28", 758.0, 803.0, &[15]), ("n20", 791.0, 821.0, &[15]), ("n26", 859.0, 894.0, &[15]), ("n18", 860.0, 875.0, &[15]),
    ("n5", 869.0, 894.0, &[15, 30]), ("n100", 919.4, 925.0, &[15]), ("n8", 925.0, 960.0, &[15]), ("n51", 1427.0, 1432.0, &[15]),
    ("n50", 1432.0, 1517.0, &[15]), ("n74", 1475.0, 1518.0, &[15]), ("n3", 1805.0, 1880.0, &[15]), ("n39", 1880.0, 1920.0, &[15, 30]),
    ("n101", 1900.0, 1910.0, &[15, 30]), ("n2", 1930.0, 1990.0, &[15]), ("n25", 1930.0, 1995.0, &[15]), ("n70", 1995.0, 2020.0, &[15]),
    ("n34", 2010.0, 2025.0, &[15, 30]), ("n1", 2110.0, 2170.0, &[15]), ("n66", 2110.0, 2200.0, &[15, 30]), ("n65", 2110.0, 2200.0, &[15]),
    ("n40", 2300.0, 2400.0, &[15, 30]), ("n30", 2350.0, 2360.0, &[15]), ("n53", 2483.5, 2495.0, &[15]), ("n41", 2496.0, 2690.0, &[15, 30]),
    ("n38", 2570.0, 2620.0, &[15, 30]), ("n7", 2620.0, 2690.0, &[15]), ("n77", 3300.0, 4200.0, &[30]), ("n78", 3300.0, 3800.0, &[30]),
    ("n48", 3550.0, 3700.0, &[30]), ("n79", 4400.0, 5000.0, &[30]), ("n46", 5150.0, 5925.0, &[30]), ("n96", 5925.0, 7125.0, &[30]),
    ("n104", 6425.0, 7125.0, &[30]),
];

/// Bands a block at `hz` with this spacing can belong to.
pub fn bands(hz: f64, scs_khz: u8) -> Vec<&'static str> {
    let mhz = hz / 1e6;
    BANDS.iter().filter(|b| b.3.contains(&scs_khz) && (b.1..=b.2).contains(&mhz)).map(|b| b.0).collect()
}

/// NR-ARFCN of a frequency below 24.25 GHz.
pub fn arfcn(hz: f64) -> u32 {
    if hz < 3e9 { (hz / 5e3).round() as u32 } else { 600_000 + ((hz - 3e9) / 15e3).round() as u32 }
}

/// The synchronisation raster between two frequencies: (GSCN, Hz).
fn raster(lo: f64, hi: f64) -> Vec<(u32, f64)> {
    let mut out = Vec::new();
    for n in (lo / 1.2e6).floor().max(1.0) as u32..=((hi.min(3e9) / 1.2e6).ceil().max(0.0) as u32).min(2499) {
        for m in [1u32, 3, 5] {
            out.push((3 * n + m / 2 - 1, n as f64 * 1.2e6 + m as f64 * 50e3));
        }
    }
    if hi >= 3e9 {
        for n in ((lo.max(3e9) - 3e9) / 1.44e6).floor() as u32..=((hi - 3e9) / 1.44e6).ceil() as u32 {
            out.push((7499 + n, 3e9 + n as f64 * 1.44e6));
        }
    }
    out.retain(|&(_, f)| (lo..=hi).contains(&f));
    out
}

/// First symbol of block `i` within its half-frame (38.213 §4.1): case A for 15 kHz, C for 30 kHz, B in the two
/// bands that use it.
fn first_symbol(i: usize, scs: f64, hz: f64) -> usize {
    let mhz = hz / 1e6;
    if scs > 20e3 && ((869.0..=894.0).contains(&mhz) || (2110.0..=2200.0).contains(&mhz)) {
        return 28 * (i / 4) + [4, 8, 16, 20][i % 4];
    }
    14 * (i / 2) + [2, 8][i % 2]
}

/// When symbol `l` starts (with its cyclic prefix), seconds from a half-frame's or slot's start.
fn symbol_time(l: usize, scs: f64) -> f64 {
    let half_ms = if scs > 20e3 { 14 } else { 7 };
    l as f64 * (2048.0 + 144.0) / 2048.0 / scs + l.div_ceil(half_ms) as f64 * 16.0 / 30.72e6
}

// ---------- the capture's spectrum ----------

/// The whole capture transformed once: any channel at any rate is then a slice of it, exactly resampled.
struct Spectrum {
    x: Vec<Complex32>,
    fs: f64,
    planner: FftPlanner<f32>,
}

/// The largest 2^a·3^b·5^c up to `n`: lengths the FFT is quick at.
fn smooth(n: usize) -> usize {
    let mut best = 1;
    let mut a = 1;
    while a <= n {
        let mut b = a;
        while b <= n {
            let mut c = b;
            while c <= n {
                best = best.max(c);
                c *= 2;
            }
            b *= 3;
        }
        a *= 5;
    }
    best
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

impl Spectrum {
    /// None when `fs` has no reasonable ratio to 1.92 MS/s or the capture is too short.
    fn new(iq: &[Complex32], fs: f64) -> Option<Self> {
        let rate = fs.round() as usize;
        let unit = rate / gcd(rate, 1_920_000);
        if unit > 5000 || iq.len() < unit {
            return None;
        }
        let mut x = iq[..unit * smooth(iq.len() / unit)].to_vec();
        let mut planner = FftPlanner::new();
        planner.plan_fft_forward(x.len()).process(&mut x);
        Some(Self { x, fs, planner })
    }

    /// Spectrum of the channel `rate` wide around `offset_hz`, zeros where it leaves the capture.
    fn slice(&self, offset_hz: f64, rate: f64) -> Vec<Complex32> {
        let n = self.x.len() as i64;
        let m = (n as f64 * rate / self.fs).round() as i64;
        let k0 = (offset_hz / self.fs * n as f64).round() as i64;
        (0..m)
            .map(|k| {
                let j = k0 + if k < (m + 1) / 2 { k } else { k - m };
                if (-n / 2..(n + 1) / 2).contains(&j) { self.x[j.rem_euclid(n) as usize] } else { Complex32::default() }
            })
            .collect()
    }

    fn inverse(&mut self, x: &mut [Complex32]) {
        self.planner.plan_fft_inverse(x.len()).process(x);
        let k = 1.0 / self.x.len() as f32;
        x.iter_mut().for_each(|v| *v *= k);
    }

    /// The channel around `offset_hz` at `rate` samples a second.
    fn band(&mut self, offset_hz: f64, rate: f64) -> Vec<Complex32> {
        let mut y = self.slice(offset_hz, rate);
        self.inverse(&mut y);
        y
    }
}

// ---------- synchronisation signals ----------

fn pss(n2: u8) -> [f32; 127] {
    let mut x = [0u8; 127];
    for (i, b) in [0, 1, 1, 0, 1, 1, 1].into_iter().enumerate() {
        x[i] = b;
    }
    for i in 0..120 {
        x[i + 7] = x[i + 4] ^ x[i];
    }
    std::array::from_fn(|n| 1.0 - 2.0 * x[(n + 43 * n2 as usize) % 127] as f32)
}

fn sss(pci: u16) -> [f32; 127] {
    let (mut x0, mut x1) = ([0u8; 127], [0u8; 127]);
    (x0[0], x1[0]) = (1, 1);
    for i in 0..120 {
        x0[i + 7] = x0[i + 4] ^ x0[i];
        x1[i + 7] = x1[i + 1] ^ x1[i];
    }
    let (n1, n2) = (pci as usize / 3, pci as usize % 3);
    let (m0, m1) = (15 * (n1 / 112) + 5 * n2, n1 % 112);
    std::array::from_fn(|n| (1.0 - 2.0 * x0[(n + m0) % 127] as f32) * (1.0 - 2.0 * x1[(n + m1) % 127] as f32))
}

/// The PSS as `n` samples of unit energy.
fn pss_time(n2: u8, n: usize, planner: &mut FftPlanner<f32>) -> Vec<Complex32> {
    let mut x = vec![Complex32::default(); n];
    for (i, v) in pss(n2).into_iter().enumerate() {
        x[(56 + i + n - 120) % n] = Complex32::new(v, 0.0);
    }
    planner.plan_fft_inverse(n).process(&mut x);
    let k = 1.0 / (127.0 * n as f32).sqrt();
    x.iter().map(|v| v * k).collect()
}

/// Energy in the `n` samples from every start, not less than a twentieth of the mean: silence would match anything.
fn energies(y: &[Complex32], n: usize) -> Vec<f32> {
    if y.len() < n {
        return Vec::new();
    }
    let floor = y.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / y.len() as f64 * n as f64 / 20.0 + 1e-30;
    let mut e: f64 = y[..n].iter().map(|v| v.norm_sqr() as f64).sum();
    (0..=y.len() - n)
        .map(|i| {
            let now = e.max(floor) as f32;
            if i + n < y.len() {
                e += y[i + n].norm_sqr() as f64 - y[i].norm_sqr() as f64;
            }
            now
        })
        .collect()
}

/// For every start, how much of the energy in a symbol's length is the PSS (0‥1), for each of the three.
fn match_pss(y: &[Complex32], planner: &mut FftPlanner<f32>) -> [Vec<f32>; 3] {
    let m = y.len();
    let energy = energies(y, N);
    let mut f = y.to_vec();
    planner.plan_fft_forward(m).process(&mut f);
    std::array::from_fn(|n2| {
        let mut t = pss_time(n2 as u8, N, planner);
        t.resize(m, Complex32::default());
        planner.plan_fft_forward(m).process(&mut t);
        for (t, f) in t.iter_mut().zip(&f) {
            *t = f * t.conj() / m as f32;
        }
        planner.plan_fft_inverse(m).process(&mut t);
        t.iter().zip(&energy).map(|(c, e)| c.norm_sqr() / e).collect()
    })
}

struct Hit {
    score: f32,
    /// Raster frequency from the capture's centre.
    offset: f64,
    gscn: u32,
    scs: f64,
    cfo: f64,
}

/// Raster points between two offsets where a PSS stands out, best first. One block period of 20 ms is searched:
/// a phone counts on no longer one when it looks for its first cell.
fn search(iq: &[Complex32], fs: f64, center_hz: f64, lo: f64, hi: f64) -> Vec<Hit> {
    const SCORE: f32 = 0.22;
    /// Correlation in pieces that stay in the processor's cache; each gives K − 127 positions.
    const K: usize = 1024;
    const HOP: usize = K - 127;
    let Some(mut sp) = Spectrum::new(&iq[..iq.len().min((0.0215 * fs) as usize)], fs) else { return Vec::new() };
    let (fwd, inv) = (sp.planner.plan_fft_forward(K), sp.planner.plan_fft_inverse(K));
    let mut hits: Vec<Hit> = Vec::new();
    for khz in [15u8, 30] {
        let scs = khz as f64 * 1e3;
        let half = 120.0 * scs;
        // the PSS itself has to be in the capture, the rest of the block only in the carrier
        let lim = fs / 2.0 - 64.0 * scs;
        let mut points = raster(center_hz + (lo + half - 200e3).max(-lim), center_hz + (hi - half + 200e3).min(lim));
        points.retain(|p| !bands(p.1, khz).is_empty());
        let Some(top) = points.last().map(|p| p.1) else { continue };
        // the correlation loses under 2 dB a third of a subcarrier off
        let steps = ((top * PPM / scs - 0.35) / 0.7).ceil().max(0.0) as i32;
        let templates: Vec<(f64, Vec<Complex32>)> = (-steps..=steps)
            .flat_map(|k| (0..3).map(move |n2| (0.7 * k as f64, n2)))
            .map(|(off, n2)| {
                let mut t = pss_time(n2, 128, &mut sp.planner);
                for (i, v) in t.iter_mut().enumerate() {
                    *v *= Complex32::from_polar(1.0 / K as f32, (2.0 * PI * off * i as f64 / 128.0) as f32);
                }
                t.resize(K, Complex32::default());
                fwd.process(&mut t);
                (off * scs, t.iter().map(|v| v.conj()).collect())
            })
            .collect();
        let mut scratch = vec![Complex32::default(); inv.get_inplace_scratch_len().max(fwd.get_inplace_scratch_len())];
        let mut part = vec![Complex32::default(); K];
        for (gscn, f) in points {
            let y = sp.band(f - center_hz, 128.0 * scs);
            let energy = energies(&y, 128);
            let mut best = (0f32, 0f64);
            for from in (0..energy.len()).step_by(HOP) {
                let mut piece = vec![Complex32::default(); K];
                let n = K.min(y.len() - from);
                piece[..n].copy_from_slice(&y[from..from + n]);
                fwd.process_with_scratch(&mut piece, &mut scratch);
                for (cfo, t) in &templates {
                    for ((p, a), b) in part.iter_mut().zip(&piece).zip(t) {
                        *p = a * b;
                    }
                    inv.process_with_scratch(&mut part, &mut scratch);
                    for (c, e) in part[..HOP].iter().zip(&energy[from..]) {
                        let score = c.norm_sqr() / e;
                        if score > best.0 {
                            best = (score, *cfo);
                        }
                    }
                }
            }
            if best.0 > SCORE {
                hits.push(Hit { score: best.0, offset: f - center_hz, gscn, scs, cfo: best.1 });
            }
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    // the same block also shows at neighbouring points of the raster
    let mut out: Vec<Hit> = Vec::new();
    for h in hits {
        if out.iter().all(|o| (o.offset - h.offset).abs() > 60.0 * (o.scs + h.scs)) {
            out.push(h);
        }
    }
    out
}

/// One synchronisation block found in a channel at 256 samples a symbol.
#[derive(Clone, Copy, Debug)]
struct Block {
    /// Where the PSS starts, after its cyclic prefix.
    at: usize,
    pci: u16,
    /// Share of the energy that is PSS, and of the next symbol but one that is SSS.
    score: f32,
}

/// 240 subcarriers of the symbol whose prefix ends at `at`.
fn block_symbol(y: &[Complex32], at: usize, planner: &mut FftPlanner<f32>) -> Vec<Complex32> {
    const BACK: usize = 6;
    let mut b = y[at - BACK..at - BACK + N].to_vec();
    planner.plan_fft_forward(N).process(&mut b);
    (0..240)
        .map(|k| {
            let bin = (k + N - 120) % N;
            b[bin] * Complex32::from_polar(1.0 / (N as f32).sqrt(), (2.0 * PI * (k as f64 - 120.0) * BACK as f64 / N as f64) as f32)
        })
        .collect()
}

/// Running mean over ±`r`.
fn smoothed(x: &[Complex32], r: usize) -> Vec<Complex32> {
    (0..x.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(r), (i + r + 1).min(x.len()));
            x[a..b].iter().sum::<Complex32>() / (b - a) as f32
        })
        .collect()
}

/// The blocks in a channel: PSS peaks whose SSS names a cell.
fn blocks(y: &[Complex32], planner: &mut FftPlanner<f32>) -> Vec<Block> {
    const LEN: usize = 4 * (N + CP);
    let matches = match_pss(y, planner);
    let last = y.len().saturating_sub(LEN);
    let top = matches.iter().flat_map(|m| &m[..last.min(m.len())]).cloned().fold(0.0, f32::max);
    let thr = (0.3 * top).max(0.15);
    let mut peaks: Vec<(f32, usize, u8)> = Vec::new();
    for (n2, m) in matches.iter().enumerate() {
        for i in CP..last {
            if m[i] > thr && m[i] >= m[i - 1] && m[i] >= m[i + 1] {
                peaks.push((m[i], i, n2 as u8));
            }
        }
    }
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<(f32, usize, u8)> = Vec::new();
    for p in peaks {
        if kept.iter().all(|k| k.2 != p.2 || k.1.abs_diff(p.1) > N + CP) && kept.len() < 32 {
            kept.push(p);
        }
    }
    let all: Vec<[f32; 127]> = (0..1008).map(sss).collect();
    let mut out = Vec::new();
    for (score, at, n2) in kept {
        let (a, b) = (block_symbol(y, at, planner), block_symbol(y, at + 2 * (N + CP), planner));
        let p = pss(n2);
        let h: Vec<Complex32> = (0..127).map(|i| a[56 + i] * p[i]).collect();
        let h = smoothed(&h, 4);
        let z: Vec<Complex32> = (0..127).map(|i| b[56 + i] * h[i].conj()).collect();
        let e: f32 = 127.0 * z.iter().map(|v| v.norm_sqr()).sum::<f32>() + 1e-30;
        // the phase between the two symbols depends on the carrier and what's left of the frequency error
        let fit = |pci: u16| z.iter().zip(&all[pci as usize]).map(|(z, d)| z * d).sum::<Complex32>().norm_sqr() / e;
        let (best, pci) = (0..336).map(|n1| 3 * n1 + n2 as u16).map(|pci| (fit(pci), pci)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        if best > 0.25 {
            out.push(Block { at, pci, score: score.min(best) });
        }
    }
    out
}

/// Frequency error from the cyclic prefixes of the blocks' four symbols.
fn cfo_of(y: &[Complex32], blocks: &[Block], scs: f64) -> f64 {
    let mut acc = Complex32::default();
    for b in blocks {
        for l in 0..4 {
            let p = b.at - CP + l * (N + CP);
            for i in p + 3..p + CP {
                acc += y[i + N] * y[i].conj();
            }
        }
    }
    acc.arg() as f64 / (2.0 * PI) * scs
}

// ---------- the broadcast channel ----------

/// Values of a QPSK reference signal: r(m) from bits 2m and 2m+1 of the scrambling sequence.
fn reference(c_init: u32, from: usize, len: usize) -> Vec<Complex32> {
    let c = gold(c_init, 2 * (from + len));
    let a = std::f32::consts::FRAC_1_SQRT_2;
    (from..from + len).map(|m| Complex32::new(a * (1.0 - 2.0 * c[2 * m] as f32), a * (1.0 - 2.0 * c[2 * m + 1] as f32))).collect()
}

/// (symbol, subcarrier) of the PBCH's data and of its reference signal, in the order they are filled.
fn pbch_res(pci: u16) -> (Vec<(usize, usize)>, Vec<(usize, usize)>) {
    let v = pci as usize % 4;
    (1..4).flat_map(|l| (0..240).map(move |k| (l, k))).filter(|&(l, k)| l != 2 || !(48..192).contains(&k)).partition(|&(_, k)| k % 4 != v)
}

fn pbch_reference(pci: u16, i_bar: usize) -> Vec<Complex32> {
    let (i, id) = (i_bar as u32 + 1, pci as u32);
    reference((i * (id / 4 + 1) << 11) + (i << 6) + id % 4, 0, 144)
}

/// The channel at `k` from pilots within ±`reach` subcarriers: a straight line through them.
fn channel(pilots: &[(usize, Complex32)], k: usize, reach: usize) -> Complex32 {
    let (mut n, mut sx, mut sxx) = (0f32, 0f32, 0f32);
    let (mut sy, mut sxy) = (Complex32::default(), Complex32::default());
    for &(p, h) in pilots.iter().filter(|p| p.0.abs_diff(k) <= reach) {
        let x = p as f32 - k as f32;
        n += 1.0;
        sx += x;
        sxx += x * x;
        sy += h;
        sxy += h * x;
    }
    let det = n * sxx - sx * sx;
    if det.abs() < 1e-3 { sy / n.max(1.0) } else { (sy * sxx - sxy * sx) / det }
}

fn llr(z: Complex32, out: &mut Vec<f32>) {
    out.push(z.re);
    out.push(z.im);
}

fn descramble(llr: &mut [f32], c: &[u8]) {
    for (v, &b) in llr.iter_mut().zip(c) {
        if b == 1 {
            *v = -*v;
        }
    }
}

/// PBCH payload interleaver (38.212 Table 7.1.1-1).
const G: [usize; 32] = [16, 23, 18, 17, 8, 30, 10, 6, 24, 7, 0, 5, 3, 2, 1, 4, 9, 11, 12, 13, 14, 15, 19, 20, 21, 22, 25, 26, 27, 28, 29, 31];

/// Where each of the 32 payload bits goes: the frame number first, then the half-frame bit, the block index and the
/// rest (§7.1.1).
fn payload_order() -> [usize; 32] {
    let (mut sfn, mut ssb, mut other) = (0, 11, 14);
    std::array::from_fn(|i| {
        let j = match i {
            1..=6 | 24..=27 => &mut sfn,
            28 => return G[10],
            29..=31 => &mut ssb,
            _ => &mut other,
        };
        *j += 1;
        G[*j - 1]
    })
}

/// The scrambling of the payload (§7.1.2, up to eight blocks): the half-frame bit and the bits that select the
/// sequence stay plain.
fn scramble_payload(a: &mut [u8], pci: u16) {
    const PLAIN: [usize; 3] = [G[7], G[8], G[10]];
    let v = 2 * a[G[7]] as usize + a[G[8]] as usize;
    let c = gold(pci as u32, 4 * 29);
    for (j, i) in (0..32).filter(|i| !PLAIN.contains(i)).enumerate() {
        a[i] ^= c[29 * v + j];
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Mib {
    pub sfn: u16,
    /// Subcarrier spacing of SIB1 and the messages that follow, kHz.
    pub scs_khz: u8,
    /// Offset of the block from the carrier's grid, in 15 kHz steps; 24 and more says that there is no SIB1 here.
    pub k_ssb: u8,
    pub dmrs_pos: u8,
    /// Row of the CORESET 0 table and of the search space table.
    pub coreset0: u8,
    pub search0: u8,
    pub barred: bool,
    pub half_frame: u8,
}

fn parse_mib(a: &[u8]) -> Option<Mib> {
    let order = payload_order();
    let b: Vec<u8> = order.iter().map(|&i| a[i]).collect();
    if b[0] != 0 {
        return None; // messageClassExtension
    }
    Some(Mib {
        sfn: ((value_of(&b[1..7]) << 4) | value_of(&b[24..28])) as u16,
        scs_khz: if b[7] == 1 { 30 } else { 15 },
        k_ssb: (b[29] << 4) | value_of(&b[8..12]) as u8,
        dmrs_pos: 2 + b[12],
        coreset0: value_of(&b[13..17]) as u8,
        search0: value_of(&b[17..21]) as u8,
        barred: b[21] == 0,
        half_frame: b[28],
    })
}

/// The MIB of one block, the block's index in its half-frame, and the broadcast channel's symbols, equalised.
fn read_mib(y: &[Complex32], b: &Block, hz: f64, planner: &mut FftPlanner<f32>) -> Option<(Mib, usize, Vec<Complex32>)> {
    let grid: Vec<Vec<Complex32>> = (0..4).map(|l| block_symbol(y, b.at + l * (N + CP), planner)).collect();
    let (data, pilots) = pbch_res(b.pci);
    // the reference signal says which block it is (and, with four, which half-frame)
    let at = |r: &[Complex32]| -> Vec<Complex32> { pilots.iter().zip(r).map(|(&(l, k), r)| grid[l][k] * r.conj()).collect() };
    let (i_bar, h) = (0..8)
        .map(|i| (i, at(&pbch_reference(b.pci, i))))
        .max_by(|a, b| {
            let fit = |h: &[Complex32]| h.chunks(12).map(|c| c.iter().sum::<Complex32>().norm_sqr()).sum::<f32>();
            fit(&a.1).total_cmp(&fit(&b.1))
        })?;
    let mut soft = Vec::with_capacity(864);
    let mut points = Vec::with_capacity(432);
    for l in 1..4 {
        let known: Vec<(usize, Complex32)> = pilots.iter().zip(&h).filter(|(p, _)| p.0 == l).map(|(p, h)| (p.1, *h)).collect();
        for &(_, k) in data.iter().filter(|d| d.0 == l) {
            let hk = channel(&known, k, 18);
            llr(grid[l][k] * hk.conj(), &mut soft);
            points.push(grid[l][k] * hk.conj() / hk.norm_sqr().max(1e-12));
        }
    }
    // a half-frame has up to eight blocks above 3 GHz; below, up to four, and then the signal also tells the
    // half-frames apart. Which applies there depends on the band and the release: the CRC knows
    let code = Polar::new(56, 864);
    let mut tried = vec![i_bar];
    if i_bar > 3 && hz < 3e9 {
        tried.push(i_bar - 4);
    }
    tried.into_iter().find_map(|v| {
        let mut soft = soft.clone();
        descramble(&mut soft, &gold(b.pci as u32, 864 * (v + 1))[864 * v..]);
        let mut a = code.decode(&soft, 8, |c| crc24c(c) == 0)?;
        a.truncate(32);
        scramble_payload(&mut a, b.pci);
        Some((parse_mib(&a)?, v, points.clone()))
    })
}

// ---------- system information ----------

/// CORESET 0: resource blocks, symbols and the offset from the block, in resource blocks of its own spacing
/// (38.213 tables 13-1 to 13-6; the 40 MHz ones are for band n79).
fn coreset0(ssb_khz: u8, khz: u8, wide: bool, row: usize) -> Option<(usize, usize, usize)> {
    const T1: [(u8, u8, u8); 15] = [(24, 2, 0), (24, 2, 2), (24, 2, 4), (24, 3, 0), (24, 3, 2), (24, 3, 4), (48, 1, 12), (48, 1, 16), (48, 2, 12), (48, 2, 16), (48, 3, 12), (48, 3, 16), (96, 1, 38), (96, 2, 38), (96, 3, 38)];
    const T2: [(u8, u8, u8); 14] = [(24, 2, 5), (24, 2, 6), (24, 2, 7), (24, 2, 8), (24, 3, 5), (24, 3, 6), (24, 3, 7), (24, 3, 8), (48, 1, 18), (48, 1, 20), (48, 2, 18), (48, 2, 20), (48, 3, 18), (48, 3, 20)];
    const T3: [(u8, u8, u8); 9] = [(48, 1, 2), (48, 1, 6), (48, 2, 2), (48, 2, 6), (48, 3, 2), (48, 3, 6), (96, 1, 28), (96, 2, 28), (96, 3, 28)];
    const T4: [(u8, u8, u8); 16] = [(24, 2, 0), (24, 2, 1), (24, 2, 2), (24, 2, 3), (24, 2, 4), (24, 3, 0), (24, 3, 1), (24, 3, 2), (24, 3, 3), (24, 3, 4), (48, 1, 12), (48, 1, 14), (48, 1, 16), (48, 2, 12), (48, 2, 14), (48, 2, 16)];
    const T5: [(u8, u8, u8); 9] = [(48, 1, 4), (48, 2, 4), (48, 3, 4), (96, 1, 0), (96, 1, 56), (96, 2, 0), (96, 2, 56), (96, 3, 0), (96, 3, 56)];
    const T6: [(u8, u8, u8); 10] = [(24, 2, 0), (24, 2, 4), (24, 3, 0), (24, 3, 4), (48, 1, 0), (48, 1, 28), (48, 2, 0), (48, 2, 28), (48, 3, 0), (48, 3, 28)];
    let table: &[(u8, u8, u8)] = match (ssb_khz, khz, wide) {
        (15, 15, _) => &T1,
        (15, _, _) => &T2,
        (_, 15, false) => &T3,
        (_, _, false) => &T4,
        (_, 15, true) => &T5,
        (_, _, true) => &T6,
    };
    table.get(row).map(|&(a, b, c)| (a as usize, b as usize, c as usize))
}

/// Where its search space is: O, M and the first symbol for block `i` (Table 13-11).
fn search0(row: usize, i: usize, symbols: usize) -> (usize, f64, usize) {
    let odd = if i % 2 == 1 { symbols } else { 0 };
    [(0, 1.0, 0), (0, 0.5, odd), (2, 1.0, 0), (2, 0.5, odd), (5, 1.0, 0), (5, 0.5, odd), (7, 1.0, 0), (7, 0.5, odd), (0, 2.0, 0), (5, 2.0, 0), (0, 1.0, 1), (0, 1.0, 2), (2, 1.0, 1), (2, 1.0, 2), (5, 1.0, 1), (5, 1.0, 2)][row]
}

/// The bandwidth of CORESET 0, on a grid of its own.
#[derive(Clone, Copy)]
struct Part {
    n_rb: usize,
    scs: f64,
    /// FFT points.
    n: usize,
    /// True frequency of its middle: the transmitter starts every symbol with the phase its carrier has then.
    hz: f64,
}

impl Part {
    fn new(n_rb: usize, scs: f64, hz: f64) -> Self {
        let n = [512, 1024, 1536][(n_rb / 24).ilog2() as usize];
        Self { n_rb, scs, n, hz }
    }
    fn rate(&self) -> f64 {
        self.n as f64 * self.scs
    }
    /// Length of symbol `l`'s cyclic prefix.
    fn cp(&self, l: usize) -> usize {
        let long = if self.scs > 20e3 { l % 14 == 0 } else { l % 7 == 0 };
        144 * self.n / 2048 + if long { if self.scs > 20e3 { self.n / 64 } else { self.n / 128 } } else { 0 }
    }
    /// Phase the carrier has turned since the slot's start when symbol `l` begins after its prefix.
    fn phase(&self, l: usize) -> f64 {
        let t = symbol_time(l, self.scs) + self.cp(l) as f64 / self.rate();
        -2.0 * PI * (self.hz * t).fract()
    }
    /// Symbol `l` of the slot that starts at sample `slot`: its subcarriers, the lowest first.
    fn symbol(&self, y: &[Complex32], slot: f64, l: usize, planner: &mut FftPlanner<f32>) -> Option<Vec<Complex32>> {
        let cp = self.cp(l);
        let back = cp / 3;
        let at = (slot + symbol_time(l, self.scs) * self.rate()).round() as i64 + (cp - back) as i64;
        if at < 0 || at as usize + self.n > y.len() {
            return None;
        }
        let mut b = y[at as usize..at as usize + self.n].to_vec();
        planner.plan_fft_forward(self.n).process(&mut b);
        let (scale, half) = (1.0 / (self.n as f32).sqrt(), 6 * self.n_rb);
        let turn = -self.phase(l);
        Some(
            (0..2 * half)
                .map(|k| {
                    let f = k as f64 - half as f64;
                    b[(k + self.n - half) % self.n] * Complex32::from_polar(scale, (2.0 * PI * f * back as f64 / self.n as f64 + turn) as f32)
                })
                .collect(),
        )
    }
}

/// Seed of the control and shared channels' reference signals in symbol `l` of slot `ns`.
fn symbol_seed(ns: usize, l: usize, pci: u16) -> u32 {
    let id = pci as u64;
    (((1u64 << 17) * (14 * ns as u64 + l as u64 + 1) * (2 * id + 1) + 2 * id) % (1 << 31)) as u32
}

/// (symbol, resource block) of a control channel of `level` CCEs from `first`, in the order it is filled: CORESET 0
/// interleaves bundles of six groups over two rows, shifted by the cell's number.
fn pdcch_regs(n_rb: usize, symbols: usize, pci: u16, first: usize, level: usize) -> Vec<(usize, usize)> {
    let bundles = n_rb * symbols / 6;
    let c = bundles / 2;
    let mut out: Vec<(usize, usize)> = (first..first + level)
        .map(|j| (j % 2 * c + j / 2 + pci as usize) % bundles)
        .flat_map(|b| (6 * b..6 * b + 6).map(move |reg| (reg % symbols, reg / symbols)))
        .collect();
    out.sort_unstable();
    out
}

/// Where the candidates of the common search space start: (level, first CCE).
fn candidates(cces: usize) -> Vec<(usize, usize)> {
    [(4, 4), (8, 2), (16, 1)]
        .iter()
        .filter(|&&(level, _)| level <= cces)
        .flat_map(|&(level, m)| (0..m).map(move |i| (level, level * ((i * cces / (level * m)) % (cces / level)))))
        .collect()
}

/// The part of DCI format 1_0 that schedules system information.
#[derive(Clone, Debug, PartialEq)]
struct Dci {
    /// Physical resource blocks, from CORESET 0's lowest.
    prbs: Vec<usize>,
    time_row: usize,
    mcs: usize,
    rv: usize,
}

fn dci_size(n_rb: usize) -> usize {
    (n_rb * (n_rb + 1) / 2).next_power_of_two().trailing_zeros() as usize + 28
}

/// Virtual to physical resource blocks: pairs written over two rows, or as they are.
fn physical(n_rb: usize, interleaved: bool, vrb: usize) -> usize {
    let bundles = n_rb / 2;
    let j = vrb / 2;
    if !interleaved || j == bundles - 1 { vrb } else { 2 * (j % 2 * (bundles / 2) + j / 2) + vrb % 2 }
}

fn parse_dci(b: &[u8], n_rb: usize) -> Option<Dci> {
    let f = b.len() - 28;
    let riv = value_of(&b[..f]) as usize;
    let (mut len, mut start) = (riv / n_rb + 1, riv % n_rb);
    if start + len > n_rb {
        (len, start) = (n_rb - len + 2, n_rb - 1 - start);
    }
    let r = &b[f..];
    let mcs = value_of(&r[5..10]) as usize;
    // system information comes in QPSK only; the indicator is 0 for SIB1
    if start + len > n_rb || mcs > 9 || r[12] != 0 {
        return None;
    }
    let mut prbs: Vec<usize> = (start..start + len).map(|v| physical(n_rb, r[4] == 1, v)).collect();
    prbs.sort_unstable();
    Some(Dci { prbs, time_row: value_of(&r[..4]) as usize, mcs, rv: value_of(&r[10..12]) as usize })
}

/// Looks for a DCI with the system information's identity in one slot.
fn find_dci(grid: &[Vec<Complex32>], first: usize, part: &Part, pci: u16, ns: usize) -> Option<Dci> {
    let (n_rb, symbols) = (part.n_rb, grid.len());
    let refs: Vec<Vec<Complex32>> = (0..symbols).map(|l| reference(symbol_seed(ns, first + l, pci), 0, 3 * n_rb)).collect();
    let size = dci_size(n_rb);
    for (level, cce) in candidates(n_rb * symbols / 6) {
        let regs = pdcch_regs(n_rb, symbols, pci, cce, level);
        let mut soft = Vec::with_capacity(108 * level);
        for &(l, rb) in &regs {
            // resource blocks of the same bundle next to this one share its precoding
            let width = 6 / symbols;
            let start = rb / width * width;
            let known: Vec<(usize, Complex32)> =
                (start..start + width).flat_map(|r| (0..3).map(move |i| (r, i))).map(|(r, i)| (12 * r + 4 * i + 1, grid[l][12 * r + 4 * i + 1] * refs[l][3 * r + i].conj())).collect();
            for k in (12 * rb..12 * rb + 12).filter(|k| k % 4 != 1) {
                llr(grid[l][k] * channel(&known, k, 12 * width).conj(), &mut soft);
            }
        }
        let c = gold(pci as u32, soft.len());
        descramble(&mut soft, &c);
        let ok = |c: &[u8]| {
            // 24 ones go before the bits, and the identity over the last sixteen of the CRC
            let mut x = vec![1u8; 24];
            x.extend_from_slice(&c[..size]);
            crc24c(&x) ^ value_of(&c[size..]) == SI_RNTI
        };
        if let Some(d) = Polar::new(size + 24, 108 * level).decode(&soft, 8, ok).and_then(|c| parse_dci(&c[..size], n_rb)) {
            return Some(d);
        }
    }
    None
}

/// Default time allocation A (38.214 Table 5.1.2.1.1-2): mapping type B, first symbol, length.
fn time_allocation(row: usize, pos: usize) -> (bool, usize, usize) {
    let d = pos - 2;
    [
        (false, 2 + d, 12 - d), (false, 2 + d, 10 - d), (false, 2 + d, 9 - d), (false, 2 + d, 7 - d), (false, 2 + d, 5 - d), (true, 9 + d, 4), (true, 4 + 2 * d, 4), (true, 5, 7),
        (true, 5, 2), (true, 9, 2), (true, 12, 2), (false, 1, 13), (false, 1, 6), (false, 2, 4), (true, 4, 7), (true, 8, 4),
    ][row]
}

/// Symbols of the slot that carry the reference signal (38.211 Table 7.4.1.1.2-3, two additional positions, which
/// is what holds before a phone is configured).
fn reference_symbols(type_b: bool, start: usize, len: usize, pos: usize) -> Vec<usize> {
    if type_b {
        return if len == 7 { vec![start, start + 4] } else { vec![start] };
    }
    match start + len {
        0..=7 => vec![pos],
        8 | 9 => vec![pos, 7],
        10..=12 => vec![pos, 6, 9],
        _ => vec![pos, 7, 11],
    }
}

/// Code rates of QPSK in MCS table 1, ×1024.
const RATES: [usize; 10] = [120, 157, 193, 251, 308, 379, 449, 526, 602, 679];

/// Transport block sizes up to 3824 bits (38.214 Table 5.1.3.2-2).
const TBS: [u16; 93] = [
    24, 32, 40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128, 136, 144, 152, 160, 168, 176, 184, 192, 208, 224, 240,
    256, 272, 288, 304, 320, 336, 352, 368, 384, 408, 432, 456, 480, 504, 528, 552, 576, 608, 640, 672, 704, 736, 768,
    808, 848, 888, 928, 984, 1032, 1064, 1128, 1160, 1192, 1224, 1256, 1288, 1320, 1352, 1416, 1480, 1544, 1608, 1672,
    1736, 1800, 1864, 1928, 2024, 2088, 2152, 2216, 2280, 2408, 2472, 2536, 2600, 2664, 2728, 2792, 2856, 2976, 3104,
    3240, 3368, 3496, 3624, 3752, 3824,
];

/// Transport block of a QPSK transmission over `prbs` resource blocks with `per_prb` data elements in each.
fn block_bits(prbs: usize, per_prb: usize, mcs: usize) -> Option<usize> {
    let info = per_prb.min(156) * prbs * 2 * RATES[mcs] / 1024;
    let n = (info.max(1).ilog2() as i32 - 6).max(3);
    let want = (info >> n << n).max(24);
    TBS.iter().map(|&t| t as usize).find(|&t| t >= want)
}

/// Where SIB1's transmission is in its slot, shared by the receiver and the synthetic transmitter.
struct Shared {
    start: usize,
    len: usize,
    pilots: Vec<usize>,
    /// Data elements in a resource block of a reference symbol: none, unless the transmission is two symbols long.
    beside: usize,
    tbs: usize,
}

impl Shared {
    fn new(d: &Dci, pos: usize) -> Option<Self> {
        let (type_b, start, len) = time_allocation(d.time_row, pos);
        let pilots = reference_symbols(type_b, start, len, pos);
        let beside = if len == 2 { 6 } else { 0 };
        let per_prb = 12 * (len - pilots.len()) + beside * pilots.len();
        Some(Self { start, len, beside, tbs: block_bits(d.prbs.len(), per_prb, d.mcs)?, pilots })
    }
    /// (symbol, subcarrier) of the data, in the order it is filled.
    fn data(&self, d: &Dci) -> Vec<(usize, usize)> {
        (self.start..self.start + self.len)
            .flat_map(|l| d.prbs.iter().flat_map(move |p| (12 * p..12 * p + 12).map(move |k| (l, k))))
            .filter(|(l, k)| !self.pilots.contains(l) || (self.beside > 0 && k % 2 == 1))
            .collect()
    }
}

/// SIB1's bits as sent in one slot, soft.
fn shared_channel(y: &[Complex32], slot: f64, part: &Part, pci: u16, ns: usize, d: &Dci, s: &Shared, planner: &mut FftPlanner<f32>) -> Option<Vec<f32>> {
    let mut grid = vec![Vec::new(); 14];
    for l in s.start..s.start + s.len {
        grid[l] = part.symbol(y, slot, l, planner)?;
    }
    let refs: Vec<Vec<(usize, Complex32)>> = s
        .pilots
        .iter()
        .map(|&l| {
            let r = reference(symbol_seed(ns, l, pci), 0, 6 * part.n_rb);
            d.prbs.iter().flat_map(|p| 6 * p..6 * p + 6).map(|m| (2 * m, grid[l][2 * m] * r[m].conj())).collect()
        })
        .collect();
    // the channel per resource block pair (they share a precoder) at each reference symbol, a line in between
    let mut soft = Vec::new();
    for (l, k) in s.data(d) {
        let pair = k / 24 * 24;
        let near = |i: usize| -> Complex32 {
            let a = refs[i].partition_point(|p| p.0 < pair);
            let b = refs[i].partition_point(|p| p.0 < pair + 24);
            channel(&refs[i][a..b], k, 24)
        };
        let after = s.pilots.iter().position(|&p| p >= l);
        let h = match after {
            Some(0) => near(0),
            Some(i) if s.pilots[i] == l => near(i),
            Some(i) => {
                let (a, b) = (s.pilots[i - 1] as f32, s.pilots[i] as f32);
                let w = (l as f32 - a) / (b - a);
                near(i - 1) * (1.0 - w) + near(i) * w
            }
            None => near(s.pilots.len() - 1),
        };
        llr(grid[l][k] * h.conj(), &mut soft);
    }
    let c = gold((SI_RNTI << 15) + pci as u32, soft.len());
    descramble(&mut soft, &c);
    let mean = soft.iter().map(|v| v.abs()).sum::<f32>() / soft.len().max(1) as f32;
    soft.iter_mut().for_each(|v| *v /= mean.max(1e-20));
    Some(soft)
}

/// What SIB1 says about the cell.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Sib1 {
    pub plmns: Vec<Plmn>,
    pub tac: Option<u32>,
    /// NR cell identity, 36 bits: the base station's number and the cell in it (the operator chooses the split).
    pub cell_id: u64,
    pub q_rx_lev_min_dbm: Option<i16>,
    /// System information blocks the cell announces.
    pub sibs: Vec<u8>,
    pub carrier: Option<Carrier>,
}

/// The carrier as SIB1 describes it.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Carrier {
    pub band: Option<u16>,
    pub scs_khz: u8,
    pub n_rb: u16,
    /// Its width by the resource blocks (38.101-1 Table 5.3.2-1); None for a number not in the table.
    pub width_mhz: Option<u8>,
    /// Centre, once the block it is counted from is known.
    pub center_hz: f64,
}

/// Channel widths, MHz, with their resource blocks at 15, 30 and 60 kHz (0: not defined).
#[rustfmt::skip]
const WIDTHS: [(u8, [u16; 3]); 13] = [
    (5, [25, 11, 0]), (10, [52, 24, 11]), (15, [79, 38, 18]), (20, [106, 51, 24]), (25, [133, 65, 31]), (30, [160, 78, 38]), (40, [216, 106, 51]),
    (50, [270, 133, 65]), (60, [0, 162, 79]), (70, [0, 189, 93]), (80, [0, 217, 107]), (90, [0, 245, 121]), (100, [0, 273, 135]),
];

struct Bits<'a>(&'a [u8]);

impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<u32> {
        if n > self.0.len() {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(value_of(a))
    }
}

/// SIB1 from a BCCH-DL-SCH message (unaligned PER): who runs the cell, and the carrier. More operators are listed
/// when the cell is shared; the first entry has the tracking area and the cell identity. The carrier's centre
/// comes out relative to the resource block grid under the synchronisation block.
pub fn parse_sib1(bits: &[u8]) -> Option<Sib1> {
    let mut r = Bits(bits);
    if r.take(2)? != 0b01 {
        return None; // not SIB1
    }
    let opt = r.take(11)?;
    let mut s = Sib1::default();
    if opt >> 10 == 1 {
        // cellSelectionInfo
        let o = r.take(4)?;
        s.q_rx_lev_min_dbm = Some((r.take(6)? as i16 - 70) * 2);
        for (bit, n) in [(8, 3), (4, 6), (2, 5), (1, 3)] {
            if o & bit != 0 {
                r.take(n)?;
            }
        }
    }
    let extended = r.take(1)? == 1;
    r.take(1)?; // cellReservedForOtherUse
    let mut mcc = String::new();
    for e in 0..=r.take(4)? {
        let digit = |r: &mut Bits| r.take(4).filter(|d| *d < 10).map(|d| char::from(b'0' + d as u8));
        let more = r.take(1)?;
        let o = r.take(2)?;
        for _ in 0..=r.take(4)? {
            if r.take(1)? == 1 {
                mcc = (0..3).map(|_| digit(&mut r)).collect::<Option<String>>()?;
            }
            let digits = 2 + r.take(1)?;
            let mnc = (0..digits).map(|_| digit(&mut r)).collect::<Option<String>>()?;
            s.plmns.push(Plmn { mcc: mcc.clone(), mnc });
        }
        let tac = if o & 2 != 0 { Some(r.take(24)?) } else { None };
        if o & 1 != 0 {
            r.take(8)?;
        }
        let cell = ((r.take(18)? as u64) << 18) | r.take(18)? as u64;
        r.take(1)?;
        if e == 0 {
            (s.tac, s.cell_id) = (tac, cell);
        }
        if more == 1 {
            // extensions of later releases: the first entry is what matters
            return s.plmns.iter().all(|p| p.mcc.len() == 3).then_some(s);
        }
    }
    if !extended {
        s.carrier = parse_carrier(&mut r, opt, &mut s.sibs);
    }
    s.plmns.iter().all(|p| p.mcc.len() == 3).then_some(s)
}

/// The part of SIB1 between the operators and the carrier's place and width.
fn parse_carrier(r: &mut Bits, opt: u32, sibs: &mut Vec<u8>) -> Option<Carrier> {
    if opt >> 9 & 1 == 1 {
        // connEstFailureControl
        let offset = r.take(1)?;
        r.take(5 + 4 * offset as usize)?;
    }
    if opt >> 8 & 1 == 1 {
        // si-SchedulingInfo
        let o = r.take(4)?;
        for _ in 0..=r.take(5)? {
            r.take(4)?;
            for _ in 0..=r.take(5)? {
                let (tag, later) = (r.take(2)? >> 1, r.take(1)?);
                let kind = r.take(if later == 1 { 7 } else { 4 })? as u8;
                if later == 0 && kind < 8 {
                    sibs.push(2 + kind);
                }
                r.take(5 * tag as usize)?;
            }
        }
        r.take(4)?;
        if o & 0b1110 != 0 {
            return None; // requests on demand, or a later release: too long a way to the carrier
        }
        r.take(24 * (o & 1) as usize)?;
    }
    if opt >> 7 & 1 == 0 {
        return None;
    }
    r.take(1 + 4 + 1)?; // servingCellConfigCommon and its downlinkConfigCommon
    let mut c = Carrier::default();
    for _ in 0..=r.take(3)? {
        let o = r.take(2)?;
        if o & 2 != 0 {
            let band = r.take(10)? as u16 + 1;
            c.band.get_or_insert(band);
        }
        if o & 1 != 0 {
            for _ in 0..=r.take(3)? {
                let p_max = r.take(1)?;
                r.take(6 * p_max as usize + 3)?;
            }
        }
    }
    let point_a = -180e3 * r.take(12)? as f64;
    for i in 0..=r.take(3)? {
        let (later, offset, scs, n_rb) = (r.take(1)?, r.take(12)?, r.take(3)?, r.take(9)? as u16 + 1);
        if scs > 2 {
            return None;
        }
        let hz = 15e3 * (1 << scs) as f64;
        if i == 0 || n_rb > c.n_rb {
            (c.scs_khz, c.n_rb) = (15 << scs, n_rb);
            c.width_mhz = WIDTHS.iter().find(|w| w.1[scs as usize] == n_rb).map(|w| w.0);
            c.center_hz = point_a + (12.0 * offset as f64 + 6.0 * n_rb as f64) * hz;
        }
        if later == 1 {
            break;
        }
    }
    Some(c)
}

/// Reads SIB1 of the cell whose block `i` (MIB `m`) starts `t` seconds into the capture. The second value says
/// that the control channel is not inside the capture.
fn read_sib1(sp: &mut Spectrum, center_hz: f64, ssb_hz: f64, scs: f64, cfo: f64, pci: u16, m: &Mib, i: usize, t: f64) -> (Option<Sib1>, bool) {
    let khz = scs / 1e3;
    let wide = (4.4e9..5e9).contains(&ssb_hz);
    if m.k_ssb >= 24 {
        return (None, false);
    }
    let Some((n_rb, symbols, offset)) = coreset0(khz as u8, m.scs_khz, wide, m.coreset0 as usize) else { return (None, false) };
    let sc = m.scs_khz as f64 * 1e3;
    let low = ssb_hz - 120.0 * scs - m.k_ssb as f64 * 15e3 - offset as f64 * 12.0 * sc;
    let part = Part::new(n_rb, sc, low + 6.0 * n_rb as f64 * sc);
    let at = part.hz - center_hz;
    if at.abs() + 6.0 * n_rb as f64 * sc > sp.fs * 0.49 {
        return (None, true);
    }
    let y = sp.band(at + cfo, part.rate());
    // the sampling clock and the tuner share a crystal, so its error stretches time as well
    let stretch = 1.0 - cfo / ssb_hz;
    let frame0 = t - symbol_time(first_symbol(i, scs, ssb_hz), scs) - m.half_frame as f64 * 5e-3;
    let slots = m.scs_khz as usize / 15 * 10;
    let (o, step, first) = search0(m.search0 as usize, i, symbols);
    let n0 = o * m.scs_khz as usize / 15 + (i as f64 * step) as usize;
    let mut sums: Vec<(usize, Ldpc, Vec<f32>)> = Vec::new();
    let duration = y.len() as f64 / part.rate();
    let (from, to) = (-(frame0 / 10e-3).floor() as i64 - 1, ((duration - frame0) / 10e-3).ceil() as i64);
    for f in from..=to {
        if (m.sfn as i64 + f).rem_euclid(2) as usize != n0 / slots % 2 {
            continue;
        }
        for ns in [n0 % slots, (n0 + 1) % slots] {
            let from_ssb = f as f64 * 10e-3 + ns as f64 * 10e-3 / slots as f64 + frame0 - t;
            let slot = (t + from_ssb * stretch) * part.rate();
            let Some(grid) = (first..first + symbols).map(|l| part.symbol(&y, slot, l, &mut sp.planner)).collect::<Option<Vec<_>>>() else { continue };
            let Some(d) = find_dci(&grid, first, &part, pci, ns) else { continue };
            let Some(s) = Shared::new(&d, m.dmrs_pos as usize) else { continue };
            let Some(soft) = shared_channel(&y, slot, &part, pci, ns, &d, &s, &mut sp.planner) else { continue };
            // repeated within 160 ms with other redundancy versions: they add up
            let k = match sums.iter().position(|x| x.0 == s.tbs) {
                Some(k) => k,
                None => {
                    let Some(code) = Ldpc::new(s.tbs + 16) else { continue };
                    let n = code.buffer();
                    sums.push((s.tbs, code, vec![0.0; n]));
                    sums.len() - 1
                }
            };
            let (_, code, sum) = &mut sums[k];
            for (p, v) in code.positions(soft.len(), d.rv, 2).into_iter().zip(&soft) {
                sum[p] += v;
            }
            if let Some(b) = code.decode(sum, 25, |b| crc16(b) == 0) {
                if let Some(mut s) = parse_sib1(&b) {
                    if let Some(c) = &mut s.carrier {
                        c.center_hz += ssb_hz - 120.0 * scs - m.k_ssb as f64 * 15e3;
                    }
                    return (Some(s), false);
                }
            }
        }
    }
    (None, false)
}

/// A cell heard on a synchronisation raster frequency.
#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    /// Centre of its synchronisation block (not of the carrier, which it does not say).
    pub freq_hz: f64,
    pub gscn: u32,
    pub arfcn: u32,
    pub scs_khz: u8,
    /// Bands with such a block there, often more than one.
    pub bands: Vec<&'static str>,
    pub pci: u16,
    /// Signal to noise and interference in the synchronisation signals.
    pub snr_db: f32,
    pub cfo_hz: f32,
    /// Blocks received in the capture, and which of the cell's beams the strongest was.
    pub blocks: u32,
    pub beam: Option<u8>,
    pub mib: Option<Mib>,
    pub sib1: Option<Sib1>,
    /// SIB1's channel lies outside the capture: another capture around `freq_hz` would hold it.
    pub cut_off: bool,
    /// Other cells on the same frequency, weaker.
    pub others: Vec<u16>,
    /// The broadcast channel of the block whose MIB was read.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// NR cells between two offsets from the capture's centre, the strongest of each frequency.
pub fn cells(iq: &[Complex32], fs: f64, center_hz: f64, lo: f64, hi: f64) -> Vec<Cell> {
    let hits = search(iq, fs, center_hz, lo, hi);
    if hits.is_empty() {
        return Vec::new();
    }
    let Some(mut sp) = Spectrum::new(&iq[..iq.len().min((0.17 * fs) as usize)], fs) else { return Vec::new() };
    let mut out = Vec::new();
    for h in hits.into_iter().take(6) {
        let rate = N as f64 * h.scs;
        let y = sp.band(h.offset + h.cfo, rate);
        let found = blocks(&y, &mut sp.planner);
        let Some(best) = found.iter().max_by(|a, b| a.score.total_cmp(&b.score)).copied() else { continue };
        let mut own: Vec<Block> = found.iter().filter(|b| b.pci == best.pci).copied().collect();
        own.sort_by(|a, b| b.score.total_cmp(&a.score));
        // a lone weak match can be chance; a second block of the same cell isn't
        if own.len() < 2 && best.score < 0.4 {
            continue;
        }
        let cfo = h.cfo + cfo_of(&y, &own, h.scs);
        let y = sp.band(h.offset + cfo, rate);
        let hz = center_hz + h.offset;
        let mut others: Vec<u16> = found.iter().map(|b| b.pci).filter(|p| *p != best.pci).collect();
        others.sort_unstable();
        others.dedup();
        let khz = (h.scs / 1e3) as u8;
        let mut cell = Cell {
            freq_hz: hz,
            gscn: h.gscn,
            arfcn: arfcn(hz),
            scs_khz: khz,
            bands: bands(hz, khz),
            pci: best.pci,
            snr_db: 10.0 * (best.score / (1.0 - best.score).max(1e-3)).log10(),
            cfo_hz: cfo as f32,
            blocks: own.len() as u32,
            beam: None,
            mib: None,
            sib1: None,
            cut_off: false,
            others,
            constellation: None,
        };
        // the broadcast channel is as wide as the whole block
        cell.cut_off = h.offset.abs() + 120.0 * h.scs > fs * 0.49;
        if !cell.cut_off {
            if let Some((b, (m, i, points))) = own.iter().take(6).find_map(|b| read_mib(&y, b, hz, &mut sp.planner).map(|m| (b, m))) {
                cell.constellation = crate::constellation::measure("qpsk", 2, &points, &crate::constellation::square(4));
                let t = (b.at - CP) as f64 / rate;
                (cell.sib1, cell.cut_off) = read_sib1(&mut sp, center_hz, hz, h.scs, cfo, best.pci, &m, i, t);
                (cell.mib, cell.beam) = (Some(m), Some(i as u8));
            }
        }
        out.push(cell);
    }
    out
}

/// A synthetic cell, for the tests and the demo.
pub mod synth {
    use super::*;
    use crate::turbo::bits_of;

    pub struct Tx {
        pub pci: u16,
        /// Spacing of everything, kHz, and the carrier's width in resource blocks.
        pub scs_khz: u8,
        pub n_rb: usize,
        pub ssb_hz: f64,
        /// Frame number at the start.
        pub sfn: u16,
        pub coreset0: u8,
        pub search0: u8,
        /// Block 0's offset from the grid, in 15 kHz steps; 31 for a cell without SIB1.
        pub k_ssb: u8,
        pub beam: usize,
        pub sib1: Option<Identity>,
        pub mcs: usize,
        pub interleaved: bool,
        /// Share of the other resource blocks in use.
        pub load: f32,
    }

    /// What the cell says about itself.
    pub struct Identity {
        pub plmns: Vec<(&'static str, &'static str)>,
        pub tac: u32,
        pub cell_id: u64,
        pub band: u16,
    }

    /// SIB1 up to the carrier's width: a phone reads on, but `parse_sib1` doesn't.
    fn sib1_bits(id: &Identity, point_a: usize, scs_khz: u8, n_rb: usize) -> Vec<u8> {
        let mut b = vec![0, 1];
        b.extend(bits_of(0b101_1000_0000, 11)); // cellSelectionInfo, si-SchedulingInfo, servingCellConfigCommon
        b.extend(bits_of(0b0010, 4));
        b.extend(bits_of(10, 6)); // −120 dBm
        b.extend(bits_of(20, 5));
        b.extend([0, 0]);
        b.extend(bits_of(0, 4)); // one entry
        b.extend([0, 1, 0]); // with a tracking area
        b.extend(bits_of(id.plmns.len() as u32 - 1, 4));
        for (i, (mcc, mnc)) in id.plmns.iter().enumerate() {
            b.push((i == 0) as u8);
            if i == 0 {
                mcc.bytes().for_each(|d| b.extend(bits_of((d - b'0') as u32, 4)));
            }
            b.push((mnc.len() == 3) as u8);
            mnc.bytes().for_each(|d| b.extend(bits_of((d - b'0') as u32, 4)));
        }
        b.extend(bits_of(id.tac, 24));
        b.extend(bits_of((id.cell_id >> 18) as u32, 18));
        b.extend(bits_of(id.cell_id as u32 & 0x3FFFF, 18));
        b.push(1);
        // one message with SIB2 and SIB3, every 16 frames, window of 10 slots
        b.extend([0; 4]);
        b.extend(bits_of(0, 5));
        b.extend(bits_of(1, 4));
        b.extend(bits_of(1, 5));
        for sib in 0..2 {
            b.extend([1, 0, 0]);
            b.extend(bits_of(sib, 4));
            b.extend(bits_of(3, 5));
        }
        b.extend(bits_of(1, 4));
        b.extend([0; 6]);
        b.extend(bits_of(0, 3));
        b.extend([1, 0]);
        b.extend(bits_of(id.band as u32 - 1, 10));
        b.extend(bits_of(point_a as u32, 12));
        b.extend(bits_of(0, 3));
        b.push(0);
        b.extend(bits_of(0, 12));
        b.extend(bits_of((scs_khz == 30) as u32, 3));
        b.extend(bits_of(n_rb as u32 - 1, 9));
        b
    }

    fn qpsk(bits: &[u8]) -> Vec<Complex32> {
        let a = std::f32::consts::FRAC_1_SQRT_2;
        bits.chunks_exact(2).map(|b| Complex32::new(a * (1.0 - 2.0 * b[0] as f32), a * (1.0 - 2.0 * b[1] as f32))).collect()
    }

    fn scrambled(mut bits: Vec<u8>, c: &[u8]) -> Vec<u8> {
        bits.iter_mut().zip(c).for_each(|(b, c)| *b ^= c);
        bits
    }

    fn mib_payload(t: &Tx, sfn: u16) -> Vec<u8> {
        let mut b = vec![0u8];
        b.extend(bits_of(sfn as u32 >> 4, 6));
        b.push((t.scs_khz == 30) as u8);
        b.extend(bits_of(t.k_ssb as u32 & 15, 4));
        b.push(0); // reference signal in symbol 2
        b.extend(bits_of(t.coreset0 as u32, 4));
        b.extend(bits_of(t.search0 as u32, 4));
        b.extend([1, 0, 0]); // not barred
        b.extend(bits_of(sfn as u32 & 15, 4));
        b.push(0); // first half-frame
        b.extend([t.k_ssb >> 4, 0, 0]);
        let mut a = vec![0u8; 32];
        for (v, to) in b.iter().zip(payload_order()) {
            a[to] = *v;
        }
        a
    }

    fn with_crc24(mut a: Vec<u8>) -> Vec<u8> {
        a.extend(bits_of(crc24c(&a), 24));
        a
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        fn gauss(&mut self) -> f32 {
            ((-2.0 * self.next().ln()).sqrt() * (2.0 * PI * self.next()).cos()) as f32
        }
    }

    impl Tx {
        fn scs(&self) -> f64 {
            self.scs_khz as f64 * 1e3
        }
        /// Resource block of the carrier the block's offset counts from, and the block's lowest subcarrier.
        fn ssb_at(&self) -> (usize, usize) {
            let rb = (self.n_rb - 20) / 2;
            (rb, 12 * rb + self.k_ssb as usize % 24 * 15 / self.scs_khz as usize)
        }
        /// Centre of the carrier.
        pub fn center_hz(&self) -> f64 {
            self.ssb_hz + (6.0 * self.n_rb as f64 - 120.0 - self.ssb_at().1 as f64) * self.scs()
        }

        /// `frames` frames of the downlink around `center_hz`, with noise per sample of rms `noise` for a mean signal
        /// power of about 1; returns the sample rate too.
        pub fn downlink(&self, frames: usize, noise: f32, seed: u64) -> (Vec<Complex32>, f64) {
            let scs = self.scs();
            let n = (12 * self.n_rb * 5 / 4).next_power_of_two();
            let part = Part { n_rb: self.n_rb, scs, n, hz: self.center_hz() };
            let slots = self.scs_khz as usize / 15 * 10;
            let mut rng = Rng(seed);
            let mut planner = FftPlanner::<f32>::new();
            let ifft = planner.plan_fft_inverse(n);
            let mut out = Vec::with_capacity((frames as f64 * 0.01 * part.rate()) as usize);
            for f in 0..frames {
                let sfn = (self.sfn + f as u16) % 1024;
                for ns in 0..slots {
                    let grid = self.slot(sfn, ns, slots, &mut rng);
                    for (l, sym) in grid.iter().enumerate() {
                        let mut b = vec![Complex32::default(); n];
                        let turn = Complex32::from_polar(1.0 / (12.0 * self.n_rb as f32).sqrt(), part.phase(l) as f32);
                        for (k, v) in sym.iter().enumerate() {
                            b[(k + n - 6 * self.n_rb) % n] = v * turn;
                        }
                        ifft.process(&mut b);
                        out.extend_from_slice(&b[n - part.cp(l)..]);
                        out.extend_from_slice(&b);
                    }
                }
            }
            for v in out.iter_mut() {
                *v += Complex32::new(rng.gauss(), rng.gauss()) * noise * std::f32::consts::FRAC_1_SQRT_2;
            }
            (out, part.rate())
        }

        fn slot(&self, sfn: u16, ns: usize, slots: usize, rng: &mut Rng) -> Vec<Vec<Complex32>> {
            let mut grid = vec![vec![Complex32::default(); 12 * self.n_rb]; 14];
            // traffic: pairs of symbols and resource blocks at random
            for rb in 0..self.n_rb {
                if rng.next() < self.load as f64 {
                    for sym in grid.iter_mut() {
                        for v in &mut sym[12 * rb..12 * rb + 12] {
                            *v = qpsk(&[(rng.next() < 0.5) as u8, (rng.next() < 0.5) as u8])[0];
                        }
                    }
                }
            }
            let (ssb_rb, ssb_sc) = self.ssb_at();
            let first = first_symbol(self.beam, self.scs(), self.ssb_hz);
            if sfn % 2 == 0 && ns == first / 14 {
                self.block(&mut grid[first % 14..first % 14 + 4], ssb_rb, ssb_sc, sfn);
            }
            if let (Some(id), true) = (&self.sib1, self.k_ssb < 24) {
                let (n_rb, symbols, offset) = coreset0(self.scs_khz, self.scs_khz, false, self.coreset0 as usize).unwrap();
                let sib = sib1_bits(id, ssb_rb * self.scs_khz as usize / 15, self.scs_khz, self.n_rb);
                let (o, step, first) = search0(self.search0 as usize, self.beam, symbols);
                let n0 = o * slots / 10 + (self.beam as f64 * step) as usize;
                if sfn as usize % 2 == n0 / slots % 2 && ns == n0 % slots {
                    self.system_information(&mut grid, n_rb, symbols, first, ssb_rb - offset, ns, [0, 2, 3, 1][sfn as usize / 2 % 4], &sib);
                }
            }
            grid
        }

        fn block(&self, sym: &mut [Vec<Complex32>], rb: usize, sc: usize, sfn: u16) {
            for s in sym.iter_mut() {
                s[12 * rb..12 * rb + 252].fill(Complex32::default());
            }
            for (i, (a, b)) in pss((self.pci % 3) as u8).into_iter().zip(sss(self.pci)).enumerate() {
                sym[0][sc + 56 + i] = Complex32::new(a, 0.0);
                sym[2][sc + 56 + i] = Complex32::new(b, 0.0);
            }
            let mut a = mib_payload(self, sfn);
            scramble_payload(&mut a, self.pci);
            let bits = Polar::new(56, 864).encode(&with_crc24(a));
            let v = self.beam;
            let bits = scrambled(bits, &gold(self.pci as u32, 864 * (v + 1))[864 * v..]);
            let (data, pilots) = pbch_res(self.pci);
            for (&(l, k), d) in data.iter().zip(qpsk(&bits)) {
                sym[l][sc + k] = d;
            }
            for (&(l, k), r) in pilots.iter().zip(pbch_reference(self.pci, self.beam)) {
                sym[l][sc + k] = r;
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn system_information(&self, grid: &mut [Vec<Complex32>], n_rb: usize, symbols: usize, first: usize, low: usize, ns: usize, rv: usize, sib: &[u8]) {
            let k0 = 12 * low;
            // the resource blocks: as few as hold it, from the third on
            let (start, row) = (2, 0);
            let make = |len: usize| Dci {
                prbs: {
                    let mut p: Vec<usize> = (start..start + len).map(|v| physical(n_rb, self.interleaved, v)).collect();
                    p.sort_unstable();
                    p
                },
                time_row: row,
                mcs: self.mcs,
                rv,
            };
            let len = (1..=n_rb - start).find(|&len| Shared::new(&make(len), 2).is_some_and(|s| s.tbs >= sib.len())).expect("room for SIB1");
            let d = make(len);
            let riv = if len - 1 <= n_rb / 2 { n_rb * (len - 1) + start } else { n_rb * (n_rb - len + 1) + n_rb - 1 - start };
            let size = dci_size(n_rb);
            let mut b = bits_of(riv as u32, size - 28);
            b.extend(bits_of(row as u32, 4));
            b.push(self.interleaved as u8);
            b.extend(bits_of(self.mcs as u32, 5));
            b.extend(bits_of(rv as u32, 2));
            b.extend([0; 16]);
            let mut x = vec![1u8; 24];
            x.extend_from_slice(&b);
            b.extend(bits_of(crc24c(&x) ^ SI_RNTI, 24));
            let cces = n_rb * symbols / 6;
            let &(level, cce) = candidates(cces).iter().rfind(|c| c.0 <= 8).unwrap();
            for sym in &mut grid[first..first + symbols] {
                sym[k0..k0 + 12 * n_rb].fill(Complex32::default());
            }
            let bits = Polar::new(size + 24, 108 * level).encode(&b);
            let mut data = qpsk(&scrambled(bits, &gold(self.pci as u32, 108 * level))).into_iter();
            for (l, rb) in pdcch_regs(n_rb, symbols, self.pci, cce, level) {
                let r = reference(symbol_seed(ns, first + l, self.pci), 3 * rb, 3);
                for k in 0..12 {
                    grid[first + l][k0 + 12 * rb + k] = if k % 4 == 1 { r[k / 4] } else { data.next().unwrap() };
                }
            }
            let s = Shared::new(&d, 2).unwrap();
            let mut tb = sib.to_vec();
            tb.resize(s.tbs, 0);
            tb.extend(bits_of(crc16(&tb), 16));
            let code = Ldpc::new(s.tbs + 16).unwrap();
            let coded = code.encode(&tb);
            let at = s.data(&d);
            let bits: Vec<u8> = code.positions(2 * at.len(), rv, 2).into_iter().map(|p| coded[p]).collect();
            let bits = scrambled(bits, &gold((SI_RNTI << 15) + self.pci as u32, 2 * at.len()));
            for ((l, k), v) in at.into_iter().zip(qpsk(&bits)) {
                grid[l][k0 + k] = v;
            }
            for &l in &s.pilots {
                let r = reference(symbol_seed(ns, l, self.pci), 0, 6 * n_rb);
                for &p in &d.prbs {
                    for m in 6 * p..6 * p + 6 {
                        // the elements between them are empty, so these get their power
                        grid[l][k0 + 2 * m] = r[m] * std::f32::consts::SQRT_2;
                        grid[l][k0 + 2 * m + 1] = Complex32::default();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;
    use crate::filter::resample_poly;
    use crate::fm::Mixer;

    fn tx() -> Tx {
        Tx {
            pci: 417,
            scs_khz: 15,
            n_rb: 52,
            ssb_hz: 645.0 * 1.2e6 + 150e3,
            sfn: 316,
            coreset0: 1,
            search0: 4,
            k_ssb: 6,
            beam: 0,
            sib1: Some(Identity { plmns: vec![("999", "70"), ("999", "71")], tac: 0x00_1234, cell_id: 0x1_2345_6789, band: 28 }),
            mcs: 2,
            interleaved: false,
            load: 0.5,
        }
    }

    /// The cell as a receiver tuned to `center` hears it, its crystal `ppm` off.
    fn received(t: &Tx, frames: usize, noise: f32, fs: f64, center: f64, ppm: f64) -> Vec<Complex32> {
        let (x, rate) = t.downlink(frames, noise, 11);
        let mut y = resample_poly(&x, fs.round() as usize, rate.round() as usize);
        Mixer::new(-(t.center_hz() - center + ppm * 1e-6 * t.ssb_hz), fs).process(&mut y);
        y
    }

    fn check(t: &Tx, c: &Cell) {
        assert_eq!((c.pci, c.freq_hz, c.scs_khz), (t.pci, t.ssb_hz, t.scs_khz));
        let m = c.mib.as_ref().expect("MIB");
        assert_eq!((m.k_ssb, m.coreset0, m.search0, m.scs_khz, m.barred), (t.k_ssb, t.coreset0, t.search0, t.scs_khz, false));
        assert_eq!(c.beam, Some(t.beam as u8));
    }

    #[test]
    fn a_10_mhz_cell_through_20_msps_with_a_frequency_error() {
        let t = tx();
        let center = t.center_hz() - 3e6;
        let iq = received(&t, 6, 0.4, 20e6, center, 7.0);
        let cs = cells(&iq, 20e6, center, -2e6, 8e6);
        assert_eq!(cs.len(), 1, "{cs:?}");
        check(&t, &cs[0]);
        assert!((cs[0].cfo_hz as f64 - 7e-6 * t.ssb_hz).abs() < 300.0, "{}", cs[0].cfo_hz);
        assert_eq!(cs[0].bands, ["n28"]);
        let s = cs[0].sib1.as_ref().expect("SIB1");
        assert_eq!((s.plmns.len(), s.plmns[1].mcc.as_str(), s.plmns[1].mnc.as_str()), (2, "999", "71"));
        assert_eq!((s.tac, s.cell_id, s.q_rx_lev_min_dbm), (Some(0x1234), 0x1_2345_6789, Some(-120)));
        let k = s.carrier.as_ref().expect("carrier");
        assert_eq!((k.band, k.width_mhz, k.scs_khz, s.sibs.as_slice()), (Some(28), Some(10), 15, &[2u8, 3][..]));
        assert!((k.center_hz - t.center_hz()).abs() < 1.0, "{} {}", k.center_hz, t.center_hz());
        // the broadcast channel's symbols, and with less noise
        let c = cs[0].constellation.as_ref().expect("constellation");
        assert_eq!((c.modulation, c.ideal.len()), ("qpsk", 8));
        let clean = cells(&received(&t, 6, 0.1, 20e6, center, 7.0), 20e6, center, -2e6, 8e6);
        let k = clean[0].constellation.as_ref().expect("constellation");
        assert!(c.mer_db > 6.0 && k.mer_db > c.mer_db + 6.0, "{} {}", c.mer_db, k.mer_db);
    }

    #[test]
    fn a_30_khz_cell_at_3_5_ghz_on_its_third_beam() {
        let t = Tx { pci: 1006, scs_khz: 30, n_rb: 51, ssb_hz: 3e9 + 400.0 * 1.44e6, coreset0: 13, search0: 0, k_ssb: 4, beam: 2, interleaved: true, sib1: Some(Identity { plmns: vec![("999", "070")], tac: 77, cell_id: 5, band: 78 }), ..tx() };
        let center = t.center_hz();
        let iq = received(&t, 5, 0.3, 20e6, center, -4.0);
        let cs = cells(&iq, 20e6, center, -9e6, 9e6);
        assert_eq!(cs.len(), 1, "{cs:?}");
        check(&t, &cs[0]);
        assert_eq!(cs[0].bands, ["n77", "n78", "n48"]);
        let s = cs[0].sib1.as_ref().expect("SIB1");
        assert_eq!((s.plmns[0].mnc.as_str(), s.tac, s.cell_id), ("070", Some(77), 5));
        let k = s.carrier.as_ref().expect("carrier");
        assert_eq!((k.band, k.width_mhz, k.scs_khz), (Some(78), Some(20), 30));
        assert!((k.center_hz - t.center_hz()).abs() < 1.0, "{} {}", k.center_hz, t.center_hz());
    }

    #[test]
    fn a_100_mhz_carrier_is_read_through_a_fifth_of_it() {
        let t = Tx { pci: 88, scs_khz: 30, n_rb: 273, ssb_hz: 3e9 + 450.0 * 1.44e6, coreset0: 13, search0: 0, k_ssb: 4, sib1: Some(Identity { plmns: vec![("999", "70")], tac: 9, cell_id: 6, band: 78 }), ..tx() };
        let (x, rate) = t.downlink(5, 0.3, 11);
        // what a receiver at `center` keeps of it: the rest of the carrier filtered off
        let through = |center: f64| {
            let mut y = x.clone();
            Mixer::new(center - t.center_hz() - 3e-6 * t.ssb_hz, rate).process(&mut y);
            resample_poly(&y, 20_000_000, rate.round() as usize)
        };
        // captures side by side, 11 MHz apart: at worst the synchronisation block is this far from the middle
        for off in [-5.5e6, 5.5e6] {
            let cs = cells(&through(t.ssb_hz + off), 20e6, t.ssb_hz + off, -9.5e6, 9.5e6);
            assert_eq!(cs.len(), 1, "{off}: {cs:?}");
            check(&t, &cs[0]);
            // SIB1's channel is 17 MHz wide: another capture, centred on the block, is needed
            assert!(cs[0].sib1.is_none() && cs[0].cut_off, "{off}: {:?}", cs[0]);
        }
        let cs = cells(&through(t.ssb_hz), 20e6, t.ssb_hz, -9.5e6, 9.5e6);
        assert_eq!(cs.len(), 1, "{cs:?}");
        let k = cs[0].sib1.as_ref().and_then(|s| s.carrier.as_ref()).expect("SIB1 with the carrier");
        assert_eq!((k.band, k.width_mhz), (Some(78), Some(100)));
        assert!((k.center_hz - t.center_hz()).abs() < 1.0, "{} {}", k.center_hz, t.center_hz());
        // a part of the carrier without the block names nothing
        assert!(cells(&through(t.ssb_hz + 33e6), 20e6, t.ssb_hz + 33e6, -9.5e6, 9.5e6).is_empty());
    }

    #[test]
    fn a_cell_that_works_only_with_lte_has_no_sib1() {
        let t = Tx { k_ssb: 31, ..tx() };
        let iq = received(&t, 5, 0.3, 20e6, t.center_hz(), 0.0);
        let cs = cells(&iq, 20e6, t.center_hz(), -5e6, 5e6);
        assert_eq!(cs[0].mib.as_ref().map(|m| m.k_ssb), Some(31));
        assert!(cs[0].sib1.is_none() && !cs[0].cut_off);
    }

    #[test]
    fn a_narrow_receiver_still_names_the_cell() {
        // 2.4 MS/s hold the PSS and SSS but not the broadcast channel
        let t = tx();
        let iq = received(&t, 5, 0.3, 2.4e6, t.ssb_hz + 60e3, 3.0);
        let cs = cells(&iq, 2.4e6, t.ssb_hz + 60e3, -4e6, 4e6);
        assert_eq!((cs.len(), cs[0].pci, cs[0].cut_off), (1, 417, true));
    }

    #[test]
    fn noise_and_lte_are_not_nr() {
        let lte = crate::lte::tests::synth_downlink(101, 60, 0.1, 5);
        let y = resample_poly(&lte, 2_400_000, 1_920_000);
        assert!(cells(&y, 2.4e6, 806e6, -4e6, 4e6).is_empty());
        let t = Tx { load: 1.0, ..tx() };
        let (x, rate) = t.downlink(5, 30.0, 4);
        assert!(cells(&x, rate, t.center_hz(), -5e6, 5e6).is_empty());
    }

    #[test]
    fn small_rules() {
        assert_eq!(raster(775.2e6, 775.4e6).iter().map(|r| r.0).collect::<Vec<_>>(), [1937, 1938]);
        // 48 resource blocks at 15 kHz: the size every description of DCI 1_0 gives
        assert_eq!((dci_size(24), dci_size(48), dci_size(96)), (37, 39, 41));
        // the longest SIB1 a phone has to take is 2976 bits
        assert!(TBS.contains(&2976));
        assert_eq!(candidates(8), [(4, 0), (4, 0), (4, 4), (4, 4), (8, 0), (8, 0)]);
    }
}
