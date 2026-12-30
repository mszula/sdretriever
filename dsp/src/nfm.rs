//! Analogue narrowband FM: two-way radio, PMR and FRS, amateur repeaters, marine VHF. The discriminator's audio tells
//! speech by its rhythm (as am.rs does with the envelope), and below the voice band a squelch code says the radio is an
//! analogue one: a CTCSS tone of the standard set, or a DCS word that passes its Golay code, over and over. A row of tones
//! before the voice is a selective call (selcall.rs).
//!
//! DCS: 134.4 bit/s NRZ under the voice, a 23-bit word repeated without a gap. The word is the nine bits of the code's
//! three octal digits, then 0, 0, 1, then eleven parity bits that make it a word of the cyclic Golay (23,12) code; bit
//! 0 goes first, and a 1 swings the carrier up. An "inverted" code is the word with every bit turned over, which is
//! another code's word shifted round (023 inverted sends what 047 sends), so the normal reading is the one given.

use std::collections::HashMap;
use std::sync::OnceLock;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, RealDecimator, convolve_same_real, lowpass};
use crate::fm::Mixer;

/// The 50 CTCSS tones radios offer (TIA-603's 39 and the 11 more that radios carry), Hz.
pub const CTCSS: [f32; 50] = [
    67.0, 69.3, 71.9, 74.4, 77.0, 79.7, 82.5, 85.4, 88.5, 91.5, 94.8, 97.4, 100.0, 103.5, 107.2, 110.9, 114.8, 118.8,
    123.0, 127.3, 131.8, 136.5, 141.3, 146.2, 151.4, 156.7, 159.8, 162.2, 165.5, 167.9, 171.3, 173.8, 177.3, 179.9,
    183.5, 186.2, 189.9, 192.8, 196.6, 199.5, 203.5, 206.5, 210.7, 218.1, 225.7, 229.1, 233.6, 241.8, 250.3, 254.1,
];

/// The 104 DCS codes radios offer, written as their three octal digits read as a decimal number (23 is "023").
pub const DCS: [u16; 104] = [
    23, 25, 26, 31, 32, 36, 43, 47, 51, 53, 54, 65, 71, 72, 73, 74, 114, 115, 116, 122, 125, 131, 132, 134, 143, 145,
    152, 155, 156, 162, 165, 172, 174, 205, 212, 223, 225, 226, 243, 244, 245, 246, 251, 252, 255, 261, 263, 265, 266,
    271, 274, 306, 311, 315, 325, 331, 332, 343, 346, 351, 356, 364, 365, 371, 411, 412, 413, 423, 431, 432, 445, 446,
    452, 454, 455, 462, 464, 465, 466, 503, 506, 516, 523, 526, 532, 546, 565, 606, 612, 624, 627, 631, 632, 654, 662,
    664, 703, 712, 723, 731, 732, 734, 743, 754,
];

const DCS_BAUD: f64 = 134.4;
/// Rate of the analysis: the channel at about 24 kHz, the voice band at 8 kHz, what lies under it at 800 Hz.
const SUB_RATE: f64 = 800.0;

/// A DCS code as radios name it: "023", or "023" inverted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Dcs {
    /// The three octal digits read as a decimal number.
    pub code: u16,
    pub inverted: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Fraction of 100 ms windows with the carrier up.
    pub carrier_share: f32,
    /// Peak deviation while it was up (99th percentile of the voice-band audio), kHz.
    pub deviation_khz: f32,
    pub speech: bool,
    /// Spread of the voice band's power over 20 ms windows (coefficient of variation): speech ≳ 0.8.
    pub rhythm: f32,
    pub ctcss_hz: Option<f32>,
    pub dcs: Option<Dcs>,
    /// The last selective call, without whom it was for.
    pub selcall: Option<crate::selcall::Call>,
    /// The carrier, from the discriminator's mean while it was up, Hz from the capture's centre.
    pub carrier_hz: f64,
    pub seconds: f32,
}

/// The octal value of a code written in digits (754 → 0o754).
fn octal(code: u16) -> u32 {
    (code / 100) as u32 * 64 + (code / 10 % 10) as u32 * 8 + (code % 10) as u32
}

/// The remainder of a polynomial over GF(2) (bit i = xⁱ) divided by the Golay code's generator x¹¹+x¹⁰+x⁶+x⁵+x⁴+x²+1.
fn golay_rem(mut a: u32) -> u32 {
    const G: u32 = 0xC75;
    while a >= 1 << 11 {
        a ^= G << (31 - a.leading_zeros() - 11);
    }
    a
}

/// The 23-bit word of a code, bit 0 sent first.
pub fn dcs_word(code: u16) -> u32 {
    let data = 0x800 | octal(code);
    (0..1u32 << 11).map(|p| data | p << 12).find(|&w| golay_rem(w) == 0).unwrap()
}

/// Every 23 bits a DCS signal can show (any shift of a word, normal or inverted), with the code they belong to. A
/// normal code wins where an inverted one shows the same bits.
fn dcs_table() -> &'static HashMap<u32, Dcs> {
    static T: OnceLock<HashMap<u32, Dcs>> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = HashMap::new();
        let rot = |w: u32, k: u32| ((w >> k) | (w << (23 - k))) & 0x7F_FFFF;
        for inverted in [false, true] {
            for &code in &DCS {
                let w = dcs_word(code) ^ if inverted { 0x7F_FFFF } else { 0 };
                for k in 0..23 {
                    t.entry(rot(w, k)).or_insert(Dcs { code, inverted });
                }
            }
        }
        t
    })
}

/// What the discriminator gives: the channel's level and its instantaneous frequency (Hz), at `rate`.
struct Demod {
    rate: f64,
    level: Vec<f32>,
    freq: Vec<f32>,
}

fn demodulate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Demod {
    let (d1, d2) = crate::am::factors(fs);
    let fs1 = fs / d1 as f64;
    let rate = fs1 / d2 as f64;
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let (mut y1, mut y2, mut z) = (Vec::new(), Vec::new(), Vec::new());
    ComplexDecimator::new(lowpass(8 * d1 + 1, (fs1 * 0.4).min(40e3), fs), d1).process(&x, &mut y1);
    ComplexDecimator::new(lowpass(8 * d2 + 1, rate * 0.45, fs1), d2).process(&y1, &mut y2);
    // ±7 kHz: a 25 kHz channel's ±5 kHz deviation with the voice band
    ComplexDecimator::new(lowpass(129, 7.0e3, rate), 1).process(&y2, &mut z);
    let k = (rate / (2.0 * std::f64::consts::PI)) as f32;
    let mut prev = Complex32::new(1.0, 0.0);
    let freq = z
        .iter()
        .map(|&s| {
            let f = (s * prev.conj()).arg() * k;
            prev = s;
            f
        })
        .collect();
    Demod { rate, level: z.iter().map(|v| v.norm()).collect(), freq }
}

/// The longest stretch of windows that are all up, as (first, count).
fn longest_run(up: &[bool]) -> (usize, usize) {
    let (mut best, mut start) = ((0, 0), None);
    for (i, &u) in up.iter().chain(std::iter::once(&false)).enumerate() {
        match (u, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s > best.1 {
                    best = (s, i - s);
                }
                start = None;
            }
            _ => {}
        }
    }
    best
}

/// The CTCSS tone in `x` (at SUB_RATE, mean removed): a line among 60–260 Hz well over everything else there, on one
/// of the standard tones.
fn ctcss(x: &[f32]) -> Option<f32> {
    let n = x.len();
    if n < (0.4 * SUB_RATE) as usize {
        return None;
    }
    let w: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect();
    let xw: Vec<f32> = x.iter().zip(&w).map(|(a, b)| a * b).collect();
    let step = 0.05f32;
    let grid: Vec<f32> = (0..=(200.0 / step) as usize).map(|k| 60.0 + k as f32 * step).collect();
    let power: Vec<f32> = grid
        .iter()
        .map(|&f| {
            // Goertzel
            let c = 2.0 * (2.0 * std::f32::consts::PI * f / SUB_RATE as f32).cos();
            let (mut s1, mut s2) = (0f32, 0f32);
            for &v in &xw {
                let s = v + c * s1 - s2;
                s2 = s1;
                s1 = s;
            }
            s1 * s1 + s2 * s2 - c * s1 * s2
        })
        .collect();
    let (k, &peak) = power.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
    let f = grid[k];
    let mut sorted = power.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2];
    let second = power.iter().zip(&grid).filter(|(_, g)| (*g - f).abs() > 3.0).map(|(p, _)| *p).fold(0f32, f32::max);
    // the tone's deviation, Hz: under a hundred is no tone a radio sends
    let amplitude = 2.0 * peak.sqrt() / w.iter().sum::<f32>();
    if peak < 30.0 * median || peak < 5.0 * second || amplitude < 60.0 {
        return None;
    }
    let tone = *CTCSS.iter().min_by(|a, b| (*a - f).abs().total_cmp(&(*b - f).abs()))?;
    ((tone - f).abs() <= 1.2).then_some(tone)
}

/// The DCS code in `x` (at SUB_RATE, mean removed): its bits at the clock that opens the eye most, and the same code
/// read at every shift for two whole words or more.
fn dcs(x: &[f32]) -> Option<Dcs> {
    let table = dcs_table();
    let at = |t: f64| {
        let i = t.floor() as usize;
        let fr = (t - i as f64) as f32;
        x.get(i + 1).map(|b| x[i] * (1.0 - fr) + b * fr)
    };
    let mut best: Option<(f32, f64, f64)> = None;
    for rate in [DCS_BAUD * 0.997, DCS_BAUD, DCS_BAUD * 1.003] {
        let spb = SUB_RATE / rate;
        for p in 0..16 {
            let phase = p as f64 / 16.0 * spb;
            let v: Vec<f32> = (0..).map(|k| at(phase + k as f64 * spb)).take_while(|v| v.is_some()).flatten().collect();
            let open = v.iter().map(|s| s.abs()).sum::<f32>() / v.len().max(1) as f32;
            if best.is_none_or(|(o, _, _)| open > o) {
                best = Some((open, rate, phase));
            }
        }
    }
    let (_, rate, phase) = best?;
    let spb = SUB_RATE / rate;
    let bits: Vec<u32> = (0..).map(|k| at(phase + k as f64 * spb)).take_while(|v| v.is_some()).flatten().map(|s| (s > 0.0) as u32).collect();
    if bits.len() < 46 + 23 {
        return None;
    }
    let mut word = bits[..23].iter().enumerate().fold(0u32, |w, (j, &b)| w | b << j);
    let (mut run, mut last, mut found): (usize, Option<Dcs>, Option<(Dcs, usize)>) = (0, None, None);
    for i in 0..=bits.len() - 23 {
        if i > 0 {
            // the oldest bit leaves at the bottom, the newest comes in at bit 22
            word = (word >> 1) | bits[i + 22] << 22;
        }
        let d = table.get(&word).copied();
        run = if d.is_some() && d == last { run + 1 } else { d.is_some() as usize };
        last = d;
        if let Some(d) = d.filter(|_| found.is_none_or(|(_, r)| run > r)) {
            found = Some((d, run));
        }
    }
    found.filter(|&(_, r)| r >= 46).map(|(d, _)| d)
}

/// Coefficient of variation: the standard deviation over the mean.
fn spread(x: &[f32]) -> f32 {
    let mean = x.iter().sum::<f32>() / x.len().max(1) as f32;
    let var = x.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / x.len().max(1) as f32;
    var.sqrt() / mean.max(1e-12)
}

/// Looks at the FM channel at `offset_hz`. Some only for analogue FM: a squelch tone or code, a selective call, or speech.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let d = demodulate(iq, fs, offset_hz);
    let rate = d.rate;
    let skip = (rate * 0.02) as usize;
    let w100 = (rate * 0.1) as usize;
    if d.freq.len() < skip + 4 * w100 {
        return None;
    }
    let seconds = (iq.len() as f64 / fs) as f32;
    let levels: Vec<f32> = d.level[skip..].chunks_exact(w100).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let max = levels.iter().cloned().fold(0.0, f32::max);
    let min = levels.iter().cloned().fold(f32::MAX, f32::min);
    let keyed = min < 0.35 * max;
    let up: Vec<bool> = levels.iter().map(|&l| !keyed || l > 0.5 * max).collect();
    let carrier_share = up.iter().filter(|&&u| u).count() as f32 / up.len() as f32;
    // the voice band at 8 kHz, and what lies under it at 800 Hz
    let d3 = ((rate / 8e3).round() as usize).max(1);
    let rate8 = rate / d3 as f64;
    let mut a8 = Vec::new();
    RealDecimator::new(lowpass(97, 3.4e3, rate), d3).process(&d.freq[skip..], &mut a8);
    let d4 = ((rate8 / SUB_RATE).round() as usize).max(1);
    let mut sub = Vec::new();
    RealDecimator::new(lowpass(255, 280.0, rate8), d4).process(&a8, &mut sub);
    let under = convolve_same_real(&a8, &lowpass(255, 330.0, rate8));
    let voice: Vec<f32> = a8.iter().zip(&under).map(|(a, b)| a - b).collect();
    let (w8, w20) = ((rate8 * 0.1) as usize, (rate8 * 0.02) as usize);
    // the carrier's frequency, and the deviation
    let mut sum = (0f64, 0usize);
    let mut peaks = Vec::new();
    for (i, c) in a8.chunks_exact(w8).enumerate().filter(|(i, _)| up.get(*i).copied().unwrap_or(false)) {
        sum = (sum.0 + c.iter().map(|&v| v as f64).sum::<f64>(), sum.1 + c.len());
        peaks.extend(voice[i * w8..(i + 1) * w8].iter().map(|v| v.abs()));
    }
    if sum.1 == 0 {
        return None;
    }
    let mean_hz = sum.0 / sum.1 as f64;
    peaks.sort_by(f32::total_cmp);
    let deviation_khz = peaks.get(peaks.len() * 99 / 100).copied().unwrap_or(0.0) / 1e3;
    // speech: the voice band's power over 20 ms windows rises and falls, with pauses, and goes on doing so
    let mut powers = Vec::new();
    let mut tenths: Vec<Vec<f32>> = Vec::new();
    for (_, c) in voice.chunks_exact(w8).enumerate().filter(|(i, _)| up.get(*i).copied().unwrap_or(false)) {
        let p: Vec<f32> = c.chunks_exact(w20).map(|s| s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).collect();
        powers.extend(&p);
        tenths.push(p);
    }
    let (mut rhythm, mut speech) = (0.0, false);
    if powers.len() >= 20 && tenths.len() >= 4 {
        rhythm = spread(&powers);
        let mut sorted = powers.clone();
        sorted.sort_by(f32::total_cmp);
        // silence between the words, or, with an engine or a room behind the voice, what is left there 12 dB under the
        // loud ones (a real channel 50 dB over the noise never fell silent)
        let quiet = sorted[sorted.len() / 10];
        let pauses = quiet < 0.12 * sorted[sorted.len() / 2] || quiet < 0.06 * sorted[sorted.len() * 9 / 10];
        let loud = sorted[sorted.len() * 9 / 10].sqrt() > 250.0;
        tenths.sort_by(|a, b| b.iter().sum::<f32>().total_cmp(&a.iter().sum()));
        let goes_on = spread(&tenths[2..].concat()) > 0.35;
        speech = rhythm > 0.8 && pauses && loud && goes_on && deviation_khz < 8.0;
    }
    // the squelch: over the longest stretch the carrier stayed up
    let (first, count) = longest_run(&up);
    let per = (SUB_RATE * 0.1) as usize;
    let lo = (first * per).min(sub.len());
    let hi = ((first + count) * per).min(sub.len());
    let mut x: Vec<f32> = sub[lo..hi].to_vec();
    // the filters' start
    x.drain(..x.len().min(if lo == 0 { (SUB_RATE * 0.16) as usize } else { 0 }));
    let m = x.iter().sum::<f32>() / x.len().max(1) as f32;
    x.iter_mut().for_each(|v| *v -= m);
    let dcs = dcs(&x);
    let ctcss_hz = if dcs.is_none() { ctcss(&x) } else { None };
    // a tone's deviation is over 300 Hz
    let selcall = crate::selcall::Finder::new(rate8).calls(&voice, 300.0).pop();
    if ctcss_hz.is_none() && dcs.is_none() && selcall.is_none() && !speech {
        return None;
    }
    Some(Report { carrier_share, deviation_khz, speech, rhythm, ctcss_hz, dcs, selcall, carrier_hz: offset_hz + mean_hz, seconds })
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

/// What goes under the voice.
#[derive(Clone, Copy, Debug)]
pub enum Squelch {
    None,
    Tone(f32),
    Dcs(Dcs),
}

/// An analogue FM transmission at `fs`, `offset_hz` from the centre: the carrier up from `on_s` to `off_s`, speech (if
/// `speech`) at 2.5 kHz peak deviation through a radio's 300 Hz high-pass, the squelch at 500 Hz under it, all from a
/// transmitter whose clocks run `drift_ppm` fast; noise of `noise` on each part.
#[allow(clippy::too_many_arguments)]
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, on_s: f64, off_s: f64, speech: bool, squelch: Squelch, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    let voice = if speech { crate::am::synth_voice(SOUND, seconds + 0.1, seed) } else { vec![0.0; ((seconds + 0.1) * SOUND) as usize] };
    keyed(voice, fs, offset_hz, seconds, on_s, off_s, squelch, noise, drift_ppm, seed)
}

/// The same with a selective call before the speech: `digits` in the tones of `system`, `tone_ms` each.
#[allow(clippy::too_many_arguments)]
pub fn synth_called(fs: f64, offset_hz: f64, seconds: f64, on_s: f64, off_s: f64, call: (&str, &str, f64), noise: f32, seed: u64) -> Vec<Complex32> {
    let (system, digits, tone_ms) = call;
    let mut voice = crate::am::synth_voice(SOUND, seconds + 0.1, seed);
    let peak = voice.iter().fold(0f32, |m, v| m.max(v.abs()));
    let tones = crate::selcall::sound(system, digits, tone_ms, tone_ms, SOUND);
    let from = ((on_s + 0.15) * SOUND) as usize;
    let end = (from + tones.len() + (0.2 * SOUND) as usize).min(voice.len());
    voice[..end].fill(0.0);
    voice.iter_mut().skip(from).zip(&tones).for_each(|(v, t)| *v = 0.8 * peak * t);
    keyed(voice, fs, offset_hz, seconds, on_s, off_s, Squelch::None, noise, 0.0, seed)
}

/// The rate of the sound before it goes on the air.
const SOUND: f64 = 24_000.0;

#[allow(clippy::too_many_arguments)]
fn keyed(mut voice: Vec<f32>, fs: f64, offset_hz: f64, seconds: f64, on_s: f64, off_s: f64, squelch: Squelch, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    let rate = SOUND;
    let clock = 1.0 + drift_ppm * 1e-6;
    let low = convolve_same_real(&voice, &lowpass(511, 300.0, rate));
    voice.iter_mut().zip(&low).for_each(|(v, l)| *v -= l);
    let peak = voice.iter().fold(0f32, |m, v| m.max(v.abs())).max(1e-9);
    let word = match squelch {
        Squelch::Dcs(d) => dcs_word(d.code) ^ if d.inverted { 0x7F_FFFF } else { 0 },
        _ => 0,
    };
    // the DCS bits as NRZ, smoothed as a radio's encoder does
    let nrz: Vec<f32> = (0..voice.len())
        .map(|i| {
            let bit = ((i as f64 / rate * DCS_BAUD * clock) as u64 % 23) as u32;
            if word >> bit & 1 == 1 { 1.0 } else { -1.0 }
        })
        .collect();
    let nrz = convolve_same_real(&nrz, &lowpass(241, 250.0, rate));
    let modulation: Vec<f32> = (0..voice.len())
        .map(|i| {
            let t = i as f64 / rate;
            let sq = match squelch {
                Squelch::None => 0.0,
                Squelch::Tone(f) => (2.0 * std::f64::consts::PI * f as f64 * clock * t).sin() as f32,
                Squelch::Dcs(_) => nrz[i],
            };
            2500.0 * voice[i] / peak + 500.0 * sq
        })
        .collect();
    let mut g = crate::voice::Lcg(seed ^ 0x9E);
    let mut phase = 0f64;
    (0..(fs * seconds) as usize)
        .map(|i| {
            let t = i as f64 / fs;
            let n = Complex32::new(noise * g.next(), noise * g.next());
            if t < on_s || t >= off_s {
                return n;
            }
            let pos = t * rate;
            let k = (pos as usize).min(modulation.len() - 2);
            let fr = (pos - k as f64) as f32;
            let m = modulation[k] * (1.0 - fr) + modulation[k + 1] * fr;
            phase = (phase + 2.0 * std::f64::consts::PI * (offset_hz + m as f64) / fs) % (2.0 * std::f64::consts::PI);
            Complex32::from_polar(0.3, phase as f32) + n
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 240_000.0;

    fn noisy(snr_db: f64) -> f32 {
        crate::voice::noise_for(snr_db, 0.09, 12.5e3, FS)
    }

    #[test]
    fn dcs_words_are_golay_words() {
        assert_eq!(DCS.len(), 104);
        assert_eq!(dcs_word(23), 0x76_3813);
        // 023 inverted is 047 shifted round
        let t = dcs_table();
        assert_eq!(t.get(&(dcs_word(23) ^ 0x7F_FFFF)), Some(&Dcs { code: 47, inverted: false }));
        for &c in &DCS {
            let w = dcs_word(c);
            assert_eq!(golay_rem(w), 0);
            assert_eq!(w >> 9 & 7, 4, "{c}");
            assert_eq!(t.get(&w), Some(&Dcs { code: c, inverted: false }));
        }
    }

    #[test]
    fn reads_ctcss_tones_close_to_each_other() {
        for (i, tone) in [67.0, 69.3, 100.0, 196.6, 199.5, 254.1].into_iter().enumerate() {
            let iq = synth(FS, 2_300.0, 1.5, 0.0, 9.0, true, Squelch::Tone(tone), noisy(15.0), 80.0, i as u64);
            let r = report(&iq, FS, 0.0).expect("analogue FM");
            assert_eq!(r.ctcss_hz, Some(tone), "{tone}");
            assert!(r.dcs.is_none());
            assert!((r.carrier_hz - 2_300.0).abs() < 150.0, "{}", r.carrier_hz);
        }
    }

    #[test]
    fn reads_dcs_codes_normal_and_inverted() {
        for (i, (code, inverted)) in [(23, false), (754, false), (411, false), (25, true)].into_iter().enumerate() {
            let d = Dcs { code, inverted };
            let iq = synth(FS, -1_800.0, 1.5, 0.1, 9.0, true, Squelch::Dcs(d), noisy(15.0), -120.0, 10 + i as u64);
            let r = report(&iq, FS, 0.0).expect("analogue FM");
            assert!(r.ctcss_hz.is_none());
            let got = r.dcs.expect("a DCS code");
            if inverted {
                // the same bits as a normal code: that one is read, and it turns back into this one
                assert!(!got.inverted);
                let w = dcs_word(code) ^ 0x7F_FFFF;
                assert!((0..23).any(|k| ((w >> k) | (w << (23 - k))) & 0x7F_FFFF == dcs_word(got.code)));
            } else {
                assert_eq!(got, d);
            }
        }
    }

    #[test]
    fn tells_speech_without_a_squelch_code() {
        let iq = synth(FS, 0.0, 1.5, 0.0, 9.0, true, Squelch::None, noisy(18.0), 0.0, 3);
        let r = report(&iq, FS, 0.0).expect("speech");
        assert!(r.speech, "rhythm {}", r.rhythm);
        assert!(r.ctcss_hz.is_none() && r.dcs.is_none());
        assert!((1.5..3.5).contains(&r.deviation_khz), "{}", r.deviation_khz);
    }

    /// An engine behind the voice, 50 dB over the radio's noise: the channel never falls silent between the words.
    #[test]
    fn tells_speech_with_a_noise_behind_it() {
        let rate = 24_000.0;
        let heard = |voice: f32, engine: f32| {
            (0..6u64)
                .filter(|&seed| {
                    let speech = crate::am::synth_voice(rate, 1.6, seed);
                    let peak = speech.iter().fold(0f32, |m, v| m.max(v.abs()));
                    let mut g = crate::voice::Lcg(seed + 40);
                    let hum = convolve_same_real(&(0..speech.len()).map(|_| g.next()).collect::<Vec<f32>>(), &lowpass(129, 2.5e3, rate));
                    let rms = (hum.iter().map(|v| v * v).sum::<f32>() / hum.len() as f32).sqrt();
                    let mut phase = 0f64;
                    let iq: Vec<Complex32> = (0..(FS * 1.5) as usize)
                        .map(|i| {
                            let k = (i as f64 / FS * rate) as usize;
                            let hz = voice * speech[k] / peak + engine * hum[k] / rms;
                            phase = (phase + hz as f64 / FS).fract();
                            Complex32::from_polar(0.3, (std::f64::consts::TAU * phase) as f32)
                                + Complex32::new(1e-3 * g.next(), 1e-3 * g.next())
                        })
                        .collect();
                    report(&iq, FS, 0.0).is_some_and(|r| r.speech)
                })
                .count()
        };
        assert!(heard(3000.0, 120.0) >= 4, "{} of 6", heard(3000.0, 120.0));
        assert_eq!(heard(0.0, 800.0), 0, "the engine alone");
    }

    #[test]
    fn a_selective_call_before_the_voice() {
        for (i, (system, told, tone_ms)) in [("ZVEI", "ZVEI", 70.0), ("CCIR", "CCIR", 100.0), ("CCIR", "CCIR/EEA", 40.0)].into_iter().enumerate() {
            for snr in [12.0, 20.0] {
                let iq = synth_called(FS, 1_700.0, 1.5, 0.1, 1.45, (system, "31415", tone_ms), noisy(snr), 20 + i as u64);
                let c = report(&iq, FS, 0.0).and_then(|r| r.selcall).unwrap_or_else(|| panic!("{system} at {snr} dB"));
                assert_eq!((c.system, (c.tone_ms / 5.0).round() * 5.0), (told, tone_ms as f32));
            }
        }
        // the voice alone calls nobody
        for seed in 0..12 {
            let iq = synth(FS, 0.0, 1.5, 0.0, 9.0, true, Squelch::None, noisy(20.0), 0.0, seed);
            assert!(report(&iq, FS, 0.0).is_none_or(|r| r.selcall.is_none()), "{seed}");
        }
    }

    #[test]
    fn keyed_transmission_counts_only_while_up() {
        let iq = synth(FS, 1_000.0, 1.5, 0.3, 1.3, true, Squelch::Tone(88.5), noisy(15.0), 50.0, 4);
        let r = report(&iq, FS, 0.0).expect("analogue FM");
        assert_eq!(r.ctcss_hz, Some(88.5));
        assert!((0.5..0.8).contains(&r.carrier_share), "{}", r.carrier_share);
    }

    #[test]
    fn noise_a_bare_carrier_and_data_are_not_analogue_fm() {
        let mut g = crate::voice::Lcg(7);
        let noise: Vec<Complex32> = (0..(FS * 1.5) as usize).map(|_| Complex32::new(g.next(), g.next())).collect();
        assert!(report(&noise, FS, 0.0).is_none(), "noise");
        let bare = synth(FS, 500.0, 1.5, 0.0, 9.0, false, Squelch::None, noisy(20.0), 0.0, 5);
        assert!(report(&bare, FS, 0.0).is_none(), "a bare carrier");
        for (i, mode) in ["P25", "YSF", "NXDN", "dPMR", "M17", "D-STAR"].into_iter().enumerate() {
            let digital = crate::voice::synth_capture_of(mode, 1.5, FS, 0.0, noisy(20.0), 6 + i as u64);
            assert!(report(&digital, FS, 0.0).is_none(), "{mode}");
        }
        let dmr = crate::dmr::synth_capture(1.5, FS, 0.0, noisy(20.0), 12);
        assert!(report(&dmr, FS, 0.0).is_none(), "DMR");
    }
}
