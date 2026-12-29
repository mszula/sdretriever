//! FT8: what radio amateurs send most on short waves, a call sign and a few words in 12.6 seconds, up to twenty and more
//! at once in 3 kHz, and still read far below what an ear can hear. After Franke, Somerville and Taylor, "The FT4 and FT8
//! Communication Protocols" (QEX, July 2020).
//!
//! Eight tones 6.25 Hz apart, 79 of them 160 ms each: three times the same seven (a Costas array) and between them 58
//! that carry three bits each.
//!
//! The way in: the strength of all tones at all times; the places where those of the Costas arrays are stronger than their
//! neighbours; around each a narrow stream of its own, in which time and frequency are found exactly; how sure each bit is,
//! from one symbol alone and from two and three together, as their phases go on; and the code. What was read is made again
//! and subtracted, and then what it covered is looked for.
//!
//! The programs of amateurs go by the clock, as everybody starts at a quarter of a minute. Here a start is looked for at any
//! time, so neither the computer's clock nor a recording's has to be right.

use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};

use crate::ft8_fec::{self as fec, MESSAGE, WORD};
use crate::ft8_message::{self as message, Calls, Message};
use crate::narrow::Narrow;

/// Where they meet: the frequency a radio for one sideband is set to, and the signals are up to 3 kHz above it. Most of
/// them are in the table of WSJT-X.
pub const DIALS_HZ: [f64; 16] = [
    1.84e6, 3.573e6, 5.357e6, 7.074e6, 10.136e6, 14.074e6, 18.1e6, 21.074e6, 24.915e6, 28.074e6, 50.313e6, 50.323e6, 70.154e6, 144.174e6,
    432.174e6, 1296.174e6,
];

const TONE_HZ: f64 = 6.25;
const SYMBOL_S: f64 = 0.16;
const SYMBOLS: usize = 79;
const COSTAS: [u8; 7] = [3, 1, 4, 0, 6, 5, 2];
/// The symbols that carry the message: 29 after the first array, 29 after the second.
const HALVES: [usize; 2] = [7, 43];
const HALF: usize = 29;
/// The tone of three bits.
const GRAY: [u8; 8] = [0, 1, 3, 2, 5, 6, 4, 7];

/// The middle of the channel above the dial.
const MIDDLE_HZ: f64 = 1500.0;
/// Signals are this far above the dial, their lowest tone.
const FROM_HZ: f64 = 100.0;
const TO_HZ: f64 = 3100.0;

/// The stream of a signal alone.
const OWN_RATE: usize = 200;
const OWN_SYMBOL: usize = 32;

/// How long a piece is that is looked through at a time, with all of the signals that begin in it.
const PIECE_S: f64 = 25.6;
/// Before the first start in it.
const BEFORE_S: f64 = 1.0;
/// Starts are looked for in so much at a time: a third of a slot.
const TURN_S: f64 = 5.0;
const SLOT_S: f64 = 15.0;
/// The tones of the arrays have to be so many times stronger than those next to them.
const STANDS_OUT: f32 = 2.0;
/// Of the 21 symbols of the arrays, so many have to be the strongest.
const ARRAYS_HEARD: usize = 8;
const CANDIDATES: usize = 120;
const PASSES: usize = 3;

pub struct Decode {
    /// When it began, seconds of the stream.
    pub at_s: f64,
    pub dial_hz: f64,
    /// Its lowest tone above the dial, as programs show it.
    pub audio_hz: f64,
    /// Strength against the noise in 2500 Hz, as programs show it.
    pub db: f32,
    pub message: Message,
}

/// Work left on a piece.
struct Job {
    /// The first sample, of all.
    from: u64,
    /// Starts from here to there are looked for, in samples of the piece.
    starts: (usize, usize),
    pass: usize,
    found: usize,
    /// The spectrum of the piece as it was when this pass began.
    spectrum: Vec<Complex32>,
    /// The usual power of a tone without a signal, by frequency.
    floor: Vec<f32>,
    candidates: Vec<Candidate>,
    seen: Vec<Vec<u8>>,
}

#[derive(Clone, Copy)]
struct Candidate {
    at: usize,
    bin: i32,
    score: f32,
}

pub struct Channel {
    pub dial_hz: f64,
    narrow: Narrow,
    rate: usize,
    /// How far above and below its place a signal is looked for, because the radio's clock is off.
    reach_hz: f64,
    /// The next start that wasn't looked for.
    next: u64,
    /// When a slot begins, seconds, once signals have shown it.
    slot: Option<f64>,
    job: Option<Job>,
    whole: Arc<dyn Fft<f32>>,
    tones: Arc<dyn Fft<f32>>,
    own: Arc<dyn Fft<f32>>,
}

impl Channel {
    pub fn new(fs: f64, center_hz: f64, dial_hz: f64) -> Self {
        let rate = if dial_hz < 60e6 { 6400 } else { 12_800 };
        let plan = &mut FftPlanner::new();
        let piece = (PIECE_S * rate as f64) as usize;
        Self {
            dial_hz,
            narrow: Narrow::new(fs, dial_hz + MIDDLE_HZ - center_hz, rate, BEFORE_S),
            rate,
            reach_hz: (30e-6 * dial_hz).min(0.45 * rate as f64 - (TO_HZ - MIDDLE_HZ) - 8.0 * TONE_HZ),
            next: 0,
            slot: None,
            job: None,
            whole: plan.plan_fft_forward(piece),
            tones: plan.plan_fft_forward(2 * (SYMBOL_S * rate as f64) as usize),
            own: plan.plan_fft_inverse((PIECE_S * OWN_RATE as f64) as usize),
        }
    }

    /// Whether all of it is in a stream of `fs` around `center_hz`.
    pub fn fits(fs: f64, center_hz: f64, dial_hz: f64) -> bool {
        let off = dial_hz + MIDDLE_HZ - center_hz;
        off.abs() + 1600.0 < 0.46 * fs
    }

    /// New samples, then work on those that are there; `steps` limits it, so that it doesn't hold up what comes in.
    pub fn push(&mut self, iq: &[Complex32], steps: usize, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.push(iq);
        self.work(steps, calls, out);
    }

    /// What is left at the end of a recording.
    pub fn finish(&mut self, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.silence(14.0);
        self.work(usize::MAX, calls, out);
    }

    fn work(&mut self, steps: usize, calls: &mut Calls, out: &mut Vec<Decode>) {
        for _ in 0..steps {
            if self.job.is_none() && !self.begin() {
                break;
            }
            let mut job = self.job.take().unwrap();
            if let Some(c) = job.candidates.pop() {
                if let Some(d) = self.read(&mut job, c, calls) {
                    job.found += 1;
                    out.push(d);
                }
                self.job = Some(job);
            } else if job.pass < PASSES && (job.pass == 0 || job.found > 0) {
                self.look(&mut job);
                self.job = Some(job);
            } else {
                self.narrow.drop_before((job.from + job.starts.1 as u64).saturating_sub((BEFORE_S * self.rate as f64) as u64));
            }
        }
    }

    /// The next piece, when all of a signal that starts at its end has come.
    fn begin(&mut self) -> bool {
        let rate = self.rate as f64;
        let turn = (TURN_S * rate) as u64;
        let end = match self.slot {
            // signals start in the middle of a turn
            Some(slot) => {
                let first = self.narrow.sample(slot) as u64 + turn / 2;
                let least = self.next + turn * 3 / 5;
                first + least.saturating_sub(first).div_ceil(turn) * turn
            }
            None => self.next + turn,
        };
        if self.narrow.all() < end + ((SYMBOLS as f64 * SYMBOL_S + 0.2) * rate) as u64 {
            return false;
        }
        let from = self.next.saturating_sub((BEFORE_S * rate) as u64).max(self.narrow.gone);
        let starts = ((self.next - from) as usize, (end - from) as usize);
        self.next = end;
        self.job = Some(Job { from, starts, pass: 0, found: 0, spectrum: Vec::new(), floor: Vec::new(), candidates: Vec::new(), seen: Vec::new() });
        true
    }

    /// Bins of half a tone from the middle of the channel to `hz` above the dial.
    fn bin(&self, hz: f64) -> i32 {
        ((hz - MIDDLE_HZ) / (TONE_HZ / 2.0)).round() as i32
    }

    /// Where signals may be in the piece, the likeliest at the end.
    fn look(&self, job: &mut Job) {
        job.pass += 1;
        job.found = 0;
        let mut x = self.narrow.piece(job.from, self.whole.len());
        let symbol = (SYMBOL_S * self.rate as f64) as usize;
        let step = symbol / 4;
        let (low, high) = (self.bin(FROM_HZ - self.reach_hz), self.bin(TO_HZ + self.reach_hz));
        let width = (high - low + 16) as usize;
        let last = job.starts.1 + SYMBOLS * symbol;
        let times = (last - job.starts.0) / step;
        // the strength of each half tone, and of the eight tones from it on
        let mut power = vec![0f32; times * width];
        let mut eight = vec![0f32; times * width];
        let mut z = vec![Complex32::default(); 2 * symbol];
        for (k, (p, e)) in power.chunks_exact_mut(width).zip(eight.chunks_exact_mut(width)).enumerate() {
            let at = job.starts.0 + k * step;
            z.fill(Complex32::default());
            if at + symbol <= x.len() {
                z[..symbol].copy_from_slice(&x[at..at + symbol]);
                self.tones.process(&mut z);
            }
            for (i, p) in p.iter_mut().enumerate() {
                *p = z[(low + i as i32).rem_euclid(2 * symbol as i32) as usize].norm_sqr();
            }
            for i in 0..width - 14 {
                e[i] = (0..8).map(|t| p[i + 2 * t]).sum();
            }
        }
        // the noise: what a third of the times at the frequencies around stays below
        job.floor = (0..width)
            .step_by(8)
            .map(|i| {
                let mut v: Vec<f32> = (0..times).step_by(4).flat_map(|t| power[t * width + i.saturating_sub(16)..t * width + (i + 16).min(width)].iter().copied()).collect();
                let third = v.len() / 3;
                *v.select_nth_unstable_by(third, f32::total_cmp).1 / 0.405
            })
            .collect();
        let starts = (job.starts.1 - job.starts.0) / step;
        let mut score = vec![0f32; starts * width];
        for (t, row) in score.chunks_exact_mut(width).enumerate() {
            for (f, s) in row[..width - 16].iter_mut().enumerate() {
                let (mut right, mut all) = (0.0, 0.0);
                for a in [0, 36, 72] {
                    for (k, &c) in COSTAS.iter().enumerate() {
                        let at = (t + 4 * (a + k)) * width + f;
                        right += power[at + 2 * c as usize];
                        all += eight[at];
                    }
                }
                *s = 7.0 * right / (all - right).max(f32::MIN_POSITIVE);
            }
        }
        let highest = |t: usize, f: usize| {
            let s = score[t * width + f];
            (t.saturating_sub(1)..(t + 2).min(starts)).all(|u| (f.saturating_sub(1)..f + 2).all(|g| score[u * width + g] <= s))
        };
        job.candidates = (0..starts * width)
            .filter(|&i| score[i] > STANDS_OUT && highest(i / width, i % width))
            .map(|i| Candidate { at: job.starts.0 + i / width * step, bin: low + (i % width) as i32, score: score[i] })
            .collect();
        job.candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        job.candidates.truncate(CANDIDATES);
        job.candidates.reverse();
        self.whole.process(&mut x);
        job.spectrum = x;
    }

    /// A narrow stream around `hz` of the channel, itself at 0.
    fn own_stream(&self, job: &Job, hz: f64) -> (Vec<Complex32>, f64) {
        let n = self.whole.len() as i64;
        let middle = (hz * PIECE_S).round();
        let mut z = vec![Complex32::default(); self.own.len()];
        // all of its tones, and an edge that falls softly
        let (flat, end) = ((31.0 * PIECE_S) as i64, (50.0 * PIECE_S) as i64);
        for k in -end..=end {
            let fall = ((k.abs() - flat).max(0) as f32 / (end - flat) as f32 * std::f32::consts::PI).cos() * 0.5 + 0.5;
            z[k.rem_euclid(self.own.len() as i64) as usize] = job.spectrum[(middle as i64 + k).rem_euclid(n) as usize] * (fall / n as f32);
        }
        self.own.process(&mut z);
        (z, middle / PIECE_S)
    }

    fn read(&mut self, job: &mut Job, c: Candidate, calls: &mut Calls) -> Option<Decode> {
        let hz = c.bin as f64 * TONE_HZ / 2.0;
        // the lowest tone is 3.5 below the middle of the eight
        let below = 3.5 * TONE_HZ;
        let (z, middle) = self.own_stream(job, hz + below);
        let per = self.rate / OWN_RATE;
        let coarse = (c.at / per) as i32;
        // exactly when and where
        let mut best = (0.0, 0, 0.0);
        let turns = |off: f64| -> Vec<[Complex32; OWN_SYMBOL]> {
            (0..8).map(|t| std::array::from_fn(|n| Complex64::from_polar(1.0, -TAU * (off + t as f64 * TONE_HZ) * n as f64 / OWN_RATE as f64)).map(|v: Complex64| Complex32::new(v.re as f32, v.im as f32))).collect()
        };
        // how far the phase of a symbol is when it begins at `off`
        let on = |off: f64, k: usize| {
            let v = Complex64::from_polar(1.0, -TAU * off * k as f64 * SYMBOL_S);
            Complex32::new(v.re as f32, v.im as f32)
        };
        for step in -8..=8 {
            let off = hz - middle + 0.25 * step as f64;
            let turn = turns(off);
            for at in coarse - 8..=coarse + 8 {
                // the phase goes on within an array, so its symbols add up before their strength is taken
                let sum: f32 = [0, 36, 72]
                    .iter()
                    .map(|a| {
                        let all: Complex32 = COSTAS
                            .iter()
                            .enumerate()
                            .map(|(k, &t)| tone(&z, at + ((a + k) * OWN_SYMBOL) as i32, &turn[t as usize]) * on(off, k))
                            .sum();
                        all.norm_sqr()
                    })
                    .sum();
                if sum > best.0 {
                    best = (sum, at, off);
                }
            }
        }
        let (_, at, off) = best;
        let turn = turns(off);
        let heard: Vec<[Complex32; 8]> = (0..SYMBOLS).map(|k| std::array::from_fn(|t| tone(&z, at + (k * OWN_SYMBOL) as i32, &turn[t]) * on(off, k))).collect();
        let strongest = |s: &[Complex32; 8]| (0..8).max_by(|&a: &usize, &b: &usize| s[a].norm_sqr().total_cmp(&s[b].norm_sqr())).unwrap() as u8;
        let arrays = [0, 36, 72].iter().flat_map(|a| (0..7).map(move |k| (a + k, COSTAS[k]))).filter(|&(k, t)| strongest(&heard[k]) == t).count();
        if arrays < ARRAYS_HEARD {
            return None;
        }
        let sure: Vec<[f32; WORD]> = (1..=3).map(|n| bits(&heard, n)).collect();
        let bits = sure.iter().find_map(fec::decode).or_else(|| sure.iter().find_map(|s| fec::decode_hard(s, NEAR)))?;
        let tones = tones(&bits);
        let start = at as f64 * per as f64;
        // over half a second
        self.narrow.subtract(job.from as f64 + start, &wave(&tones, middle + off, self.rate as f64), self.rate / 4);
        if job.seen.iter().any(|s| s[..] == bits[..]) {
            return None;
        }
        job.seen.push(bits.to_vec());
        let message = message::read(&bits, calls)?;
        let hz = middle + off;
        // its power, and that of the noise in one hertz
        let power = heard.iter().zip(&tones).map(|(s, &t)| s[t as usize].norm_sqr()).sum::<f32>() / SYMBOLS as f32 / (OWN_SYMBOL * OWN_SYMBOL) as f32;
        let place = ((c.bin - self.bin(FROM_HZ - self.reach_hz)) as usize / 8).min(job.floor.len() - 1);
        let noise = (job.floor[place] / (SYMBOL_S * self.rate as f64) as f32 / self.rate as f32).max(f32::MIN_POSITIVE);
        let db = 10.0 * ((power / noise - TONE_HZ as f32).max(1.0) / 2500.0).log10();
        let at_s = self.narrow.seconds(job.from as f64 + start);
        let since = self.slot.map_or(0.0, |s| (at_s - s + SLOT_S / 2.0).rem_euclid(SLOT_S) - SLOT_S / 2.0);
        // most start together; one whose clock is wrong moves it a little
        self.slot = Some(self.slot.map_or(at_s, |s| s + since.clamp(-0.1, 0.1)).rem_euclid(SLOT_S));
        Some(Decode { at_s, dial_hz: self.dial_hz, audio_hz: hz + MIDDLE_HZ, db, message })
    }
}

/// How much of what was heard may speak against a word that was found by trying the nearest ones.
const NEAR: f32 = 0.12;

/// A symbol from `at` on against one of the tones.
fn tone(z: &[Complex32], at: i32, turn: &[Complex32; OWN_SYMBOL]) -> Complex32 {
    let Some(x) = usize::try_from(at).ok().and_then(|a| z.get(a..a + OWN_SYMBOL)) else { return Complex32::default() };
    x.iter().zip(turn).map(|(a, b)| a * b).sum()
}

/// How sure each bit is, from `n` symbols at a time: the strongest of all they could be with a 0 there against the
/// strongest with a 1.
fn bits(heard: &[[Complex32; 8]], n: usize) -> [f32; WORD] {
    let mut soft = [0f32; WORD];
    for (h, half) in HALVES.iter().enumerate() {
        for first in (0..HALF).step_by(n) {
            // the last ones reach back, for symbols that were done already
            let at = first.min(HALF - n);
            let mut best = [[0f32; 2]; 9];
            for all in 0..1usize << (3 * n) {
                let sum: Complex32 = (0..n).map(|k| heard[half + at + k][GRAY[all >> (3 * (n - 1 - k)) & 7] as usize]).sum();
                let strength = sum.norm_sqr();
                for (b, best) in best[..3 * n].iter_mut().enumerate() {
                    let v = &mut best[all >> (3 * n - 1 - b) & 1];
                    *v = v.max(strength);
                }
            }
            for b in 3 * (first - at)..3 * n {
                soft[3 * (h * HALF + at) + b] = best[b][0].sqrt() - best[b][1].sqrt();
            }
        }
    }
    let rms = (soft.iter().map(|s| s * s).sum::<f32>() / WORD as f32).sqrt().max(f32::MIN_POSITIVE);
    soft.map(|s| s * 2.83 / rms)
}

/// The symbols of a message.
pub fn tones(message: &[u8; MESSAGE]) -> [u8; SYMBOLS] {
    let word = fec::encode(message);
    let mut t = [0; SYMBOLS];
    for a in [0, 36, 72] {
        t[a..a + 7].copy_from_slice(&COSTAS);
    }
    for (k, b) in word.chunks_exact(3).enumerate() {
        t[HALVES[k / HALF] + k % HALF] = GRAY[(b[0] << 2 | b[1] << 1 | b[2]) as usize];
    }
    t
}

fn erf(x: f64) -> f64 {
    // Abramowitz and Stegun 7.1.26
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0 - t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429)))) * (-x * x).exp();
    y * x.signum()
}

/// A transmission of strength 1, its lowest tone at `hz`. The frequency goes from tone to tone along a Gaussian, twice as
/// wide as a symbol is long.
pub fn wave(tones: &[u8], hz: f64, rate: f64) -> Vec<Complex32> {
    let symbol = SYMBOL_S * rate;
    let n = (tones.len() as f64 * symbol).round() as usize;
    let k = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt() * 2.0;
    let pulse = |t: f64| 0.5 * (erf(k * (t + 0.5)) - erf(k * (t - 0.5)));
    let ramp = symbol / 8.0;
    let mut phase = 0.0f64;
    (0..n)
        .map(|i| {
            let t = i as f64 / symbol;
            let s = t as usize;
            // the first and the last tone go on beyond the ends
            let of = |s: i64| tones[s.clamp(0, tones.len() as i64 - 1) as usize] as f64;
            let b: f64 = (-1..=1).map(|d| of(s as i64 + d) * pulse(t - (s as i64 + d) as f64 - 0.5)).sum();
            let edge = (i as f64 + 0.5).min(n as f64 - i as f64 - 0.5);
            let a = if edge < ramp { 0.5 - 0.5 * (std::f64::consts::PI * edge / ramp).cos() } else { 1.0 };
            let v = Complex64::from_polar(a, phase);
            phase = (phase + TAU * (hz + b * TONE_HZ) / rate) % TAU;
            Complex32::new(v.re as f32, v.im as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Noise(u32);
    impl Noise {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((self.0 >> 8) as f64 + 0.5) / 16_777_216.0
        }
        fn sample(&mut self, rms: f64) -> Complex32 {
            let r = rms * (-self.next().ln()).sqrt();
            let v = Complex64::from_polar(r, TAU * self.next());
            Complex32::new(v.re as f32, v.im as f32)
        }
    }

    const FS: f64 = 48_000.0;
    const CENTER: f64 = 14.08e6;
    const DIAL: f64 = 14.074e6;

    /// Signals in noise of 1 in 2500 Hz: text, start, audio frequency, dB.
    fn air(seconds: f64, signals: &[(&str, f64, f64, f64)], seed: u32) -> Vec<Complex32> {
        let mut r = Noise(seed);
        let mut x: Vec<Complex32> = (0..(seconds * FS) as usize).map(|_| r.sample((FS / 2500.0).sqrt())).collect();
        for &(text, at, hz, db) in signals {
            let w = wave(&tones(&message::write(text).unwrap()), DIAL + hz - CENTER, FS);
            let a = 10f64.powf(db / 20.0) as f32;
            let turn = Complex32::from_polar(a, (r.next() * TAU) as f32);
            w.iter().enumerate().for_each(|(k, w)| if let Some(x) = x.get_mut((at * FS) as usize + k) { *x += w * turn });
        }
        x
    }

    fn hear(x: &[Complex32]) -> Vec<Decode> {
        let (mut c, mut calls, mut out) = (Channel::new(FS, CENTER, DIAL), Calls::default(), Vec::new());
        x.chunks(12_000).for_each(|p| c.push(p, usize::MAX, &mut calls, &mut out));
        c.finish(&mut calls, &mut out);
        out
    }

    fn texts(d: &[Decode]) -> Vec<&str> {
        d.iter().map(|d| d.message.text.as_str()).collect()
    }

    #[test]
    fn a_call_and_an_answer() {
        let d = hear(&air(35.0, &[("CQ K1ABC FN42", 3.5, 1234.0, -10.0), ("K1ABC G0XYZ IO91", 18.7, 2100.5, -15.0)], 1));
        assert_eq!(texts(&d), ["CQ K1ABC FN42", "K1ABC G0XYZ IO91"]);
        for (d, (at, hz, db)) in d.iter().zip([(3.5, 1234.0, -10.0), (18.7, 2100.5, -15.0)]) {
            println!("{} {} {}", d.at_s, d.audio_hz, d.db);
            assert!((d.at_s - at).abs() < 0.02 && (d.audio_hz - hz).abs() < 0.6 && (d.db - db).abs() < 1.5, "{} {} {}", d.at_s, d.audio_hz, d.db);
        }
    }

    /// `cargo test --profile ci --lib ft8::tests::how_it_does -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_it_does() {
        for db in [-18.0, -19.0, -20.0, -21.0, -22.0] {
            let (mut read, mut wrong) = (0, 0);
            for seed in 0..5 {
                let signals: Vec<_> = (0..10).map(|k| ("CQ K1ABC FN42", 2.5 + 0.13 * k as f64, 300.0 + 251.3 * k as f64, db)).collect();
                // the same message at many places counts at each, so they are given their own
                let own: Vec<String> = (0..10).map(|k| format!("CQ K{k}ABC FN4{k}")).collect();
                let signals: Vec<_> = signals.iter().zip(&own).map(|(s, t)| (t.as_str(), s.1, s.2, s.3)).collect();
                let d = hear(&air(17.0, &signals, 100 + seed));
                read += texts(&d).iter().filter(|t| own.iter().any(|o| o == *t)).count();
                wrong += texts(&d).iter().filter(|t| !own.iter().any(|o| o == *t)).count();
            }
            println!("{db} dB: {read} of 50, {wrong} wrong");
        }
        let t = std::time::Instant::now();
        let d = hear(&air(600.0, &[], 5));
        println!("ten minutes of noise in {:?}: {:?}", t.elapsed(), texts(&d));
    }
}
