//! What a signal looks like where its receiver decides: the points of its constellation, or for frequency shift keying
//! the frequency at each symbol, and how far they lie from where they belong. The signal's card draws them. A decoder
//! that confirmed a signal hands over the symbols it decided on, on its carrier and its clock, and this file measures
//! them.
//!
//! The measure is the modulation error ratio (ETSI TR 101 290, clause 9.11): MER = 10·log10(Σ|ideal|² / Σ|error|²),
//! each point taken for the nearest ideal one after the gain that fits them best. With a good receiver it is the
//! signal-to-noise ratio at the decisions. A filter, clock or carrier that is off pulls it down, and the picture shows
//! smeared, stretched or turning clouds. A point decided wrongly lies nearer another ideal one, so on a weak signal
//! (below about 6 dB for QPSK) the number reads a little high.

use rustfft::num_complex::Complex32;
use serde::Serialize;

/// Fewer symbols than this say too little.
const LEAST: usize = 48;
/// At most this many points go to the card; MER counts all of them.
const SHOWN: usize = 640;
/// The points as integers: one unit of an ideal constellation with a mean power of one.
pub const UNIT: f32 = 40.0;
/// MER is not given above this: the rest is the 8-bit converter and rounding.
const MOST_DB: f32 = 45.0;
/// Symbols over which the carrier's phase is followed (an odd number, the symbol in the middle).
const WINDOW: usize = 33;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Constellation {
    /// bpsk, qpsk, oqpsk, pi4_dqpsk, dqpsk, d8psk, sdpsk, qam16, qam64, fsk4
    pub modulation: &'static str,
    /// Two numbers a point (I and Q), or one: the frequency, for frequency shift keying.
    pub dims: u8,
    /// Points from the whole capture, `dims` numbers each, UNIT to a unit.
    pub points: Vec<i8>,
    /// Where they belong, the same way.
    pub ideal: Vec<i8>,
    pub mer_db: f32,
    /// Symbols measured.
    pub symbols: u32,
    /// The carrier it was read on, where one capture holds several (LTE, 5G).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freq_hz: Option<f64>,
    /// Measured on a modulation the signal alone suggested (blind.rs), not on a decoder's word.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blind: bool,
}

/// `m` phases a turn, the first at `first` radians.
pub fn phases(m: usize, first: f32) -> Vec<Complex32> {
    (0..m).map(|k| Complex32::from_polar(1.0, first + k as f32 * std::f32::consts::TAU / m as f32)).collect()
}

/// Square QAM of `m` points (16, 64), with a mean power of one.
pub fn square(m: usize) -> Vec<Complex32> {
    let side = (m as f32).sqrt().round() as i32;
    let axis: Vec<f32> = (0..side).map(|i| (2 * i - side + 1) as f32).collect();
    let pts: Vec<Complex32> = axis.iter().flat_map(|&q| axis.iter().map(move |&i| Complex32::new(i, q))).collect();
    let p = pts.iter().map(|v| v.norm_sqr()).sum::<f32>() / pts.len() as f32;
    pts.iter().map(|v| v / p.sqrt()).collect()
}

/// `m` equally spaced levels on the real axis (four: ±1 and ±3), with a mean power of one.
pub fn levels(m: usize) -> Vec<Complex32> {
    let pts: Vec<f32> = (0..m).map(|i| (2 * i as i32 - m as i32 + 1) as f32).collect();
    let p = pts.iter().map(|v| v * v).sum::<f32>() / m as f32;
    pts.iter().map(|v| Complex32::new(v / p.sqrt(), 0.0)).collect()
}

fn nearest(v: Complex32, ideal: &[Complex32]) -> Complex32 {
    *ideal.iter().min_by(|a, b| (v - **a).norm_sqr().total_cmp(&(v - **b).norm_sqr())).unwrap()
}

fn to_i8(v: f32) -> i8 {
    (v * UNIT).round().clamp(-127.0, 127.0) as i8
}

/// Symbols measured against the ideal points: scaled to them, the MER over all of them, and a share spread over the
/// capture for the card. For FSK the levels go in as real numbers, with what a tuning error adds taken off.
pub fn measure(modulation: &'static str, dims: u8, points: &[Complex32], ideal: &[Complex32]) -> Option<Constellation> {
    let pts: Vec<Complex32> = points.iter().copied().filter(|v| v.re.is_finite() && v.im.is_finite()).collect();
    if pts.len() < LEAST || ideal.is_empty() {
        return None;
    }
    let energy: f32 = pts.iter().map(|v| v.norm_sqr()).sum();
    if energy <= 0.0 {
        return None;
    }
    // the gain that fits the points best, the decisions taken again with it a few times
    let mut g = (pts.len() as f32 / energy).sqrt();
    for _ in 0..4 {
        let fit: f32 = pts.iter().map(|v| (v.conj() * nearest(v * g, ideal)).re).sum();
        if fit <= 0.0 {
            return None;
        }
        g = fit / energy;
    }
    let (mut sig, mut err) = (0f32, 0f32);
    for v in &pts {
        let d = nearest(v * g, ideal);
        sig += d.norm_sqr();
        err += (v * g - d).norm_sqr();
    }
    let mer_db = (10.0 * (sig / err.max(sig * 1e-9)).log10()).min(MOST_DB);
    let shown = pts.len().min(SHOWN);
    let mut out = Vec::with_capacity(dims as usize * shown);
    for v in (0..shown).map(|i| pts[i * pts.len() / shown]) {
        out.push(to_i8(v.re * g));
        if dims == 2 {
            out.push(to_i8(v.im * g));
        }
    }
    let ideal = ideal.iter().flat_map(|v| if dims == 2 { vec![to_i8(v.re), to_i8(v.im)] } else { vec![to_i8(v.re)] }).collect();
    Some(Constellation { modulation, dims, points: out, ideal, mer_db, symbols: pts.len() as u32, freq_hz: None, blind: false })
}

/// Levels of frequency shift keying, in any unit, measured against `m` levels. What a tuning error adds, and the
/// scale, are fitted to the nearest levels a few times: data that is not spread evenly over the levels (idle words,
/// a preamble) would move a plain mean.
pub fn fsk(modulation: &'static str, values: &[f32], m: usize) -> Option<Constellation> {
    let v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let n = v.len() as f32;
    if v.len() < LEAST {
        return None;
    }
    let ideal: Vec<f32> = levels(m).iter().map(|l| l.re).collect();
    let nearest = |x: f32| *ideal.iter().min_by(|a, b| (x - **a).abs().total_cmp(&(x - **b).abs())).unwrap();
    // to begin with, the levels spread evenly: the mean is the offset, and the spread the scale of unit power
    let mut b = v.iter().sum::<f32>() / n;
    let mut a = (v.iter().map(|x| (x - b) * (x - b)).sum::<f32>() / n).sqrt();
    for _ in 0..4 {
        if a <= 0.0 {
            return None;
        }
        // least squares of v = a·d + b, d the nearest level of each
        let d: Vec<f32> = v.iter().map(|x| nearest((x - b) / a)).collect();
        let (sd, sdd) = (d.iter().sum::<f32>(), d.iter().map(|x| x * x).sum::<f32>());
        let (sv, sdv) = (v.iter().sum::<f32>(), d.iter().zip(&v).map(|(d, x)| d * x).sum::<f32>());
        let det = n * sdd - sd * sd;
        if det.abs() > 1e-9 * n * n {
            a = (n * sdv - sd * sv) / det;
        }
        b = (sv - a * sd) / n;
    }
    let pts: Vec<Complex32> = v.iter().map(|x| Complex32::new(x - b, 0.0)).collect();
    measure(modulation, 1, &pts, &levels(m))
}

/// Symbols of phase shift keying (`m` phases, the first at `first`), turned onto those phases. What is left of the
/// carrier's frequency and phase comes from the m-th power, which is the same for every symbol: the frequency over
/// the whole stretch, the phase over WINDOW symbols around each one. Only where the signal stands well over the noise
/// (bursts, and not the gaps between them), each stretch on its own. The phase is known only to a step of the
/// constellation, which looks the same either way.
pub fn onto_phases(s: &[Complex32], m: usize, first: f32) -> Vec<Complex32> {
    let mut out = Vec::new();
    for (a, b) in stretches(s) {
        let r = &s[a..b];
        let power = |v: &Complex32| {
            let n = v.norm();
            if n > 0.0 { (v / n).powi(m as i32) } else { Complex32::default() }
        };
        let u: Vec<Complex32> = r.iter().map(power).collect();
        let w = u.windows(2).map(|p| p[1] * p[0].conj()).sum::<Complex32>().arg() / m as f32;
        let r: Vec<Complex32> = r.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, -w * k as f32)).collect();
        let mut sum = vec![Complex32::default()];
        for v in r.iter().map(power) {
            let last = *sum.last().unwrap();
            sum.push(last + v);
        }
        let step = std::f32::consts::TAU / m as f32;
        let mut prev: Option<f32> = None;
        for (k, v) in r.iter().enumerate() {
            let (lo, hi) = (k.saturating_sub(WINDOW / 2), (k + WINDOW / 2 + 1).min(r.len()));
            let mut phi = ((sum[hi] - sum[lo]).arg() - m as f32 * first) / m as f32;
            // the m-th power knows the phase to a step: the one nearest the last
            if let Some(p) = prev {
                phi += ((p - phi) / step).round() * step;
            }
            prev = Some(phi);
            out.push(v * Complex32::from_polar(1.0, -phi));
        }
    }
    out
}

/// Stretches of at least 24 symbols where the power (over 8 symbols) is more than a quarter of what the strongest
/// tenth of them have: a continuous signal is one stretch, a burst is one each.
fn stretches(s: &[Complex32]) -> Vec<(usize, usize)> {
    const AVG: usize = 8;
    if s.len() < 24 {
        return Vec::new();
    }
    let mut acc = vec![0f32];
    for v in s {
        let last = *acc.last().unwrap();
        acc.push(last + v.norm_sqr());
    }
    let smooth: Vec<f32> = (0..s.len())
        .map(|k| {
            let (lo, hi) = (k.saturating_sub(AVG / 2), (k + AVG / 2).min(s.len()));
            (acc[hi] - acc[lo]) / (hi - lo) as f32
        })
        .collect();
    let mut sorted = smooth.clone();
    sorted.sort_by(f32::total_cmp);
    let top = sorted[sorted.len() * 9 / 10];
    let mut out = Vec::new();
    let mut k = 0;
    while k < s.len() {
        if smooth[k] <= 0.25 * top {
            k += 1;
            continue;
        }
        let a = k;
        while k < s.len() && smooth[k] > 0.25 * top {
            k += 1;
        }
        // the edges of a burst are half on, half off
        let (a, b) = (a + AVG / 2, k.saturating_sub(AVG / 2));
        if b >= a + 24 {
            out.push((a, b));
        }
    }
    out
}

/// Several captures' (or bursts') symbols together, at most `most` of them, spread over all.
pub(crate) fn keep(into: &mut Vec<Complex32>, more: &[Complex32], most: usize) {
    into.extend_from_slice(more);
    if into.len() > most {
        let step = into.len().div_ceil(most);
        *into = into.iter().step_by(step).copied().collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gaussian noise of unit variance in each part, near enough: four uniform numbers.
    fn noise(g: &mut crate::voice::Lcg) -> Complex32 {
        let n = |g: &mut crate::voice::Lcg| (0..4).map(|_| g.next()).sum::<f32>() * 3f32.sqrt();
        Complex32::new(n(g), n(g))
    }

    /// `n` random symbols of `ideal` with noise for a signal-to-noise ratio of `snr_db`.
    fn noisy(ideal: &[Complex32], n: usize, snr_db: f32, seed: u64) -> (Vec<Complex32>, Vec<usize>) {
        let mut g = crate::voice::Lcg(seed);
        let sigma = (10f32.powf(-snr_db / 10.0) / 2.0).sqrt();
        let picks: Vec<usize> = (0..n).map(|_| ((g.next() + 0.5) * ideal.len() as f32) as usize % ideal.len()).collect();
        (picks.iter().map(|&i| ideal[i] + noise(&mut g) * sigma).collect(), picks)
    }

    #[test]
    fn alphabets_have_unit_power() {
        for a in [phases(4, 0.7), square(16), square(64), levels(4), levels(2)] {
            let p = a.iter().map(|v| v.norm_sqr()).sum::<f32>() / a.len() as f32;
            assert!((p - 1.0).abs() < 1e-5, "{p}");
        }
        assert_eq!(levels(4).iter().map(|v| (v.re * 5f32.sqrt()).round() as i32).collect::<Vec<_>>(), [-3, -1, 1, 3]);
    }

    #[test]
    fn mer_is_the_signal_to_noise_ratio() {
        for (ideal, snr) in [(phases(4, std::f32::consts::FRAC_PI_4), 20.0), (square(16), 25.0), (square(64), 30.0), (phases(8, 0.0), 22.0)] {
            let (pts, _) = noisy(&ideal, 4000, snr, 3);
            // in any scale
            let pts: Vec<Complex32> = pts.iter().map(|v| v * 7.5).collect();
            let c = measure("x", 2, &pts, &ideal).unwrap();
            assert!((c.mer_db - snr).abs() < 1.0, "{} at {snr}", c.mer_db);
            assert_eq!(c.symbols, 4000);
            assert_eq!(c.points.len(), 2 * SHOWN);
            assert_eq!(c.ideal.len(), 2 * ideal.len());
        }
    }

    #[test]
    fn less_noise_more_mer() {
        let q = phases(4, std::f32::consts::FRAC_PI_4);
        let mer = |snr| measure("qpsk", 2, &noisy(&q, 2000, snr, 5).0, &q).unwrap().mer_db;
        assert!(mer(10.0) < mer(15.0) && mer(15.0) < mer(25.0));
    }

    #[test]
    fn four_level_fsk_with_an_offset() {
        let (pts, _) = noisy(&levels(4), 3000, 24.0, 9);
        // a tuning error and some gain, as an FM discriminator gives them
        let values: Vec<f32> = pts.iter().map(|v| 640.0 * v.re + 210.0).collect();
        let c = fsk("fsk4", &values, 4).unwrap();
        // the noise is half in the real part, which is all there is of it here
        assert!((c.mer_db - 27.0).abs() < 1.0, "{}", c.mer_db);
        assert_eq!(c.dims, 1);
        assert_eq!(c.ideal, [-54, -18, 18, 54]);
    }

    #[test]
    fn fsk_whose_data_favours_one_level() {
        // three of every four symbols on the upper level of two, as idle words and preambles leave them
        let ideal = levels(2);
        let (pts, picks) = noisy(&ideal, 4000, 24.0, 13);
        let kept = pts.iter().zip(&picks).enumerate().filter(|(k, (_, p))| **p == 1 || k % 3 == 0);
        let values: Vec<f32> = kept.map(|(_, (v, _))| 3.0 * v.re - 0.4).collect();
        let c = fsk("fsk2", &values, 2).unwrap();
        assert!((c.mer_db - 27.0).abs() < 1.0, "{}", c.mer_db);
        // a plain mean would have taken a third of the way between the levels for the offset
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!(mean > 1.0, "{mean}");
    }

    #[test]
    fn a_turning_carrier_is_taken_out() {
        for (m, first) in [(4, std::f32::consts::FRAC_PI_4), (8, 0.0), (2, 0.0)] {
            let ideal = phases(m, first);
            let (pts, _) = noisy(&ideal, 3000, 22.0, 11);
            // 0.3 % of the symbol rate off, and a phase that wanders
            let turned: Vec<Complex32> = pts.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(0.4, 1.1 + 0.019 * k as f32 + 0.2 * (k as f32 / 400.0).sin())).collect();
            let c = measure("x", 2, &onto_phases(&turned, m, first), &ideal).unwrap();
            assert!(c.mer_db > 19.5, "{m} phases: {}", c.mer_db);
            // without it the points lie on a ring (for eight phases a ring is 13 dB off them)
            let raw = measure("x", 2, &turned, &ideal).map_or(0.0, |c| c.mer_db);
            assert!(raw < c.mer_db - 6.0, "{raw}");
        }
    }

    #[test]
    fn only_the_bursts() {
        let q = phases(4, std::f32::consts::FRAC_PI_4);
        let mut g = crate::voice::Lcg(2);
        let mut s = Vec::new();
        for b in 0..5 {
            s.extend((0..200).map(|_| noise(&mut g) * 0.03));
            let (burst, _) = noisy(&q, 300, 20.0, 40 + b);
            let turn = Complex32::from_polar(1.0, b as f32);
            s.extend(burst.iter().map(|v| v * turn));
        }
        let on = onto_phases(&s, 4, std::f32::consts::FRAC_PI_4);
        assert!((5 * 280..=5 * 300).contains(&on.len()), "{}", on.len());
        assert!(measure("qpsk", 2, &on, &q).unwrap().mer_db > 18.5);
        // noise alone holds no stretch worth a picture, or a poor one
        let n: Vec<Complex32> = (0..2000).map(|_| noise(&mut g)).collect();
        assert!(measure("qpsk", 2, &onto_phases(&n, 4, std::f32::consts::FRAC_PI_4), &q).is_none_or(|c| c.mer_db < 6.0));
    }

    #[test]
    fn too_few_or_nothing() {
        let q = phases(4, 0.0);
        assert!(measure("x", 2, &q[..2], &q).is_none());
        assert!(measure("x", 2, &vec![Complex32::default(); 100], &q).is_none());
        assert!(fsk("fsk4", &[], 4).is_none());
    }

    #[test]
    fn kept_symbols_spread_over_all() {
        let mut v = Vec::new();
        for k in 0..10 {
            keep(&mut v, &vec![Complex32::new(k as f32, 0.0); 300], 1000);
        }
        assert!(v.len() <= 1000);
        assert!(v.iter().any(|c| c.re == 0.0) && v.iter().any(|c| c.re == 9.0));
    }
}
