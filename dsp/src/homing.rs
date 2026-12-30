//! The signal that rescuers home in on: distress beacons of ships, aircraft and people send it on 121.5 MHz (some on 243 MHz)
//! for as long as their battery lasts. A carrier in AM with a tone that slides up or down by 700 Hz or more between 300 and
//! 1600 Hz, two to four times a second, again and again (Rec. ITU-R M.690-3, annex 1).
//!
//! It says nothing about who it is. The tone is followed through the envelope, a spectrum every 10 ms: it has to come back
//! to the same pitch after one slide, and to go one way all along it. A voice, a siren that goes up and down, music and a
//! steady tone don't.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::am::AmDemod;

/// The channels for distress, and how far off a beacon may be.
const DISTRESS_HZ: [f64; 2] = [121.5e6, 243e6];
const OFF_HZ: f64 = 10e3;

/// The tone, with room for the drift of a cheap oscillator.
const LOWEST_HZ: f64 = 250.0;
const HIGHEST_HZ: f64 = 1_750.0;
/// The slide: 700 Hz by the book, less what its ends lose in a spectrum of 25 ms.
const SLIDE_HZ: f64 = 550.0;
/// Slides a second, with some room.
const SLOWEST: f64 = 1.8;
const FASTEST: f64 = 4.4;
const HOP_S: f64 = 0.01;
const LONG_S: f64 = 0.025;
/// How much of the sound between those pitches the tone has.
const CLEAR: f32 = 0.45;
/// Moments that have a clear tone, and those of them that agree with one slide later.
const TONAL: f64 = 0.7;
const AGREE: f64 = 0.8;
const SAME_HZ: f64 = 70.0;
/// Parts of a slide that are compared with each other.
const PARTS: usize = 10;
/// Two slides and a half at least.
const SHORTEST_S: f64 = 1.2;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Beacon {
    /// Slides a second, and the pitch from its beginning to its end.
    pub rate: f64,
    pub from_hz: f64,
    pub to_hz: f64,
    /// On a channel for distress. Others are used for training.
    pub distress: bool,
}

/// The homing signal of the carrier `offset_hz` from the centre of a capture; `hz` is where that is on the air.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64, hz: f64) -> Option<Beacon> {
    if (iq.len() as f64) < SHORTEST_S * fs {
        return None;
    }
    let mut d = AmDemod::new(fs, offset_hz);
    let sound = d.envelope(iq);
    let (rate, from_hz, to_hz) = slide(&sound[(0.02 * d.audio_rate) as usize..], d.audio_rate)?;
    let distress = DISTRESS_HZ.iter().any(|c| (hz - c).abs() <= OFF_HZ);
    Some(Beacon { rate, from_hz, to_hz, distress })
}

/// The pitch of the sound every 10 ms, None where no tone stands out.
fn pitches(sound: &[f32], fs: f64) -> Vec<Option<f64>> {
    let long = (LONG_S * fs) as usize;
    let n = (4 * long).next_power_of_two();
    let fft = FftPlanner::new().plan_fft_forward(n);
    let window = crate::sweep::hann(long);
    let bin = fs / n as f64;
    let (lo, hi) = ((LOWEST_HZ / bin) as usize, (HIGHEST_HZ / bin) as usize);
    // a tone is as wide as the window makes it
    let near = (2.0 * fs / long as f64 / bin) as usize;
    sound
        .windows(long)
        .step_by((HOP_S * fs) as usize)
        .map(|w| {
            let mean = w.iter().sum::<f32>() / long as f32;
            let mut x: Vec<Complex32> = w.iter().zip(&window).map(|(v, k)| Complex32::new((v - mean) * k, 0.0)).collect();
            x.resize(n, Complex32::default());
            fft.process(&mut x);
            let p: Vec<f32> = x[..hi + near].iter().map(|v| v.norm_sqr()).collect();
            let top = (lo..hi).max_by(|&a, &b| p[a].total_cmp(&p[b]))?;
            let tone: f32 = p[top.saturating_sub(near)..top + near].iter().sum();
            let all: f32 = p[lo.saturating_sub(near)..].iter().sum();
            (tone > CLEAR * all).then_some(top as f64 * bin)
        })
        .collect()
}

/// Slides a second and the pitch at both ends.
fn slide(sound: &[f32], fs: f64) -> Option<(f64, f64, f64)> {
    let pitch = pitches(sound, fs);
    let clear = pitch.iter().flatten().count() as f64;
    if clear < TONAL * pitch.len() as f64 {
        return None;
    }
    // how well the tone agrees with itself so many steps later
    let agree = |lag: usize| {
        let pairs: Vec<f64> = pitch.iter().zip(&pitch[lag..]).filter_map(|(a, b)| Some((((*a)? - (*b)?) as f64).abs())).collect();
        pairs.iter().filter(|d| **d < SAME_HZ).count() as f64 / pairs.len().max(1) as f64
    };
    let (shortest, longest) = ((1.0 / FASTEST / HOP_S) as usize, (1.0 / SLOWEST / HOP_S) as usize);
    let lags: Vec<(usize, f64)> = (shortest..=longest.min(pitch.len() / 2)).map(|l| (l, agree(l))).collect();
    let best = lags.iter().map(|l| l.1).fold(0.0, f64::max);
    if best < AGREE {
        return None;
    }
    // of two slides and one, the one
    let first = lags.iter().position(|l| l.1 > best - 0.08)?;
    let end = (first + 4).min(lags.len());
    let near = &lags[first..end];
    let top = near.iter().map(|l| l.1).fold(0.0, f64::max);
    let same: Vec<usize> = near.iter().filter(|l| l.1 == top).map(|l| l.0).collect();
    let long = same.iter().sum::<usize>() as f64 / same.len() as f64;
    // finer, by how far the phase may drift over the capture
    let folded = |long: f64| -> Option<(f64, Vec<f64>)> {
        let mut parts = vec![Vec::new(); PARTS];
        for (i, f) in pitch.iter().enumerate() {
            if let Some(f) = f {
                parts[((i as f64 / long).fract() * PARTS as f64) as usize % PARTS].push(*f);
            }
        }
        let mut spread = 0.0;
        let mut middle = Vec::new();
        for p in &mut parts {
            if p.is_empty() {
                return None;
            }
            p.sort_by(f64::total_cmp);
            let m = p[p.len() / 2];
            spread += p.iter().map(|f| (f - m).abs().min(300.0)).sum::<f64>() / p.len() as f64;
            middle.push(m);
        }
        Some((spread, middle))
    };
    let (long, (_, middle)) = (-10..=10).map(|k| long + k as f64 * 0.1).filter_map(|l| Some((l, folded(l)?))).min_by(|a, b| a.1.0.total_cmp(&b.1.0))?;
    // the slide begins after the greatest leap; from there it goes one way, except for a part that has both ends
    let leap = (0..PARTS).max_by(|&a, &b| (middle[(a + 1) % PARTS] - middle[a]).abs().total_cmp(&(middle[(b + 1) % PARTS] - middle[b]).abs()))?;
    let along: Vec<f64> = (1..=PARTS).map(|k| middle[(leap + k) % PARTS]).collect();
    let steps: Vec<f64> = along.windows(2).map(|w| w[1] - w[0]).collect();
    let way = steps.iter().sum::<f64>().signum();
    let forth = steps.iter().filter(|s| **s * way > 10.0).count();
    let back = steps.iter().map(|s| (-*s * way).max(0.0)).fold(0.0, f64::max);
    let (from_hz, to_hz) = (along[0], along[PARTS - 1]);
    (forth >= PARTS - 3 && back < SAME_HZ && (to_hz - from_hz).abs() >= SLIDE_HZ).then(|| (1.0 / (long * HOP_S), from_hz.round(), to_hz.round()))
}

/// A made-up beacon for the tests: `rate` slides a second from one pitch to another, the carrier full for a
/// third of each wave and low for the rest.
#[cfg(test)]
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, rate: f64, from_hz: f64, to_hz: f64) -> Vec<Complex32> {
    use std::f64::consts::TAU;
    let mut wave = 0f64;
    (0..(fs * seconds) as usize)
        .map(|i| {
            let t = i as f64 / fs;
            wave = (wave + (from_hz + (to_hz - from_hz) * (t * rate).fract()) / fs).fract();
            let level = if wave < 0.35 { 0.3 } else { 0.025 };
            Complex32::from_polar(level, (TAU * (offset_hz * t).fract()) as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;
    use crate::ofdm::synth::Rng;

    const FS: f64 = 240e3;
    const AT: f64 = 40e3;

    fn noisy(mut x: Vec<Complex32>, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut g = Rng(seed);
        x.iter_mut().for_each(|v| *v += Complex32::new(g.gauss(), g.gauss()) * sigma);
        x
    }

    #[test]
    fn slides_down_and_up() {
        for (k, (rate, from, to)) in [(3.1, 1_500.0, 420.0), (2.0, 1_300.0, 580.0), (4.0, 1_600.0, 320.0), (2.6, 350.0, 1_400.0)].into_iter().enumerate() {
            for seconds in [1.5, 4.0] {
                let x = noisy(synth(FS, AT, seconds, rate, from, to), 0.02, 3 + k as u64);
                let b = report(&x, FS, AT + 20.0, 121.5e6 + 2e3).unwrap_or_else(|| panic!("{rate} a second, {from} to {to}, {seconds} s"));
                assert!((b.rate - rate).abs() < 0.12, "{b:?} for {rate}");
                assert!((b.from_hz - from).abs() < 120.0 && (b.to_hz - to).abs() < 120.0, "{b:?} for {from} to {to}");
                assert!(b.distress);
            }
        }
        let x = noisy(synth(FS, AT, 1.5, 3.0, 1_500.0, 420.0), 0.02, 1);
        assert!(!report(&x, FS, AT, 121.775e6).unwrap().distress);
    }

    #[test]
    fn weaker_than_it_could_be_listened_to() {
        // the carrier's peak 5 dB over the noise in 8 kHz
        let sigma = 0.3 * 10f32.powf(-5.0 / 20.0) / 2f32.sqrt() * (FS as f32 / 8e3).sqrt();
        let found = (0..10).filter(|&s| report(&noisy(synth(FS, AT, 1.5, 3.0, 1_500.0, 420.0), sigma, 20 + s), FS, AT, 121.5e6).is_some()).count();
        assert!(found >= 8, "{found} of 10");
    }

    #[test]
    fn no_beacon_in_voices_music_tones_or_sirens() {
        for seed in 0..12 {
            let voice = cs8_to_complex(&crate::am::synth_capture(FS, AT, 3.0, 3.0, 0.0, 3.0, seed));
            assert_eq!(report(&voice, FS, AT, 121.5e6), None, "voice {seed}");
            let music = cs8_to_complex(&crate::am::synth_station(FS, AT, 3.0, true, 3.0, seed));
            assert_eq!(report(&music, FS, AT, 121.5e6), None, "music {seed}");
            let noise = noisy(vec![Complex32::default(); (3.0 * FS) as usize], 0.1, seed);
            assert_eq!(report(&noise, FS, AT, 121.5e6), None, "noise {seed}");
        }
        let am = |pitch: &dyn Fn(f64) -> f64| -> Vec<Complex32> {
            let mut wave = 0f64;
            let x = (0..(3.0 * FS) as usize)
                .map(|i| {
                    let t = i as f64 / FS;
                    wave += std::f64::consts::TAU * pitch(t) / FS;
                    Complex32::from_polar(0.3 * (1.0 + 0.8 * wave.sin()) as f32, (std::f64::consts::TAU * (AT * t).fract()) as f32)
                })
                .collect();
            noisy(x, 0.02, 9)
        };
        let up_and_down = |t: f64| 950.0 + 500.0 * (std::f64::consts::TAU * 3.0 * t).sin();
        let two_tones = |t: f64| if (t * 2.5).fract() < 0.5 { 600.0 } else { 1_400.0 };
        let short = |t: f64| 900.0 + 300.0 * (t * 3.0).fract();
        for (name, x) in [("a siren", am(&up_and_down)), ("two tones", am(&two_tones)), ("one tone", am(&|_| 1_000.0)), ("a short slide", am(&short))] {
            assert_eq!(report(&x, FS, AT, 121.5e6), None, "{name}");
        }
    }
}
