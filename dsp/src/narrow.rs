//! A narrow stream out of a wide one, at a rate that suits a decoder exactly, and kept for as long as the decoder needs to
//! go back. For FT8, JS8 and WSPR, which listen to a whole transmission before they read it, and take out what they have read.

use rustfft::num_complex::{Complex32, Complex64};

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::resample::Resampler;

pub struct Narrow {
    pub rate: usize,
    mixer: Mixer,
    first: ComplexDecimator,
    second: Resampler,
    late_s: f64,
    /// Silence that the stream begins with, so that a transmission may begin before it.
    before_s: f64,
    pub stream: Vec<Complex32>,
    /// Samples dropped from its front.
    pub gone: u64,
}

/// What several narrow streams have in common: a part of a wide one that has them all, so that only one has to go through
/// every sample. It keeps the time of the wide one.
pub struct Part {
    pub fs: f64,
    pub center_hz: f64,
    /// None where the stream isn't much wider than the part.
    narrowing: Option<(Mixer, ComplexDecimator)>,
    /// The first of the filter's samples are from before the beginning.
    skip: usize,
}

impl Part {
    /// From `lo_hz` to `hi_hz` of a stream of `fs` around `center_hz`.
    pub fn new(fs: f64, center_hz: f64, (lo_hz, hi_hz): (f64, f64)) -> Self {
        // what is folded onto the part comes from far enough for a short filter
        let a = (fs / (4.0 * (hi_hz - lo_hz)).max(48e3)).floor() as usize;
        if a < 2 {
            return Self { fs, center_hz, narrowing: None, skip: 0 };
        }
        let (fs1, middle) = (fs / a as f64, (lo_hz + hi_hz) / 2.0);
        let taps = lowpass(8 * a + 1, 0.5 * fs1, fs);
        Self { fs: fs1, center_hz: middle, narrowing: Some((Mixer::new(middle - center_hz, fs), ComplexDecimator::new(taps, a))), skip: 4 }
    }

    pub fn push<'a>(&mut self, iq: &'a [Complex32]) -> std::borrow::Cow<'a, [Complex32]> {
        let Some((mixer, first)) = &mut self.narrowing else { return iq.into() };
        let mut x = iq.to_vec();
        mixer.process(&mut x);
        let mut out = Vec::new();
        first.process(&x, &mut out);
        let early = self.skip.min(out.len());
        self.skip -= early;
        out.drain(..early);
        out.into()
    }
}

impl Narrow {
    /// What is around `offset_hz` of a stream of `fs`.
    pub fn new(fs: f64, offset_hz: f64, rate: usize, before_s: f64) -> Self {
        let a = ((fs / (5.0 * rate as f64)).floor() as usize).max(1);
        let fs1 = fs / a as f64;
        let taps = lowpass((8 * a) | 1, 0.5 * fs1, fs);
        let late_s = (taps.len() - 1) as f64 / 2.0 / fs;
        let stream = vec![Complex32::default(); (before_s * rate as f64) as usize];
        Self { rate, mixer: Mixer::new(offset_hz, fs), first: ComplexDecimator::new(taps, a), second: Resampler::new(fs1, rate as f64), late_s, before_s, stream, gone: 0 }
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        let mut middle = Vec::new();
        self.first.process(&x, &mut middle);
        let flat: Vec<f32> = middle.iter().flat_map(|v| [v.re, v.im]).collect();
        let mut fine = Vec::new();
        self.second.push(&flat, &mut fine);
        self.stream.extend(fine.chunks_exact(2).map(|v| Complex32::new(v[0], v[1])));
    }

    pub fn silence(&mut self, seconds: f64) {
        self.stream.extend(std::iter::repeat_n(Complex32::default(), (seconds * self.rate as f64) as usize));
    }

    /// How many samples there have been.
    pub fn all(&self) -> u64 {
        self.gone + self.stream.len() as u64
    }

    /// When a sample was on the air, seconds from the beginning.
    pub fn seconds(&self, sample: f64) -> f64 {
        sample / self.rate as f64 - self.before_s - self.late_s
    }

    /// The sample of a time.
    pub fn sample(&self, seconds: f64) -> f64 {
        (seconds + self.before_s + self.late_s) * self.rate as f64
    }

    /// `n` samples from `from` on, with silence after the last there is.
    pub fn piece(&self, from: u64, n: usize) -> Vec<Complex32> {
        let mut x: Vec<Complex32> = self.stream[(from - self.gone) as usize..].iter().take(n).copied().collect();
        x.resize(n, Complex32::default());
        x
    }

    pub fn drop_before(&mut self, sample: u64) {
        let n = (sample.saturating_sub(self.gone) as usize).min(self.stream.len());
        self.stream.drain(..n);
        self.gone += n as u64;
    }

    /// Takes a transmission out that is like `wave` from sample `start` on, with the strength and phase it had from moment to
    /// moment: the mean over about `over` samples.
    pub fn subtract(&mut self, start: f64, wave: &[Complex32], over: usize) {
        let first = start.round() as i64 - self.gone as i64;
        let n = self.stream.len();
        let there = |k: usize| usize::try_from(first + k as i64).ok().filter(|&i| i < n);
        let gain: Vec<Complex64> = wave
            .iter()
            .enumerate()
            .map(|(k, w)| {
                let v = there(k).map_or(Complex32::default(), |i| self.stream[i] * w.conj());
                Complex64::new(v.re as f64, v.im as f64)
            })
            .collect();
        // two averages, one after the other
        let gain = average(&average(&gain, over), over);
        for (k, (g, w)) in gain.iter().zip(wave).enumerate() {
            if let Some(i) = there(k) {
                self.stream[i] -= Complex32::new(g.re as f32, g.im as f32) * w;
            }
        }
    }
}

/// The mean over `n` samples around each.
fn average(x: &[Complex64], n: usize) -> Vec<Complex64> {
    let half = n / 2;
    let mut sums = vec![Complex64::default()];
    x.iter().for_each(|v| sums.push(sums[sums.len() - 1] + v));
    (0..x.len())
        .map(|k| {
            let (a, b) = (k.saturating_sub(half), (k + half + 1).min(x.len()));
            (sums[b] - sums[a]) / (b - a) as f64
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_keeps_time_and_frequency() {
        let fs = 2.28e6;
        let mut p = Part::new(fs, 14.2e6, (14.07e6, 14.1e6));
        // a tone that begins after 0.1 s
        let x: Vec<Complex32> = (0..456_000).map(|i| if i < 228_000 { Complex32::default() } else { Complex32::from_polar(1.0, (std::f64::consts::TAU * (-119e3 * i as f64 / fs).fract()) as f32) }).collect();
        let out: Vec<Complex32> = x.chunks(10_007).flat_map(|c| p.push(c).into_owned()).collect();
        assert!(p.fs < 150e3 && (out.len() as f64 / p.fs - 0.2).abs() < 1e-4);
        let start = out.iter().position(|v| v.norm() > 0.5).unwrap();
        assert!((start as f64 / p.fs - 0.1).abs() < 1.0 / p.fs, "{start}");
        let turn = (out[start + 100] * out[start + 99].conj()).arg() as f64 / std::f64::consts::TAU * p.fs;
        assert!((p.center_hz + turn - 14.081e6).abs() < 20.0 && (out[start + 100].norm() - 1.0).abs() < 0.02, "{turn}");
    }
}
