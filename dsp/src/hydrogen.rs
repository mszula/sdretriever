//! The line of neutral hydrogen, 1420.406 MHz: clouds of it all over the Milky Way glow at this frequency, moved up or down
//! by how fast they come or go. A radio with a directional antenna and an amplifier sees it as a low hill in the noise, a few
//! percent high after a minute.
//!
//! What stands in the way is the radio's own response, whose slopes and ripples are higher than the hill. So the radio listens
//! in turns at two places, with the line above its middle and then as far below. The response is the same in both and goes
//! away in their ratio; the line stays, once upright and once upside down in the other place, and the two are folded together
//! (frequency switching, as radio telescopes do it).

use std::f64::consts::TAU;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

/// The line at rest (a hyperfine transition known to a millihertz).
pub const LINE_HZ: f64 = 1_420_405_751.77;
const LIGHT_KMS: f64 = 299_792.458;

const N: usize = 4096;
/// The profile: speeds up to this far either way, in these steps. Hydrogen of the disc stays within them from most places
/// of the sky.
const REACH_KMS: f64 = 150.0;
const STEP_KMS: f64 = 2.0;
/// Beyond this there is seldom any, so what is there tells the slope that is left and the noise.
const EMPTY_KMS: f64 = 110.0;
/// How much of the band counts, and how far from its middle the radio's own spike reaches.
const USABLE: f64 = 0.46;
const SPIKE_HZ: f64 = 12e3;
/// A line: this many times the noise, over this many steps, and at least this share of the whole noise.
const SURE: f32 = 6.0;
const WIDE: usize = 3;
const LOWEST: f32 = 0.002;

/// One place that the radio listens at: the mean of its spectra, each brought to the same level.
#[derive(Clone)]
struct Place {
    offset_hz: f64,
    sum: Vec<f64>,
    blocks: f64,
}

/// What was heard. `share`: how much the noise rises at each speed, as a share of all of it, the first one at `from_kms`
/// and `step_kms` apart. Speeds are as seen from here: positive goes away.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Profile {
    pub seconds: f64,
    pub from_kms: f64,
    pub step_kms: f64,
    pub share: Vec<f32>,
    pub peak: Option<Peak>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Peak {
    pub kms: f64,
    pub share: f32,
    /// Times the noise of the profile.
    pub sigma: f32,
}

#[derive(Default)]
pub struct Hydrogen {
    places: Vec<Place>,
    fs: f64,
    seconds: f64,
}

/// The frequency of hydrogen that goes away at `kms`, from the line at rest.
fn doppler(kms: f64) -> f64 {
    -kms / LIGHT_KMS * LINE_HZ
}

fn median(v: &mut [f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f64::total_cmp).1
}

impl Hydrogen {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a stretch of samples at `fs` around `center_hz`.
    pub fn push(&mut self, iq: &[Complex32], fs: f64, center_hz: f64) {
        if self.fs != fs {
            // another rate has other bins
            *self = Hydrogen { fs, ..Default::default() };
        }
        let fft = FftPlanner::new().plan_fft_forward(N);
        let win: Vec<f32> = (0..N).map(|i| (0.5 - 0.5 * (TAU * i as f64 / N as f64).cos()) as f32).collect();
        let blocks: Vec<&[Complex32]> = (0..).map(|k| k * N / 2).take_while(|at| at + N <= iq.len()).map(|at| &iq[at..at + N]).collect();
        // radars and mobile networks nearby come in bursts: the blocks they are in don't count
        let power: Vec<f64> = blocks.iter().map(|b| b.iter().map(|v| v.norm_sqr() as f64).sum()).collect();
        let usual = median(&mut power.clone());
        let mut sum = vec![0f64; N];
        let mut used = 0.0;
        for (b, _) in blocks.iter().zip(&power).filter(|(_, p)| **p < 1.3 * usual) {
            let mut x: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * w).collect();
            fft.process(&mut x);
            for (s, v) in sum.iter_mut().zip(&x) {
                *s += v.norm_sqr() as f64;
            }
            used += 1.0;
        }
        let mut inside: Vec<f64> = (0..N).filter(|&k| self.bin_hz(k).abs() < USABLE * fs).map(|k| sum[k]).collect();
        let level = median(&mut inside);
        if used == 0.0 || !(level > 0.0) {
            return;
        }
        for s in &mut sum {
            *s *= used / level;
        }
        self.seconds += iq.len() as f64 / fs;
        let offset_hz = LINE_HZ - center_hz;
        match self.places.iter_mut().find(|p| (p.offset_hz - offset_hz).abs() < fs / N as f64) {
            Some(p) => {
                p.sum.iter_mut().zip(&sum).for_each(|(a, b)| *a += b);
                p.blocks += used;
            }
            None => self.places.push(Place { offset_hz, sum, blocks: used }),
        }
    }

    fn bin_hz(&self, k: usize) -> f64 {
        (if k < N / 2 { k as f64 } else { k as f64 - N as f64 }) * self.fs / N as f64
    }

    /// The hill so far; None until the radio was at both places.
    pub fn profile(&self) -> Option<Profile> {
        let up = self.places.iter().filter(|p| p.offset_hz > 0.0).max_by(|a, b| a.blocks.total_cmp(&b.blocks))?;
        let down = self.places.iter().filter(|p| p.offset_hz < 0.0).max_by(|a, b| a.blocks.total_cmp(&b.blocks))?;
        let ratio: Vec<f64> = up.sum.iter().zip(&down.sum).map(|(a, b)| (a / up.blocks) / (b / down.blocks) - 1.0).collect();
        let hz_per_bin = self.fs / N as f64;
        // the middle one of the bins of a step, so that a carrier in it doesn't count
        let around = |hz: f64, half_hz: f64| -> Option<f64> {
            if hz.abs() + half_hz > USABLE * self.fs || hz.abs() < SPIKE_HZ + half_hz {
                return None;
            }
            let (lo, hi) = (((hz - half_hz) / hz_per_bin).round() as i64, ((hz + half_hz) / hz_per_bin).round() as i64);
            Some(median(&mut (lo..hi.max(lo + 1)).map(|k| ratio[k.rem_euclid(N as i64) as usize]).collect::<Vec<_>>()))
        };
        let half_hz = doppler(STEP_KMS).abs() / 2.0;
        let steps = (2.0 * REACH_KMS / STEP_KMS) as usize + 1;
        let kms = |i: usize| i as f64 * STEP_KMS - REACH_KMS;
        let folded: Vec<Option<f64>> = (0..steps)
            .map(|i| {
                let hz = doppler(kms(i));
                let both = [around(up.offset_hz + hz, half_hz), around(down.offset_hz + hz, half_hz).map(|v| -v)];
                let known: Vec<f64> = both.into_iter().flatten().collect();
                (!known.is_empty()).then(|| known.iter().sum::<f64>() / known.len() as f64)
            })
            .collect();
        // the slope that is left, through both empty ends
        let end = |side: f64| {
            let v: Vec<f64> = (0..steps).filter(|&i| kms(i) * side > EMPTY_KMS).filter_map(|i| folded[i]).collect();
            median(&mut v.clone())
        };
        let (left, right) = (end(-1.0), end(1.0));
        if left.is_nan() || right.is_nan() {
            return None;
        }
        let mid = (REACH_KMS + EMPTY_KMS) / 2.0;
        let line = |i: usize| left + (right - left) * (kms(i) + mid) / (2.0 * mid);
        // a step that neither place knows lies between its neighbours
        let mut share: Vec<f32> = (0..steps).map(|i| folded[i].map_or(f32::NAN, |v| (v - line(i)) as f32)).collect();
        for i in 0..steps {
            if share[i].is_nan() {
                let next = share[i..].iter().find(|v| !v.is_nan()).copied().unwrap_or(0.0);
                let before = if i > 0 { share[i - 1] } else { next };
                share[i] = (before + next) / 2.0;
            }
        }
        let mut quiet: Vec<f64> = (0..steps).filter(|&i| kms(i).abs() > EMPTY_KMS).map(|i| share[i].abs() as f64).collect();
        let noise = 1.48 * median(&mut quiet) as f32 / (WIDE as f32).sqrt();
        let smooth = |i: usize| share[i - WIDE / 2..=i + WIDE / 2].iter().sum::<f32>() / WIDE as f32;
        let top = (WIDE / 2..steps - WIDE / 2).max_by(|&a, &b| smooth(a).total_cmp(&smooth(b)))?;
        let high = smooth(top);
        // half as high on both sides at least: a hill, not one step
        let hill = (1..=WIDE / 2 + 1).all(|d| [top.checked_sub(d), Some(top + d)].into_iter().flatten().filter(|&i| i < steps).all(|i| share[i] > high / 4.0));
        let peak = (high > SURE * noise && high > LOWEST && hill).then(|| Peak { kms: kms(top), share: high, sigma: high / noise });
        Some(Profile { seconds: self.seconds, from_kms: -REACH_KMS, step_kms: STEP_KMS, share, peak })
    }
}

/// `seconds` of the noise of a radio at `center_hz`, with a response of its own and with clouds of hydrogen in it, each with
/// its speed, the width of its hill (km/s, one sigma) and its height as a share of the noise.
pub fn synth(fs: f64, center_hz: f64, seconds: f64, clouds: &[(f64, f64, f64)], seed: u64) -> Vec<Complex32> {
    const M: usize = 65_536;
    let fft = FftPlanner::new().plan_fft_inverse(M);
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut unit = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let shape: Vec<f64> = (0..M)
        .map(|k| {
            let hz = (if k < M / 2 { k as f64 } else { k as f64 - M as f64 }) * fs / M as f64;
            let x = 2.0 * hz / fs;
            let own = (1.0 - 0.4 * x.powi(4) + 0.03 * x) * (1.0 + 0.06 * (TAU * hz / 700e3).cos());
            let kms = -(center_hz + hz - LINE_HZ) / LINE_HZ * LIGHT_KMS;
            let sky: f64 = clouds.iter().map(|(at, wide, high)| high * (-((kms - at) / wide).powi(2) / 2.0).exp()).sum();
            (own * (1.0 + sky) / M as f64).sqrt() * 0.12
        })
        .collect();
    let len = (fs * seconds) as usize;
    let mut out = Vec::with_capacity(len + M);
    while out.len() < len {
        let mut x: Vec<Complex32> = shape
            .iter()
            .map(|a| {
                let r = a * (-(unit().max(1e-300)).ln()).sqrt();
                let ph = TAU * unit();
                Complex32::new((r * ph.cos()) as f32, (r * ph.sin()) as f32)
            })
            .collect();
        fft.process(&mut x);
        out.extend_from_slice(&x);
    }
    out.truncate(len);
    // the radio's own spike in the middle
    out.iter_mut().for_each(|v| *v += Complex32::new(0.02, 0.01));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 2.4e6;
    const ASIDE: f64 = 600e3;

    /// `turns` of half a second at each place, `add` putting more into the samples.
    fn heard(clouds: &[(f64, f64, f64)], turns: u64, add: impl Fn(&mut [Complex32], f64)) -> Hydrogen {
        let mut h = Hydrogen::new();
        for turn in 0..2 * turns {
            let center = LINE_HZ + if turn % 2 == 0 { -ASIDE } else { ASIDE };
            let mut x = synth(FS, center, 0.5, clouds, turn + 1);
            add(&mut x, center);
            h.push(&x, FS, center);
        }
        h
    }

    #[test]
    fn hydrogen_of_two_arms() {
        let p = heard(&[(-20.0, 12.0, 0.06), (45.0, 9.0, 0.03)], 6, |_, _| {}).profile().unwrap();
        let peak = p.peak.expect("a hill");
        assert!((peak.kms + 20.0).abs() <= 4.0, "{peak:?}");
        assert!((peak.share - 0.06).abs() < 0.01, "{peak:?}");
        let at = |kms: f64| p.share[((kms - p.from_kms) / p.step_kms).round() as usize];
        assert!((at(45.0) - 0.03).abs() < 0.012 && at(90.0).abs() < 0.01 && at(-100.0).abs() < 0.01, "{:?}", p.share);
        assert!((p.seconds - 6.0).abs() < 1e-6);
    }

    #[test]
    fn a_response_is_no_hydrogen() {
        let p = heard(&[], 6, |_, _| {}).profile().unwrap();
        assert!(p.peak.is_none(), "{:?}", p.peak);
        // 0.75% of noise a step
        assert!(p.share.iter().all(|v| v.abs() < 0.035), "{:?}", p.share);
    }

    #[test]
    fn carriers_and_bursts_are_no_hydrogen() {
        let p = heard(&[], 6, |x, center| {
            // a computer's carrier 60 kHz off the line, and a radar's pulse now and then
            let w = TAU * (LINE_HZ + 60e3 - center) / FS;
            for (i, v) in x.iter_mut().enumerate() {
                *v += Complex32::from_polar(0.02, (w * i as f64 % TAU) as f32);
                if i % 120_000 < 2_000 {
                    *v += Complex32::from_polar(0.5, (TAU * 0.2 * i as f64 % TAU) as f32);
                }
            }
        });
        let p = p.profile().unwrap();
        assert!(p.peak.is_none(), "{:?}", p.peak);
    }

    #[test]
    fn one_place_says_nothing() {
        let mut h = Hydrogen::new();
        h.push(&synth(FS, LINE_HZ - ASIDE, 0.5, &[(0.0, 10.0, 0.1)], 3), FS, LINE_HZ - ASIDE);
        assert!(h.profile().is_none());
    }
}
