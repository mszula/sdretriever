//! ATIS: the signature that a ship's radio on Europe's inland waterways puts at the end of whatever is said on it, on any
//! VHF channel, when the button is let go. After EN 300 698-1, annexes B and C.
//!
//! It is built like a digital selective call (dsc.rs), with 121 for the kind of call and ten digits that stand for the
//! ship's call sign: a 9, the three digits of its country, the second letter of the call sign as 01 to 26, and its number.
//! It takes 0.3 s. The way in is the sound of whatever is being listened to.

use std::f64::consts::TAU;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dsc::{BAUD, modulate, sequences, transmission};

const FORMAT: u8 = 121;
const EOS: u8 = 127;
/// A signature with its dot pattern: 360 bits.
const LONG_S: f64 = 360.0 / BAUD;
/// How often the sound is searched, s.
const EVERY_S: f64 = 0.25;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Signature {
    /// Ten digits: "9244038075" is PC8075.
    pub id: String,
}

pub struct Decoder {
    rate: f64,
    /// The end of the sound: a signature and what came since the last search.
    sound: Vec<f32>,
    fresh: usize,
    /// Samples before those in `sound`.
    before: u64,
    /// Where the last signature began, in samples: the next search finds it again.
    last: Option<(String, f64)>,
}

impl Decoder {
    pub fn new(rate: f64) -> Decoder {
        Decoder { rate, sound: Vec::new(), fresh: 0, before: 0, last: None }
    }

    /// Takes the sound of a channel in FM; gives the signatures that ended in it.
    pub fn push(&mut self, sound: &[f32]) -> Vec<Signature> {
        self.sound.extend_from_slice(sound);
        self.fresh += sound.len();
        let mut out = Vec::new();
        if (self.fresh as f64) < EVERY_S * self.rate {
            return out;
        }
        self.fresh = 0;
        for s in sequences(&self.sound, self.rate, &[FORMAT]) {
            let Some(id) = identity(&s.content).filter(|_| s.eos == EOS) else { continue };
            let at = self.before as f64 + s.at_s * self.rate;
            // every phase of the bits that finds it, and the search after this one, find the same
            let known = self.last.as_ref().is_some_and(|(was, when)| *was == id && (at - when).abs() < 0.1 * self.rate);
            if !known {
                self.last = Some((id.clone(), at));
                out.push(Signature { id });
            }
        }
        let keep = ((LONG_S + 0.05) * self.rate) as usize;
        let gone = self.sound.len().saturating_sub(keep);
        self.sound.drain(..gone);
        self.before += gone as u64;
        out
    }
}

/// Ten digits from five characters: a 9, then a country, whose digits begin with 2 to 7.
fn identity(content: &[u8]) -> Option<String> {
    if content.len() != 5 || content.iter().any(|&c| c > 99) || content[0] < 92 || content[0] > 97 {
        return None;
    }
    Some(content.iter().map(|c| format!("{c:02}")).collect())
}

/// A signature for the demo and the tests: the characters of a sequence, as dsc::transmission takes them.
pub fn signature(id: &str) -> Vec<u8> {
    let d: Vec<u8> = id.bytes().map(|b| b - b'0').collect();
    let mut c = vec![FORMAT];
    c.extend(d.chunks(2).map(|p| p[0] * 10 + p[1]));
    c.push(EOS);
    c
}

/// A second of something like a voice in FM, the signature after it, and a while of nothing.
pub fn spoken(fs: f64, offset_hz: f64, id: &str) -> Vec<Complex32> {
    let mut phase = 0f64;
    let mut x: Vec<Complex32> = (0..fs as usize)
        .map(|i| {
            let t = i as f64 / fs;
            let v = ((TAU * 140.0 * t).sin() + 0.6 * (TAU * 1310.0 * t).sin()) * (TAU * 3.0 * t).sin();
            phase += TAU * (offset_hz + 1800.0 * v) / fs;
            Complex32::from_polar(0.7, phase as f32)
        })
        .collect();
    x.extend(modulate(&transmission(&signature(id)), fs, offset_hz, 1.0 - 3e-5, 0.7));
    x.extend(vec![Complex32::default(); (0.4 * fs) as usize]);
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};
    use crate::receiver::{Mode, Receiver, Squelch};

    /// What the receiver plays when `ids` sign off after a second of voice each, in noise.
    fn heard(ids: &[&str], snr_db: f32, chunk: usize) -> Vec<Signature> {
        let fs = 240e3;
        let mut x = drift(&ids.iter().flat_map(|id| spoken(fs, 30e3, id)).collect::<Vec<_>>(), 12.0);
        let sigma = 0.7 * (fs / 16e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(4);
        for v in &mut x {
            *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma);
        }
        let mut rx = Receiver::new(fs, 30e3, Mode::Nfm, 12.5e3, Squelch::Off);
        let mut d = Decoder::new(rx.audio_rate);
        x.chunks(chunk).flat_map(|c| d.push(&rx.process(c))).collect()
    }

    #[test]
    fn the_example_of_the_standard() {
        // EN 300 698-1, annex C: PC8075 is 92 44 03 80 75, its error-check character 110
        let c = signature("9244038075");
        assert_eq!(c, [121, 92, 44, 3, 80, 75, 127]);
        assert_eq!(c.iter().fold(0, |a, v| a ^ v), 110);
        assert_eq!(transmission(&c).len(), 360);
    }

    #[test]
    fn who_spoke_is_read_once_after_each_time() {
        let ids = ["9244038075", "9211019999", "9211019999"];
        for (snr, chunk) in [(30.0, 24_000), (12.0, 7_001), (12.0, 200_000)] {
            let got = heard(&ids, snr, chunk);
            assert_eq!(got.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ids, "{snr} dB, {chunk}");
        }
    }

    #[test]
    fn nothing_from_noise_or_a_call_of_another_kind() {
        let mut d = Decoder::new(24e3);
        let mut r = Rng(8);
        let noise: Vec<f32> = (0..24_000 * 120).map(|_| r.gauss()).collect();
        assert!(noise.chunks(2_400).all(|c| d.push(c).is_empty()));
        assert_eq!(identity(&[92, 44, 3, 80]), None);
        assert_eq!(identity(&[12, 44, 3, 80, 75]), None);
        assert_eq!(identity(&[99, 44, 3, 80, 75]), None);
    }
}
