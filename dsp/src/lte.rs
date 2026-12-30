//! LTE cell identities (PCI) from the PSS and SSS every cell broadcasts every 5 ms (3GPP TS 36.211 §6.11).
//! Only these open synchronisation signals are read; PCI = 3·N1 + N2.
//!
//! The carrier is shifted to zero and resampled to 1.92 MS/s (a 128-point FFT covers the central 62 subcarriers),
//! correlated with the three PSS (Zadoff–Chu roots 25/29/34) summed every 5 ms, then the SSS is equalised with the
//! PSS channel and voted over 168 × 2 sequences. Where the SSS sits says the duplex mode: one symbol before the
//! PSS in FDD, three in TDD (the PSS opens the special subframe there), normal CP in both.

use std::collections::HashMap;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

pub const FS_L: f64 = 1.92e6;
const N: usize = 128;
const PERIOD: usize = 9600; // 5 ms at 1.92 MS/s
const SSS_BEFORE: usize = 137; // FDD: one symbol (128) plus a normal cyclic prefix (9) earlier
/// TDD: the SSS ends subframe 0 (or 5), the PSS is the third symbol of subframe 1 (or 6): 137 + 138 + 137.
const SSS_BEFORE_TDD: usize = 412;
/// How far the PSS has to stand over the median (`pss_strength`) for a carrier. A busy one sends its data as strong as
/// the PSS, whose 62 subcarriers then add up to some 62 times the median and hardly more, less with noise: a threshold
/// of 63 lost every other synthetic one. Noise alone stays under 12, and what else correlates (Wi-Fi, Bluetooth,
/// analogue video) has no SSS.
pub const MIN_PSS: f32 = 45.0;

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    pub pci: u16,
    pub n1: u16,
    pub n2: u8,
    /// PSS correlation power over its median (all offsets in 5 ms), dB.
    pub above_db: f32,
    /// SSS votes agreeing with the chosen N1 (subframes 0 and 5 together), out of all PSS periods.
    pub sss_votes: u32,
    pub sss_total: u32,
    /// The SSS sat where TDD puts it.
    pub tdd: bool,
    /// Measured on its reference signals (`lte_cell::measure`): RSRP against the strongest cell on the carrier, since
    /// the receiver's gain is not known, RSRQ and SINR, dB.
    pub rsrp_db: Option<f32>,
    pub rsrq_db: Option<f32>,
    pub sinr_db: Option<f32>,
    /// Where its PSS starts at 1.92 MS/s.
    #[serde(skip)]
    pub pos: usize,
}

/// 62 values onto 128 FFT bins: −31…−1 and +1…+31 (DC empty). Returns the bins' indices too.
fn bins_of(d: &[Complex32]) -> (Vec<Complex32>, Vec<usize>) {
    let mut x = vec![Complex32::default(); N];
    let idx: Vec<usize> = (-31i32..0).chain(1..32).map(|k| k.rem_euclid(N as i32) as usize).collect();
    for (v, &i) in d.iter().zip(&idx) {
        x[i] = *v;
    }
    (x, idx)
}

pub(crate) fn pss(n2: u8) -> Vec<Complex32> {
    let u = [25.0, 29.0, 34.0][n2 as usize];
    (0..62)
        .map(|n| {
            let n = n as f64;
            let ph = if n <= 30.0 { -std::f64::consts::PI * u * n * (n + 1.0) / 63.0 } else { -std::f64::consts::PI * u * (n + 1.0) * (n + 2.0) / 63.0 };
            Complex32::from_polar(1.0, ph as f32)
        })
        .collect()
}

fn mseq(taps: &[usize]) -> [f32; 31] {
    let mut x = vec![0u8, 0, 0, 0, 1];
    for i in 0..26 {
        x.push(taps.iter().map(|t| x[i + t]).sum::<u8>() % 2);
    }
    let mut out = [0f32; 31];
    for (o, v) in out.iter_mut().zip(x) {
        *o = 1.0 - 2.0 * v as f32;
    }
    out
}

/// SSS for N1, N2 in subframe 0 (`first`) or 5.
pub fn sss(n1: u16, n2: u8, first: bool) -> [f32; 62] {
    let (s_t, c_t, z_t) = (mseq(&[2, 0]), mseq(&[3, 0]), mseq(&[4, 2, 1, 0]));
    let n1 = n1 as usize;
    let qp = n1 / 30;
    let q = (n1 + qp * (qp + 1) / 2) / 30;
    let mp = n1 + q * (q + 1) / 2;
    let m0 = mp % 31;
    let m1 = (m0 + mp / 31 + 1) % 31;
    let n2 = n2 as usize;
    let mut d = [0f32; 62];
    for n in 0..31 {
        let (s0, s1) = (s_t[(n + m0) % 31], s_t[(n + m1) % 31]);
        let (c0, c1) = (c_t[(n + n2) % 31], c_t[(n + n2 + 3) % 31]);
        let (z0, z1) = (z_t[(n + m0 % 8) % 31], z_t[(n + m1 % 8) % 31]);
        if first {
            d[2 * n] = s0 * c0;
            d[2 * n + 1] = s1 * c1 * z0;
        } else {
            d[2 * n] = s1 * c0;
            d[2 * n + 1] = s0 * c1 * z1;
        }
    }
    d
}

/// Time-domain PSS (no CP): ifft(bins) · √N.
fn pss_time(n2: u8) -> Vec<Complex32> {
    let (mut x, _) = bins_of(&pss(n2));
    FftPlanner::<f32>::new().plan_fft_inverse(N).process(&mut x);
    let k = 1.0 / (N as f32).sqrt();
    x.iter().map(|v| v * k).collect()
}

/// Shifts the carrier at `offset_hz` to zero and resamples to 1.92 MS/s: first an integer decimation to about
/// 2.5 MS/s (cheap), then a short rational step. Going there in one step takes a filter
/// too long for a browser (10 001 taps for 20 → 1.92 MS/s).
pub fn to_lte_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let d = ((fs / 2.4e6).floor() as usize).max(1);
    let (x, fs2) = if d > 1 {
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, 1.0e6, fs), d).process(&x, &mut y);
        (y, fs / d as f64)
    } else {
        (x, fs)
    };
    resample_poly(&x, FS_L.round() as usize, fs2.round() as usize)
}

/// |correlation|² of y with a template, for every start position where the template fits.
fn correlate(y: &[Complex32], t: &[Complex32]) -> Vec<f32> {
    let n = (y.len() + t.len()).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let mut a = vec![Complex32::default(); n];
    a[..y.len()].copy_from_slice(y);
    let mut b = vec![Complex32::default(); n];
    b[..t.len()].copy_from_slice(t);
    fwd.process(&mut a);
    fwd.process(&mut b);
    for (p, q) in a.iter_mut().zip(&b) {
        *p *= q.conj();
    }
    planner.plan_fft_inverse(n).process(&mut a);
    let k = 1.0 / n as f32;
    a[..y.len() - t.len() + 1].iter().map(|v| (v * k).norm_sqr()).collect()
}

/// For each N2: PSS peaks within the 5 ms period as (position, power per period, ratio over the median).
pub fn find_pss(y: &[Complex32]) -> Vec<(u8, Vec<(usize, f32, f32)>)> {
    let mut out = Vec::new();
    for n2 in 0..3u8 {
        if y.len() < PERIOD + N {
            out.push((n2, Vec::new()));
            continue;
        }
        let c = correlate(y, &pss_time(n2));
        let k = c.len() / PERIOD;
        let mut fold = vec![0f32; PERIOD];
        for r in 0..k {
            for (f, v) in fold.iter_mut().zip(&c[r * PERIOD..(r + 1) * PERIOD]) {
                *f += v;
            }
        }
        let mut sorted = fold.clone();
        sorted.sort_by(f32::total_cmp);
        let med = sorted[PERIOD / 2].max(1e-30);
        let max = sorted[PERIOD - 1];
        let mut order: Vec<usize> = (0..PERIOD).collect();
        order.sort_by(|&a, &b| fold[b].total_cmp(&fold[a]));
        let mut peaks: Vec<(usize, f32, f32)> = Vec::new();
        for i in order {
            if fold[i] < 0.25 * max || fold[i] < 12.0 * med || peaks.len() >= 3 {
                break;
            }
            if peaks.iter().all(|&(j, _, _)| i.abs_diff(j).min(PERIOD - i.abs_diff(j)) > 40) {
                peaks.push((i, fold[i] / k as f32, fold[i] / med));
            }
        }
        out.push((n2, peaks));
    }
    out
}

/// SSS votes at every PSS position, the SSS `before` samples earlier: (N1, subframe 0 or 5) → count.
fn read_sss(y: &[Complex32], n2: u8, pos: usize, before: usize) -> HashMap<(u16, u8), u32> {
    let mut votes = HashMap::new();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let (x_pss, idx) = bins_of(&pss(n2));
    let table: Vec<[f32; 62]> = [true, false].iter().flat_map(|&first| (0..168).map(move |n1| sss(n1, n2, first))).collect();
    let mut p = pos;
    while p + N <= y.len() {
        if p >= before {
            let mut yp = y[p..p + N].to_vec();
            let mut ys = y[p - before..p - before + N].to_vec();
            fft.process(&mut yp);
            fft.process(&mut ys);
            // complex: a frequency error turns the SSS against the PSS channel by 2π·f·Δt (Δt of 3 symbols in
            // TDD makes 1 kHz half a turn); no SSS is the negative of another, so the magnitude decides
            let z: Vec<Complex32> = idx
                .iter()
                .map(|&i| {
                    let h = yp[i] / x_pss[i];
                    ys[i] * h.conj()
                })
                .collect();
            let (best, _) = table
                .iter()
                .enumerate()
                .map(|(j, s)| (j, s.iter().zip(&z).map(|(a, b)| b * *a).sum::<Complex32>().norm_sqr()))
                .fold((0, f32::NEG_INFINITY), |m, x| if x.1 > m.1 { x } else { m });
            *votes.entry(((best % 168) as u16, if best < 168 { 0 } else { 5 })).or_default() += 1;
        }
        p += PERIOD;
    }
    votes
}

/// Cells on one carrier (already at 1.92 MS/s and centred). The SSS is read where FDD and where TDD put it; the
/// place where the periods agree on one N1 wins (elsewhere sits data, whose votes scatter), FDD on a tie.
pub fn cells(y: &[Complex32]) -> Vec<Cell> {
    let mut out = Vec::new();
    for (n2, peaks) in find_pss(y) {
        for (pos, _power, ratio) in peaks {
            let mut best: Option<(u16, u32, u32, bool)> = None;
            for (tdd, before) in [(false, SSS_BEFORE), (true, SSS_BEFORE_TDD)] {
                let votes = read_sss(y, n2, pos, before);
                let total: u32 = votes.values().sum();
                let mut per_n1: HashMap<u16, u32> = HashMap::new();
                for (&(n1, _), &n) in &votes {
                    *per_n1.entry(n1).or_default() += n;
                }
                // the lowest N1 among equal counts, so the choice does not depend on the hash order
                let top = per_n1.iter().map(|(&n1, &n)| (n, std::cmp::Reverse(n1))).max();
                if let Some((n, std::cmp::Reverse(n1))) = top {
                    if best.is_none_or(|b| n > b.1) {
                        best = Some((n1, n, total, tdd));
                    }
                }
            }
            if let Some((n1, n, total, tdd)) = best {
                out.push(Cell {
                    pci: 3 * n1 + n2 as u16,
                    n1,
                    n2,
                    above_db: 10.0 * ratio.log10(),
                    sss_votes: n,
                    sss_total: total,
                    tdd,
                    rsrp_db: None,
                    rsrq_db: None,
                    sinr_db: None,
                    pos,
                });
            }
        }
    }
    out
}

/// Strongest PSS ratio for a carrier at `offset_hz`, from the first `seconds` (the 100 kHz raster scan).
pub fn pss_strength(iq: &[Complex32], fs: f64, offset_hz: f64, seconds: f64) -> f32 {
    let n = iq.len().min((fs * seconds) as usize);
    let y = to_lte_rate(&iq[..n], fs, offset_hz);
    find_pss(&y).iter().flat_map(|(_, p)| p.iter().map(|x| x.2)).fold(0.0, f32::max)
}

/// Downlink band and EARFCN (3GPP TS 36.101) for a frequency in Hz: of the FDD bands seen in Europe so far, or of
/// the TDD bands. Where bands overlap the first listed is taken: a guess, which the band SIB1 names overrides.
pub fn earfcn(freq_hz: f64, tdd: bool) -> Option<(&'static str, u32)> {
    channel(freq_hz, tdd, None)
}

/// The same in the band `named`, if any.
fn channel(freq_hz: f64, tdd: bool, named: Option<&str>) -> Option<(&'static str, u32)> {
    const FDD: [(&str, f64, f64, u32); 11] = [
        ("B20", 791.0, 821.0, 6150),
        ("B28", 758.0, 788.0, 9210),
        ("B8", 925.0, 960.0, 3450),
        ("B3", 1805.0, 1880.0, 1200),
        ("B1", 2110.0, 2170.0, 0),
        ("B7", 2620.0, 2690.0, 2750),
        ("B87", 420.0, 425.0, 70546),
        ("B88", 422.0, 427.0, 70596),
        ("B31", 462.5, 467.5, 9870),
        ("B72", 461.0, 466.0, 68936),
        ("B73", 460.0, 465.0, 68986),
    ];
    const TDD: [(&str, f64, f64, u32); 12] = [
        ("B38", 2570.0, 2620.0, 37750),
        ("B40", 2300.0, 2400.0, 38650),
        ("B41", 2496.0, 2690.0, 39650),
        ("B39", 1880.0, 1920.0, 38250),
        ("B34", 2010.0, 2025.0, 36200),
        ("B42", 3400.0, 3600.0, 41590),
        ("B43", 3600.0, 3800.0, 43590),
        ("B48", 3550.0, 3700.0, 55240),
        ("B33", 1900.0, 1920.0, 36000),
        ("B37", 1910.0, 1930.0, 37550),
        ("B35", 1850.0, 1910.0, 36350),
        ("B36", 1930.0, 1990.0, 36950),
    ];
    let f = freq_hz / 1e6;
    let bands: &[(&str, f64, f64, u32)] = if tdd { &TDD } else { &FDD };
    let fits = |(n, lo, hi, _): &&(&str, f64, f64, u32)| (*lo..=*hi).contains(&f) && named.is_none_or(|x| x == *n);
    bands.iter().find(fits).map(|(n, lo, _, off)| (*n, (off + ((f - lo) * 10.0).round() as u32)))
}

/// Blocks of occupied spectrum between `lo_off` and `hi_off` (offsets from the capture centre, Hz): runs at most
/// 12 dB under the loudest part, at least 0.9 MHz wide, as (start, end) offsets.
fn occupied_blocks(iq: &[Complex32], fs: f64, lo_off: f64, hi_off: f64) -> Vec<(f64, f64)> {
    const M: usize = 1024;
    let n = iq.len().min((fs * 0.04) as usize);
    let fft = FftPlanner::<f32>::new().plan_fft_forward(M);
    let win = crate::sweep::hann(M);
    let mut psd = vec![0f32; M];
    let mut blocks = 0;
    for b in iq[..n].chunks_exact(M) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + M / 2) % M] += v.norm_sqr();
        }
        blocks += 1;
    }
    if blocks == 0 {
        return Vec::new();
    }
    let bin = fs / M as f64;
    let off = |k: usize| (k as f64 - (M / 2) as f64) * bin;
    let db: Vec<f32> = (0..M)
        .map(|k| {
            let (a, z) = (k.saturating_sub(2), (k + 3).min(M));
            10.0 * (psd[a..z].iter().sum::<f32>() / (z - a) as f32 + 1e-20).log10()
        })
        .collect();
    let lo = (lo_off - 0.5e6).max(-fs / 2.0 + 0.3e6);
    let hi = (hi_off + 0.5e6).min(fs / 2.0 - 0.3e6);
    let region: Vec<usize> = (0..M).filter(|&k| (lo..=hi).contains(&off(k))).collect();
    if region.is_empty() {
        return Vec::new();
    }
    let mut levels: Vec<f32> = region.iter().map(|&k| db[k]).collect();
    levels.sort_by(f32::total_cmp);
    let thr = levels[levels.len() * 9 / 10] - 12.0;
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let mut gap = 0;
    for (i, &k) in region.iter().enumerate() {
        let on = db[k] >= thr;
        match (on, start) {
            (true, None) => {
                start = Some(k);
                gap = 0;
            }
            (true, Some(_)) => gap = 0,
            (false, Some(a)) => {
                gap += 1;
                // a dip of a few bins (the unused DC subcarrier, a fade) does not end the block
                if gap > 3 || i + 1 == region.len() {
                    let z = k - gap;
                    if off(z) - off(a) >= 0.9e6 {
                        out.push((off(a), off(z)));
                    }
                    start = None;
                }
            }
            (false, None) => {}
        }
    }
    if let Some(a) = start {
        let z = *region.last().unwrap();
        if off(z) - off(a) >= 0.9e6 {
            out.push((off(a), off(z)));
        }
    }
    out
}

/// Occupied widths of LTE carriers (90% of 3, 5, 10, 15, 20 MHz).
const OCCUPIED: [f64; 5] = [2.7e6, 4.5e6, 9.0e6, 13.5e6, 18.0e6];

/// LTE carriers inside the band `lo_off`…`hi_off` (offsets from `center_hz`), strongest first. Neighbouring
/// operators' carriers often touch, so a block of occupied spectrum can hold several: candidates sit one
/// standard carrier width in from either edge of each block (and in its middle), are searched ±200 kHz on the
/// raster and confirmed by the PSS and SSS; a carrier with confirmed cells covers its width and the candidates
/// inside it are skipped. One without (the PSS also correlates a few raster points off the true one, where the
/// SSS then disagrees) covers nothing: when the band lies inside a wider carrier, a candidate near its middle
/// must still get its turn. Such carriers are reported only where no confirmed one sits.
pub fn carriers_in(iq: &[Complex32], fs: f64, center_hz: f64, lo_off: f64, hi_off: f64) -> Vec<Carrier> {
    let mut blocks = occupied_blocks(iq, fs, lo_off, hi_off);
    if blocks.is_empty() {
        blocks.push((lo_off, hi_off));
    }
    let mut out: Vec<Carrier> = Vec::new();
    let mut weak: Vec<Carrier> = Vec::new();
    for (a, z) in blocks {
        let mut cands: Vec<(f64, f64)> = Vec::new();
        for o in OCCUPIED.into_iter().filter(|&o| o <= z - a + 0.4e6) {
            cands.push((a + o / 2.0, o));
            cands.push((z - o / 2.0, o));
        }
        cands.push(((a + z) / 2.0, z - a));
        let mut covered: Vec<(f64, f64)> = Vec::new();
        let mut tried: Vec<f64> = Vec::new();
        for (c, o) in cands {
            if covered.iter().any(|&(l, h)| c >= l && c <= h) || tried.iter().any(|t| (t - c).abs() < 150e3) {
                continue;
            }
            tried.push(c);
            if let Some(mut k) = decode_near(iq, fs, center_hz, c, 200e3) {
                k.occupied_hz = o;
                if k.cells.is_empty() {
                    weak.push(k);
                    continue;
                }
                let at = k.freq_hz - center_hz;
                covered.push((at - o / 2.0, at + o / 2.0));
                if out.iter().all(|x| (x.freq_hz - k.freq_hz).abs() > 50e3) {
                    out.push(k);
                }
            }
        }
    }
    for w in weak {
        let inside = out.iter().any(|x| (x.freq_hz - w.freq_hz).abs() <= x.occupied_hz.max(1.08e6) / 2.0);
        if !inside && out.iter().all(|x| (x.freq_hz - w.freq_hz).abs() > 1e6) {
            out.push(w);
        }
    }
    out.sort_by(|a, b| {
        let s = |c: &Carrier| c.cells.first().map_or(0.0, |x| x.above_db);
        s(b).total_cmp(&s(a))
    });
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        fn gauss(&mut self) -> f32 {
            ((-2.0 * self.next().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.next()).cos()) as f32
        }
    }

    /// A downlink at 1.92 MS/s: 14 symbols per ms with normal CP (10 + 9 × 6 samples per slot), random QPSK on
    /// 72 central carriers, PSS and SSS in the last two symbols of slots 0 and 10 (subframes 0 and 5).
    pub fn synth_downlink(pci: u16, ms: usize, noise: f32, seed: u64) -> Vec<Complex32> {
        synth_downlink_duplex(pci, ms, noise, seed, false)
    }

    /// The same in FDD or TDD. TDD is uplink–downlink configuration 2 (D S U D D D S U D D): the SSS ends
    /// subframes 0 and 5, the PSS is the third symbol of subframes 1 and 6, only the first 10 symbols of those two
    /// special subframes are sent (DwPTS) and the uplink subframes are silent.
    pub fn synth_downlink_duplex(pci: u16, ms: usize, noise: f32, seed: u64, tdd: bool) -> Vec<Complex32> {
        let (n1, n2) = (pci / 3, (pci % 3) as u8);
        let mut rng = Rng(seed);
        let ifft = FftPlanner::<f32>::new().plan_fft_inverse(N);
        let mut out = Vec::new();
        for slot in 0..ms * 2 {
            for sym in 0..7 {
                let cp = if sym == 0 { 10 } else { 9 };
                let mut x = vec![Complex32::default(); N];
                let slot_in_frame = slot % 20;
                let sf = slot_in_frame / 2;
                let (sss_at, pss_at) = if tdd { ((1, 6), (2, 2)) } else { ((0, 5), (0, 6)) };
                let half = |s: usize| s == slot_in_frame || s + 10 == slot_in_frame;
                let silent = tdd && (sf == 2 || sf == 7 || ((sf == 1 || sf == 6) && (slot_in_frame % 2) * 7 + sym >= 10));
                if silent {
                } else if half(pss_at.0) && sym == pss_at.1 {
                    x = bins_of(&pss(n2)).0;
                } else if half(sss_at.0) && sym == sss_at.1 {
                    let d: Vec<Complex32> = sss(n1, n2, slot_in_frame < 10).iter().map(|&v| Complex32::new(v, 0.0)).collect();
                    x = bins_of(&d).0;
                } else {
                    for k in (-36i32..0).chain(1..37) {
                        x[k.rem_euclid(N as i32) as usize] = Complex32::new(
                            if rng.next() < 0.5 { 0.7 } else { -0.7 },
                            if rng.next() < 0.5 { 0.7 } else { -0.7 },
                        );
                    }
                }
                ifft.process(&mut x);
                let k = 1.0 / (N as f32).sqrt();
                let s: Vec<Complex32> = x.iter().map(|v| v * k).collect();
                out.extend_from_slice(&s[N - cp..]);
                out.extend_from_slice(&s);
            }
        }
        out.iter().map(|v| v + Complex32::new(noise * rng.gauss(), noise * rng.gauss())).collect()
    }

    #[test]
    fn sss_sequences_are_distinct() {
        let a = sss(123, 1, true);
        let b = sss(124, 1, true);
        let c = sss(123, 1, false);
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn finds_the_pci_of_a_synthetic_cell() {
        let y = synth_downlink(370, 60, 0.3, 1);
        let cells = cells(&y);
        let best = cells.iter().max_by(|a, b| a.above_db.total_cmp(&b.above_db)).expect("a cell");
        assert_eq!(best.pci, 370, "{cells:?}");
        assert!(best.sss_votes * 2 > best.sss_total, "{best:?}");
        assert!(!best.tdd, "{best:?}");
    }

    #[test]
    fn finds_the_pci_and_the_duplex_of_a_tdd_cell() {
        for (pci, seed) in [(370u16, 4u64), (29, 5), (503, 6)] {
            let y = synth_downlink_duplex(pci, 60, 0.3, seed, true);
            let cells = cells(&y);
            let best = cells.iter().max_by(|a, b| a.above_db.total_cmp(&b.above_db)).expect("a cell");
            assert_eq!((best.pci, best.tdd), (pci, true), "{cells:?}");
            assert!(best.sss_votes * 2 > best.sss_total, "{best:?}");
        }
    }

    #[test]
    fn finds_the_pci_after_resampling_from_20_msps() {
        // up to 20 MS/s with a 1.5 MHz offset, then back through to_lte_rate
        let y = synth_downlink(405, 40, 0.2, 2);
        let mut up = resample_poly(&y, 500, 48);
        Mixer::new(-1.5e6, 20e6).process(&mut up);
        let back = to_lte_rate(&up, 20e6, 1.5e6);
        let pcis: Vec<u16> = cells(&back).iter().map(|c| c.pci).collect();
        assert!(pcis.contains(&405), "{pcis:?}");
        // a Zadoff–Chu sequence shifted in frequency looks like one shifted in time, so 300 kHz off the carrier
        // still correlates; the scan must simply find the true raster point strongest
        let on = pss_strength(&up, 20e6, 1.5e6, 0.04);
        let off = pss_strength(&up, 20e6, 1.2e6, 0.04);
        assert!(on > 60.0 && on > off * 1.5, "on {on}, off {off}");
    }

    #[test]
    fn earfcn_matches_lte_py() {
        assert_eq!(earfcn(803.5e6, false), Some(("B20", 6275)));
        assert_eq!(earfcn(796.0e6, false), Some(("B20", 6200)));
        assert_eq!(earfcn(100e6, false), None);
        assert_eq!(earfcn(2595e6, true), Some(("B38", 38000)));
        assert_eq!(earfcn(2350e6, true), Some(("B40", 39150)));
        assert_eq!(earfcn(2595e6, false), None);
        // two bands lie over each other here
        assert_eq!(earfcn(423.7e6, false), Some(("B87", 70583)));
        assert_eq!(channel(423.7e6, false, Some("B88")), Some(("B88", 70613)));
        assert_eq!(channel(423.7e6, false, Some("B20")), None);
        // and three here
        assert_eq!(earfcn(465.0e6, false), Some(("B31", 9895)));
        assert_eq!(earfcn(461.8e6, false), Some(("B72", 68944)));
        assert_eq!(earfcn(460.7e6, false), Some(("B73", 68993)));
        assert_eq!(channel(463.5e6, false, Some("B72")), Some(("B72", 68961)));
        assert_eq!(channel(463.5e6, false, Some("B73")), Some(("B73", 69021)));
    }
}

/// A recognised LTE carrier: where it is, its band and EARFCN, and the cells heard on it.
#[derive(Clone, Debug, Serialize)]
pub struct Carrier {
    pub freq_hz: f64,
    /// Width of the occupied block it was found in (0 when searched blind), Hz.
    pub occupied_hz: f64,
    pub band: Option<String>,
    pub earfcn: Option<u32>,
    /// Time division duplex (the strongest cell's SSS said so).
    pub tdd: bool,
    pub cells: Vec<Cell>,
    /// MIB and SIB1 of the strongest cell, when the capture held enough of the carrier to read them.
    pub cell: Option<crate::lte_cell::CellInfo>,
}

/// Looks for an LTE carrier near `offset_hz` (±`span_hz` on the 100 kHz raster; the band centre from the sweep is
/// only approximate) and reads its cells. Cells whose SSS agrees in fewer than 40% of periods are dropped: below
/// that the vote is close to random (an 80 ms capture has only 16).
pub fn decode_near(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64, span_hz: f64) -> Option<Carrier> {
    let raster = |hz: f64| (hz / 100e3).round() * 100e3;
    let abs = raster(center_hz + offset_hz);
    let steps = (span_hz / 100e3).round() as i64;
    let (best, strength) = (-steps..=steps)
        .map(|k| abs + k as f64 * 100e3)
        .filter(|f| (f - center_hz).abs() < fs / 2.0 - 1e6)
        .map(|f| (f, pss_strength(iq, fs, f - center_hz, 0.06)))
        .fold((abs, 0f32), |m, x| if x.1 > m.1 { x } else { m });
    if strength < MIN_PSS {
        return None;
    }
    let y = to_lte_rate(iq, fs, best - center_hz);
    let mut cs: Vec<Cell> = cells(&y).into_iter().filter(|c| c.sss_votes as f32 >= 0.4 * c.sss_total as f32).collect();
    cs.sort_by(|a, b| b.above_db.total_cmp(&a.above_db));
    crate::lte_cell::measure(&y, &mut cs);
    let tdd = cs.first().is_some_and(|c| c.tdd);
    let e = earfcn(best, tdd);
    Some(Carrier { freq_hz: best, occupied_hz: 0.0, band: e.map(|x| x.0.into()), earfcn: e.map(|x| x.1), tdd, cells: cs, cell: None })
}

impl Carrier {
    /// Takes the band that the cell's SIB1 names over the one guessed from the frequency.
    pub fn settle_band(&mut self) {
        let Some(n) = self.cell.as_ref().and_then(|c| c.sib1.as_ref()?.band) else { return };
        let name = format!("B{n}");
        if self.band.as_ref() != Some(&name) {
            self.earfcn = channel(self.freq_hz, self.tdd, Some(&name)).map(|x| x.1);
            self.band = Some(name);
        }
    }
}
