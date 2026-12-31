//! Wideband FM: station selection from an IQ capture, discriminator, the MPX baseband (mono audio, 19 kHz
//! pilot, stereo subcarrier, RDS at 57 kHz) and stereo audio with de-emphasis (ITU-R BS.450, the pilot-tone system).
//! Decimation is by integers, so it can also run as a stream.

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

/// The stereo pilot, whose double is the carrier of the difference between the channels.
const PILOT_HZ: f64 = 19e3;
/// Bandwidth of the loop that follows the pilot, Hz: it takes the station's clock against ours (a few Hz at most), and
/// lets in little of the noise.
const LOOP_HZ: f64 = 8.0;
/// The pilot is looked at through two one-pole filters this wide: the sound stays 4 kHz away from it.
const PILOT_BAND_HZ: f64 = 400.0;
/// Pilot over the noise in that band, dB: at the first the sound is still mono, from the second on fully stereo. The
/// difference between the channels sits higher in the MPX, where FM's noise is stronger, so in stereo a weak station
/// hisses some 20 dB more than in mono.
const BLEND_DB: (f32, f32) = (22.0, 36.0);
/// How fast the measures of the pilot and the blend move, seconds.
const PILOT_AVERAGE_S: f64 = 0.08;

/// Stereo audio from the discriminator output: 15 kHz low-pass, decimation to ~48 kHz and de-emphasis. The difference
/// between the channels is demodulated with the pilot's own phase; without a pilot, or with a weak one, both channels
/// carry the same.
pub struct StereoAudio {
    sum: RealDecimator,
    pilot: ComplexDecimator,
    difference: ComplexDecimator,
    /// The pilot's band alone: the state of its two filters, and how fast they move.
    narrow: [Complex32; 2],
    narrow_rate: f32,
    /// Phase of the 19 kHz oscillator; the 38 kHz one is its double, so the two never part.
    osc: f64,
    step: f64,
    /// The pilot against the oscillator: phase, and its change a sample.
    theta: f64,
    drift: f64,
    gains: (f64, f64),
    /// Averages of the pilot along its phase and of the power across it, and how fast they move.
    level: f32,
    noise: f32,
    average: f32,
    blend: f32,
    alpha: f32,
    state: [f32; 2],
    mono: Vec<f32>,
    /// Audio sample rate (fs1 / integer factor).
    pub fs: f64,
}

impl StereoAudio {
    /// `deemphasis_us`: 50 in Europe and most of the world, 75 in the Americas and South Korea.
    pub fn new(fs1: f64, deemphasis_us: f64) -> Self {
        let d = ((fs1 / 48e3).round() as usize).max(1);
        let fs = fs1 / d as f64;
        // one filter for all three, so that they are late by the same
        let taps = lowpass(taps_for(255, TARGET_FS1, fs1), 15e3, fs1);
        let w = 2.0 * std::f64::consts::PI * LOOP_HZ / fs;
        Self {
            sum: RealDecimator::new(taps.clone(), d),
            pilot: ComplexDecimator::new(taps.clone(), d),
            difference: ComplexDecimator::new(taps, d),
            narrow: [Complex32::default(); 2],
            narrow_rate: (1.0 - (-2.0 * std::f64::consts::PI * PILOT_BAND_HZ / fs).exp()) as f32,
            osc: 0.0,
            step: -2.0 * std::f64::consts::PI * PILOT_HZ / fs1,
            theta: 0.0,
            drift: 0.0,
            gains: (std::f64::consts::SQRT_2 * w, w * w),
            level: 0.0,
            noise: 0.0,
            average: (1.0 / (fs * PILOT_AVERAGE_S)) as f32,
            blend: 0.0,
            alpha: (-1.0 / (fs * deemphasis_us * 1e-6)).exp() as f32,
            state: [0.0; 2],
            mono: Vec::new(),
            fs,
        }
    }

    /// Discriminator output (Hz) in, audio scaled so ±75 kHz deviation is about ±1: left and right in turns.
    pub fn process(&mut self, disc: &[f32], out: &mut Vec<f32>) {
        let (mut at_pilot, mut at_double) = (Vec::with_capacity(disc.len()), Vec::with_capacity(disc.len()));
        let rot = Complex32::from_polar(1.0, self.step as f32);
        for chunk in disc.chunks(4096) {
            let mut z = Complex32::from_polar(1.0, self.osc as f32);
            for &v in chunk {
                at_pilot.push(z * v);
                at_double.push(z * z * v);
                z *= rot;
            }
            self.osc = (self.osc + self.step * chunk.len() as f64) % (2.0 * std::f64::consts::PI);
        }
        let (mut pilot, mut difference) = (Vec::new(), Vec::new());
        self.mono.clear();
        self.sum.process(disc, &mut self.mono);
        self.pilot.process(&at_pilot, &mut pilot);
        self.difference.process(&at_double, &mut difference);

        out.reserve(2 * self.mono.len());
        for ((m, p), d) in self.mono.iter().zip(&pilot).zip(&difference) {
            let mut z = *p;
            for state in &mut self.narrow {
                *state += (z - *state) * self.narrow_rate;
                z = *state;
            }
            let back = Complex32::from_polar(1.0, -self.theta as f32);
            z *= back;
            let error = z.arg() as f64;
            self.drift += self.gains.1 * error;
            self.theta = (self.theta + self.drift + self.gains.0 * error) % (2.0 * std::f64::consts::PI);
            self.level += self.average * (z.re - self.level);
            self.noise += self.average * (z.im * z.im - self.noise);
            let aim = if self.level > 0.0 { ((self.pilot_db() - BLEND_DB.0) / (BLEND_DB.1 - BLEND_DB.0)).clamp(0.0, 1.0) } else { 0.0 };
            self.blend += self.average * (aim - self.blend);
            // the pilot is sin(ωt) and the difference rides on sin(2ωt), so it comes out on the imaginary axis
            let half = 2.0 * (d * back * back).im * self.blend;
            for (state, v) in self.state.iter_mut().zip([m + half, m - half]) {
                *state = (1.0 - self.alpha) * (v / 75e3) + self.alpha * *state;
                out.push(*state);
            }
        }
    }

    /// The pilot over the noise beside it, dB.
    fn pilot_db(&self) -> f32 {
        10.0 * ((self.level * self.level + 1e-9) / (2.0 * self.noise + 1e-9)).log10()
    }

    /// Whether the channels differ now: there is a pilot, strong enough.
    pub fn stereo(&self) -> bool {
        self.blend > 0.05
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

#[cfg(test)]
mod tests {
    use super::*;

    const TAU: f64 = 2.0 * std::f64::consts::PI;

    /// A station 300 kHz from the centre with a tone in each channel, at 2.4 MS/s: the pilot off by `ppm`, noise in the
    /// air of amplitude `noise`. `pilot`: its share of the deviation, none for a mono station.
    fn station(seconds: f64, left_hz: f64, right_hz: f64, pilot: f64, ppm: f64, noise: f32) -> Vec<Complex32> {
        let fs = 2.4e6;
        let mut phase = 0.0f64;
        let mut seed = 7u64;
        let mut uniform = move || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        (0..(seconds * fs) as usize)
            .map(|i| {
                let t = i as f64 / fs;
                let (l, r) = ((TAU * left_hz * t).sin(), (TAU * right_hz * t).sin());
                let w = TAU * PILOT_HZ * (1.0 + ppm * 1e-6) * t + 1.0;
                let side = if pilot > 0.0 { 0.45 * (l - r) * (2.0 * w).sin() } else { 0.0 };
                let mpx = 0.45 * (l + r) + side + pilot * w.sin();
                phase += TAU * 75e3 * mpx / fs;
                let (a, b) = ((-2.0 * uniform().ln()).sqrt() as f32 * noise, TAU as f32 * uniform() as f32);
                Complex32::from_polar(0.5, ((phase + TAU * 300e3 * t) % TAU) as f32) + Complex32::from_polar(a, b)
            })
            .collect()
    }

    fn listen(iq: &[Complex32]) -> (Vec<f32>, Vec<f32>, StereoAudio) {
        let mut demod = FmDemod::new(2.4e6, 300e3);
        let mut audio = StereoAudio::new(demod.fs1, 50.0);
        let mut out = Vec::new();
        for part in iq.chunks(131_072) {
            let (mut disc, mut mpx) = (Vec::new(), Vec::new());
            demod.process(part, &mut disc, &mut mpx);
            audio.process(&disc, &mut out);
        }
        // the end, where everything has settled
        let half = out.len() / 4 * 2;
        (out[half..].iter().step_by(2).copied().collect(), out[half + 1..].iter().step_by(2).copied().collect(), audio)
    }

    /// Amplitude of the tone at `hz`.
    fn tone(x: &[f32], fs: f64, hz: f64) -> f32 {
        let z: Complex32 = x.iter().enumerate().map(|(i, v)| Complex32::from_polar(*v, (-TAU * hz * i as f64 / fs) as f32)).sum();
        2.0 * z.norm() / x.len() as f32
    }

    fn db(a: f32, b: f32) -> f32 {
        20.0 * (a / b).log10()
    }

    #[test]
    fn each_channel_has_its_own_sound() {
        for ppm in [-60.0, 0.0, 60.0] {
            let (l, r, audio) = listen(&station(1.5, 1000.0, 3000.0, 0.09, ppm, 0.02));
            assert!(audio.stereo(), "{ppm} ppm: blend {} at {} dB", audio.blend, audio.pilot_db());
            let (ll, lr) = (tone(&l, audio.fs, 1000.0), tone(&l, audio.fs, 3000.0));
            let (rr, rl) = (tone(&r, audio.fs, 3000.0), tone(&r, audio.fs, 1000.0));
            assert!(db(ll, rl) > 30.0 && db(rr, lr) > 30.0, "{ppm} ppm: {ll} {lr} {rr} {rl}");
            // 0.9 of the deviation, less the de-emphasis of 50 us at 1 kHz
            assert!((ll - 0.86).abs() < 0.04, "{ll}");
        }
    }

    #[test]
    fn a_mono_station_plays_the_same_in_both() {
        let (l, r, audio) = listen(&station(1.0, 1000.0, 3000.0, 0.0, 0.0, 0.02));
        assert!(!audio.stereo());
        assert!(l.iter().zip(&r).all(|(a, b)| (a - b).abs() < 0.01));
        assert!((tone(&l, audio.fs, 1000.0) - 0.43).abs() < 0.03);
    }

    #[test]
    fn a_weak_station_falls_back_to_mono() {
        // about 12 dB in the channel: the difference would hiss far over the sum
        let (l, r, audio) = listen(&station(1.5, 1000.0, 3000.0, 0.09, 20.0, 0.4));
        let apart: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).powi(2)).sum::<f32>() / l.len() as f32;
        assert!(apart.sqrt() < 0.1, "blend {} at {} dB, apart {}", audio.blend, audio.pilot_db(), apart.sqrt());
        assert!(tone(&l, audio.fs, 1000.0) > 0.35);
    }
}
