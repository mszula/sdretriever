//! Galileo's open signal on 1575.42 MHz (E1) as a stream: holds on to the satellites that `gnss.rs` finds and reads their
//! navigation message, I/NAV, whose signatures `osnma.rs` checks (Galileo OS SIS ICD 2.1).
//!
//! Each satellite sends two codes of 4 ms on BOC(1,1): a pilot (E1-C), whose signs follow a known pattern of 25, and data
//! (E1-B), a symbol with each code. The loops for the carrier and the code follow the pilot, which has no surprises, and the
//! data is read beside it. A page of the message takes 2 s in two parts, each with a pattern of ten symbols to find it by, an
//! interleaver, and a convolutional code of rate ½; a CRC covers both.
//!
//! **No position.** To say who sends, it is enough to read what they send. When their codes arrive, which is what a receiver
//! works its place out from, is known to each satellite's own loop alone: it is not compared with another's, nor handed on.
//! The orbits go to `osnma.rs` as bits to be hashed.

use std::f64::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::gnss::{self, E1_CHIPS, FS, GALILEO_SPAN_S, L1_HZ, REFERENCE_HZ};
use crate::osnma::{Operator, Osnma, Page, SUBFRAME_S, Standing, Trust, Verdict};
use crate::resample::Resampler;
use crate::viterbi::{GX, GY, Viterbi};
use crate::voice::Lcg;

/// The rate the stream should come at, so that nothing has to be resampled: a code is then 8192 samples.
pub const RATE_HZ: f64 = FS;
const N: usize = 8192;
/// A period of the codes, s.
const PERIOD_S: f64 = 0.004;

// ---------- the message ----------

/// The pattern at the start of each part of a page (4.3.2.1).
const SYNC: [u8; 10] = [0, 1, 0, 1, 1, 0, 0, 0, 0, 0];
/// Symbols in a part, and in both.
const PART: usize = 250;
const PAGE: usize = 2 * PART;
/// The interleaver: written in columns of eight, read in rows of thirty (4.1.4.2).
const ROWS: usize = 8;
const COLUMNS: usize = 30;

/// CRC-24Q (5.1.9.4) of `count` bits, the first the highest.
fn crc24q(bits: impl Iterator<Item = u8>) -> u32 {
    bits.fold(0, |c, b| (c << 1 ^ if (c >> 23 & 1) as u8 ^ b == 1 { 0x86_4CFB } else { 0 }) & 0xFF_FFFF)
}

fn bit(v: u128, at: usize) -> u8 {
    (v >> at & 1) as u8
}

/// What the CRC of a page covers: its first part without the tail, and the second as far as the CRC.
fn covered(even: u128, odd: u128) -> impl Iterator<Item = u8> {
    (6..120).rev().map(move |i| bit(even, i)).chain((38..120).rev().map(move |i| bit(odd, i)))
}

/// The word and the OSNMA of a page from its two parts of 120 bits (table 36). None: the CRC is wrong, or it is an alert,
/// which has neither.
pub fn page(even: u128, odd: u128) -> Option<(u128, u64)> {
    let right = bit(even, 119) == 0 && bit(odd, 119) == 1 && crc24q(covered(even, odd)) as u128 == odd >> 14 & 0xFF_FFFF;
    let nominal = bit(even, 118) == 0 && bit(odd, 118) == 0;
    (right && nominal).then_some(((even >> 6 & ((1 << 112) - 1)) << 16 | odd >> 102 & 0xFFFF, (odd >> 62 & 0xFF_FFFF_FFFF) as u64))
}

/// The time at which the page with this word began, seconds of Galileo's time, if the word says so (tables 44 and 52).
fn said(word: u128) -> Option<u32> {
    let (week, second) = match word >> 122 {
        0 if word >> 120 & 3 == 2 => (word >> 20, word),
        5 => (word >> 43, word >> 23),
        _ => return None,
    };
    let (week, second) = ((week & 0xFFF) as u32, (second & 0xF_FFFF) as u32);
    (second < 604_800).then_some(week * 604_800 + second)
}

/// The 120 bits of a part from its 240 symbols behind the pattern, as LLRs, positive for 0.
fn part(symbols: &[f32]) -> u128 {
    let mut v = Viterbi::new();
    // zeros before and after: the code starts and ends in state 0
    let known = 25.0;
    (0..8).for_each(|_| v.step(known, known));
    for pair in 0..120 {
        let at = |i: usize| symbols[i % ROWS * COLUMNS + i / ROWS];
        // the second branch is inverted
        v.step(at(2 * pair), -at(2 * pair + 1));
    }
    (0..8).for_each(|_| v.step(known, known));
    let mut bits = Vec::new();
    v.release(8, &mut bits);
    bits[8..].iter().fold(0, |a, &b| a << 1 | b as u128)
}

/// A page and where it began, in symbols.
struct Read {
    at: usize,
    word: u128,
    osnma: u64,
}

/// Finds the pages in one satellite's symbols.
#[derive(Default)]
struct Pages {
    /// The symbols from number `from` on, as LLRs.
    soft: Vec<f32>,
    from: usize,
    /// Where the next page starts and whether everything is upside down, once a page was read.
    next: Option<(usize, bool)>,
    /// Pages with a wrong CRC in a row since.
    missed: usize,
}

/// Of the symbols of three patterns in a row, as many may be wrong.
const WRONG: usize = 6;
/// So many wrong pages in a row: they are looked for again.
const MISSED: usize = 8;

impl Pages {
    fn push(&mut self, llr: f32) -> Option<Read> {
        self.soft.push(llr);
        let end = self.from + self.soft.len();
        let (start, turned) = match self.next {
            Some((at, turned)) => (at, turned),
            // both parts of a page and the pattern of the next: any symbol may be the start
            None => {
                let start = end.checked_sub(PAGE + SYNC.len()).filter(|&s| s >= self.from)?;
                let at = start - self.from;
                let same: usize = [0, PART, PAGE].iter().map(|p| SYNC.iter().zip(&self.soft[at + p..]).filter(|&(&b, &l)| (l < 0.0) == (b == 1)).count()).sum();
                let all = 3 * SYNC.len();
                if self.soft.len() > 2 * PAGE {
                    self.soft.drain(..PAGE / 2);
                    self.from += PAGE / 2;
                }
                if same.min(all - same) > WRONG {
                    return None;
                }
                (start, same < all / 2)
            }
        };
        if end < start + PAGE {
            return None;
        }
        let sign = if turned { -1.0 } else { 1.0 };
        let parts = [0, PART].map(|p| {
            let at = start - self.from + p + SYNC.len();
            let symbols: Vec<f32> = self.soft[at..at + PART - SYNC.len()].iter().map(|l| l * sign).collect();
            part(&symbols)
        });
        let read = page(parts[0], parts[1]);
        if read.is_some() || self.next.is_some() {
            self.missed = if read.is_some() { 0 } else { self.missed + 1 };
            self.next = (self.missed < MISSED).then_some((start + PAGE, turned));
            self.soft.drain(..start + PAGE - self.from);
            self.from = start + PAGE;
        }
        read.map(|(word, osnma)| Read { at: start, word, osnma })
    }
}

// ---------- the loops ----------

/// The pilot's pattern of signs, CS25₁ (table 20: 380AD90 without the last three bits).
const PATTERN: [u8; 25] = [0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 0, 0, 1, 0];
/// The places of a code between two samples that there is a copy for.
const EIGHTHS: i32 = 8;
/// Samples a copy goes on for at each end.
const MARGIN: i32 = 3;

/// One code as it arrives through the band that is kept, at every eighth of a sample.
struct Copy {
    /// `EIGHTHS` of them, each `N` samples and the margins.
    at: Vec<f32>,
    /// The sum of its squares.
    power: f32,
}

impl Copy {
    fn new(chips: &[u8], planner: &mut FftPlanner<f32>) -> Copy {
        let spectrum = gnss::code_spectrum(chips, N, true, planner);
        let inverse = planner.plan_fft_inverse(N);
        let mut at = Vec::with_capacity(EIGHTHS as usize * (N + 2 * MARGIN as usize));
        for late in 0..EIGHTHS {
            let turn = -2.0 * PI * late as f64 / EIGHTHS as f64 / N as f64;
            let whole = |k: usize| if k < N / 2 { k as f64 } else { k as f64 - N as f64 };
            let mut x: Vec<Complex32> = spectrum.iter().enumerate().map(|(k, c)| c.conj() * Complex32::from_polar(1.0, (turn * whole(k)) as f32)).collect();
            inverse.process(&mut x);
            at.extend((-MARGIN..N as i32 + MARGIN).map(|i| x[i.rem_euclid(N as i32) as usize].re));
        }
        let power = at[MARGIN as usize..][..N].iter().map(|v| v * v).sum();
        Copy { at, power }
    }

    /// The copy that starts `late` eighths of a sample after the first sample.
    fn late(&self, late: i32) -> &[f32] {
        let row = late.rem_euclid(EIGHTHS) as usize * (N + 2 * MARGIN as usize);
        &self.at[row + (MARGIN - late.div_euclid(EIGHTHS)) as usize..][..N]
    }
}

/// Samples in a vector register, or a few of them.
const LANES: usize = 8;

/// `x` turned by a carrier of `step` turns a sample that stands at `from`, against each of the copies.
fn correlate<const K: usize>(x: &[Complex32], from: f64, step: f64, copies: [&[f32]; K]) -> [Complex32; K] {
    let turned = |t: f64| (2.0 * PI * t.fract()).sin_cos();
    let (mut wr, mut wi) = ([0f32; LANES], [0f32; LANES]);
    for l in 0..LANES {
        let (s, c) = turned(from + step * l as f64);
        (wr[l], wi[l]) = (c as f32, -s as f32);
    }
    let (s, c) = turned(step * LANES as f64);
    let (sr, si) = (c as f32, -s as f32);
    let mut sums = [[[0f32; LANES]; 2]; K];
    for (i, x) in x[..N].chunks_exact(LANES).enumerate() {
        let (mut yr, mut yi) = ([0f32; LANES], [0f32; LANES]);
        for l in 0..LANES {
            yr[l] = x[l].re * wr[l] - x[l].im * wi[l];
            yi[l] = x[l].re * wi[l] + x[l].im * wr[l];
            (wr[l], wi[l]) = (wr[l] * sr - wi[l] * si, wr[l] * si + wi[l] * sr);
        }
        for (sum, copy) in sums.iter_mut().zip(&copies) {
            let c: &[f32; LANES] = copy[i * LANES..][..LANES].try_into().expect("whole registers");
            for l in 0..LANES {
                sum[0][l] += yr[l] * c[l];
                sum[1][l] += yi[l] * c[l];
            }
        }
    }
    sums.map(|[r, i]| Complex32::new(r.iter().sum(), i.iter().sum()))
}

/// Codes added up for each step of the loops: 20 ms.
const TOGETHER: usize = 5;
const STEP_S: f64 = TOGETHER as f64 * PERIOD_S;
/// The carrier's loop is of the third order, so that a carrier that drifts leaves no error: a radio warming up moves it by
/// tens of hertz a second. Its noise bandwidth, and the shares of its three parts (Kaplan, Understanding GPS, 5.5).
const CARRIER_HZ: f64 = 8.0;
const NATURAL: f64 = CARRIER_HZ / 0.7845;
const SHARES: (f64, f64) = (1.1, 2.4);
/// The code's loop only has to take out what the carrier leaves it: little, once it is there. Its bandwidth in the first
/// seconds and later.
const CODE_HZ: (f64, f64) = (2.0, 0.25);
const CODE_SETTLES_S: f64 = 3.0;
/// Codes looked at to find the pilot's pattern and the exact carrier, and how far the best must stand out of the rest.
const CATCH: usize = 75;
const CATCH_FFT: usize = 256;
const CAUGHT: f32 = 20.0;
/// Steps after which it is looked whether a satellite is still there, and how steady its carrier has to be: 1 is a pure
/// one, 0 noise.
const LOOK: usize = 50;
const STEADY: f32 = 0.3;
const UNSTEADY: usize = 3;

/// How far the loops got with a satellite.
enum Stage {
    /// The pilot, code by code, and its power with the carrier a turn a code lower, as it is, and a turn higher.
    Catching(Vec<Complex32>, [f32; 3]),
    Following(Loops),
}

struct Loops {
    /// The place in the pilot's pattern of the next code.
    pattern: usize,
    /// The carrier and how fast it moves, Hz and Hz/s.
    carrier: f64,
    drift: f64,
    /// Sums of the pilot over a step: early, on time, late, and a whole sample early and late. How many codes are in them,
    /// and by how much the copies were off the code's start, samples.
    sums: [Complex32; 5],
    codes: usize,
    aside: f64,
    /// The pilot's size with one code, averaged.
    size: f32,
    /// Since the last look: steps, the carrier's steadiness, and the power on time and a sample to each side.
    steps: usize,
    steady: (f32, f32),
    sides: [f32; 3],
    unsteady: usize,
    seconds: f64,
}

/// One satellite being followed.
struct Channel {
    prn: u8,
    data: Copy,
    pilot: Copy,
    /// How much more of the pilot a late copy catches than an early one for each sample that the code is late.
    slope: f32,
    /// Where its next code starts, samples of the stream; the carrier there (turns) and its frequency.
    start: f64,
    turn: f64,
    hz: f64,
    stage: Stage,
    /// The power of the samples, averaged.
    noise: f32,
    symbols: usize,
    pages: Pages,
    /// Pages read since it was last asked.
    read: u32,
    clock: PageClock,
    cn0_db: f32,
}

/// Tells when a satellite's pages were sent. Those before the first that says so wait for it.
#[derive(Default)]
struct PageClock {
    /// A symbol, and Galileo's time at its start.
    known: Option<(usize, u32)>,
    waiting: Vec<(Read, f64)>,
}

/// Pages that may wait for the time: a minute's.
const WAITING: usize = 30;

impl PageClock {
    /// The pages that can be dated now: they began at a time of Galileo's and arrived at a sample of the stream.
    fn date(&mut self, read: Read, sample: f64) -> Vec<(u32, Read, f64)> {
        if let Some(t) = said(read.word) {
            self.known = Some((read.at, t));
        } else if self.known.is_some_and(|(at, _)| !(read.at - at).is_multiple_of(PAGE)) {
            // a piece of the stream got lost, and how long it was only the satellite can say
            (self.known, self.waiting) = (None, Vec::new());
        }
        self.waiting.push((read, sample));
        let Some((at, t)) = self.known else {
            let many = self.waiting.len().saturating_sub(WAITING);
            self.waiting.drain(..many);
            return Vec::new();
        };
        let when = |r: &Read| t as i64 + (r.at as i64 - at as i64) / PART as i64;
        self.waiting.drain(..).filter_map(|(r, sample)| Some((u32::try_from(when(&r)).ok()?, r, sample))).collect()
    }
}

/// What a channel needs besides its own state.
struct Tools {
    fft: Arc<dyn Fft<f32>>,
    planner: FftPlanner<f32>,
}

impl Channel {
    fn new(prn: u8, start: f64, hz: f64, planner: &mut FftPlanner<f32>) -> Channel {
        let [data, pilot] = gnss::e1_codes(prn as usize).map(|c| Copy::new(&c, planner));
        let at = |late: i32| pilot.late(0).iter().zip(pilot.late(late)).map(|(a, b)| a * b).sum::<f32>() / pilot.power;
        let slope = (at(EIGHTHS / 2 - 1) - at(EIGHTHS / 2 + 1)) * EIGHTHS as f32;
        Channel {
            prn, data, pilot, slope, start, turn: 0.0, hz,
            stage: Stage::Catching(Vec::with_capacity(CATCH), [0.0; 3]),
            noise: 0.0, symbols: 0, pages: Pages::default(), read: 0, clock: PageClock::default(), cn0_db: 0.0,
        }
    }

    /// Goes through the codes that are whole in `x`, whose first sample is number `first` of the stream. The pages read, with
    /// the sample they began at. None: the satellite is gone.
    fn follow(&mut self, x: &[Complex32], first: u64, tools: &Tools) -> Option<Vec<(u32, Read, f64)>> {
        let mut read = Vec::new();
        loop {
            let at = self.start - first as f64;
            let from = at.round();
            // before the stream: it was dropped meanwhile
            if from < 0.0 {
                return None;
            }
            let Some(part) = x.get(from as usize..from as usize + N) else { return Some(read) };
            let late = ((at - from) * EIGHTHS as f64).round() as i32;
            let half = EIGHTHS / 2;
            let pilot = [-half, 0, half, -EIGHTHS, EIGHTHS].map(|d| self.pilot.late(late + d));
            let copies = [pilot[0], pilot[1], pilot[2], pilot[3], pilot[4], self.data.late(late)];
            let [early, on, behind, before, after, data] = correlate(part, self.turn, self.hz / FS, copies);
            let power = part.iter().step_by(8).map(|v| v.norm_sqr()).sum::<f32>() / (N / 8) as f32;
            self.noise += (power - self.noise) * if self.noise == 0.0 { 1.0 } else { 0.01 };
            // the copy's own start, which the loop for the code corrects from
            let aside = from + late as f64 / EIGHTHS as f64 - at;
            // on to the next code; the turn is counted at whole samples
            self.start += N as f64 / (1.0 + self.hz / L1_HZ);
            let next = (self.start - first as f64).round();
            self.turn = (self.turn + self.hz / FS * (next - from)).fract();
            match &mut self.stage {
                Stage::Catching(codes, beside) => {
                    codes.push(on);
                    for (p, d) in beside.iter_mut().zip([-1.0, 0.0, 1.0]) {
                        *p += correlate(part, 0.0, (self.hz + d / PERIOD_S) / FS, [copies[1]])[0].norm_sqr();
                    }
                    if codes.len() == CATCH {
                        let (pattern, hz, turn) = catch(codes, *beside, tools)?;
                        self.hz += hz;
                        self.turn = (self.turn + turn).fract();
                        let size = codes.iter().zip((0..25).cycle().skip(pattern)).map(|(c, _)| c.norm_sqr()).sum::<f32>() / CATCH as f32;
                        let size = (size - self.noise * self.pilot.power).max(0.0).sqrt();
                        self.stage = Stage::Following(Loops {
                            pattern: (pattern + CATCH) % 25, carrier: self.hz, drift: 0.0,
                            sums: Default::default(), codes: 0, aside: 0.0, size,
                            steps: 0, steady: (0.0, 0.0), sides: [0.0; 3], unsteady: 0, seconds: 0.0,
                        });
                    }
                }
                Stage::Following(l) => {
                    let sign = if PATTERN[l.pattern] == 1 { -1.0 } else { 1.0 };
                    l.pattern = (l.pattern + 1) % 25;
                    for (s, v) in l.sums.iter_mut().zip([early, on, behind, before, after]) {
                        *s += v * sign;
                    }
                    l.aside += aside;
                    l.codes += 1;
                    // the pilot is sent upside down (Eq. 11); an LLR of a symbol, whose size is the pilot's
                    let spread = (self.noise * self.data.power / 2.0).max(1e-20);
                    let llr = -2.0 * data.re * l.size / spread;
                    if l.codes == TOGETHER {
                        let gone = l.step(&mut self.hz, &mut self.start, self.slope);
                        if gone {
                            return None;
                        }
                        // of the whole signal the pilot has a half of ten elevenths
                        let a = l.size / self.pilot.power;
                        self.cn0_db = 10.0 * ((2.2 * a * a) as f64 * FS / self.noise.max(1e-20) as f64).max(1.0).log10() as f32;
                    }
                    self.symbols += 1;
                    if let Some(r) = self.pages.push(llr) {
                        self.read += 1;
                        let sample = first as f64 + from - ((self.symbols - 1 - r.at) * N) as f64;
                        read.extend(self.clock.date(r, sample));
                    }
                }
            }
        }
    }
}

/// The place in the pattern of the first of these codes of the pilot, how far the carrier is off (Hz) and how far it has
/// turned after the last of them. `beside`: their power with the carrier a turn a code lower, as it is, and higher. None: no
/// pattern shows.
fn catch(codes: &[Complex32], beside: [f32; 3], tools: &Tools) -> Option<(usize, f64, f64)> {
    let mut best = (0f32, 0, 0);
    let mut total = 0f32;
    let mut spectrum = vec![Complex32::default(); CATCH_FFT];
    let turned = |pattern: usize, x: &mut Vec<Complex32>| {
        x.fill(Complex32::default());
        for (i, (x, c)) in x.iter_mut().zip(codes).enumerate() {
            *x = if PATTERN[(pattern + i) % 25] == 1 { -c } else { *c };
        }
        tools.fft.process(x);
    };
    for pattern in 0..25 {
        turned(pattern, &mut spectrum);
        for (k, v) in spectrum.iter().enumerate() {
            let p = v.norm_sqr();
            total += p;
            if p > best.0 {
                best = (p, pattern, k);
            }
        }
    }
    let (top, pattern, k) = best;
    if top < CAUGHT * total / (25 * CATCH_FFT) as f32 {
        return None;
    }
    turned(pattern, &mut spectrum);
    let size = |d: usize| spectrum[(k + d) % CATCH_FFT].norm();
    let (a, b, c) = (size(CATCH_FFT - 1), size(0), size(1));
    let between = (0.5 * (a - c) / (a - 2.0 * b + c)).clamp(-0.5, 0.5) as f64;
    // a carrier that is off by whole turns a code looks the same from code to code, but it catches less of each: which it is
    // shows in how much three carriers next to each other catch
    let caught = |off: f64| if off.abs() < 1e-6 { 1.0 } else { ((PI * off).sin() / (PI * off)).powi(2) };
    let like = |step: f64| {
        let made = [-1.0, 0.0, 1.0].map(|d| caught(step - d));
        made.iter().zip(beside).map(|(m, p)| m * p as f64).sum::<f64>() / made.iter().map(|m| m * m).sum::<f64>().sqrt()
    };
    let part = (k as f64 + between) / CATCH_FFT as f64;
    let step = [part - 1.0, part, part - 2.0, part + 1.0].into_iter().max_by(|a, b| like(*a).total_cmp(&like(*b))).expect("four of them");
    // the phase in the middle of them, where an error of the frequency counts least, and on to the end
    let middle = (CATCH - 1) as f64 / 2.0;
    let sum = codes.iter().enumerate().fold(Complex32::default(), |s, (i, c)| {
        let sign = if PATTERN[(pattern + i) % 25] == 1 { -1.0 } else { 1.0 };
        s + c * sign * Complex32::from_polar(1.0, (-2.0 * PI * step * (i as f64 - middle)) as f32)
    });
    Some((pattern, step / PERIOD_S, sum.arg() as f64 / (2.0 * PI) + step * (CATCH as f64 / 2.0)))
}

impl Loops {
    /// Moves the carrier and the code after a step's sums. True: the satellite is gone.
    fn step(&mut self, hz: &mut f64, start: &mut f64, slope: f32) -> bool {
        let [early, on, late, before, after] = self.sums;
        let off = on.im.atan2(on.re) as f64 / (2.0 * PI);
        self.drift += STEP_S * NATURAL.powi(3) * off;
        self.carrier += STEP_S * (self.drift + SHARES.0 * NATURAL.powi(2) * off);
        *hz = self.carrier + SHARES.1 * NATURAL * off;
        let count = TOGETHER as f32;
        let quick = if self.seconds < CODE_SETTLES_S { 0.1 } else { 0.02 };
        self.size = (self.size + (on.re / count - self.size) * quick).max(0.0);
        // the code is late: the late copy catches more. The copies stood off the code's place by `aside` on average
        let whole = (self.size * count * slope).max(1e-20);
        let behind = ((late.re - early.re) / whole).clamp(-0.5, 0.5) as f64 + self.aside / TOGETHER as f64;
        let width = if self.seconds < CODE_SETTLES_S { CODE_HZ.0 } else { CODE_HZ.1 };
        *start += 4.0 * width * STEP_S * behind;
        self.steady.0 += on.re * on.re - on.im * on.im;
        self.steady.1 += on.norm_sqr();
        for (s, v) in self.sides.iter_mut().zip([before, on, after]) {
            *s += v.re * v.re;
        }
        (self.sums, self.codes, self.aside) = (Default::default(), 0, 0.0);
        self.seconds += STEP_S;
        self.steps += 1;
        if self.steps < LOOK {
            return false;
        }
        let steady = self.steady.0 > STEADY * self.steady.1;
        self.unsteady = if steady { 0 } else { self.unsteady + 1 };
        // BOC's correlation has a smaller peak on each side, half a chip off, that the loop may sit on: the true one is then
        // to that side
        let [before, on, after] = self.sides;
        if before.max(after) > 1.2 * on {
            *start += if before > after { -1.0 } else { 1.0 };
        }
        (self.steps, self.steady, self.sides) = (0, (0.0, 0.0), [0.0; 3]);
        self.unsteady >= UNSTEADY
    }
}

// ---------- the listener ----------

/// The search goes over the satellites and this much of their carriers at a time.
const SLICE_HZ: f64 = 2e3;
/// How far a satellite's motion moves its carrier.
const MOTION_HZ: f64 = 4e3;
/// How much of the stream passes between two slices, seconds: in the first round, which finds the strong ones soon, and
/// after it or once `ENOUGH` are followed, when each slice is looked at thoroughly. The search takes longer than following
/// those found, and the stream can't wait: a slower computer has to keep up too.
const SLICE_EVERY_S: (f64, f64) = (0.1, 0.5);
const ENOUGH: usize = 4;
/// A strong satellite shows beside its true carrier too, weaker with each 250 Hz. And it shows this far to each side: its
/// two lobes are 2.046 MHz apart and `FS` is hardly more, so what a radio's filter lets through beyond the edge of one falls
/// on the other. So what was found is looked at again with what is there, as long as that is stronger, a few times at most.
const BESIDE_HZ: f64 = 400.0;
const IMAGE_HZ: f64 = FS - 2.046e6;
const CLIMB: usize = 6;
/// The most of them at once, when the stream comes in long pieces.
const MOST_SLICES: u64 = 8;
/// More satellites than this don't make it any surer.
const MOST: usize = 10;
const SATELLITES: u8 = 36;
/// Seconds after which satellites without a page are too weak to be read.
const WEAK_S: f64 = 40.0;
/// What is kept of the stream: the span of a search.
const HELD: usize = (GALILEO_SPAN_S * FS) as usize;

/// How it goes with the reception, while there is no verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reception {
    Searching,
    /// No satellite of Galileo was found.
    Nothing,
    /// They are there, but too weak to be read.
    Weak,
    Reading,
}

/// A satellite of Galileo that was followed.
#[derive(Clone, Debug, Serialize)]
pub struct Heard {
    pub prn: u8,
    /// Its strength when it was last followed, dB-Hz.
    pub cn0_db: f32,
    pub pages: u32,
    #[serde(flatten)]
    pub standing: Standing,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub verdict: Verdict,
    pub reception: Reception,
    pub satellites: Vec<Heard>,
    /// Tags that passed; blocks of the signed root key, those that came and all; whether its signature was checked.
    pub tags: u32,
    pub blocks: usize,
    pub blocks_all: usize,
    pub signed: bool,
    /// How far the satellites' time is ahead of the computer's, whole seconds.
    pub ahead_s: Option<i64>,
    pub seconds: f64,
}

/// Listens to L1 without a break and tells whether Galileo's satellites are the real ones.
pub struct Listener {
    resampler: Option<Resampler>,
    /// The stream from sample `first` on, at `FS`.
    x: Vec<Complex32>,
    first: u64,
    channels: Vec<Channel>,
    tools: Tools,
    /// The next slice of the search, whether every one was looked at, and the sample it is due at.
    slice: usize,
    round: bool,
    due: u64,
    /// Satellites that got lost, and their carriers: looked for first.
    lost: Vec<(u8, f64)>,
    heard: Vec<Heard>,
    osnma: Osnma,
}

impl Listener {
    /// For a stream at `fs`.
    pub fn new(fs: f64, trust: Trust) -> Listener {
        let mut planner = FftPlanner::new();
        Listener {
            resampler: ((fs - FS).abs() > 0.5).then(|| Resampler::new(fs, FS)),
            x: Vec::new(),
            first: 0,
            channels: Vec::new(),
            tools: Tools { fft: planner.plan_fft_forward(CATCH_FFT), planner },
            slice: 0,
            round: false,
            due: HELD as u64,
            lost: Vec::new(),
            heard: Vec::new(),
            osnma: Osnma::new(trust),
        }
    }

    /// The stream stopped for a moment: the satellites are looked for again, where they were.
    pub fn interrupted(&mut self) {
        self.lost.extend(self.channels.drain(..).map(|c| (c.prn, c.hz)));
    }

    pub fn seconds(&self) -> f64 {
        (self.first + self.x.len() as u64) as f64 / FS
    }

    /// Takes the next samples, L1 in their middle. `now_unix`: the clock's time at the last of them, if it says when they were
    /// received.
    pub fn push(&mut self, iq: &[Complex32], now_unix: Option<f64>) {
        // the radio's own spike in the middle; the codes have nothing there
        let dc = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
        match &mut self.resampler {
            None => self.x.extend(iq.iter().map(|v| v - dc)),
            Some(r) => {
                let flat: Vec<f32> = iq.iter().flat_map(|v| [v.re - dc.re, v.im - dc.im]).collect();
                let mut out = Vec::new();
                r.push(&flat, &mut out);
                self.x.extend(out.chunks_exact(2).map(|p| Complex32::new(p[0], p[1])));
            }
        }
        let end = self.first + self.x.len() as u64;
        let mut lost = Vec::new();
        let mut pages: Vec<(u8, u32, Read, f64)> = Vec::new();
        for c in &mut self.channels {
            match c.follow(&self.x, self.first, &self.tools) {
                Some(read) => pages.extend(read.into_iter().map(|(gst, r, sample)| (c.prn, gst, r, sample))),
                None => lost.push((c.prn, c.hz)),
            }
        }
        // what every satellite sent before what any sent after: they end within a tenth of a second of each other
        pages.sort_by_key(|p| p.1);
        for (prn, gst, read, sample) in pages {
            let heard = now_unix.map(|t| t - (end as f64 - sample) / FS);
            self.osnma.page(Page { prn, gst, word: read.word, osnma: read.osnma }, heard);
        }
        for c in &mut self.channels {
            if let Stage::Following(_) = c.stage {
                let read = std::mem::take(&mut c.read);
                match self.heard.iter_mut().find(|h| h.prn == c.prn) {
                    Some(h) => (h.cn0_db, h.pages) = (c.cn0_db, h.pages + read),
                    None => self.heard.push(Heard { prn: c.prn, cn0_db: c.cn0_db, pages: read, standing: self.osnma.standing(c.prn) }),
                }
            }
        }
        self.channels.retain(|c| lost.iter().all(|l| l.0 != c.prn));
        self.lost.extend(lost);
        self.search(end);
        let keep = self.x.len().saturating_sub(HELD);
        self.x.drain(..keep);
        self.first += keep as u64;
    }

    /// Looks at the slices of the search that are due, in the newest samples.
    fn search(&mut self, end: u64) {
        let from = match self.x.len().checked_sub(HELD) {
            Some(from) if end >= self.due && self.channels.len() < MOST => from,
            _ => return,
        };
        let calm = self.round || self.channels.len() >= ENOUGH;
        let every = ((if calm { SLICE_EVERY_S.1 } else { SLICE_EVERY_S.0 }) * FS) as u64;
        let slices = (end - self.due) / every + 1;
        self.due += slices * every;
        for _ in 0..slices.min(MOST_SLICES) {
            let again = self.lost.pop();
            let (prn, lo, hi) = again.map_or_else(|| self.next_slice(), |(prn, hz)| (prn, hz - BESIDE_HZ, hz + BESIDE_HZ));
            if let Some((s, start)) = self.find(from, prn, lo, hi, calm || again.is_some()) {
                let start = (self.first + from as u64) as f64 + start.max(0.0);
                self.channels.push(Channel::new(prn, start, s.offset_hz as f64, &mut self.tools.planner));
            }
        }
    }

    /// A satellite with its carrier from `lo` to `hi`, or where it really is if it only shows there.
    fn find(&mut self, from: usize, prn: u8, lo: f64, hi: f64, thorough: bool) -> Option<(gnss::Satellite, f64)> {
        let mut look = |lo, hi, thorough| gnss::galileo(&self.x[from..], prn, lo, hi, thorough, &mut self.tools.planner);
        let mut best = look(lo, hi, thorough)?;
        for _ in 0..CLIMB {
            let mut near = |aside: f64| {
                let hz = best.0.offset_hz as f64 + aside;
                look(hz - BESIDE_HZ, hz + BESIDE_HZ, true).filter(|s| s.0.cn0_db > best.0.cn0_db + 0.5)
            };
            match near(0.0).or_else(|| near(-IMAGE_HZ)).or_else(|| near(IMAGE_HZ)) {
                Some(s) => best = s,
                None => break,
            }
        }
        Some(best)
    }

    /// The next satellite that isn't followed yet, and where its carrier is looked for: from no offset outwards, to both
    /// sides in turns, every satellite at each.
    fn next_slice(&mut self) -> (u8, f64, f64) {
        let count = ((MOTION_HZ + REFERENCE_HZ) / SLICE_HZ) as usize * 2 * SATELLITES as usize;
        loop {
            let (ring, prn) = (self.slice / SATELLITES as usize, (self.slice % SATELLITES as usize) as u8 + 1);
            self.slice += 1;
            if self.slice == count {
                (self.slice, self.round) = (0, true);
            }
            if self.channels.iter().any(|c| c.prn == prn) {
                continue;
            }
            let far = (ring / 2) as f64 * SLICE_HZ;
            return if ring % 2 == 0 { (prn, far, far + SLICE_HZ) } else { (prn, -far - SLICE_HZ, -far) };
        }
    }

    pub fn report(&self) -> Report {
        let f = self.osnma.findings();
        let mut satellites = self.heard.clone();
        satellites.iter_mut().for_each(|h| h.standing = self.osnma.standing(h.prn));
        satellites.sort_by_key(|h| h.prn);
        let read = satellites.iter().any(|h| h.pages > 0);
        let reception = match () {
            _ if read => Reception::Reading,
            _ if !satellites.is_empty() && self.seconds() > WEAK_S => Reception::Weak,
            _ if satellites.is_empty() && self.round => Reception::Nothing,
            _ => Reception::Searching,
        };
        Report { verdict: f.verdict, reception, satellites, tags: f.tags, blocks: f.blocks.0, blocks_all: f.blocks.1, signed: f.signed, ahead_s: f.ahead_s, seconds: self.seconds() }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The 120 bits of a page's two parts with a right CRC. The bits for search and rescue are left at zero.
fn parts(word: u128, osnma: u64) -> [u128; 2] {
    let even = (word >> 16) << 6;
    let odd = 1 << 119 | (word & 0xFFFF) << 102 | (osnma as u128) << 62;
    [even, odd | (crc24q(covered(even, odd)) as u128) << 14]
}

/// The 250 symbols of a part.
fn symbols(part: u128) -> [u8; PART] {
    let mut out = [0; PART];
    out[..SYNC.len()].copy_from_slice(&SYNC);
    let mut register = 0u32;
    for i in 0..120 {
        register = register << 1 & 0x7F | bit(part, 119 - i) as u32;
        for (k, g) in [GX, GY].into_iter().enumerate() {
            let at = 2 * i + k;
            out[SYNC.len() + at % ROWS * COLUMNS + at / ROWS] = ((register & g).count_ones() & 1) as u8 ^ k as u8;
        }
    }
    out
}

/// A satellite on air: C/N0 (dB-Hz), how far its carrier is off at the start (its motion and the radio's clock) and how fast
/// that changes (Hz/s), and how long its signal is on its way.
#[derive(Clone, Copy, Debug)]
pub struct OnAir {
    pub prn: u8,
    pub cn0_db: f64,
    pub offset_hz: f64,
    pub drift_hz_s: f64,
    pub delay_s: f64,
}

/// What a test does to the word and the OSNMA of a page before it is sent, by satellite and time.
pub type Meddling = Box<dyn FnMut(u8, u32, &mut u128, &mut u64) + Send>;

struct Sender {
    air: OnAir,
    codes: [Vec<u8>; 2],
    /// Chips since the start, the turn of the carrier, and the second whose symbols are at hand.
    chips: f64,
    turn: f64,
    second: u32,
    symbols: [u8; PART],
    subframe: (u32, [[u128; 2]; 15]),
}

/// Galileo's satellites as a radio hears them on L1, with the messages of a made-up operator.
pub struct Transmitter {
    operator: Operator,
    senders: Vec<Sender>,
    gst: u32,
    fs: f64,
    over: usize,
    filter: Option<ComplexDecimator>,
    samples: u64,
    noise: Lcg,
    pub meddle: Option<Meddling>,
}

impl Transmitter {
    /// From `gst` on at `fs`, L1 in the middle. `over`: how many times finer the edges of the codes are drawn, before a filter
    /// takes off what lies beyond the band as a radio's own does. At 1 they fall on the samples as they come.
    pub fn new(operator: Operator, air: &[OnAir], gst: u32, fs: f64, over: usize, seed: u64) -> Transmitter {
        let sender = |a: &OnAir| Sender {
            air: *a,
            codes: gnss::e1_codes(a.prn as usize),
            chips: -a.delay_s * 1.023e6,
            turn: a.delay_s * 1e3 % 1.0,
            second: u32::MAX,
            symbols: [0; PART],
            subframe: (u32::MAX, [[0; 2]; 15]),
        };
        let filter = (over > 1).then(|| ComplexDecimator::new(lowpass(24 * over + 1, 0.47 * fs, fs * over as f64), over));
        Transmitter { operator, senders: air.iter().map(sender).collect(), gst, fs, over, filter, samples: 0, noise: Lcg(seed), meddle: None }
    }

    /// The next `count` samples, in noise of unit power.
    pub fn next(&mut self, count: usize) -> Vec<Complex32> {
        let fine = self.fs * self.over as f64;
        let mut clean = vec![Complex32::default(); count * self.over];
        for s in &mut self.senders {
            // an eleventh of the power is on a wave of six times the rate, upside down in the pilot (Eq. 11)
            let (slow, fast) = ((5f32 / 11.0).sqrt(), (0.5f32 / 11.0).sqrt());
            let size = (10f64.powf(s.air.cn0_db / 10.0) / fine * self.over as f64).sqrt() as f32;
            let from = self.samples as f64 / self.fs;
            let hz = |t: f64| s.air.offset_hz + s.air.drift_hz_s * t;
            for (piece, out) in clean.chunks_mut(256).enumerate() {
                let hz = hz(from + (piece * 256) as f64 / fine);
                let (rate, step) = (1.023e6 * (1.0 + hz / L1_HZ) / fine, hz / fine);
                let mut w = Complex32::from_polar(size, (2.0 * PI * s.turn) as f32);
                let by = Complex32::from_polar(1.0, (2.0 * PI * step) as f32);
                for v in out.iter_mut() {
                    // the time before the start only to begin with
                    let chips = s.chips + SECONDS_BEFORE as f64 * 1.023e6;
                    s.chips += rate;
                    let chip = chips as u64;
                    let (code, second) = (chip / E1_CHIPS as u64, (chip / 1_023_000) as u32);
                    if s.second != second {
                        s.second = second;
                        let t = self.gst + second - SECONDS_BEFORE;
                        let page = (t - 1) % SUBFRAME_S;
                        let subframe = t - 1 - page;
                        if s.subframe.0 != subframe {
                            let mut sent = self.operator.subframe(s.air.prn, subframe);
                            for (i, (word, osnma)) in sent.iter_mut().enumerate() {
                                if let Some(m) = &mut self.meddle {
                                    m(s.air.prn, subframe + 1 + 2 * i as u32, word, osnma);
                                }
                            }
                            s.subframe = (subframe, sent.map(|(w, o)| parts(w, o)));
                        }
                        s.symbols = symbols(s.subframe.1[(page / 2) as usize][(page % 2) as usize]);
                    }
                    let (at, within) = ((chip % E1_CHIPS as u64) as usize, chips.fract());
                    let wave = if within < 0.5 { slow } else { -slow };
                    let quick = if (within * 12.0) as usize % 2 == 0 { fast } else { -fast };
                    let level = |b: u8| 1.0 - 2.0 * b as f32;
                    let data = level(s.codes[0][at] ^ s.symbols[(code % PART as u64) as usize]);
                    let pilot = level(s.codes[1][at] ^ PATTERN[(code % 25) as usize]);
                    *v += w * (data * (wave + quick) - pilot * (wave - quick));
                    w *= by;
                }
                s.turn = (s.turn + step * out.len() as f64).fract();
            }
        }
        self.samples += count as u64;
        let mut x = match &mut self.filter {
            Some(f) => {
                let mut y = Vec::with_capacity(count + 1);
                f.process(&clean, &mut y);
                y
            }
            None => clean,
        };
        x.iter_mut().for_each(|v| *v += gauss(&mut self.noise));
        x
    }
}

/// Whole seconds that the count of chips is kept ahead of the start, so that it stays above zero.
const SECONDS_BEFORE: u32 = 2;

/// Complex noise of unit power.
fn gauss(rng: &mut Lcg) -> Complex32 {
    let size = (-(rng.next() + 0.5).max(1e-7).ln()).sqrt();
    let (s, c) = (2.0 * std::f32::consts::PI * rng.next()).sin_cos();
    Complex32::new(size * c, size * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u32 = 1400 * 604_800 + 2 * 86_400 + 3600 * 5 + 1200;

    fn bits(s: &str) -> Vec<u8> {
        s.bytes().filter(|b| *b != b' ').map(|b| b - b'0').collect()
    }

    #[test]
    fn a_part_is_coded_as_the_specification_shows() {
        // annex D.2: a part, and its symbols behind the pattern
        let given = bits(
            "11111111 11110000 11001100 10101010 00000000 00001111 00110011 01010101 11100011 11101100 11011111 10001010 00011100 00010011 01000000",
        );
        let sent = bits(
            "10100000 01011111 10001100 11110000 01011110 10100000 00011001 11100011 10101000 01010000 01001111 01010111 01111000 10000110 11111010 11100111 \
             10011000 00011111 11100010 00001001 11110110 00001001 11000111 01100000 10010111 01001000 11000110 11011001 00000111 00111010",
        );
        let given = given.iter().fold(0u128, |a, &b| a << 1 | b as u128);
        let out = symbols(given);
        assert_eq!((&out[..10], &out[10..]), (&SYNC[..], &sent[..]));
        // and back, with a tenth of the symbols lost
        let llrs: Vec<f32> = sent.iter().enumerate().map(|(i, &b)| if i % 10 == 3 { 0.0 } else { 2.0 - 4.0 * b as f32 }).collect();
        assert_eq!(part(&llrs), given);
    }

    #[test]
    fn pages_say_when_they_were_sent() {
        // two of the Receiver Guidelines' vectors (A.6.3): words 5 and 0, sent from second 345655 and 345657 of week 1248
        let word = |even: &str, odd: &str| page(u128::from_str_radix(even, 16).unwrap(), u128::from_str_radix(odd, 16).unwrap()).expect("a right CRC").0;
        let five = word("0554A02C22607F7FC009C0A8C6EA80", "AAAAB3FEAB6E0EEAAAAA754D4B0100");
        let none = word("009555555555555555555555538140", "918E47D7C2DBFAAAAAAA4A4B4DCAC0");
        assert_eq!([five, none].map(|w| said(w).map(|t| (t / 604_800, t % 604_800))), [Some((1248, 345_655)), Some((1248, 345_657))]);
        // a wrong bit is seen, wherever it is
        assert_eq!(page(0x0554A02C22607F7FC009C0A8C6EA80, 0xAAAAB3FEAB6E0EEAAAAA754D4B0100 ^ 1 << 70), None);
    }

    #[test]
    fn a_satellite_is_caught_on_its_own_carrier() {
        // a strong one, looked for beside it, where it shows as well
        let mut planner = FftPlanner::new();
        for (k, aside) in [0.0, 90.0, 140.0, -130.0, 170.0, -160.0].into_iter().enumerate() {
            let sat = air(11 + k as u8, 40.0, 1_000.0 * k as f64 - 2_600.0);
            let mut t = Transmitter::new(Operator::new("test", &[sat.prn], START), &[sat], START, FS, 1, k as u64);
            let x = t.next((0.7 * FS) as usize);
            let (_, start) = gnss::galileo(&x, sat.prn, sat.offset_hz - 125.0, sat.offset_hz + 125.0, true, &mut planner).expect("heard");
            let tools = Tools { fft: planner.plan_fft_forward(CATCH_FFT), planner: FftPlanner::new() };
            let mut c = Channel::new(sat.prn, start, sat.offset_hz + aside, &mut planner);
            assert!(c.follow(&x, 0, &tools).is_some(), "{aside}");
            assert!(matches!(c.stage, Stage::Following(_)) && (c.hz - sat.offset_hz).abs() < 4.0, "{aside}: {} for {}", c.hz, sat.offset_hz);
        }
    }

    fn air(prn: u8, cn0_db: f64, offset_hz: f64) -> OnAir {
        OnAir { prn, cn0_db, offset_hz, drift_hz_s: 0.0, delay_s: 0.07 + prn as f64 * 4.7e-4 }
    }

    fn listen(l: &mut Listener, t: &mut Transmitter, seconds: f64) {
        // as large as an RTL-SDR's transfers
        let block = 65_536;
        for _ in 0..(seconds * t.fs / block as f64) as usize {
            let x = t.next(block);
            l.push(&x, None);
        }
    }

    #[test]
    fn follows_carriers_that_move_through_a_real_band() {
        // the edges of the codes drawn finely, a radio 3 ppm off that warms up by 1 ppm a minute, satellites that turn
        let mut sats = [air(4, 45.0, -4_700.0 + 2_900.0), air(19, 38.0, -4_700.0 - 3_300.0), air(27, 34.0, -4_700.0 + 400.0)];
        for (s, turn) in sats.iter_mut().zip([-0.6, 0.4, -0.1]) {
            s.drift_hz_s = 26.0 + turn;
        }
        let operator = Operator::new("test", &sats.map(|s| s.prn), START);
        let trust = operator.trust();
        let mut t = Transmitter::new(operator, &sats, START, FS, 4, 1);
        let mut l = Listener::new(FS, trust);
        // what is searched for is not what is tested here
        l.lost = sats.iter().map(|s| (s.prn, s.offset_hz + 60.0)).collect();
        listen(&mut l, &mut t, 20.0);
        let r = l.report();
        assert_eq!(r.satellites.len(), 3, "{r:?}");
        for (h, s) in r.satellites.iter().zip(&sats) {
            assert!((h.cn0_db as f64 - s.cn0_db).abs() < 1.5, "{h:?} {s:?}");
            // 20 s hold nine pages, the first of them lost to the start
            assert!(h.pages >= if s.cn0_db > 35.0 { 8 } else { 6 }, "{h:?}");
        }
    }

    #[test]
    fn noise_and_gps_give_no_satellite() {
        let gps = [gnss::OnAir { system: gnss::System::Gps, prn: 7, cn0_db: 48.0, offset_hz: 900.0, phase: 100.0 }];
        for (on_air, seed) in [(&[][..], 5), (&gps[..], 6)] {
            let x = gnss::synth(gnss::Band::L1, on_air, FS, 0.0, 6.0, seed);
            let mut l = Listener::new(FS, Trust::galileo());
            x.chunks(65_536).for_each(|b| l.push(b, None));
            assert!(l.report().satellites.is_empty(), "{:?}", l.report());
        }
    }

    #[test]
    fn finds_the_satellites_by_itself() {
        // of the last one the image shows first, 2 kHz below
        let sats = [air(8, 44.0, 700.0), air(33, 42.0, -3_300.0), air(7, 45.0, 2_300.0)];
        let mut t = Transmitter::new(Operator::new("test", &[7, 8, 33], START), &sats, START, FS, 1, 3);
        let mut l = Listener::new(FS, Trust::galileo());
        listen(&mut l, &mut t, 19.0);
        let r = l.report();
        assert_eq!(r.satellites.iter().map(|s| s.prn).collect::<Vec<_>>(), [7, 8, 33], "{r:?}");
        assert!(r.satellites.iter().all(|s| s.pages > 0 && s.cn0_db > 39.0), "{r:?}");
        // a piece of the stream gets lost: they are found again where they were
        let read: Vec<u32> = r.satellites.iter().map(|s| s.pages).collect();
        l.interrupted();
        t.next(100_000);
        listen(&mut l, &mut t, 9.0);
        let r = l.report();
        assert_eq!(r.satellites.len(), 3, "{r:?}");
        assert!(r.satellites.iter().zip(&read).all(|(s, before)| s.pages >= before + 2), "{r:?} after {read:?}");
    }

    #[test]
    fn the_sky_is_told_to_be_real_from_the_signal_alone() {
        let sats = [air(5, 44.0, 1_900.0), air(11, 40.0, -2_600.0), air(24, 37.0, 300.0)];
        // a subframe with the data, one with the tags and one with their key
        let start = START + 26;
        let operator = Operator::new("test", &sats.map(|s| s.prn), start);
        let trust = operator.trust();
        // a radio at another rate, with no whole number of samples to ours
        let fs = 2.4e6;
        let mut t = Transmitter::new(operator, &sats, start, fs, 1, 2);
        let mut l = Listener::new(fs, trust);
        l.lost = sats.iter().map(|s| (s.prn, s.offset_hz - 80.0)).collect();
        listen(&mut l, &mut t, 1.0);
        l.due = u64::MAX;
        listen(&mut l, &mut t, 96.0);
        let r = l.report();
        assert_eq!((r.verdict, r.signed), (Verdict::Authentic, true), "{r:?}");
        assert!(r.satellites.iter().all(|h| h.standing.confirmed), "{r:?}");
    }
}
