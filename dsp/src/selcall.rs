//! Selective calling on analogue radio: a row of tones, one after another without a pause, opens the loudspeaker of the
//! radio or the group they stand for. Each system has a tone for every digit and one more that takes the place of a digit
//! sent twice. The tables are those of Wikipedia's "Selcall"; how long a tone lasts is measured, not assumed.
//!
//! Told is that there was a call and by which system. Whom it was for is nobody else's business, so the digits aren't
//! kept: they go no further than the search below.
//!
//! The variants of ZVEI (I, II, III, D, P) give the same tones to the same or to neighbouring digits, so a call alone
//! doesn't say which one it is. CCIR and EEA differ in how long their tones last, and only CCIR's 100 ms (±10) is sure.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

/// The digits 0 to 9 first, then the tone for a repeated digit, then the rest.
const CCIR: [f32; 16] =
    [1981.0, 1124.0, 1197.0, 1275.0, 1358.0, 1446.0, 1540.0, 1640.0, 1747.0, 1860.0, 2110.0, 2400.0, 930.0, 2247.0, 991.0, 1055.0];
const EIA: [f32; 16] =
    [600.0, 741.0, 882.0, 1023.0, 1164.0, 1305.0, 1446.0, 1587.0, 1728.0, 1869.0, 459.0, 2151.0, 2433.0, 2010.0, 2292.0, 1091.0];
/// Those of all its variants.
const ZVEI: [f32; 18] = [
    2400.0, 1060.0, 1160.0, 1270.0, 1400.0, 1530.0, 1670.0, 1830.0, 2000.0, 2200.0, 2600.0, 970.0, 2800.0, 885.0, 825.0, 810.0, 740.0,
    680.0,
];

/// How far a tone may be from the table: a window's reading, and the mean of a whole tone.
const NEAR: f32 = 0.018;
const NEAR_MEAN: f32 = 0.011;
/// And how much the tones of one call may differ in that: they come from one clock.
const APART: f32 = 0.005;
/// The spectra: 16 ms each, every 2 ms.
const WINDOW_S: f64 = 0.016;
const HOP_S: f64 = 0.002;
/// How much of the sound between 300 Hz and 3 kHz has to be in one line.
const PURE: f32 = 0.75;
/// Fewer tones than this are no call, and with fewer different ones it may be a siren.
const TONES: usize = 5;
const DIFFERENT: usize = 3;
const MOST: usize = 16;

/// A call: by which system, how long its tones last, and when it began and ended.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Call {
    /// "CCIR", "CCIR/EEA" (the same tones, not as long as CCIR's), "ZVEI" or "EIA".
    pub system: &'static str,
    pub tone_ms: f32,
    #[serde(skip)]
    pub at_s: f64,
    #[serde(skip)]
    pub end_s: f64,
}

/// What a window of the sound is: a single tone or not, and how loud.
#[derive(Clone, Copy)]
struct Look {
    hz: f32,
    level: f32,
}

/// The spectra of a sound, for the rate it has.
struct Spectra {
    rate: f64,
    window: Vec<f32>,
    hop: usize,
    fft: Arc<dyn Fft<f32>>,
}

impl Spectra {
    fn new(rate: f64) -> Spectra {
        let n = (WINDOW_S * rate).round() as usize;
        let window = (0..n).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / n as f32).cos()).collect();
        Spectra { rate, window, hop: ((HOP_S * rate).round() as usize).max(1), fft: FftPlanner::new().plan_fft_forward((2 * n).next_power_of_two()) }
    }

    fn looks(&self, sound: &[f32]) -> Vec<Option<Look>> {
        let size = self.fft.len();
        let bin = self.rate as f32 / size as f32;
        let at = |hz: f32| ((hz / bin).round() as usize).min(size / 2 - 1);
        let (lo, hi, reach) = (at(300.0), at(3000.0), at(2.0 / WINDOW_S as f32));
        let mut x = vec![Complex32::default(); size];
        sound
            .windows(self.window.len())
            .step_by(self.hop)
            .map(|s| {
                x.fill(Complex32::default());
                x.iter_mut().zip(s.iter().zip(&self.window)).for_each(|(o, (v, w))| o.re = v * w);
                self.fft.process(&mut x);
                let p = |k: usize| x[k].norm_sqr();
                let all: f32 = (lo..=hi).map(p).sum();
                let top = (lo..=hi).max_by(|&a, &b| p(a).total_cmp(&p(b)))?;
                let line: f32 = (top.saturating_sub(reach).max(lo)..=(top + reach).min(hi)).map(p).sum();
                if all <= 0.0 || line < PURE * all {
                    return None;
                }
                let [a, b, c] = [top - 1, top, top + 1].map(|k| p(k).max(1e-30).ln());
                let bend = a - 2.0 * b + c;
                let part = if bend < 0.0 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
                Some(Look { hz: (top as f32 + part) * bin, level: 2.0 * p(top).sqrt() / self.window.iter().sum::<f32>() })
            })
            .collect()
    }
}

/// A tone of a table that was held: which one, over which windows, how far off on average, how loud.
struct Held {
    tone: usize,
    from: usize,
    to: usize,
    off: f32,
    level: f32,
}

fn held(looks: &[Option<Look>], table: &[f32], least: usize) -> Vec<Held> {
    let tone_of = |l: Look| {
        let (i, off) = table.iter().map(|t| l.hz / t - 1.0).enumerate().min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
        (off.abs() < NEAR).then_some(i)
    };
    let tones: Vec<Option<usize>> = looks.iter().map(|l| l.and_then(tone_of)).collect();
    let mut out = Vec::new();
    let mut from = 0;
    while from < tones.len() {
        let to = from + tones[from..].iter().take_while(|t| **t == tones[from]).count();
        if let Some(tone) = tones[from].filter(|_| to - from >= least) {
            // the ends hear the tones beside it too
            let mid = &looks[from + (to - from) / 4..to - (to - from) / 4];
            let (hz, level) = mid.iter().flatten().fold((0.0, 0.0), |s, l| (s.0 + l.hz, s.1 + l.level));
            let off = hz / mid.len() as f32 / table[tone] - 1.0;
            if off.abs() < NEAR_MEAN {
                out.push(Held { tone, from, to, off, level: level / mid.len() as f32 });
            }
        }
        from = to;
    }
    out
}

/// Rows of tones that all last as long: (first, last, how long a tone is in windows).
fn rows(held: &[Held], gap: usize) -> Vec<(usize, usize, f32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + TONES <= held.len() {
        let joined = |k: usize| {
            let (a, b) = (&held[k - 1], &held[k]);
            b.from - a.to <= gap && a.tone != b.tone && (0.17..6.0).contains(&(a.level / b.level))
        };
        // where a tone goes over into the next
        let turn = |k: usize| 0.5 * (held[k - 1].to + held[k].from) as f32;
        let mut j = i + 1;
        let (mut sum, mut n) = (0.0, 0);
        while j < held.len() && joined(j) {
            if j > i + 1 {
                let long = turn(j) - turn(j - 1);
                if n > 0 && (long - sum / n as f32).abs() > (0.15 * sum / n as f32).max(4.0) {
                    break;
                }
                (sum, n) = (sum + long, n + 1);
            }
            j += 1;
        }
        // the first may be longer, to wake up sleeping radios
        let long = sum / (n as f32).max(1.0);
        let last = (held[j - 1].to - held[j - 1].from) as f32;
        let whole = (held[i].to - held[i].from) as f32 > 0.5 * long && (0.5..1.6).contains(&(last / long));
        let mut tones: Vec<usize> = held[i..j].iter().map(|h| h.tone).collect();
        let count = tones.len();
        tones.sort_unstable();
        tones.dedup();
        if (TONES..=MOST).contains(&count) && whole && tones.len() >= DIFFERENT {
            out.push((i, j - 1, long));
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

/// Finds calls in the sound of an FM channel.
pub struct Finder {
    spectra: Spectra,
}

impl Finder {
    pub fn new(rate: f64) -> Finder {
        Finder { spectra: Spectra::new(rate) }
    }

    /// Those in `sound`, whose tones are louder than `least`.
    pub fn calls(&self, sound: &[f32], least: f32) -> Vec<Call> {
        let mut looks = self.spectra.looks(sound);
        looks.iter_mut().for_each(|l| *l = l.filter(|l| l.level > least));
        let hop = self.spectra.hop as f64 / self.spectra.rate;
        let ticks = |s: f64| (s / hop).round() as usize;
        let mut found: Vec<(usize, f32, Call)> = Vec::new();
        for (system, table) in [("CCIR", &CCIR[..]), ("ZVEI", &ZVEI[..]), ("EIA", &EIA[..])] {
            let held = held(&looks, table, ticks(0.008));
            for (i, j, long) in rows(&held, ticks(0.024)) {
                let tone_ms = (long as f64 * hop * 1e3) as f32;
                if !(18.0..=130.0).contains(&tone_ms) {
                    continue;
                }
                let system = if system == "CCIR" && !(88.0..=112.0).contains(&tone_ms) { "CCIR/EEA" } else { system };
                let count = (j - i + 1) as f32;
                let mean = held[i..=j].iter().map(|h| h.off).sum::<f32>() / count;
                let off = (held[i..=j].iter().map(|h| (h.off - mean).powi(2)).sum::<f32>() / count).sqrt();
                // a melody goes on with notes that no table has
                let goes_on = |from: usize, to: usize| {
                    let beside = &looks[from.min(looks.len())..to.min(looks.len())];
                    let loud = beside.iter().flatten().filter(|l| l.level > 0.25 * held[i].level).count();
                    beside.len() > 4 && loud * 5 > beside.len() * 4
                };
                let (apart, half) = (ticks(0.012), (long / 2.0) as usize);
                let (first, last) = (held[i].from.saturating_sub(apart), held[j].to + apart);
                if off > APART || goes_on(first.saturating_sub(half), first) || goes_on(last, last + half) {
                    continue;
                }
                let (at_s, end_s) = (held[i].from as f64 * hop, held[j].to as f64 * hop + WINDOW_S);
                found.push((j - i + 1, off, Call { system, tone_ms, at_s, end_s }));
            }
        }
        // the same sound by two tables: the one that explains more of it, or fits better
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
        let mut out: Vec<Call> = Vec::new();
        for (_, _, c) in found {
            if out.iter().all(|o| c.end_s <= o.at_s || c.at_s >= o.end_s) {
                out.push(c);
            }
        }
        out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        out
    }
}

/// How often the sound of a channel is searched, s, and how much of it is kept: a call with a long first tone.
const EVERY_S: f64 = 0.25;
const KEEP_S: f64 = 2.5;

/// Calls in what is being listened to.
pub struct Listener {
    finder: Finder,
    rate: f64,
    sound: Vec<f32>,
    fresh: usize,
    before: u64,
    /// Where the last call ended, s from the start.
    told: f64,
}

impl Listener {
    pub fn new(rate: f64) -> Listener {
        Listener { finder: Finder::new(rate), rate, sound: Vec::new(), fresh: 0, before: 0, told: 0.0 }
    }

    /// Takes the sound of a channel in FM; gives the calls that ended in it.
    pub fn push(&mut self, sound: &[f32]) -> Vec<Call> {
        self.sound.extend_from_slice(sound);
        self.fresh += sound.len();
        if (self.fresh as f64) < EVERY_S * self.rate {
            return Vec::new();
        }
        self.fresh = 0;
        let start = self.before as f64 / self.rate;
        let end = self.sound.len() as f64 / self.rate;
        let mut out = self.finder.calls(&self.sound, 0.0);
        // one that reaches the end may go on in what comes next
        out.retain(|c| c.end_s < end - 0.1 && start + c.at_s > self.told - 0.05);
        if let Some(c) = out.last() {
            self.told = start + c.end_s;
        }
        let gone = self.sound.len().saturating_sub((KEEP_S * self.rate) as usize);
        self.sound.drain(..gone);
        self.before += gone as u64;
        out
    }
}

/// The sound of a call, for the demo and the tests: `digits` in the tones of `system`, `tone_ms` each, the first `first_ms`.
pub fn sound(system: &str, digits: &str, tone_ms: f64, first_ms: f64, rate: f64) -> Vec<f32> {
    let table = match system {
        "ZVEI" => &ZVEI[..],
        "EIA" => &EIA[..],
        _ => &CCIR[..],
    };
    let (mut phase, mut last, mut out) = (0f64, 99, Vec::new());
    let mut owed = 0.0;
    for (i, d) in digits.bytes().map(|b| (b - b'0') as usize).enumerate() {
        let tone = if d == last { 10 } else { d };
        last = tone;
        owed += rate * if i == 0 { first_ms } else { tone_ms } / 1e3;
        while (out.len() as f64) < owed {
            phase = (phase + table[tone] as f64 / rate).fract();
            out.push((std::f64::consts::TAU * phase).sin() as f32);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    const RATE: f64 = 8000.0;

    /// `x` after some silence, in the noise of a discriminator, which rises with the frequency.
    fn aired(x: &[f32], noise: f32, seed: u64) -> Vec<f32> {
        let mut g = Lcg(seed);
        let mut last = 0.0;
        let quiet = vec![0.0; (0.3 * RATE) as usize];
        let all = quiet.iter().chain(x).chain(&quiet);
        all.map(|v| {
            let n = g.next();
            let d = n - last;
            last = n;
            v + noise * d
        })
        .collect()
    }

    fn systems(x: &[f32]) -> Vec<(&'static str, i32)> {
        Finder::new(RATE).calls(x, 0.0).iter().map(|c| (c.system, (c.tone_ms / 5.0).round() as i32 * 5)).collect()
    }

    #[test]
    fn each_system_by_its_tones() {
        for (system, told, tone_ms) in [("CCIR", "CCIR", 100.0), ("CCIR", "CCIR/EEA", 40.0), ("ZVEI", "ZVEI", 70.0), ("EIA", "EIA", 35.0)] {
            for (i, digits) in ["12345", "90817", "11234", "55560", "2468013"].into_iter().enumerate() {
                for clock in [0.996, 1.004] {
                    let x = aired(&sound(system, digits, tone_ms, tone_ms, RATE * clock), 0.1, i as u64);
                    assert_eq!(systems(&x), [(told, tone_ms as i32)], "{system} {digits}");
                }
            }
        }
        // a long first tone, for radios that sleep
        assert_eq!(systems(&aired(&sound("CCIR", "31415", 100.0, 700.0, RATE), 0.1, 9)), [("CCIR", 100)]);
    }

    #[test]
    fn two_calls_one_after_the_other() {
        let mut x = aired(&sound("ZVEI", "31415", 70.0, 70.0, RATE), 0.1, 1);
        x.extend(aired(&sound("ZVEI", "92653", 70.0, 70.0, RATE), 0.1, 2));
        assert_eq!(systems(&x).len(), 2);
        let mut l = Listener::new(RATE);
        let heard: usize = x.chunks(777).chain([&[0.0; 4000][..]]).map(|c| l.push(c).len()).sum();
        assert_eq!(heard, 2, "each told once");
    }

    /// Speech, melodies, sirens, the dial tones of telephones, a row that is too short, and noise.
    #[test]
    fn nothing_else_is_a_call() {
        let finder = Finder::new(RATE);
        for seed in 0..40 {
            assert!(finder.calls(&crate::am::synth_voice(RATE, 5.0, seed), 0.0).is_empty(), "speech {seed}");
        }
        let notes = |hz: &[f64], ms: f64| {
            let mut phase = 0f64;
            hz.iter().flat_map(|f| vec![*f; (ms * RATE / 1e3) as usize]).map(|f| { phase += f / RATE; (std::f64::consts::TAU * phase).sin() as f32 }).collect::<Vec<_>>()
        };
        let scale: Vec<f64> = [0, 2, 4, 5, 7, 9, 11, 12, 11, 9, 7, 5, 4, 2, 0].iter().map(|s| 1046.5 * 2f64.powf(*s as f64 / 12.0)).collect();
        for ms in [50.0, 80.0, 120.0] {
            assert!(finder.calls(&aired(&notes(&scale, ms), 0.05, 3), 0.0).is_empty(), "a scale, {ms} ms");
            assert!(finder.calls(&aired(&notes(&[1060.0, 1400.0].repeat(6), ms), 0.05, 3), 0.0).is_empty(), "a siren");
        }
        assert!(finder.calls(&aired(&sound("CCIR", "1234", 100.0, 100.0, RATE), 0.05, 3), 0.0).is_empty(), "four tones");
        let dial: Vec<f32> = notes(&[697.0, 770.0, 852.0, 941.0, 697.0, 770.0], 80.0).iter().zip(notes(&[1209.0, 1336.0, 1477.0, 1209.0, 1336.0, 1477.0], 80.0)).map(|(a, b)| a + b).collect();
        assert!(finder.calls(&aired(&dial, 0.05, 3), 0.0).is_empty(), "DTMF");
        for seed in 0..10 {
            assert!(finder.calls(&aired(&vec![0.0; 40_000], 1.0, seed), 0.0).is_empty(), "noise {seed}");
        }
    }

    /// cargo test --profile ci --lib -- selcall::tests::measure --ignored --nocapture
    #[test]
    #[ignore]
    fn measure() {
        for (system, tone_ms) in [("CCIR", 100.0), ("ZVEI", 70.0), ("CCIR", 40.0)] {
            for noise in [0.2, 0.3, 0.45, 0.6, 0.8] {
                let read = (0..40u64).filter(|&s| systems(&aired(&sound(system, "31415", tone_ms, tone_ms, RATE), noise, s)).len() == 1).count();
                // the difference of two samples in ±noise (uniform), against a tone of 1
                println!("{system} {tone_ms} ms, noise {noise}: {read}/40");
            }
        }
    }
}
