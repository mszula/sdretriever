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

/// Sweeps that a slow radar repeats, periods in seconds, and the share of the power that has to come again after one.
const SLOW: (f64, f64) = (0.006, 0.2);
const AGAIN: f32 = 0.3;
/// How far the sweep is multiplied with itself, in turns of its span: enough for its tone to stand clear of zero.
const TURNS: f64 = 8.0;
/// The share of that product's power in the tone. A straight line gives nearly all of it, less the noise, but an echo half
/// as strong as the sweep itself can leave a third. What only comes again, without sweeping, gives a few hundredths.
const IN_TONE: f32 = 0.2;

/// The sweep in `x` where it runs slowly, over milliseconds, in a channel about as wide as itself: a radar on short
/// waves. There the channel's filter smears the drop, and the signal comes by several ways through the ionosphere, a
/// millisecond apart, so its frequency can't be followed. But it comes again exactly after each period, and a sweep times
/// itself a moment earlier is a tone, the same one for every way it came. `x` is at most a few times as wide as the sweep.
pub fn slow(x: &[Complex32], fs: f64) -> Option<Sweep> {
    let x = &x[..x.len().min(MOST)];
    let (least, most) = ((SLOW.0 * fs) as usize, (SLOW.1 * fs) as usize);
    if least < 16 || x.len() < 5 * least {
        return None;
    }
    // its likeness to itself, at every lag
    let n = (2 * x.len()).next_power_of_two();
    let mut planner = rustfft::FftPlanner::<f32>::new();
    let (fft, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let mut a = x.to_vec();
    a.resize(n, Complex32::default());
    fft.process(&mut a);
    for v in &mut a {
        *v = Complex32::new(v.norm_sqr(), 0.0);
    }
    back.process(&mut a);
    let zero = a[0].re / x.len() as f32;
    if zero <= 0.0 {
        return None;
    }
    // four periods at least
    let most = most.min(x.len() / 4);
    let like: Vec<f32> = (0..=most).map(|k| a[k].norm() / (x.len() - k) as f32 / zero).collect();
    let top = like[least..].iter().fold(0f32, |m, v| m.max(*v));
    // the first of the lags where it comes again, at its peak
    let mut period = (least..=most).find(|&k| like[k] > 0.8 * top)?;
    while period < most && like[period + 1] > like[period] {
        period += 1;
    }
    // a carrier, or a voice's, is like itself at any lag
    let mut between = like[least / 2..period - period / 20].to_vec();
    let half = between.len() / 2;
    let usual = *between.select_nth_unstable_by(half, f32::total_cmp).1;
    if like[period] < AGAIN || usual > 0.4 * like[period] {
        return None;
    }
    // how wide it is, from how soon it stops being like itself: the first zero is at 1 / span
    let narrow = (1..least).find(|&k| like[k] < 0.5 * like[1])?;
    let lag = ((TURNS * narrow as f64 * 1.6) as usize).clamp(1, period / 4);
    let mut z: Vec<Complex32> = x[lag..].iter().zip(x).map(|(v, w)| v * w.conj()).collect();
    let kept = z.len();
    let m = z.len().next_power_of_two();
    z.resize(m, Complex32::default());
    planner.plan_fft_forward(m).process(&mut z);
    let power: Vec<f32> = z.iter().map(|v| v.norm_sqr()).collect();
    // the lines of the product are a period's rhythm apart, and the tone may lie between two of them
    let reach = (1.2 * m as f64 / period as f64).ceil() as usize;
    let mut sum: f64 = (0..2 * reach + 1).map(|k| power[(m - reach + k) % m] as f64).sum();
    let total: f64 = power.iter().map(|v| *v as f64).sum();
    let (mut best, mut at) = (0f64, 0i64);
    for k in 0..m {
        let hz = if k <= m / 2 { k as i64 } else { k as i64 - m as i64 };
        // near zero lies the power of the signal itself, whatever it is
        if sum > best && hz.unsigned_abs() as usize > 3 * reach {
            (best, at) = (sum, hz);
        }
        sum += power[(k + reach + 1) % m] as f64 - power[(k + m - reach) % m] as f64;
    }
    // the noise is in every product, and the signal's own part comes again, so the tone is weighed against that part
    let clean = (like[period] as f64).powi(2) * zero as f64 * zero as f64 * kept as f64 * m as f64;
    if best < IN_TONE as f64 * total.min(clean.max(total * 0.2)) {
        return None;
    }
    // the tone's middle, over its lines
    let (mut w, mut s) = (0f64, 0f64);
    for k in at - reach as i64..=at + reach as i64 {
        let p = power[k.rem_euclid(m as i64) as usize] as f64;
        (w, s) = (w + p, s + p * k as f64);
    }
    let rate = s / w * fs / m as f64 / (lag as f64 / fs);
    let period_s = period as f64 / fs;
    Some(Sweep { rate_hz_s: rate as f32, period_s: period_s as f32, span_hz: (rate * period_s).abs() as f32 })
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

    /// A radar on short waves by two ways, one a millisecond later, through a channel little wider than itself.
    fn by_two_ways(span: f64, sps: f64, noise: f32, fs: f64) -> Vec<Complex32> {
        let x = synth(fs, 1.5, 700.0, span, 1.0 / sps, 1.0);
        let late = (fs * 1.1e-3) as usize;
        noisy((0..x.len()).map(|i| x[i] + if i < late { Complex32::default() } else { x[i - late] * 0.5 }).collect(), noise, 11)
    }

    #[test]
    fn slow_sweeps_and_their_echoes() {
        for (span, sps) in [(14e3, 50.0), (10e3, 7.0), (-20e3, 66.66), (60e3, 92.0), (10e3, 100.0)] {
            for noise in [0.1, 1.0] {
                let fs = 2.6 * f64::abs(span);
                let s = slow(&by_two_ways(span, sps, noise, fs), fs).unwrap_or_else(|| panic!("{span} {sps} {noise}"));
                assert!((s.period_s as f64 * sps - 1.0).abs() < 0.01, "{span} {sps} {noise}: {s:?}");
                assert!((s.rate_hz_s as f64 / (span * sps) - 1.0).abs() < 0.1, "{span} {sps} {noise}: {s:?}");
            }
        }
    }

    #[test]
    fn what_comes_again_without_sweeping_is_no_radar() {
        let fs = 40e3;
        let n = 60_000;
        let mut rng = Lcg(21);
        // the same noise over and over, a carrier with a tone on it, keyed pulses, and noise alone
        let piece: Vec<Complex32> = (0..800).map(|_| Complex32::new(rng.next(), rng.next())).collect();
        let again: Vec<Complex32> = (0..n).map(|k| piece[k % 800]).collect();
        let am: Vec<Complex32> = (0..n).map(|k| Complex32::new(1.0 + 0.8 * (std::f32::consts::TAU * 50.0 * k as f32 / fs as f32).sin(), 0.0)).collect();
        let pulses: Vec<Complex32> = (0..n).map(|k| if k % 800 < 100 { Complex32::from_polar(1.0, 0.7 * k as f32) } else { Complex32::default() }).collect();
        let nothing = vec![Complex32::default(); n];
        // FM with a tone, which sweeps to and fro but in no straight line
        let fm: Vec<Complex32> = (0..n).map(|k| Complex32::from_polar(1.0, 100.0 * (std::f32::consts::TAU * 50.0 * k as f32 / fs as f32).sin())).collect();
        for (name, x) in [("again", again), ("am", am), ("fm", fm), ("pulses", pulses), ("noise", nothing)] {
            assert!(slow(&noisy(x, 0.1, 22), fs).is_none(), "{name}");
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
