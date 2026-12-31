//! Small DSP building blocks shared by the decoders: FIR design, FFT convolution, decimating FIR filters.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;

/// Low-pass FIR, Hamming window, unity gain at DC (as scipy.signal.firwin with default arguments).
pub fn lowpass(taps: usize, cutoff_hz: f64, fs: f64) -> Vec<f32> {
    let taps = taps | 1; // odd length keeps the delay a whole number of samples
    let fc = cutoff_hz / fs;
    let mid = (taps - 1) as f64 / 2.0;
    let mut h: Vec<f64> = (0..taps)
        .map(|i| {
            let x = i as f64 - mid;
            let sinc = if x == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x) };
            let w = 0.54 - 0.46 * (2.0 * std::f64::consts::PI * i as f64 / (taps - 1) as f64).cos();
            sinc * w
        })
        .collect();
    let sum: f64 = h.iter().sum();
    for v in &mut h {
        *v /= sum;
    }
    h.into_iter().map(|v| v as f32).collect()
}

/// Odd tap count scaled with the sample rate, so a filter keeps its shape when `fs` changes.
pub fn taps_for(reference_taps: usize, reference_fs: f64, fs: f64) -> usize {
    ((reference_taps as f64 * fs / reference_fs).round() as usize).max(3) | 1
}

/// Convolution in "same" mode (output as long as `x`, centred), through one FFT.
pub fn convolve_same(x: &[Complex32], h: &[f32]) -> Vec<Complex32> {
    let full = x.len() + h.len() - 1;
    let n = full.next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let mut a = vec![Complex32::default(); n];
    a[..x.len()].copy_from_slice(x);
    let mut b = vec![Complex32::default(); n];
    for (d, &v) in b.iter_mut().zip(h) {
        *d = Complex32::new(v, 0.0);
    }
    fwd.process(&mut a);
    fwd.process(&mut b);
    let scale = 1.0 / n as f32;
    for (p, q) in a.iter_mut().zip(&b) {
        *p = *p * *q * scale;
    }
    inv.process(&mut a);
    let start = (h.len() - 1) / 2;
    a[start..start + x.len()].to_vec()
}

pub fn convolve_same_real(x: &[f32], h: &[f32]) -> Vec<f32> {
    let c: Vec<Complex32> = x.iter().map(|&v| Complex32::new(v, 0.0)).collect();
    convolve_same(&c, h).into_iter().map(|v| v.re).collect()
}

/// Streaming FIR low-pass + decimation for complex samples. Keeps its history between calls.
pub struct ComplexDecimator {
    taps: Vec<f32>,
    factor: usize,
    history: Vec<Complex32>,
    phase: usize,
}

impl ComplexDecimator {
    pub fn new(taps: Vec<f32>, factor: usize) -> Self {
        let history = vec![Complex32::default(); taps.len() - 1];
        Self { taps, factor, history, phase: 0 }
    }

    pub fn process(&mut self, x: &[Complex32], out: &mut Vec<Complex32>) {
        let t = self.taps.len();
        let mut buf = std::mem::take(&mut self.history);
        buf.extend_from_slice(x);
        // output i uses buf[i .. i + t]; buf[t - 1 + k] is input sample k
        let mut i = self.phase;
        while i + t <= buf.len() {
            let mut acc = Complex32::default();
            for (c, s) in self.taps.iter().rev().zip(&buf[i..i + t]) {
                acc += *s * *c;
            }
            out.push(acc);
            i += self.factor;
        }
        self.phase = i - (buf.len() - (t - 1));
        self.history = buf[buf.len() - (t - 1)..].to_vec();
    }
}

/// Streaming FIR low-pass + decimation for real samples.
pub struct RealDecimator {
    taps: Vec<f32>,
    factor: usize,
    history: Vec<f32>,
    phase: usize,
}

impl RealDecimator {
    pub fn new(taps: Vec<f32>, factor: usize) -> Self {
        let history = vec![0.0; taps.len() - 1];
        Self { taps, factor, history, phase: 0 }
    }

    pub fn process(&mut self, x: &[f32], out: &mut Vec<f32>) {
        let t = self.taps.len();
        let mut buf = std::mem::take(&mut self.history);
        buf.extend_from_slice(x);
        let mut i = self.phase;
        while i + t <= buf.len() {
            let acc: f32 = self.taps.iter().rev().zip(&buf[i..i + t]).map(|(c, s)| c * s).sum();
            out.push(acc);
            i += self.factor;
        }
        self.phase = i - (buf.len() - (t - 1));
        self.history = buf[buf.len() - (t - 1)..].to_vec();
    }
}

/// cs8 bytes (I, Q as signed bytes) to complex samples scaled to ±1.
pub fn cs8_to_complex(data: &[u8]) -> Vec<Complex32> {
    data.chunks_exact(2).map(|p| Complex32::new(p[0] as i8 as f32 / 128.0, p[1] as i8 as f32 / 128.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowpass_passes_dc_and_stops_above_cutoff() {
        let h = lowpass(101, 10e3, 100e3);
        let gain = |f: f64| {
            let (mut re, mut im) = (0.0, 0.0);
            for (i, &c) in h.iter().enumerate() {
                let w = -2.0 * std::f64::consts::PI * f / 100e3 * i as f64;
                re += c as f64 * w.cos();
                im += c as f64 * w.sin();
            }
            20.0 * (re * re + im * im).sqrt().log10()
        };
        assert!(gain(0.0).abs() < 0.01);
        assert!(gain(5e3) > -1.0);
        assert!(gain(20e3) < -40.0);
    }

    #[test]
    fn streaming_decimator_matches_one_shot() {
        let x: Vec<Complex32> = (0..10_000).map(|i| Complex32::new((i as f32 * 0.01).sin(), (i as f32 * 0.003).cos())).collect();
        let taps = lowpass(41, 1e3, 20e3);
        let mut one = ComplexDecimator::new(taps.clone(), 5);
        let mut a = Vec::new();
        one.process(&x, &mut a);
        let mut chunked = ComplexDecimator::new(taps, 5);
        let mut b = Vec::new();
        for c in x.chunks(777) {
            chunked.process(c, &mut b);
        }
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(p, q)| (p - q).norm() < 1e-5));
    }

    #[test]
    fn fft_convolution_matches_direct() {
        let x: Vec<f32> = (0..500).map(|i| ((i * 7919) % 101) as f32 / 50.0 - 1.0).collect();
        let h = lowpass(31, 2e3, 20e3);
        let fast = convolve_same_real(&x, &h);
        let half = (h.len() - 1) / 2;
        for i in [0usize, 10, 250, 499] {
            let direct: f32 = (0..h.len())
                .filter_map(|k| (i + half).checked_sub(k).filter(|&j| j < x.len()).map(|j| h[k] * x[j]))
                .sum();
            assert!((fast[i] - direct).abs() < 1e-4, "{i}: {} vs {direct}", fast[i]);
        }
    }
}

/// Kaiser window, β as in scipy.
pub(crate) fn kaiser(n: usize, beta: f64) -> Vec<f64> {
    let i0 = |x: f64| {
        // modified Bessel function of the first kind, order 0 (power series)
        let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
        while term > 1e-12 * sum {
            term *= (x / (2.0 * k)).powi(2);
            sum += term;
            k += 1.0;
        }
        sum
    };
    let m = (n - 1) as f64;
    (0..n).map(|i| i0(beta * (1.0 - (2.0 * i as f64 / m - 1.0).powi(2)).sqrt()) / i0(beta)).collect()
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The largest factor `resample_poly` goes by exactly.
const MAX_FACTOR: usize = 4096;

/// The fraction nearest to `up`/`down` with neither part above MAX_FACTOR (a convergent of its continued fraction),
/// off by a millionth or so.
fn small_ratio(up: usize, down: usize) -> (usize, usize) {
    let (mut a, mut b) = (up as u64, down as u64);
    let ((mut p0, mut q0), (mut p, mut q)) = ((0u64, 1u64), (1u64, 0u64));
    while b != 0 {
        let k = a / b;
        // the largest step that still fits; a shorter one than `k` ends the search
        let fit = [(p, p0), (q, q0)].into_iter().filter(|&(x, _)| x > 0).map(|(x, x0)| (MAX_FACTOR as u64 - x0) / x).min().unwrap_or(k).min(k);
        if fit < k {
            // a step under half of `k` would land further off than where we are
            if fit * 2 > k {
                (p, q) = (fit * p + p0, fit * q + q0);
            }
            break;
        }
        (p0, q0, p, q) = (p, q, k * p + p0, k * q + q0);
        (a, b) = (b, a % b);
    }
    (p.max(1) as usize, q.max(1) as usize)
}

/// Rational resampling by up/down with a Kaiser-windowed FIR, like scipy.signal.resample_poly (one shot). The
/// filter is 20 times the larger factor long, so a ratio of two sample rates with nothing in common (DVB-T2's
/// 64/7 MS/s and a round one) goes by a nearby one instead: exactly, it would take gigabytes.
pub fn resample_poly(x: &[Complex32], up: usize, down: usize) -> Vec<Complex32> {
    let g = gcd(up, down);
    let (up, down) = (up / g, down / g);
    let (up, down) = if up.max(down) > MAX_FACTOR { small_ratio(up, down) } else { (up, down) };
    if up == down {
        return x.to_vec();
    }
    let max_rate = up.max(down);
    let half = 10 * max_rate;
    let len = 2 * half + 1;
    let fc = 0.5 / max_rate as f64; // cycles per sample at the upsampled rate
    let win = kaiser(len, 5.0);
    let mut h: Vec<f64> = (0..len)
        .map(|i| {
            let t = i as f64 - half as f64;
            let sinc = if t == 0.0 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * t).sin() / (std::f64::consts::PI * t) };
            sinc * win[i]
        })
        .collect();
    let s: f64 = h.iter().sum();
    for v in &mut h {
        *v *= up as f64 / s;
    }
    let h: Vec<f32> = h.into_iter().map(|v| v as f32).collect();
    // positions in the upsampled stream outgrow 32 bits (usize in WASM) for long inputs: count them in u64
    let (up64, down64, half64, len64) = (up as u64, down as u64, half as u64, len as u64);
    let n_out = (x.len() as u64 * up64).div_ceil(down64) as usize;
    let mut y = Vec::with_capacity(n_out);
    for m in 0..n_out as u64 {
        // position in the upsampled, filtered stream, with the filter delay removed
        let t = m * down64 + half64;
        let j_hi = (t / up64).min(x.len().saturating_sub(1) as u64);
        let j_lo = t.saturating_sub(len64 - 1).div_ceil(up64);
        let mut acc = Complex32::default();
        let mut j = j_lo;
        while j <= j_hi {
            acc += x[j as usize] * h[(t - j * up64) as usize];
            j += 1;
        }
        y.push(acc);
    }
    y
}

/// The band around `offset_hz` of a long signal, brought to zero and to the rate `out_fs`: whole as far as `pass_hz` from
/// its middle, nothing from `stop_hz` on. `read` hands out the samples. Output sample k lies at k / `out_fs` seconds (to a
/// few millionths when the two rates have nothing in common, as in `resample_poly`).
///
/// It goes by FFTs over blocks that overlap by a quarter (the part a block's own edges spoil), which takes a few times
/// less than a filter sample by sample.
pub fn cut_out(len: usize, fs: f64, offset_hz: f64, band: (f64, f64), out_fs: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Complex32> {
    cut_out_each(len, fs, &[offset_hz], band, out_fs, read).remove(0)
}

/// `cut_out` around each of several frequencies. They share the FFTs of the signal, which are most of the work.
pub fn cut_out_each(len: usize, fs: f64, offsets_hz: &[f64], (pass_hz, stop_hz): (f64, f64), out_fs: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Vec<Complex32>> {
    let (a, b) = (out_fs.round() as usize, fs.round() as usize);
    let g = gcd(a, b);
    let (up, down) = (a / g, b / g);
    let (up, down) = if up.max(down) > MAX_FACTOR { small_ratio(up, down) } else { (up, down) };
    // blocks of some two thousand samples out, in eighths
    let times = 8 * (256usize.div_ceil(up.min(256))).next_power_of_two();
    let (n, m) = (down * times, up * times);
    let bin = fs / n as f64;
    let middles: Vec<i64> = offsets_hz.iter().map(|f| (f / bin).round() as i64).collect();
    let mut planner = rustfft::FftPlanner::new();
    let (forward, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(m));
    // (bin out, bin from the middle, gain)
    let half = ((m.min(n) - 1) / 2) as i64;
    let gains: Vec<(usize, i64, f32)> = (-half..=half)
        .filter_map(|j| {
            let f = (j as f64 * bin).abs();
            let g = match f {
                _ if f <= pass_hz => 1.0,
                _ if f >= stop_hz => return None,
                _ => 0.5 + 0.5 * (std::f64::consts::PI * (f - pass_hz) / (stop_hz - pass_hz)).cos(),
            };
            Some((j.rem_euclid(m as i64) as usize, j, (g / n as f64) as f32))
        })
        .collect();
    let total = (len as u64 * up as u64).div_ceil(down as u64) as usize;
    let mut outs: Vec<Vec<Complex32>> = middles.iter().map(|_| Vec::with_capacity(total + m)).collect();
    let (mut x, mut y) = (vec![Complex32::default(); n], vec![Complex32::default(); m]);
    let mut scratch = vec![Complex32::default(); forward.get_inplace_scratch_len().max(back.get_inplace_scratch_len())];
    let mut b = 0i64;
    while outs.first().is_some_and(|out| out.len() < total) {
        // this block's samples, with silence before the first and after the last
        let from = b * (n as i64 / 4 * 3) - n as i64 / 8;
        let (lo, hi) = (from.clamp(0, len as i64), (from + n as i64).clamp(0, len as i64));
        x.fill(Complex32::default());
        if hi > lo {
            read(lo as usize, &mut x[(lo - from) as usize..(hi - from) as usize]);
        }
        forward.process_with_scratch(&mut x, &mut scratch);
        for (&k0, out) in middles.iter().zip(&mut outs) {
            // the shift to zero, as if it had gone on since the first sample
            let turn = Complex32::from_polar(1.0, (-std::f64::consts::TAU * (k0 * (6 * b - 1)).rem_euclid(8) as f64 / 8.0) as f32);
            y.fill(Complex32::default());
            for &(to, j, g) in &gains {
                y[to] = x[(j + k0).rem_euclid(n as i64) as usize] * turn * g;
            }
            back.process_with_scratch(&mut y, &mut scratch);
            out.extend_from_slice(&y[m / 8..m / 8 * 7]);
        }
        b += 1;
    }
    for ((&k0, offset_hz), out) in middles.iter().zip(offsets_hz).zip(&mut outs) {
        out.truncate(total);
        // what is left of the shift, less than a bin
        let left = offset_hz - k0 as f64 * bin;
        if left != 0.0 {
            crate::fm::Mixer::new(left, fs * up as f64 / down as f64).process(out);
        }
    }
    outs
}

#[cfg(test)]
mod resample_tests {
    use super::*;

    /// Tones inside and outside the band, over many blocks, from a rate with a simple ratio and from an odd one.
    #[test]
    fn a_band_cut_out_keeps_what_is_in_it() {
        for (fs, out_fs) in [(4e6, 2e6), (2.4e6, 2e6), (4e6, 4e6 / 12.0), (2.048e6, 1e6), (2_400_013.0, 500e3)] {
            let tone = |f: f64, i: usize| Complex32::from_polar(1.0, (std::f64::consts::TAU * (f * i as f64 / fs).rem_euclid(1.0)) as f32);
            let (offset, pass, stop) = (-371_234.5, 0.3 * out_fs, 0.45 * out_fs);
            let cut = |f: f64| {
                cut_out(60_000, fs, offset, (pass, stop), out_fs, |at, x| x.iter_mut().enumerate().for_each(|(i, v)| *v = tone(offset + f, at + i)))
            };
            let inside = 0.21 * out_fs;
            let y = cut(inside);
            assert_eq!(y.len(), (60_000.0 * out_fs / fs).ceil() as usize, "{fs}");
            for (k, v) in y.iter().enumerate().skip(200).take(y.len() - 400) {
                let want = Complex32::from_polar(1.0, (std::f64::consts::TAU * (inside * k as f64 / out_fs).rem_euclid(1.0)) as f32);
                // an odd rate goes by a ratio nearby, a few millionths off
                assert!((v - want).norm() < 0.02 + 1e-5 * k as f32, "{fs} to {out_fs}, sample {k}: {v} for {want}");
            }
            // the signal's own two ends spread everywhere
            let leak = cut(0.6 * out_fs)[200..y.len() - 200].iter().map(|v| v.norm()).fold(0.0, f32::max);
            assert!(leak < 0.02, "{fs}: {leak}");
        }
    }

    #[test]
    fn rates_with_nothing_in_common_get_a_small_ratio() {
        // TV's and GSM's capture rates, LoRa's and TETRA's resampling, and a ratio past 1
        for (up, down) in [(8_000_000, 9_142_857), (2_000_000, 2_166_667), (72_000, 1_083_333), (28_800, 82_909), (4_999_999, 1_000_003)] {
            let (p, q) = small_ratio(up, down);
            assert!(p.max(q) <= MAX_FACTOR, "{up}/{down}: {p}/{q}");
            let ppm = ((p as f64 / q as f64) / (up as f64 / down as f64) - 1.0).abs() * 1e6;
            assert!(ppm < 5.0, "{up}/{down}: {p}/{q} is {ppm} ppm off");
        }
        let x: Vec<Complex32> = (0..20_000).map(|i| Complex32::from_polar(1.0, i as f32 * 0.01)).collect();
        assert_eq!(resample_poly(&x, 8_000_000, 9_142_857).len(), 17_500);
    }

    #[test]
    fn resampling_keeps_a_tone_and_its_frequency() {
        // 50 kHz tone at 20 MS/s down to 1.92 MS/s (48/500, as for LTE)
        let fs = 20e6;
        let x: Vec<Complex32> = (0..200_000)
            .map(|i| Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * 50e3 * i as f64 / fs) as f32))
            .collect();
        let y = resample_poly(&x, 48, 500);
        assert_eq!(y.len(), 19_200);
        let mid = &y[1000..18_000];
        let amp = mid.iter().map(|v| v.norm()).sum::<f32>() / mid.len() as f32;
        assert!((amp - 1.0).abs() < 0.01, "amplitude {amp}");
        let rot: Complex32 = mid.windows(2).map(|w| w[1] * w[0].conj()).sum();
        let f = rot.arg() as f64 / (2.0 * std::f64::consts::PI) * 1.92e6;
        assert!((f - 50e3).abs() < 10.0, "frequency {f}");
    }
}
