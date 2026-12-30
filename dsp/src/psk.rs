//! Pieces the phase-shift keyed satellites share (orbcomm.rs, meteor.rs, inmarsat.rs): bringing a channel to a few
//! samples a symbol, where its carrier is, the symbol clock, and a carrier loop.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The channel `offset_hz` from the centre at `rate`, passed below `cutoff_hz`: an integer decimation that leaves a
/// small rational step (as tetra::to_tetra_rate), then the step.
pub(crate) fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64, rate: u64, cutoff_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let fsi = fs.round() as u64;
    let least = (rate as f64).max(2.5 * cutoff_hz);
    let d = (1..=(fs / least).floor().max(1.0) as u64)
        .filter(|d| fsi % d == 0)
        .min_by_key(|&d| {
            let f1 = fsi / d;
            let g = gcd(rate, f1);
            ((rate / g) * (f1 / g), u64::MAX - d)
        })
        .unwrap_or(1);
    let (x, f1) = if d >= 2 {
        let mut y = Vec::with_capacity(x.len() / d as usize + 1);
        ComplexDecimator::new(lowpass(8 * d as usize + 1, cutoff_hz, fs), d as usize).process(&x, &mut y);
        (y, fsi / d)
    } else {
        (x, fsi)
    };
    let g = gcd(rate, f1);
    resample_poly(&x, (rate / g) as usize, (f1 / g) as usize)
}

/// A filter's output aligned with its input.
pub(crate) fn filtered(x: &[Complex32], h: &[f32]) -> Vec<Complex32> {
    let half = h.len() / 2;
    (0..x.len())
        .map(|n| {
            let mut acc = Complex32::default();
            for (k, &c) in h.iter().enumerate() {
                let i = n as i64 + half as i64 - k as i64;
                if i >= 0 && (i as usize) < x.len() {
                    acc += x[i as usize] * c;
                }
            }
            acc
        })
        .collect()
}

/// Scaled to a mean power of one.
pub(crate) fn normalise(y: &mut [Complex32]) {
    let p = y.iter().map(|v| v.norm_sqr()).sum::<f32>() / y.len().max(1) as f32;
    let k = 1.0 / p.max(1e-20).sqrt();
    y.iter_mut().for_each(|v| *v *= k);
}

/// The power spectrum of `x` in `n` bins, averaged over the whole of it, zero frequency in the middle.
pub(crate) fn spectrum(x: &[Complex32], n: usize) -> Vec<f32> {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let win = crate::sweep::hann(n);
    let mut psd = vec![0f32; n];
    for b in x.chunks_exact(n) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + n / 2) % n] += v.norm_sqr();
        }
    }
    psd
}

/// Where the power of `x` (at `rate`) lies within `reach` of zero: the middle of what stands over the floor.
pub(crate) fn centre(x: &[Complex32], rate: f64, reach: f64) -> f64 {
    let n = 1024.min(x.len().next_power_of_two() / 2).max(64);
    let psd = spectrum(x, n);
    let mut sorted = psd.clone();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted[n / 2];
    let bin = rate / n as f64;
    let (mut w, mut s) = (0f64, 0f64);
    for (k, &p) in psd.iter().enumerate() {
        let f = (k as f64 - (n / 2) as f64) * bin;
        if f.abs() <= reach {
            let e = (p - floor).max(0.0) as f64;
            (w, s) = (w + e, s + e * f);
        }
    }
    if w > 0.0 { s / w } else { 0.0 }
}

/// The frequency of the strongest line within `reach` of zero, with a parabola through its bin and the two next to it.
pub(crate) fn line(x: &[Complex32], rate: f64, reach: f64, n: usize) -> f64 {
    let n = n.min(x.len().next_power_of_two() / 2).max(64);
    let psd = spectrum(x, n);
    let bin = rate / n as f64;
    let freq = |k: usize| (k as f64 - (n / 2) as f64) * bin;
    let k = (1..n - 1).filter(|&k| freq(k).abs() <= reach).max_by(|&a, &b| psd[a].total_cmp(&psd[b])).unwrap_or(n / 2);
    let (a, b, c) = (psd[k - 1] as f64, psd[k] as f64, psd[k + 1] as f64);
    let d = a - 2.0 * b + c;
    freq(k) + if d.abs() > 1e-20 { 0.5 * (a - c) / d * bin } else { 0.0 }
}

/// Symbols at their best instants: the clock's phase by Oerder and Meyr every `block` symbols, between them linearly.
pub(crate) fn symbols(y: &[Complex32], sps: usize, block: usize) -> Vec<Complex32> {
    let nb = y.len() / (block * sps);
    if nb == 0 {
        return Vec::new();
    }
    let tau_of = |b: usize| {
        let mut e = Complex32::default();
        for n in b * block * sps..(b + 1) * block * sps {
            let ph = -2.0 * std::f64::consts::PI * n as f64 / sps as f64;
            e += Complex32::from_polar(y[n].norm_sqr(), ph as f32);
        }
        e.arg() as f64
    };
    let mut angles: Vec<f64> = (0..nb).map(tau_of).collect();
    for i in 1..angles.len() {
        let d = (angles[i] - angles[i - 1] + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
        angles[i] = angles[i - 1] + d;
    }
    let tau: Vec<f64> = angles.iter().map(|a| -a * sps as f64 / (2.0 * std::f64::consts::PI)).collect();
    let at_symbol = |k: f64| {
        let c = k / block as f64 - 0.5;
        if c <= 0.0 {
            return tau[0];
        }
        let i = c.floor() as usize;
        if i + 1 >= nb {
            return tau[nb - 1];
        }
        let f = c - i as f64;
        tau[i] * (1.0 - f) + tau[i + 1] * f
    };
    let count = y.len() / sps;
    let mut out = Vec::with_capacity(count);
    for k in 0..count {
        let t = (k * sps) as f64 + at_symbol(k as f64);
        if t < 0.0 || t >= (y.len() - 1) as f64 {
            continue;
        }
        let i = t.floor() as usize;
        let fr = (t - i as f64) as f32;
        out.push(y[i] * (1.0 - fr) + y[i + 1] * fr);
    }
    out
}

/// A second-order carrier loop for four phases, sample by sample: what it took out goes with each sample. The loop
/// settles on one of four phases a quarter turn apart; which, the caller finds out.
pub(crate) fn costas4(y: &mut [Complex32], bandwidth: f32) {
    let damping = std::f32::consts::FRAC_1_SQRT_2;
    let d = 1.0 + 2.0 * damping * bandwidth + bandwidth * bandwidth;
    let (alpha, beta) = (4.0 * damping * bandwidth / d, 4.0 * bandwidth * bandwidth / d);
    let (mut phase, mut freq) = (0f32, 0f32);
    for v in y.iter_mut() {
        let z = *v * Complex32::from_polar(1.0, -phase);
        *v = z;
        let e = (z.re.signum() * z.im - z.im.signum() * z.re).clamp(-1.0, 1.0);
        freq += beta * e;
        phase = (phase + freq + alpha * e) % std::f32::consts::TAU;
    }
}

// ---------- synthesis (tests and the demo) ----------

/// How a synthetic satellite is heard: where, how much the Doppler shift changes in a second, how fast its clock runs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pass {
    pub seconds: f64,
    pub fs: f64,
    pub offset_hz: f64,
    pub doppler_hz_s: f64,
    pub drift_ppm: f64,
    pub noise: f32,
    pub start_s: f64,
}

/// Symbols shaped by a root raised cosine of `alpha` at `sps` samples a symbol (the transmitter's clock), brought to
/// the capture's rate and put on air. With `offset_q`, the imaginary parts go half a symbol late (offset QPSK).
pub(crate) fn place(symbols: &[Complex32], symbol_rate: f64, alpha: f64, offset_q: bool, pass: &Pass, seed: u64) -> Vec<Complex32> {
    let sps = 8;
    let h = crate::tetra::rrc(alpha, sps, 8);
    let mut up = vec![Complex32::default(); symbols.len() * sps + h.len()];
    for (k, s) in symbols.iter().enumerate() {
        for (j, &c) in h.iter().enumerate() {
            up[k * sps + j].re += s.re * c;
            let q = k * sps + j + if offset_q { sps / 2 } else { 0 };
            if let Some(v) = up.get_mut(q) {
                v.im += s.im * c;
            }
        }
    }
    let rate = symbol_rate * sps as f64 * (1.0 + pass.drift_ppm * 1e-6);
    let (a, b) = ((pass.fs * 1000.0).round() as u64, (rate * 1000.0).round() as u64);
    let g = gcd(a, b);
    let shaped = resample_poly(&up, (a / g) as usize, (b / g) as usize);
    let mut rng = crate::voice::Lcg(seed);
    let start = (pass.start_s * pass.fs) as usize;
    let mut phase = 0f64;
    (0..(pass.seconds * pass.fs) as usize)
        .map(|i| {
            let t = i as f64 / pass.fs;
            phase = (phase + 2.0 * std::f64::consts::PI * (pass.offset_hz + pass.doppler_hz_s * t) / pass.fs) % std::f64::consts::TAU;
            let n = Complex32::new(pass.noise * rng.next(), pass.noise * rng.next());
            match i.checked_sub(start).and_then(|j| shaped.get(j)) {
                Some(v) => v * Complex32::from_polar(0.3, phase as f32) + n,
                None => n,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_and_a_line() {
        let rate = 19_200.0;
        let mut g = crate::voice::Lcg(1);
        let tone: Vec<Complex32> = (0..40_000)
            .map(|i| Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * 1234.5 * i as f64 / rate) as f32) + Complex32::new(g.next(), g.next()))
            .collect();
        assert!((line(&tone, rate, 5000.0, 4096) - 1234.5).abs() < 2.0);
        assert!((centre(&tone, rate, 5000.0) - 1234.5).abs() < 30.0);
    }
}
