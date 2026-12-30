//! The time code of WWV and WWVH, the USA's time stations on short waves (2.5, 5, 10, 15, 20 and 25 MHz), in the sound of
//! what is being listened to in AM. After NIST SP 432, chapter 3.
//!
//! Under the ticks and the voice a tone of 100 Hz spells a minute, one digit of two a second: it begins 30 ms after the
//! second and ends 200 ms after it for a 0, 500 ms for a 1 and 800 ms for a mark, which every tenth second is. The first
//! second of a minute has none. There is no parity, but a third of the seconds are the same in every minute. A minute that
//! leaves no doubt counts at once, another one only when the next agrees with it.
//!
//! Both stations share their frequencies and send the same code. The beep that begins a minute tells them apart: 1000 Hz
//! is WWV in Colorado, 1200 Hz WWVH in Hawaii. That of an hour is 1500 Hz on both.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::timecode::{day_of_year, number};

const CODE_HZ: f64 = 100.0;
const BEEPS: [(&str, f64); 2] = [("WWV", 1000.0), ("WWVH", 1200.0)];
/// The sound is looked at in steps of a wave of the code, in which whole waves of the other tones vanish.
const STEPS: usize = 100;
/// A minute, and the seconds its edges fall in.
const KEPT: usize = 62 * STEPS;
/// Seconds to each side that the phase of the code is taken from: over a whole minute two clocks part too far.
const PHASE_S: usize = 5;
/// The steps of a second in which the tone is always there, there for a 1 or a mark, and there for a mark.
const ALWAYS: std::ops::Range<usize> = 3..20;
const LONG: std::ops::Range<usize> = 20..50;
const LONGEST: std::ops::Range<usize> = 50..80;
/// Half way between the tone and what is left of it in between, of its size.
const HALF: f64 = 0.55;
/// How far from there a digit has to be to be sure, and how many of the seconds that are always the same may be wrong.
const SURE: f64 = 0.2;
const WRONG: usize = 6;
/// Seconds that are always 0.
const ZEROS: [usize; 14] = [1, 8, 14, 18, 24, 27, 28, 42, 43, 44, 45, 46, 47, 48];
/// How much louder one of the two beeps has to be, in power.
const LOUDER: f64 = 4.0;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Reading {
    /// Null when the beep was not clear.
    pub id: Option<&'static str>,
    /// The time, seconds since 1970 UTC, and how long ago that was.
    pub unix_s: i64,
    pub age_s: f64,
    /// Whether the USA has summer time, and whether that changes within a day.
    pub summer: bool,
    pub change: bool,
    /// A leap second at the end of the month.
    pub leap: bool,
    /// How far the Earth's rotation is ahead of UTC.
    pub dut1_ms: i32,
}

#[derive(Clone, Copy, Default)]
struct Step {
    code: Complex64,
    beeps: [Complex64; 2],
}

pub struct Decoder {
    rate: f64,
    /// Samples taken, and the step that is being added up.
    n: u64,
    step: Step,
    steps: VecDeque<Step>,
    /// Steps taken since the start, and at the last look.
    taken: u64,
    looked: u64,
    id: Option<&'static str>,
    /// The last minute's end in steps, what it said, and whether it was told.
    last: Option<(u64, Reading, bool)>,
}

fn turned(hz: f64, n: u64, rate: f64) -> Complex64 {
    Complex64::from_polar(1.0, -TAU * (hz * n as f64 / rate).fract())
}

fn mean(x: impl ExactSizeIterator<Item = f64>) -> f64 {
    let n = x.len() as f64;
    x.sum::<f64>() / n
}

impl Decoder {
    pub fn new(rate: f64) -> Decoder {
        Decoder { rate, n: 0, step: Step::default(), steps: VecDeque::new(), taken: 0, looked: 0, id: None, last: None }
    }

    /// Takes the sound of a channel in AM; gives the time when a minute has ended in it.
    pub fn push(&mut self, sound: &[f32]) -> Option<Reading> {
        let mut out = None;
        for &v in sound {
            let v = v as f64;
            self.step.code += v * turned(CODE_HZ, self.n, self.rate);
            for (b, (_, hz)) in self.step.beeps.iter_mut().zip(BEEPS) {
                *b += v * turned(hz, self.n, self.rate);
            }
            self.n += 1;
            if (self.n as f64) < (self.taken + 1) as f64 * self.rate / STEPS as f64 {
                continue;
            }
            self.steps.push_back(std::mem::take(&mut self.step));
            self.taken += 1;
            if self.steps.len() > KEPT {
                self.steps.pop_front();
            }
            if self.steps.len() == KEPT && self.taken - self.looked >= STEPS as u64 {
                self.looked = self.taken;
                out = self.look().or(out);
            }
        }
        out
    }

    /// The code's strength at each step, by the phase it has around there.
    fn strength(&self) -> Vec<f64> {
        let mut sums = vec![Complex64::default()];
        for s in &self.steps {
            sums.push(sums[sums.len() - 1] + s.code);
        }
        let n = self.steps.len();
        (0..n)
            .map(|i| {
                let around = sums[(i + PHASE_S * STEPS).min(n)] - sums[i.saturating_sub(PHASE_S * STEPS)];
                (self.steps[i].code * around.conj()).re / around.norm().max(1e-12)
            })
            .collect()
    }

    fn look(&mut self) -> Option<Reading> {
        let a = self.strength();
        // where a second begins: after a pause that is always there comes a tone that nearly always is
        let mut folded = [0f64; STEPS];
        for (i, v) in a.iter().enumerate() {
            folded[i % STEPS] += v;
        }
        let edge = |o: usize| {
            mean(ALWAYS.map(|k| folded[(o + k) % STEPS])) - mean((LONGEST.end..STEPS + ALWAYS.start).map(|k| folded[(o + k) % STEPS]))
        };
        let begin = (0..STEPS).max_by(|&p, &q| edge(p).total_cmp(&edge(q)))?;
        let first = begin + ((a.len() - begin) / STEPS - 60) * STEPS;
        let part = |k: usize, r: &std::ops::Range<usize>| mean(a[first + k * STEPS + r.start..first + k * STEPS + r.end].iter().copied());
        // the tone's size at each second, from it and the ones beside it: short waves fade within seconds
        let size: Vec<f64> = (0..60)
            .map(|k: usize| {
                let near = [(k.wrapping_sub(1), 1.0), (k, 2.0), (k + 1, 1.0)].into_iter().filter(|(j, _)| (1..60).contains(j));
                let (sum, weight) = near.fold((0.0, 0.0), |(s, w), (j, v)| (s + v * part(j, &ALWAYS), w + v));
                sum / weight
            })
            .collect();
        if size.iter().any(|&s| s <= 0.0) {
            return None;
        }
        // above 0: there
        let there = |k: usize, r: &std::ops::Range<usize>| part(k, r) / size[k] - HALF;
        let mut wrong = 0;
        let mut expect = |v: f64, on: bool| wrong += usize::from((v > 0.0) != on);
        for k in 0..60 {
            expect(there(k, &ALWAYS), k > 0);
            expect(there(k, &LONGEST), k % 10 == 9);
            if k == 0 || k % 10 == 9 || ZEROS.contains(&k) {
                expect(there(k, &LONG), k % 10 == 9);
            }
        }
        if wrong > WRONG {
            return None;
        }
        let one = |k: usize| there(k, &LONG) > 0.0;
        let sure = wrong == 0 && (1..60).all(|k| there(k, &LONG).abs() > SURE);
        let year = number(&one, &[(4, 1), (5, 2), (6, 4), (7, 8), (51, 10), (52, 20), (53, 40), (54, 80)])?;
        let minute = number(&one, &[(10, 1), (11, 2), (12, 4), (13, 8), (15, 10), (16, 20), (17, 40)]).filter(|&m| m < 60)?;
        let hour = number(&one, &[(20, 1), (21, 2), (22, 4), (23, 8), (25, 10), (26, 20)]).filter(|&h| h < 24)?;
        let day = number(&one, &[(30, 1), (31, 2), (32, 4), (33, 8), (35, 10), (36, 20), (37, 40), (38, 80), (40, 100), (41, 200)])?;
        let dut1 = 100 * (one(56) as i32 + 2 * one(57) as i32 + 4 * one(58) as i32);
        // the beep
        let beep = |b: usize| (2..78).map(|i| self.steps[first + i].beeps[b]).sum::<Complex64>().norm_sqr();
        let (wwv, wwvh) = (beep(0), beep(1));
        if wwv.max(wwvh) > LOUDER * wwv.min(wwvh) {
            self.id = Some(BEEPS[usize::from(wwvh > wwv)].0);
        }
        let end = first + 60 * STEPS;
        let reading = Reading {
            id: self.id,
            // the code tells when its minute began
            unix_s: day_of_year(year, day)? + hour * 3600 + minute * 60 + 60,
            age_s: (self.steps.len() - end) as f64 / STEPS as f64,
            summer: one(2),
            change: one(2) != one(55),
            leap: one(3),
            dut1_ms: if one(50) { dut1 } else { -dut1 },
        };
        let end = self.taken - (self.steps.len() - end) as u64;
        let mut told = false;
        let mut agrees = false;
        if let Some((when, r, was)) = &self.last {
            // the look a second later may see the same minute, a step earlier or later
            told = *was && end.abs_diff(*when) < STEPS as u64 / 2;
            let minutes = (end - when.min(&end) + STEPS as u64 / 2) / (60 * STEPS as u64);
            agrees = minutes > 0 && reading.unix_s - r.unix_s == 60 * minutes as i64 && (reading.summer, reading.leap, reading.dut1_ms) == (r.summer, r.leap, r.dut1_ms);
        }
        if told {
            return None;
        }
        let tell = sure || agrees;
        self.last = Some((end, reading.clone(), tell));
        tell.then_some(reading)
    }
}

/// WWV or WWVH for the demo and the tests: its carrier in AM, `offset_hz` from the middle, from `unix_s` on.
pub struct Transmitter {
    fs: f64,
    offset_hz: f64,
    beep_hz: f64,
    unix_s: i64,
    n: u64,
    bits: (i64, [u8; 60]),
    /// The carrier's turn, and the sound as it stands: it changes 48 thousand times a second.
    carrier: Complex64,
    level: f32,
}

/// The seconds of the minute that begins at `unix_s`.
fn minute_of(unix_s: i64) -> [u8; 60] {
    let (year, start) = (5..100).map_while(|y| day_of_year(y, 1).map(|t| (y, t))).take_while(|y| y.1 <= unix_s).last().unwrap_or((5, unix_s));
    spelled(year, (unix_s - start) / 86_400 + 1, unix_s.rem_euclid(86_400) / 3600, unix_s.rem_euclid(3600) / 60)
}

/// What a minute's seconds are: 0, 1, 2 for a mark, 3 for the first.
fn spelled(year: i64, of_year: i64, hour: i64, minute: i64) -> [u8; 60] {
    let mut s = [0; 60];
    // tens and units, the lowest bit first; +0.3 s of UT1
    let fields = [(year % 10, 4, 4), (minute % 10, 10, 4), (minute / 10, 15, 3), (hour % 10, 20, 4), (hour / 10, 25, 2), (of_year % 10, 30, 4), (of_year / 10 % 10, 35, 4), (of_year / 100, 40, 2), (1, 50, 1), (year / 10, 51, 4), (3, 56, 3)];
    for (v, at, bits) in fields {
        for b in 0..bits {
            s[at + b] = (v >> b & 1) as u8;
        }
    }
    s[0] = 3;
    for k in (9..60).step_by(10) {
        s[k] = 2;
    }
    s
}

impl Transmitter {
    pub fn new(id: &str, fs: f64, offset_hz: f64, unix_s: i64) -> Transmitter {
        let beep_hz = BEEPS.iter().find(|b| b.0 == id).unwrap_or(&BEEPS[0]).1;
        Transmitter { fs, offset_hz, beep_hz, unix_s, n: 0, bits: (i64::MIN, [0; 60]), carrier: Complex64::new(1.0, 0.0), level: 0.0 }
    }

    pub fn next(&mut self, n: usize) -> Vec<Complex32> {
        let turn = Complex64::from_polar(1.0, TAU * self.offset_hz / self.fs);
        let hold = (self.fs / 48e3).ceil() as u64;
        self.carrier /= self.carrier.norm();
        (0..n)
            .map(|_| {
                if self.n % hold == 0 {
                    self.level = 0.3 * (1.0 + self.sound(self.n as f64 / self.fs) as f32).max(0.0);
                }
                self.n += 1;
                self.carrier *= turn;
                Complex32::new(self.carrier.re as f32, self.carrier.im as f32) * self.level
            })
            .collect()
    }

    /// The sound `t` seconds from the start.
    fn sound(&mut self, t: f64) -> f64 {
        let now = self.unix_s + t as i64;
        let (second, into) = (now.rem_euclid(60) as usize, t.fract());
        if self.bits.0 != now - second as i64 {
            self.bits = (now - second as i64, minute_of(now - second as i64));
        }
        let ends = [0.2, 0.5, 0.8, 0.0][self.bits.1[second] as usize];
        // 18 % to each side, and a sixth of it in between
        let level = if second == 0 { 0.0 } else if (0.03..ends).contains(&into) { 0.36 } else { 0.06 };
        let mut v = level * (TAU * CODE_HZ * t).sin();
        if second == 0 {
            let hz = if now.rem_euclid(3600) == 0 { 1500.0 } else { self.beep_hz };
            v += if into < 0.8 { (TAU * hz * into).sin() } else { 0.0 };
        } else if into < 0.005 {
            v += if second == 29 || second == 59 { 0.0 } else { (TAU * self.beep_hz * into).sin() };
        } else if (0.03..0.99).contains(&into) {
            v += match second {
                1..45 => 0.5 * (TAU * if now / 60 % 2 == 0 { 500.0 } else { 600.0 } * t).sin(),
                // a man's voice: a buzz that comes and goes, not far from the code's pitch
                52..60 => 0.25 * (1..5).map(|k| (TAU * 118.0 * k as f64 * t).sin()).sum::<f64>() * (TAU * 2.3 * t).sin(),
                _ => 0.0,
            };
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};
    use crate::receiver::{Mode, Receiver, Squelch};

    /// 2026-06-01 12:33:40 UTC, day 152.
    const T: i64 = 1_780_317_220;
    const FS: f64 = 48e3;

    /// What is read from `x`, whose carrier is `snr_db` over the noise in 3 kHz.
    fn heard(x: &[Complex32], snr_db: f32, ppm: f64) -> Vec<(f64, Reading)> {
        let mut x = drift(x, ppm);
        let sigma = 0.3 * (FS / 3e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(11);
        for v in &mut x {
            *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma);
        }
        let mut rx = Receiver::new(FS, 5e3, Mode::Am, 8e3, Squelch::Off);
        let mut d = Decoder::new(rx.audio_rate);
        let mut out = Vec::new();
        for (i, c) in x.chunks(4_800).enumerate() {
            out.extend(d.push(&rx.process(c)).map(|r| ((i + 1) as f64 * 0.1, r)));
        }
        out
    }

    #[test]
    fn the_example_of_the_standard() {
        // SP 432: 2001, day 173, 21:10, UT1 0.3 s ahead
        let s = spelled(1, 173, 21, 10);
        let ones: Vec<usize> = (0..60).filter(|&k| s[k] == 1).collect();
        // year 1; ten minutes; one and twenty hours; three, seventy and a hundred days; UT1
        assert_eq!(ones, [4, 15, 20, 26, 30, 31, 35, 36, 37, 40, 50, 56, 57]);
    }

    #[test]
    fn a_clear_minute_is_read_once() {
        let mut tx = Transmitter::new("WWV", FS, 5e3, T);
        let got = heard(&tx.next((145.0 * FS) as usize), 30.0, 30.0);
        // the first whole minute began 20 s after the start
        assert_eq!(got.len(), 2, "{got:?}");
        for (k, (at, r)) in got.iter().enumerate() {
            assert_eq!((r.id, r.unix_s, r.summer, r.change, r.leap, r.dut1_ms), (Some("WWV"), T + 80 + 60 * k as i64, false, false, false, 300));
            // when it says that was
            assert!((at - r.age_s - 80.0 - 60.0 * k as f64).abs() < 0.12, "{at} {r:?}");
        }
    }

    #[test]
    fn through_noise_and_fading() {
        let mut tx = Transmitter::new("WWVH", FS, 5e3, T);
        let mut x = tx.next((265.0 * FS) as usize);
        for (i, v) in x.iter_mut().enumerate() {
            // 10 dB up and down every 7 s
            *v *= 0.66 + 0.34 * (TAU * i as f64 / FS / 7.0).sin() as f32;
        }
        let got = heard(&x, 16.0, -20.0);
        assert!(!got.is_empty());
        for (at, r) in &got {
            assert_eq!(r.id, Some("WWVH"));
            assert!((at - r.age_s - (r.unix_s - T) as f64).abs() < 0.15, "{at} {r:?}");
        }
    }

    #[test]
    fn nothing_from_noise_or_a_hum() {
        let hum: Vec<Complex32> = (0..(130.0 * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                Complex32::from_polar(0.3 * (1.0 + 0.3 * (TAU * 100.0 * t).sin() * (TAU * 0.5 * t).sin().signum()) as f32, (TAU * 5e3 * t) as f32)
            })
            .collect();
        assert!(heard(&hum, 20.0, 0.0).is_empty());
        assert!(heard(&vec![Complex32::default(); (150.0 * FS) as usize], 0.0, 0.0).is_empty());
    }

    #[test]
    #[ignore = "how weak it may be, by hand"]
    fn down_to_which_noise() {
        for snr in [20.0, 16.0, 13.0, 10.0, 8.0, 6.0, 4.0, 2.0, 0.0] {
            let mut tx = Transmitter::new("WWV", FS, 5e3, T);
            let got = heard(&tx.next((325.0 * FS) as usize), snr, 10.0);
            let wrong = got.iter().filter(|(at, r)| (at - r.age_s - (r.unix_s - T) as f64).abs() > 0.2).count();
            println!("{snr} dB: {} of 5 minutes, {wrong} wrong", got.len());
        }
    }
}
