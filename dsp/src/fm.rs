//! Wideband FM: station selection from an IQ capture, discriminator, the MPX baseband (mono audio, 19 kHz
//! pilot, stereo subcarrier, RDS at 57 kHz) and mono audio with de-emphasis. Decimation is by
//! integers, so it can also run as a stream.

use rustfft::num_complex::Complex32;

use crate::filter::{ComplexDecimator, RealDecimator, lowpass, taps_for};

/// Rate after selecting the station.
pub const TARGET_FS1: f64 = 456e3;
/// Half-width kept around the station: ±75 kHz deviation plus the 60 kHz MPX.
const CHANNEL_HZ: f64 = 125e3;

/// Frequency shifter: multiplies by e^{-j2π·offset·n/fs}, keeping its phase between calls. A rotating phasor
/// (one complex multiply per sample) re-anchored on the exact phase every 4096 samples, instead of a sin/cos each.
pub struct Mixer {
    step: f64,
    phase: f64,
}

impl Mixer {
    pub fn new(offset_hz: f64, fs: f64) -> Self {
        Self { step: -2.0 * std::f64::consts::PI * offset_hz / fs, phase: 0.0 }
    }

    pub fn process(&mut self, x: &mut [Complex32]) {
        let rot = Complex32::from_polar(1.0, self.step as f32);
        for chunk in x.chunks_mut(4096) {
            let (s, c) = self.phase.sin_cos();
            let mut z = Complex32::new(c as f32, s as f32);
            for v in chunk.iter_mut() {
                *v *= z;
                z *= rot;
            }
            self.phase = (self.phase + self.step * chunk.len() as f64) % (2.0 * std::f64::consts::PI);
        }
    }
}

/// Station selection, discriminator and the MPX branch, as a stream.
pub struct FmDemod {
    mixer: Mixer,
    channel: ComplexDecimator,
    prev: Complex32,
    mpx: RealDecimator,
    /// Sample rate after channel selection (discriminator output).
    pub fs1: f64,
    /// Sample rate of the MPX signal (fs1 / 2).
    pub fs_mpx: f64,
    power_sum: f64,
    power_n: u64,
}

impl FmDemod {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let d1 = ((fs / TARGET_FS1).round() as usize).max(1);
        let fs1 = fs / d1 as f64;
        let channel = ComplexDecimator::new(lowpass(16 * d1 + 1, CHANNEL_HZ, fs), d1);
        let mpx = RealDecimator::new(lowpass(taps_for(255, TARGET_FS1, fs1), 100e3, fs1), 2);
        Self {
            mixer: Mixer::new(offset_hz, fs),
            channel,
            prev: Complex32::new(1.0, 0.0),
            mpx,
            fs1,
            fs_mpx: fs1 / 2.0,
            power_sum: 0.0,
            power_n: 0,
        }
    }

    /// IQ in; instantaneous frequency (Hz, at fs1) appended to `disc`, MPX (at fs_mpx) to `mpx`.
    pub fn process(&mut self, iq: &[Complex32], disc: &mut Vec<f32>, mpx: &mut Vec<f32>) {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        let mut y = Vec::with_capacity(x.len() / 4 + 1);
        self.channel.process(&x, &mut y);
        let k = self.fs1 as f32 / (2.0 * std::f32::consts::PI);
        let start = disc.len();
        for &s in &y {
            disc.push((s * self.prev.conj()).arg() * k);
            self.prev = s;
            self.power_sum += s.norm_sqr() as f64;
            self.power_n += 1;
        }
        self.mpx.process(&disc[start..], mpx);
    }

    /// Mean power of the selected channel (signal strength for the card).
    pub fn power(&self) -> f64 {
        if self.power_n == 0 { 0.0 } else { self.power_sum / self.power_n as f64 }
    }
}

/// One-shot: MPX of the station at `offset_hz` from the capture centre. Returns (mpx, fs_mpx, channel power).
pub fn mpx_of(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<f32>, f64, f64) {
    let mut d = FmDemod::new(fs, offset_hz);
    let (mut disc, mut mpx) = (Vec::new(), Vec::new());
    d.process(iq, &mut disc, &mut mpx);
    (mpx, d.fs_mpx, d.power())
}

/// Mono audio from the discriminator output: 15 kHz low-pass, decimation to ~48 kHz and de-emphasis.
pub struct MonoAudio {
    decim: RealDecimator,
    alpha: f32,
    state: f32,
    /// Audio sample rate (fs1 / integer factor).
    pub fs: f64,
}

impl MonoAudio {
    /// `deemphasis_us`: 50 in Europe and most of the world, 75 in the Americas and South Korea.
    pub fn new(fs1: f64, deemphasis_us: f64) -> Self {
        let d = ((fs1 / 48e3).round() as usize).max(1);
        let fs = fs1 / d as f64;
        let alpha = (-1.0 / (fs * deemphasis_us * 1e-6)).exp() as f32;
        Self { decim: RealDecimator::new(lowpass(taps_for(255, TARGET_FS1, fs1), 15e3, fs1), d), alpha, state: 0.0, fs }
    }

    /// Discriminator output (Hz) in, audio scaled so ±75 kHz deviation is about ±1.
    pub fn process(&mut self, disc: &[f32], out: &mut Vec<f32>) {
        let start = out.len();
        self.decim.process(disc, out);
        for v in &mut out[start..] {
            self.state = (1.0 - self.alpha) * (*v / 75e3) + self.alpha * self.state;
            *v = self.state;
        }
    }
}

/// A narrow channel `offset_hz` from the centre, through a discriminator: its sample rate (`rate` or a little
/// more), its instantaneous frequency (Hz) and its level. Mixed down, decimated in two integer steps and kept to
/// ±`half_width_hz`, for data sent as FSK over FM.
pub fn discriminate(iq: &[Complex32], fs: f64, offset_hz: f64, half_width_hz: f64, rate: f64) -> (f64, Vec<f32>, Vec<f32>) {
    let d = ((fs / rate).floor() as usize).max(1);
    let root = (d as f64).sqrt();
    let d2 = (1..=d).filter(|k| d % k == 0).min_by(|a, b| (*a as f64 - root).abs().total_cmp(&(*b as f64 - root).abs())).unwrap_or(1);
    let d1 = d / d2;
    let (fs1, fs2) = (fs / d1 as f64, fs / d as f64);
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let (mut y1, mut y2, mut z) = (Vec::new(), Vec::new(), Vec::new());
    ComplexDecimator::new(lowpass(8 * d1 + 1, (0.4 * fs1).min(4.0 * half_width_hz), fs), d1).process(&x, &mut y1);
    ComplexDecimator::new(lowpass(8 * d2 + 1, (0.45 * fs2).min(2.0 * half_width_hz), fs1), d2).process(&y1, &mut y2);
    let taps = ((4.0 * fs2 / half_width_hz) as usize).clamp(15, 255) | 1;
    ComplexDecimator::new(lowpass(taps, half_width_hz, fs2), 1).process(&y2, &mut z);
    let k = (fs2 / (2.0 * std::f64::consts::PI)) as f32;
    let mut prev = Complex32::new(1.0, 0.0);
    let freq = z
        .iter()
        .map(|&s| {
            let f = (s * prev.conj()).arg() * k;
            prev = s;
            f
        })
        .collect();
    (fs2, freq, z.iter().map(|v| v.norm()).collect())
}
