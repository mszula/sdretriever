//! AM voice (airband 118–137 MHz and elsewhere) and AM broadcasting, with a test for speech and one for programme.
//! The signal is moved to zero, decimated to 24 kS/s, filtered to ±4 kHz (8.33 kHz channels) and its envelope
//! taken. Speech is told by its rhythm: the
//! audio power of syllables and pauses varies a lot from one 20 ms window to the next, noise does not. Speech and
//! music both put most of their power below 2 kHz, where the noise on a bare carrier spreads evenly up to the
//! filter's edge, and neither is one steady tone, as a beacon's Morse is.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

pub const AUDIO_RATE_TARGET: f64 = 24_000.0;

/// Decimation factors (d1, d2) with d1·d2 ≈ fs / 24 kHz, d1 as close to √ as divisors allow.
pub(crate) fn factors(fs: f64) -> (usize, usize) {
    let d = (fs / AUDIO_RATE_TARGET).round().max(1.0) as usize;
    let root = (d as f64).sqrt();
    let d1 = (1..=d).filter(|k| d % k == 0).min_by(|a, b| ((*a as f64) - root).abs().total_cmp(&((*b as f64) - root).abs())).unwrap_or(1);
    (d.max(1) / d1, d1)
}

/// Streaming AM envelope of a ±4 kHz channel at ~24 kHz, for the analysis (listening goes through receiver.rs).
pub struct AmDemod {
    mixer: Mixer,
    dec1: ComplexDecimator,
    dec2: ComplexDecimator,
    channel: ComplexDecimator,
    pub audio_rate: f64,
    x1: Vec<Complex32>,
    x2: Vec<Complex32>,
    x3: Vec<Complex32>,
}

impl AmDemod {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let (d1, d2) = factors(fs);
        let fs1 = fs / d1 as f64;
        let audio_rate = fs1 / d2 as f64;
        Self {
            mixer: Mixer::new(offset_hz, fs),
            dec1: ComplexDecimator::new(lowpass(8 * d1 + 1, (fs1 * 0.4).min(40e3), fs), d1),
            dec2: ComplexDecimator::new(lowpass(8 * d2 + 1, audio_rate * 0.45, fs1), d2),
            channel: ComplexDecimator::new(lowpass(129, 4.0e3, audio_rate), 1),
            audio_rate,
            x1: Vec::new(),
            x2: Vec::new(),
            x3: Vec::new(),
        }
    }

    /// The channel at the audio rate, moved to zero (no levelling), for analysis.
    pub fn channel(&mut self, iq: &[Complex32]) -> Vec<Complex32> {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        self.x1.clear();
        self.dec1.process(&x, &mut self.x1);
        self.x2.clear();
        self.dec2.process(&self.x1, &mut self.x2);
        self.x3.clear();
        self.channel.process(&self.x2, &mut self.x3);
        self.x3.clone()
    }

    /// The envelope of the channel at the audio rate (no levelling), for analysis.
    pub fn envelope(&mut self, iq: &[Complex32]) -> Vec<f32> {
        self.channel(iq).iter().map(|v| v.norm()).collect()
    }
}

/// What a capture says about an AM signal.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Fraction of 100 ms windows with the carrier up (keyed transmissions come and go; ATIS stays).
    pub carrier_share: f32,
    /// RMS of the audio over the carrier while it is up: modulation depth.
    pub modulation: f32,
    /// Spread of the audio power over 20 ms windows (coefficient of variation): speech ≳ 0.8, noise ≈ 0.2.
    pub rhythm: f32,
    /// Share of samples, while the carrier is up, where the envelope falls under a quarter of its mean: AM
    /// speech keeps its carrier (≈ 0), on-off keyed data keeps dropping to nothing (≈ 0.5).
    pub dropouts: f32,
    /// Share of the power, while the carrier is up, in the carrier's own line, in the 100 ms that have the least
    /// there (the tenth): AM keeps more than half there however loud it gets, while FM's syllables spread it over
    /// their sidebands (a narrow channel filter turns FM's deviation into a ripple of the envelope that would pass
    /// for AM; in its pauses the carrier is bare).
    pub carrier_line: f32,
    /// Audio power per hertz in 150–2000 Hz over that in 2.5–3.5 kHz, while the carrier is up: speech and music ≳ 3,
    /// the noise on a bare carrier ≈ 1.
    pub tilt: f32,
    /// Share of the audio power in 150–4000 Hz that lies in its strongest line: a tone (a beacon's Morse, a test
    /// tone) ≈ 1, speech and music much less.
    pub tonal: f32,
    pub speech: bool,
    pub seconds: f32,
}

/// The carrier near `offset_hz`: the strongest line within ±60 kHz (the sweep knows a narrow signal only to its
/// bin, and the channel filter is ±4 kHz).
pub fn carrier_offset(iq: &[Complex32], fs: f64, offset_hz: f64) -> f64 {
    let m = ((fs / 150.0) as usize).next_power_of_two().clamp(1024, 1 << 16);
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(m);
    let win = crate::sweep::hann(m);
    let mut psd = vec![0f32; m];
    for b in iq.chunks_exact(m).take(40) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + m / 2) % m] += v.norm_sqr();
        }
    }
    let bin = fs / m as f64;
    (0..m)
        .map(|k| (k, (k as f64 - (m / 2) as f64) * bin))
        .filter(|(_, f)| (f - offset_hz).abs() <= 60e3)
        .max_by(|a, b| psd[a.0].total_cmp(&psd[b.0]))
        .map_or(offset_hz, |(_, f)| f)
}

/// The middle of a narrow FSK channel near `offset_hz`: from its strongest line (one of the tones, as often as not),
/// the centre of the power over the floor within `half_hz`, taken again from there until it stays.
pub fn channel_centre(iq: &[Complex32], fs: f64, offset_hz: f64, half_hz: f64) -> f64 {
    let m = ((fs / 150.0) as usize).next_power_of_two().clamp(1024, 1 << 16);
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(m);
    let win = crate::sweep::hann(m);
    let mut psd = vec![0f32; m];
    for b in iq.chunks_exact(m).take(40) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + m / 2) % m] += v.norm_sqr();
        }
    }
    let bin = fs / m as f64;
    let freq = |k: usize| (k as f64 - (m / 2) as f64) * bin;
    let near: Vec<usize> = (0..m).filter(|&k| (freq(k) - offset_hz).abs() <= 60e3).collect();
    let Some(&peak) = near.iter().max_by(|&&a, &&b| psd[a].total_cmp(&psd[b])) else { return offset_hz };
    let mut floor: Vec<f32> = near.iter().map(|&k| psd[k]).collect();
    floor.sort_by(f32::total_cmp);
    let floor = floor[floor.len() / 4];
    let mut c = freq(peak);
    for _ in 0..4 {
        let (mut w, mut s) = (0f64, 0f64);
        for &k in near.iter().filter(|&&k| (freq(k) - c).abs() <= half_hz) {
            let e = (psd[k] - floor).max(0.0) as f64;
            (w, s) = (w + e, s + e * freq(k));
        }
        if w <= 0.0 {
            break;
        }
        c = s / w;
    }
    c
}

/// Looks at the AM signal at `offset_hz`; None for captures too short to judge (under 0.3 s).
pub fn analyse(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let mut d = AmDemod::new(fs, offset_hz);
    let z = d.channel(iq);
    let env: Vec<f32> = z.iter().map(|v| v.norm()).collect();
    let rate = d.audio_rate;
    let skip = (rate * 0.02) as usize; // filter start-up
    let w100 = (rate * 0.1) as usize;
    if env.len() < skip + 3 * w100 {
        return None;
    }
    let env = &env[skip..];
    let levels: Vec<f32> = env.chunks_exact(w100).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let max = levels.iter().cloned().fold(0.0, f32::max);
    let min = levels.iter().cloned().fold(f32::MAX, f32::min);
    // keyed: the carrier drops well below its peak; a steady carrier counts as up all the time
    let keyed = min < 0.35 * max;
    let up: Vec<bool> = levels.iter().map(|&l| !keyed || l > 0.5 * max).collect();
    let carrier_share = up.iter().filter(|&&u| u).count() as f32 / up.len() as f32;
    // audio while up: envelope minus its 100 ms mean, over that mean
    let w20 = (rate * 0.02) as usize;
    let mut powers = Vec::new();
    let mut tenths: Vec<Vec<f32>> = Vec::new(); // the same, by the 100 ms they are from
    let mut sum2 = 0f64;
    let mut n = 0usize;
    for (i, c) in env.chunks_exact(w100).enumerate() {
        if !up[i] {
            continue;
        }
        let m = levels[i].max(1e-9);
        for s in c.chunks_exact(w20) {
            let p = s.iter().map(|&e| ((e - m) / m).powi(2)).sum::<f32>() / s.len() as f32;
            powers.push(p);
            sum2 += p as f64 * s.len() as f64;
            n += s.len();
        }
        tenths.push(powers[powers.len() - c.len() / w20..].to_vec());
    }
    let seconds = (iq.len() as f64 / fs) as f32;
    if powers.len() < 10 {
        let (tilt, tonal) = (0.0, 0.0);
        return Some(Report { carrier_share, modulation: 0.0, rhythm: 0.0, dropouts: 0.0, carrier_line: 0.0, tilt, tonal, speech: false, seconds });
    }
    let (mut low, mut all) = (0usize, 0usize);
    for (i, c) in env.chunks_exact(w100).enumerate().filter(|(i, _)| up[*i]) {
        low += c.iter().filter(|&&e| e < 0.25 * levels[i]).count();
        all += c.len();
    }
    let dropouts = low as f32 / all.max(1) as f32;
    let modulation = (sum2 / n as f64).sqrt() as f32;
    let rhythm = spread(&powers);
    // one packet in noise has a rhythm too: a loud moment among quiet ones. But the pauses of speech are the bare
    // carrier, a level line, while noise never falls quiet (its envelope spreads by 0.27)
    powers.sort_by(f32::total_cmp);
    let pauses = powers[powers.len() / 10] < 0.15;
    // and one packet over somebody's steady carrier is over after a moment, while syllables go on
    tenths.sort_by(|a, b| b.iter().sum::<f32>().total_cmp(&a.iter().sum()));
    let goes_on = keyed || spread(&tenths[2..].concat()) > 0.35;
    let carrier_line = carrier_line(&z[skip..], w100, &up);
    let speech = rhythm > 0.7 && modulation > 0.08 && dropouts < 0.1 && pauses && goes_on && carrier_line > 0.3;
    let (tilt, tonal) = audio_shape(env, &levels, w100, &up, rate);
    Some(Report { carrier_share, modulation, rhythm, dropouts, carrier_line, tilt, tonal, speech, seconds })
}

/// The spectrum of the audio (the envelope over its 100 ms mean) while the carrier is up: how much more of it lies
/// low than high (`Report::tilt`), and how much in one line (`Report::tonal`).
fn audio_shape(env: &[f32], levels: &[f32], w100: usize, up: &[bool], rate: f64) -> (f32, f32) {
    const N: usize = 1024;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let mut p = vec![0f64; N / 2];
    for (i, c) in env.chunks_exact(w100).enumerate().filter(|(i, _)| up[*i]) {
        let m = levels[i].max(1e-9);
        for b in c.chunks_exact(N) {
            let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(&e, &w)| Complex32::new((e - m) / m * w, 0.0)).collect();
            fft.process(&mut buf);
            for (k, v) in buf[..N / 2].iter().enumerate() {
                p[k] += v.norm_sqr() as f64;
            }
        }
    }
    let bin = |hz: f64| ((hz / rate * N as f64).round() as usize).min(N / 2 - 1);
    let mean = |lo: f64, hi: f64| p[bin(lo)..=bin(hi)].iter().sum::<f64>() / (bin(hi) - bin(lo) + 1) as f64;
    let tilt = mean(150.0, 2000.0) / mean(2500.0, 3500.0).max(1e-30);
    let band = &p[bin(150.0)..=bin(4000.0)];
    let k = (0..band.len()).max_by(|&a, &b| band[a].total_cmp(&band[b])).unwrap_or(0);
    let line: f64 = band[k.saturating_sub(1)..(k + 2).min(band.len())].iter().sum();
    let tonal = line / band.iter().sum::<f64>().max(1e-30);
    (tilt as f32, tonal as f32)
}

/// The share of power in the strongest line (its bin and two either side) in the 100 ms windows of `z` where the
/// carrier is up: the tenth from the lowest.
fn carrier_line(z: &[Complex32], w100: usize, up: &[bool]) -> f32 {
    let n = w100.next_power_of_two();
    let fft = rustfft::FftPlanner::new().plan_fft_forward(n);
    let mut shares: Vec<f32> = Vec::new();
    for (c, _) in z.chunks_exact(w100).zip(up).filter(|(_, u)| **u) {
        let mut buf = vec![Complex32::new(0.0, 0.0); n];
        buf[..w100].copy_from_slice(c);
        fft.process(&mut buf);
        let p: Vec<f32> = buf.iter().map(|v| v.norm_sqr()).collect();
        let total = p.iter().sum::<f32>().max(1e-12);
        let k = (0..n).max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap();
        let line: f32 = (-2i64..=2).map(|d| p[(k as i64 + d).rem_euclid(n as i64) as usize]).sum();
        shares.push(line / total);
    }
    if shares.is_empty() {
        return 0.0;
    }
    shares.sort_by(f32::total_cmp);
    shares[shares.len() / 10]
}

/// Coefficient of variation: the standard deviation over the mean.
fn spread(x: &[f32]) -> f32 {
    let mean = x.iter().sum::<f32>() / x.len().max(1) as f32;
    let var = x.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / x.len().max(1) as f32;
    var.sqrt() / mean.max(1e-12)
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.next().max(1e-7), self.next());
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f32::consts::PI * v).cos()
    }
}

/// Something like speech at `rate`: a buzzing voice (pulse train around 120 Hz) through two formants that move
/// every syllable, syllables of 120–250 ms, words separated by short pauses. Not intelligible, but it has
/// speech's rhythm and spectrum.
pub fn synth_voice(rate: f64, seconds: f64, seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed ^ 0xA0);
    let n = (rate * seconds) as usize;
    let mut out = vec![0f32; n];
    let mut t = 0usize;
    let mut phase = 0f32;
    // two-pole resonators
    let res = |f: f32, bw: f32| {
        let r = (-std::f32::consts::PI * bw / rate as f32).exp();
        let c = 2.0 * r * (2.0 * std::f32::consts::PI * f / rate as f32).cos();
        (c, -r * r)
    };
    let (mut y1, mut y2, mut z1, mut z2) = (0f32, 0f32, 0f32, 0f32);
    while t < n {
        let syllables = 2 + (rng.next() * 4.0) as usize;
        for _ in 0..syllables {
            let len = ((0.12 + rng.next() * 0.13) * rate as f32) as usize;
            let (f1, f2) = (300.0 + rng.next() * 500.0, 900.0 + rng.next() * 1400.0);
            let (a1, b1) = res(f1, 90.0);
            let (a2, b2) = res(f2, 120.0);
            let f0 = 105.0 + rng.next() * 40.0;
            for k in 0..len {
                if t >= n {
                    break;
                }
                phase += f0 / rate as f32;
                let pulse = if phase >= 1.0 {
                    phase -= 1.0;
                    1.0
                } else {
                    0.0
                };
                let x = pulse + 0.02 * rng.gauss();
                let v1 = x + a1 * y1 + b1 * y2;
                y2 = y1;
                y1 = v1;
                let v2 = x + a2 * z1 + b2 * z2;
                z2 = z1;
                z1 = v2;
                let env = (std::f32::consts::PI * k as f32 / len as f32).sin();
                out[t] = (v1 * 0.6 + v2 * 0.4) * env;
                t += 1;
            }
        }
        t += ((0.08 + rng.next() * 0.25) * rate as f32) as usize; // between words
    }
    let peak = out.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9);
    out.iter_mut().for_each(|v| *v /= peak);
    out
}

/// Something like music at `rate`: chords of plucked notes with their overtones, a new chord every half second or so,
/// a bass line under them, and the level held even as a broadcaster's processing holds it.
pub fn synth_music(rate: f64, seconds: f64, seed: u64) -> Vec<f32> {
    let mut rng = Lcg(seed ^ 0x3C);
    let n = (rate * seconds) as usize;
    let mut out = vec![0f32; n];
    let mut t = 0usize;
    while t < n {
        let len = ((0.35 + rng.next() * 0.3) * rate as f32) as usize;
        let root = 110.0 * 2f32.powf((rng.next() * 12.0).floor() / 12.0);
        // a triad an octave or two up, and the root in the bass
        let notes = [root * 0.5, root * 2.0, root * 2.0 * 2f32.powf(4.0 / 12.0), root * 2.0 * 2f32.powf(7.0 / 12.0), root * 4.0];
        for k in 0..len.min(n - t) {
            let time = k as f32 / rate as f32;
            let mut v = 0.0;
            for (j, &f) in notes.iter().enumerate() {
                let decay = (-time * (2.0 + j as f32)).exp();
                for h in 1..=4 {
                    v += decay / h as f32 * (2.0 * std::f32::consts::PI * f * h as f32 * time + j as f32).sin();
                }
            }
            out[t + k] = v;
        }
        t += len;
    }
    // the processing: an automatic gain that keeps the level up between the attacks, and a soft limiter on the peaks
    let a = (-1.0 / (0.05 * rate as f32)).exp();
    let mut level = out.iter().take((0.05 * rate) as usize).map(|v| v.abs()).sum::<f32>() / (0.05 * rate as f32);
    for v in &mut out {
        level = a * level + (1.0 - a) * v.abs();
        *v = (*v / (3.0 * level.max(1e-6))).tanh();
    }
    let peak = out.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9);
    out.iter_mut().for_each(|v| *v /= peak);
    out
}

/// An AM broadcaster at `fs`, `offset_hz` from the centre: a carrier that never stops, with music (or speech) at 80%
/// peak modulation, over noise of `noise` (int8 levels).
pub fn synth_station(fs: f64, offset_hz: f64, seconds: f64, music: bool, noise: f32, seed: u64) -> Vec<u8> {
    let audio = if music { synth_music(AUDIO_RATE_TARGET, seconds + 0.1, seed) } else { synth_voice(AUDIO_RATE_TARGET, seconds + 0.1, seed) };
    modulate(fs, offset_hz, seconds, &audio, 1.0, 0.0, noise, seed)
}

/// An AM channel at `fs`, `offset_hz` from the centre: a keyed transmission (carrier on for `on_s`, off for
/// `off_s`, repeating) of synthetic speech at 80% peak modulation, over noise of `noise` (int8 levels).
pub fn synth_capture(fs: f64, offset_hz: f64, seconds: f64, on_s: f64, off_s: f64, noise: f32, seed: u64) -> Vec<u8> {
    let voice = synth_voice(AUDIO_RATE_TARGET, seconds + 0.1, seed);
    modulate(fs, offset_hz, seconds, &voice, on_s, off_s, noise, seed)
}

/// `audio` (at 24 kHz) on a carrier keyed as `synth_capture` says.
fn modulate(fs: f64, offset_hz: f64, seconds: f64, voice: &[f32], on_s: f64, off_s: f64, noise: f32, seed: u64) -> Vec<u8> {
    let rate = AUDIO_RATE_TARGET;
    let n = (fs * seconds) as usize;
    let mut rng = Lcg(seed ^ 0x5A);
    let step = 2.0 * std::f64::consts::PI * offset_hz / fs;
    let cycle = on_s + off_s;
    (0..n)
        .flat_map(|i| {
            let t = i as f64 / fs;
            let pos = t * rate;
            let k = pos as usize;
            let fr = (pos - k as f64) as f32;
            let m = voice[k.min(voice.len() - 2)] * (1.0 - fr) + voice[(k + 1).min(voice.len() - 1)] * fr;
            let on = off_s == 0.0 || t % cycle < on_s;
            let a = if on { 40.0 * (1.0 + 0.8 * m) } else { 0.0 };
            let ph = (step * i as f64 % (2.0 * std::f64::consts::PI)) as f32;
            let v = Complex32::from_polar(a, ph) + Complex32::new(noise * rng.gauss(), noise * rng.gauss());
            [v.re.round().clamp(-127.0, 127.0) as i8 as u8, v.im.round().clamp(-127.0, 127.0) as i8 as u8]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn speech_is_told_from_an_empty_carrier() {
        let fs = 2.28e6;
        let voice = cs8_to_complex(&synth_capture(fs, 200e3, 1.5, 1.0, 0.0, 3.0, 1));
        let r = analyse(&voice, fs, 200e3).unwrap();
        assert!(r.speech, "{r:?}");
        // the same carrier without modulation, and pure noise
        let mut flat = synth_capture(fs, 200e3, 1.5, 1.0, 0.0, 3.0, 1);
        let x = cs8_to_complex(&flat);
        let step = 2.0 * std::f64::consts::PI * 200e3 / fs;
        for (i, v) in x.iter().enumerate() {
            let c = Complex32::from_polar(40.0, (step * i as f64) as f32) + (v * 128.0 - Complex32::from_polar(40.0, (step * i as f64) as f32)) * 0.0;
            flat[2 * i] = c.re.round() as i8 as u8;
            flat[2 * i + 1] = c.im.round() as i8 as u8;
        }
        let r = analyse(&cs8_to_complex(&flat), fs, 200e3).unwrap();
        assert!(!r.speech && r.modulation < 0.05, "{r:?}");
    }

    /// A broadcaster's programme is told from the noise on a bare carrier and from a beacon's keyed tone, music as well
    /// as speech.
    #[test]
    fn programme_lies_low_and_is_no_tone() {
        let fs = 2.28e6;
        for music in [true, false] {
            for seed in 1..4 {
                let r = analyse(&cs8_to_complex(&synth_station(fs, 200e3, 2.0, music, 3.0, seed)), fs, 200e3).unwrap();
                // the made-up voice keeps one pitch a syllable, so its harmonics stand out more than a person's do
                assert!(r.carrier_share == 1.0 && r.tilt > 3.0 && (!music || r.tonal < 0.3), "music {music}, seed {seed}: {r:?}");
                assert!(r.speech != music, "music {music}, seed {seed}: {r:?}");
            }
        }
        // a weak bare carrier: its noise is audio of a kind, but flat
        let mut rng = Lcg(5);
        let carrier: Vec<Complex32> = (0..(fs * 2.0) as usize)
            .map(|i| Complex32::from_polar(0.03, (2.0 * std::f64::consts::PI * (200e3 * i as f64 / fs).fract()) as f32) + Complex32::new(0.04 * rng.gauss(), 0.04 * rng.gauss()))
            .collect();
        let r = analyse(&carrier, fs, 200e3).unwrap();
        assert!(r.modulation > 0.05 && r.tilt < 1.5, "{r:?}");
        // a non-directional beacon: a steady carrier and its name in Morse on a 1020 Hz tone
        let morse = [1, 0, 1, 1, 1, 0, 0, 0, 1, 0, 1, 0, 0, 0]; // dots and dashes of 100 ms
        let beacon: Vec<Complex32> = (0..(fs * 2.0) as usize)
            .map(|i| {
                let t = i as f64 / fs;
                let key = morse[(t / 0.1) as usize % morse.len()] as f64;
                let a = 0.3 * (1.0 + 0.5 * key * (2.0 * std::f64::consts::PI * 1020.0 * t).sin());
                Complex32::from_polar(a as f32, (2.0 * std::f64::consts::PI * (200e3 * t).fract()) as f32) + Complex32::new(0.01 * rng.gauss(), 0.01 * rng.gauss())
            })
            .collect();
        let r = analyse(&beacon, fs, 200e3).unwrap();
        assert!(r.tonal > 0.7, "{r:?}");
    }

    #[test]
    fn fm_voice_through_the_narrow_filter_is_not_am_speech() {
        use crate::nfm::{Dcs, Squelch, synth};
        let fs = 2.28e6;
        for (i, squelch) in [Squelch::None, Squelch::Tone(88.5), Squelch::Dcs(Dcs { code: 23, inverted: false })].into_iter().enumerate() {
            let iq = synth(fs, 150e3, 1.5, 0.1, 1.4, true, squelch, 0.02, 20.0, 3 + i as u64);
            let r = analyse(&iq, fs, 150e3).unwrap();
            assert!(!r.speech && r.carrier_line < 0.3, "{squelch:?}: {r:?}");
        }
        // while AM keeps its carrier line however deep it goes
        let r = analyse(&cs8_to_complex(&synth_capture(fs, 200e3, 1.5, 1.0, 0.0, 3.0, 1)), fs, 200e3).unwrap();
        assert!(r.speech && r.carrier_line > 0.5, "{r:?}");
    }

    #[test]
    fn on_off_keyed_data_is_not_speech() {
        // 433 MHz style telemetry: 2 kb/s OOK packets of 60 ms every 150 ms
        let fs = 2.28e6;
        let mut rng = Lcg(9);
        let bits: Vec<bool> = (0..20_000).map(|_| rng.next() > 0.5).collect();
        let x: Vec<Complex32> = (0..(fs * 1.5) as usize)
            .map(|i| {
                let t = i as f64 / fs;
                let on = t % 0.15 < 0.06 && bits[(t * 2000.0) as usize % bits.len()];
                let a = if on { 0.3 } else { 0.0 };
                Complex32::from_polar(a, (2.0 * std::f64::consts::PI * 100e3 * t) as f32) + Complex32::new(0.01 * rng.gauss(), 0.01 * rng.gauss())
            })
            .collect();
        let r = analyse(&x, fs, 100e3).unwrap();
        assert!(!r.speech, "{r:?}");
    }

    /// Noise with one 12 ms FSK packet `offset_hz` from the centre, `db` over the noise in the ±4 kHz channel, on
    /// top of a steady carrier 12 dB over it if `carrier`.
    fn one_packet(fs: f64, offset_hz: f64, seconds: f64, db: f32, carrier: bool, seed: u64) -> Vec<Complex32> {
        let mut rng = Lcg(seed);
        let sigma = 0.02f32;
        let level = |db: f32| (2.0 * sigma * sigma * (8e3 / fs) as f32 * 10f32.powf(db / 10.0)).sqrt();
        let start = ((0.1 + 0.8 * rng.next() as f64) * seconds * fs) as usize;
        let (mut phase, mut tone) = (0f64, 0f64);
        (0..(seconds * fs) as usize)
            .map(|i| {
                let mut v = Complex32::new(sigma * rng.gauss(), sigma * rng.gauss());
                if carrier {
                    v += Complex32::from_polar(level(12.0), (2.0 * std::f64::consts::PI * (offset_hz * i as f64 / fs).fract()) as f32);
                }
                if (start..start + (0.012 * fs) as usize).contains(&i) {
                    if (i - start) % (fs / 19_200.0) as usize == 0 {
                        tone = if rng.next() > 0.5 { offset_hz } else { offset_hz - 66e3 };
                    }
                    phase = (phase + tone / fs).fract();
                    v += Complex32::from_polar(level(db), (2.0 * std::f64::consts::PI * phase) as f32);
                }
                v
            })
            .collect()
    }

    #[test]
    fn one_packet_is_not_speech() {
        let fs = 240e3;
        let mut rhythmic = 0;
        for seed in 0..30u64 {
            for (seconds, db, carrier) in [(1.5, 15.0, false), (1.5, 20.0, false), (0.5, 15.0, false), (1.5, 22.0, true), (0.5, 22.0, true)] {
                let r = analyse(&one_packet(fs, 30e3, seconds, db, carrier, seed + 1), fs, 30e3).unwrap();
                rhythmic += (r.rhythm > 0.7 && r.dropouts < 0.1) as u32;
                assert!(!r.speech, "seed {seed}, {seconds} s, {db} dB, carrier {carrier}: {r:?}");
            }
        }
        // the rhythm alone would have taken most of them for speech
        assert!(rhythmic > 75, "{rhythmic} of 150");
    }

    #[test]
    fn keyed_transmission_comes_and_goes() {
        let fs = 2.28e6;
        let x = cs8_to_complex(&synth_capture(fs, -150e3, 3.0, 1.0, 1.0, 2.0, 2));
        let r = analyse(&x, fs, -150e3).unwrap();
        // on for 0–1 s and 2–3 s
        assert!((0.55..0.8).contains(&r.carrier_share), "{r:?}");
        assert!(r.speech, "{r:?}");
    }
}
