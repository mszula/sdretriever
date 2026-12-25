//! A band out of a recording as a radio tuned to it would give it: moved to zero, at the rate a decoder or a capture asked
//! for. The band may reach past what was recorded, and is empty there: nothing comes round from the recording's other edge.

use rustfft::num_complex::Complex32;

use crate::fm::Mixer;
use crate::resample::{PASS, Resampler};

enum Step {
    Mix(Mixer),
    Rate(Resampler),
}

pub struct Retuner {
    steps: Vec<Step>,
    /// What goes from step to step, and a piece of it for the mixer.
    x: Vec<f32>,
    y: Vec<f32>,
    piece: Vec<Complex32>,
}

impl Retuner {
    /// From a recording at `from` to `to`, tuned `offset_hz` from the recording's centre.
    pub fn new(from: f64, to: f64, offset_hz: f64) -> Self {
        let mut steps = Vec::new();
        if to < from && (offset_hz == 0.0 || offset_hz.abs() + (1.0 - PASS) * to <= from / 2.0) {
            // the band and the fall of its filter lie inside: what goes round the edge while it moves is filtered out
            mix(&mut steps, offset_hz, from);
            narrow(&mut steps, from, to, (1.0 - PASS) * to);
        } else if to != from || offset_hz != 0.0 {
            let (mut fs, mut left) = (from, offset_hz);
            if 2.0 * to < fs {
                // a wide recording: only the edge the band lies on, or all that follows would run at more than its rate
                let edge = (fs / 2.0 - to).copysign(left);
                mix(&mut steps, edge, fs);
                narrow(&mut steps, fs, 2.0 * to, to);
                (fs, left) = (2.0 * to, left - edge);
            }
            // then with room beside it to move
            let wide = fs * (2.0 * left.abs() / fs + (to / fs).max(1.0)).ceil();
            steps.push(Step::Rate(Resampler::falling(fs, wide, PASS * fs, fs / 2.0)));
            mix(&mut steps, left, wide);
            if wide != to {
                steps.push(Step::Rate(Resampler::new(wide, to)));
            }
        }
        Self { steps, x: Vec::new(), y: Vec::new(), piece: Vec::new() }
    }

    /// The next samples of the recording, interleaved; what comes out of them.
    pub fn push(&mut self, iq: &[f32]) -> &[f32] {
        self.x.clear();
        self.x.extend_from_slice(iq);
        for step in &mut self.steps {
            match step {
                Step::Mix(m) => {
                    for c in self.x.chunks_mut(8192) {
                        self.piece.clear();
                        self.piece.extend(c.chunks_exact(2).map(|s| Complex32::new(s[0], s[1])));
                        m.process(&mut self.piece);
                        for (s, v) in c.chunks_exact_mut(2).zip(&self.piece) {
                            (s[0], s[1]) = (v.re, v.im);
                        }
                    }
                }
                Step::Rate(r) => {
                    self.y.clear();
                    r.push(&self.x, &mut self.y);
                    std::mem::swap(&mut self.x, &mut self.y);
                }
            }
        }
        &self.x
    }
}

fn mix(steps: &mut Vec<Step>, offset_hz: f64, fs: f64) {
    if offset_hz != 0.0 {
        steps.push(Step::Mix(Mixer::new(offset_hz, fs)));
    }
}

/// Down to `to`, a much lower rate in two steps: the first filter may fall slowly, so it is short, and the second, as
/// steep as it has to be, runs on fewer samples.
fn narrow(steps: &mut Vec<Step>, from: f64, to: f64, stop_hz: f64) {
    let by = (from / to / 2.0).floor();
    let mut fs = from;
    if by >= 2.0 {
        fs = from / by;
        steps.push(Step::Rate(Resampler::falling(from, fs, stop_hz, fs - stop_hz)));
    }
    steps.push(Step::Rate(Resampler::falling(fs, to, PASS * to, stop_hz)));
}

/// Floats in ±1 times `scale` as HackRF gives its samples: int8.
pub fn to_cs8(x: &[f32], scale: f32) -> Vec<u8> {
    // the cast stops at the ends
    x.iter().map(|v| (v * scale * 128.0).round() as i8 as u8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    /// A recording's rate, the rate asked for, and how far from its centre: a stretch of a wide one, one at its edge, more
    /// than there is, nearly the same rate, and one that begins outside.
    const CASES: [(f64, f64, f64); 10] = [
        (20e6, 2.28e6, 4.3e6),
        (20e6, 2.28e6, -9.7e6),
        (8e6, 2.048e6, 0.0),
        (2.4e6, 2.28e6, 0.9e6),
        (2.4e6, 2.28e6, 0.0),
        (2.28e6, 2.28e6, -0.7e6),
        (2e6, 2.048e6, 30e3),
        (2.4e6, 2e6, 1.15e6),
        (250e3, 2.28e6, -100e3),
        (250e3, 2.4e6, 550e3),
    ];

    fn tone(hz: f64, fs: f64, n: usize) -> Vec<f32> {
        (0..n)
            .map(|k| (2.0 * PI * (hz * k as f64 / fs).fract()).sin_cos())
            .flat_map(|(s, c)| [c as f32, s as f32])
            .collect()
    }

    /// The power of a tone at `hz` in `y`, and of everything, dB.
    fn split(y: &[f32], hz: f64, fs: f64) -> (f64, f64) {
        let n = y.len() / 2;
        let (mut re, mut im, mut all) = (0.0, 0.0, 0.0);
        for (k, s) in y.chunks_exact(2).enumerate() {
            let (i, q) = (s[0] as f64, s[1] as f64);
            let (sin, cos) = (2.0 * PI * (hz * k as f64 / fs).fract()).sin_cos();
            re += i * cos + q * sin;
            im += q * cos - i * sin;
            all += i * i + q * q;
        }
        let db = |p: f64| 10.0 * p.max(1e-20).log10();
        (db((re * re + im * im) / (n * n) as f64), db(all / n as f64))
    }

    /// The middle of what comes out of a tone `hz` from the recording's centre.
    fn heard(from: f64, to: f64, offset: f64, hz: f64) -> Vec<f32> {
        let n = (from * 0.02).max(40_000.0) as usize;
        let y = Retuner::new(from, to, offset).push(&tone(hz, from, n)).to_vec();
        y[1000..y.len() - 1000].to_vec()
    }

    #[test]
    fn a_tone_is_where_a_radio_tuned_there_would_have_it() {
        for (from, to, offset) in CASES {
            let (lo, hi) = ((offset - 0.44 * to).max(-0.44 * from), (offset + 0.44 * to).min(0.44 * from));
            for k in 0..=6 {
                let hz = lo + (hi - lo) * k as f64 / 6.0;
                let (own, all) = split(&heard(from, to, offset, hz), hz - offset, to);
                assert!(own.abs() < 0.05, "{from} to {to} at {offset}: {hz} Hz comes at {own} dB");
                assert!((all - own).abs() < 0.001, "{from} to {to} at {offset}: {hz} Hz has company");
            }
        }
    }

    #[test]
    fn nothing_comes_round_from_the_other_edge() {
        for (from, to, offset) in CASES {
            for k in 0..=20 {
                let hz = from * (k as f64 / 20.0 - 0.5);
                if (hz - offset).abs() < (1.0 - PASS) * to {
                    continue; // in the band
                }
                let (_, all) = split(&heard(from, to, offset, hz), 0.0, to);
                assert!(all < -70.0, "{from} to {to} at {offset}: {hz} Hz is still there at {all} dB");
            }
        }
    }

    #[test]
    fn the_pieces_a_recording_is_read_in_make_no_difference() {
        let x: Vec<f32> = (0..200_000u32).map(|k| (k.wrapping_mul(2_654_435_761) >> 16) as f32 / 32_768.0 - 1.0).collect();
        for (from, to, offset) in CASES {
            let whole = Retuner::new(from, to, offset).push(&x).to_vec();
            let mut r = Retuner::new(from, to, offset);
            // whole blocks of the mixer: within one its phase goes on by itself
            let y: Vec<f32> = x.chunks(8192 * 5).flat_map(|c| r.push(c).to_vec()).collect();
            assert_eq!(whole.len(), y.len(), "{from} to {to} at {offset}");
            let off = whole.iter().zip(&y).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(off < 1e-3, "{from} to {to} at {offset}: {off} apart");
        }
    }

    #[test]
    fn the_same_band_goes_through_untouched() {
        let x = tone(1e3, 2e6, 100);
        assert_eq!(Retuner::new(2e6, 2e6, 0.0).push(&x), x);
    }

    #[test]
    fn floats_become_a_hackrfs_bytes() {
        assert_eq!(to_cs8(&[0.0, 1.0 / 128.0, -1.0 / 128.0, 0.5, 1.5, -1.5], 1.0), [0, 1, 255, 64, 127, 128]);
        assert_eq!(to_cs8(&[0.1], 5.0), [64]);
    }
}
