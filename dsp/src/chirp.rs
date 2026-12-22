//! A carrier that sweeps: its frequency runs at a steady rate across a band and starts over, again and again, a
//! sawtooth. A GNSS jammer does this across 10 to 30 MHz around L1 every few tens of microseconds, so that it hits
//! every receiver's band many times a millisecond; FMCW radars do it too. The frequency of the carrier at each sample
//! (the turn of its phase from the one before) climbs in straight lines between drops of the whole span, and the
//! drops come at a steady rhythm. LoRa chirps as well, but its data moves every symbol's start, so its drops keep no
//! rhythm and it is left to its decoder.

use rustfft::num_complex::Complex32;
use serde::Serialize;

/// Samples looked at, at most.
const MOST: usize = 1 << 18;
/// Fewest drops, and how far their spacing may stray from its median.
const LEAST_DROPS: usize = 6;
const STEADY: f32 = 0.15;
/// How much of the frequency's spread between drops the straight lines must explain.
const STRAIGHT: f32 = 0.8;

#[derive(Clone, Debug, Serialize)]
pub struct Sweep {
    /// How fast the frequency runs, Hz a second: negative when it falls.
    pub rate_hz_s: f32,
    /// How often the sweep starts over, seconds.
    pub period_s: f32,
    /// The band it covers, Hz: the rate times the period, also where the capture saw only part of it.
    pub span_hz: f32,
}

/// The sweep in `x` (a channel at `fs`, brought to zero), if its frequency runs as a sawtooth.
pub fn measure(x: &[Complex32], fs: f64) -> Option<Sweep> {
    let x = &x[..x.len().min(MOST)];
    if x.len() < 4096 {
        return None;
    }
    let power = x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32;
    let scale = fs as f32 / std::f32::consts::TAU;
    // the frequency at each sample where the carrier is: a sweep wider than the capture leaves it now and then, and
    // only stretches of it count, not the odd sample of noise
    let on: Vec<bool> = x.iter().map(|v| v.norm_sqr() > 0.3 * power).collect();
    let mut kept = vec![false; x.len()];
    let mut start = 0;
    for i in 0..=x.len() {
        if i == x.len() || !on[i] {
            if i - start >= 8 {
                kept[start..i].fill(true);
            }
            start = i + 1;
        }
    }
    // near the capture's edges a little noise turns the phase's step past half a turn, to the other edge
    let edge = 0.4 * fs as f32;
    let raw: Vec<(usize, f32)> = x
        .windows(2)
        .enumerate()
        .filter(|(i, _)| kept[i + 1] && kept[*i])
        .map(|(i, w)| (i, (w[1] * w[0].conj()).arg() * scale))
        .filter(|(_, f)| f.abs() < edge)
        .collect();
    if raw.len() < x.len() / 4 {
        return None;
    }
    // a median of five against the noise's spikes
    let freq: Vec<(usize, f32)> = (2..raw.len() - 2)
        .map(|i| {
            let mut w = [raw[i - 2].1, raw[i - 1].1, raw[i].1, raw[i + 1].1, raw[i + 2].1];
            w.sort_by(f32::total_cmp);
            (raw[i].0, w[2])
        })
        .collect();
    let band = {
        let mut v: Vec<f32> = freq.iter().map(|f| f.1).collect();
        let n = v.len();
        let hi = *v.select_nth_unstable_by(n * 19 / 20, f32::total_cmp).1;
        let lo = *v.select_nth_unstable_by(n / 20, f32::total_cmp).1;
        hi - lo
    };
    if band < 0.05 * fs as f32 {
        return None;
    }
    // the drops: the frequency jumps by much of the band from one sample to the next, all the same way
    let jumps: Vec<(usize, f32)> = freq.windows(2).filter(|w| (w[1].1 - w[0].1).abs() > 0.5 * band).map(|w| (w[1].0, w[1].1 - w[0].1)).collect();
    let down = jumps.iter().filter(|j| j.1 < 0.0).count();
    let sign = if down * 2 >= jumps.len() { -1.0 } else { 1.0 };
    let mut drops: Vec<usize> = Vec::new();
    for &(i, d) in &jumps {
        if d * sign > 0.0 && drops.last().is_none_or(|&j| i > j + 8) {
            drops.push(i);
        }
    }
    if drops.len() < LEAST_DROPS {
        return None;
    }
    let mut gaps: Vec<f32> = drops.windows(2).map(|w| (w[1] - w[0]) as f32).collect();
    gaps.sort_by(f32::total_cmp);
    let gap = gaps[gaps.len() / 2];
    if gaps.iter().filter(|&&g| (g - gap).abs() > STEADY * gap).count() * 4 > gaps.len() {
        return None;
    }
    // between drops a straight line: its slope is the rate
    let (mut slopes, mut explained, mut total) = (Vec::new(), 0f64, 0f64);
    let mut at = freq.iter().peekable();
    for w in drops.windows(2) {
        let seg: Vec<(f64, f64)> = std::iter::from_fn(|| at.next_if(|f| f.0 < w[1])).filter(|f| f.0 > w[0] + 2).map(|f| (f.0 as f64 / fs, f.1 as f64)).collect();
        if seg.len() < 8 {
            continue;
        }
        let n = seg.len() as f64;
        let (mt, mf) = (seg.iter().map(|p| p.0).sum::<f64>() / n, seg.iter().map(|p| p.1).sum::<f64>() / n);
        let (stt, stf, sff) = seg.iter().fold((0.0, 0.0, 0.0), |(a, b, c), p| (a + (p.0 - mt).powi(2), b + (p.0 - mt) * (p.1 - mf), c + (p.1 - mf).powi(2)));
        if stt <= 0.0 {
            continue;
        }
        slopes.push((stf / stt) as f32);
        explained += stf * stf / stt;
        total += sff;
    }
    if slopes.len() < LEAST_DROPS / 2 || total <= 0.0 || ((explained / total) as f32) < STRAIGHT {
        return None;
    }
    slopes.sort_by(f32::total_cmp);
    let rate = slopes[slopes.len() / 2];
    if rate * sign > 0.0 {
        return None;
    }
    let period = gap / fs as f32;
    Some(Sweep { rate_hz_s: rate, period_s: period, span_hz: (rate * period).abs() })
}

/// A sawtooth sweep for tests and the demo: `span_hz` wide around `centre_hz`, starting over every `period_s`. What
/// runs past the capture's edges is gone, as the radio's filter would leave it.
pub fn synth(fs: f64, seconds: f64, centre_hz: f64, span_hz: f64, period_s: f64, amplitude: f32) -> Vec<Complex32> {
    let n = (seconds * fs) as usize;
    let rate = span_hz / period_s;
    let mut phase = 0f64;
    (0..n)
        .map(|k| {
            let t = (k as f64 / fs) % period_s;
            let f = centre_hz - span_hz / 2.0 + rate * t;
            phase = (phase + std::f64::consts::TAU * f / fs) % std::f64::consts::TAU;
            Complex32::from_polar(if f.abs() < 0.45 * fs { amplitude } else { 0.0 }, phase as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    fn noisy(mut x: Vec<Complex32>, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut rng = Lcg(seed);
        for v in &mut x {
            *v += Complex32::new(rng.next(), rng.next()) * noise;
        }
        x
    }

    #[test]
    fn a_jammer_s_sweep_its_rate_and_rhythm() {
        // 20 MS/s around L1: sweeps of 12 MHz every 9 µs, and of 30 MHz, wider than the capture, every 25 µs;
        // the noise 10 dB under the sweep
        for (span, period) in [(12e6, 9e-6), (30e6, 25e-6)] {
            let x = noisy(synth(20e6, 0.004, 250e3, span, period, 1.0), 0.8, 3);
            let s = measure(&x, 20e6).unwrap_or_else(|| panic!("{span} {period}"));
            let rate = span / period;
            assert!((s.rate_hz_s as f64 / rate - 1.0).abs() < 0.05, "{span}: {s:?}");
            assert!((s.period_s as f64 / period - 1.0).abs() < 0.05, "{span}: {s:?}");
            assert!((s.span_hz as f64 / span - 1.0).abs() < 0.08, "{span}: {s:?}");
        }
    }

    #[test]
    fn falling_sweeps_too() {
        let x = noisy(synth(20e6, 0.004, 0.0, -10e6, 12e-6, 1.0), 0.5, 4);
        let s = measure(&x, 20e6).expect("a sweep");
        assert!(s.rate_hz_s < 0.0 && (s.span_hz / 10e6 - 1.0).abs() < 0.08, "{s:?}");
    }

    #[test]
    fn no_sweep_in_what_does_not_sweep() {
        let fs = 2e6;
        let mut rng = Lcg(9);
        let noise: Vec<Complex32> = (0..1 << 16).map(|_| Complex32::new(rng.next(), rng.next())).collect();
        assert!(measure(&noise, fs).is_none(), "noise");
        // a carrier drifting slowly, and FM with a tone
        let drift: Vec<Complex32> = (0..1 << 16).map(|k| Complex32::from_polar(1.0, (1e-7 * (k * k) as f64) as f32)).collect();
        assert!(measure(&noisy(drift, 0.1, 1), fs).is_none(), "drift");
        let mut phase = 0f64;
        let fm: Vec<Complex32> = (0..1 << 16)
            .map(|k| {
                phase += std::f64::consts::TAU * 75e3 * (std::f64::consts::TAU * 1e3 * k as f64 / fs).sin() / fs;
                Complex32::from_polar(1.0, phase as f32)
            })
            .collect();
        assert!(measure(&noisy(fm, 0.1, 2), fs).is_none(), "fm");
    }

    #[test]
    fn lora_s_chirps_keep_no_rhythm() {
        // 125 kHz chirps at SF7, each starting where its symbol's value puts it
        let (fs, bw, sf) = (500e3, 125e3, 7u32);
        let m = 1usize << sf;
        let sps = (m as f64 * fs / bw) as usize;
        let mut rng = Lcg(5);
        let mut phase = 0f64;
        let mut x = Vec::new();
        for _ in 0..60 {
            let value = ((rng.next() + 0.5) * m as f32) as usize % m;
            for k in 0..sps {
                let chip = (value as f64 + k as f64 * bw / fs) % m as f64;
                let f = -bw / 2.0 + chip * bw / m as f64;
                phase = (phase + std::f64::consts::TAU * f / fs) % std::f64::consts::TAU;
                x.push(Complex32::from_polar(1.0, phase as f32));
            }
        }
        assert!(measure(&noisy(x, 0.1, 6), fs).is_none());
    }
}
