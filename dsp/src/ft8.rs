//! FT8: what radio amateurs send most on short waves, a call sign and a few words in 12.6 seconds, up to twenty and more
//! at once in 3 kHz, and still read far below what an ear can hear. And FT4, the same in 5 seconds for contests. After
//! Franke, Somerville and Taylor, "The FT4 and FT8 Communication Protocols" (QEX, July 2020).
//!
//! FT8 has eight tones 6.25 Hz apart, 79 of them 160 ms each: three times the same seven (a Costas array) and between them
//! 58 that carry three bits each. FT4 has four tones 20.8 Hz apart, 105 of them 48 ms each: four arrays of four, between
//! them 87 that carry two bits each, and at either end one that only lets the transmitter come up and go down. The messages
//! and the code are the same.
//!
//! The way in: the strength of all tones at all times; the places where those of the Costas arrays are stronger than their
//! neighbours; around each a narrow stream of its own, in which time and frequency are found exactly; how sure each bit is,
//! from one symbol alone and from two and three together, as their phases go on; and the code. What was read is made again
//! and subtracted, and then what it covered is looked for.
//!
//! JS8 is the same with another code and other messages, and at four speeds (`js8.rs`).
//!
//! The programs of amateurs go by the clock, as everybody starts at a quarter of a minute. Here a start is looked for at any
//! time, so neither the computer's clock nor a recording's has to be right.

use std::f64::consts::TAU;
use std::sync::{Arc, LazyLock};

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};

use crate::ft8_fec::{self as fec, Code, MESSAGE, WORD};
use crate::ft8_message::{self as message, Calls, Message};
use crate::narrow::Narrow;

/// What one mode has different from the other.
pub struct Mode {
    pub name: &'static str,
    /// Where they meet: the frequency a radio for one sideband is set to, and the signals are up to 3 kHz above it. Most
    /// of them are in the table of WSJT-X.
    pub dials_hz: &'static [f64],
    pub(crate) tones: usize,
    pub(crate) tone_hz: f64,
    pub(crate) symbol_s: f64,
    pub(crate) symbols: usize,
    /// The Costas arrays, and the symbols they begin with.
    pub(crate) arrays: &'static [(usize, &'static [u8])],
    /// Where the symbols are that carry the message, so many at each place.
    pub(crate) blocks: &'static [usize],
    /// Bits a symbol, and the tone of each.
    pub(crate) bits: usize,
    pub(crate) gray: &'static [u8],
    /// The Gaussian that the frequency follows, in how many times narrower than a symbol it is.
    pub(crate) bt: f64,
    /// How long the strength goes up and down at the ends, in symbols.
    pub(crate) ramp: f64,
    /// So many symbols together say how sure a bit is.
    pub(crate) together: [usize; 3],
    /// The code of its words, and what a message says.
    pub(crate) code: &'static LazyLock<Code>,
    pub(crate) read: fn(&[u8], &mut Calls) -> Option<Message>,
    /// What the message is mixed with, so that a call to everybody isn't a row of zeros.
    pub(crate) mixed: Option<&'static [u8; MESSAGE]>,
    /// The rate its stream has at least, a whole number of samples a symbol.
    pub(crate) rate: usize,
    /// How long a piece is that is looked through at a time, with all of the signals that begin in it.
    pub(crate) piece_s: f64,
    /// Transmissions begin so often.
    pub(crate) slot_s: f64,
    /// Of the symbols of the arrays, so many have to be the strongest.
    pub(crate) arrays_heard: usize,
    /// A word found by trying the nearest ones has to have this much of the power on its tones: a real one at the limit of
    /// what can be read has 0.34 in FT8 and 0.5 in FT4, one made of noise up to 0.45 in FT4.
    pub(crate) least: f32,
}

pub static FT8: Mode = Mode {
    name: "ft8",
    dials_hz: &[
        1.84e6, 3.573e6, 5.357e6, 7.074e6, 10.136e6, 14.074e6, 18.1e6, 21.074e6, 24.915e6, 28.074e6, 50.313e6, 50.323e6, 70.154e6, 144.174e6,
        432.174e6, 1296.174e6,
    ],
    tones: 8,
    tone_hz: 6.25,
    symbol_s: 0.16,
    symbols: 79,
    arrays: &[(0, &[3, 1, 4, 0, 6, 5, 2]), (36, &[3, 1, 4, 0, 6, 5, 2]), (72, &[3, 1, 4, 0, 6, 5, 2])],
    blocks: &[7, 43],
    bits: 3,
    gray: &[0, 1, 3, 2, 5, 6, 4, 7],
    bt: 2.0,
    ramp: 0.125,
    together: [1, 2, 3],
    code: &fec::FT8,
    read: read_ft8,
    mixed: None,
    rate: 6400,
    piece_s: 25.6,
    slot_s: 15.0,
    arrays_heard: 8,
    least: 0.3,
};

pub static FT4: Mode = Mode {
    name: "ft4",
    dials_hz: &[3.575e6, 7.0475e6, 10.14e6, 14.08e6, 18.104e6, 21.14e6, 24.919e6, 28.18e6, 50.318e6, 144.17e6],
    tones: 4,
    tone_hz: 12_000.0 / 576.0,
    symbol_s: 0.048,
    symbols: 105,
    arrays: &[(1, &[0, 1, 3, 2]), (34, &[1, 0, 2, 3]), (67, &[2, 3, 1, 0]), (100, &[3, 2, 0, 1])],
    blocks: &[5, 38, 71],
    bits: 2,
    gray: &[0, 1, 3, 2],
    bt: 1.0,
    ramp: 1.0,
    together: [1, 2, 4],
    code: &fec::FT8,
    read: read_ft8,
    mixed: Some(&[
        0, 1, 0, 0, 1, 0, 1, 0, 0, 1, 0, 1, 1, 1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 1, 1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 0, 0, 1, 1, 1, 1,
        0, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 1, 1, 1, 0, 0, 0, 1, 0, 1,
    ]),
    rate: 6000,
    piece_s: 12.0,
    slot_s: 7.5,
    arrays_heard: 8,
    least: 0.47,
};

fn read_ft8(bits: &[u8], calls: &mut Calls) -> Option<Message> {
    message::read(bits.try_into().ok()?, calls)
}

/// The symbols of the message in one block.
const BLOCK: usize = 29;

/// The middle of the channel above the dial.
const MIDDLE_HZ: f64 = 1500.0;
/// Signals are this far above the dial, their lowest tone.
const FROM_HZ: f64 = 100.0;
const TO_HZ: f64 = 3100.0;

/// The stream of a signal alone has so many samples a symbol.
const OWN_SYMBOL: usize = 32;

/// Before the first start in a piece.
const BEFORE_S: f64 = 1.0;
/// The tones of the arrays have to be so many times stronger than the others.
const STANDS_OUT: f32 = 2.0;
const CANDIDATES: usize = 120;
const PASSES: usize = 3;

pub struct Decode {
    /// When it began, seconds of the stream.
    pub at_s: f64,
    pub mode: &'static Mode,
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
    pub mode: &'static Mode,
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
    pub fn new(mode: &'static Mode, fs: f64, center_hz: f64, dial_hz: f64) -> Self {
        let rate = if dial_hz < 60e6 { mode.rate } else { 2 * mode.rate };
        let plan = &mut FftPlanner::new();
        let piece = (mode.piece_s * rate as f64).round() as usize;
        let symbol = (mode.symbol_s * rate as f64).round() as usize;
        Self {
            mode,
            dial_hz,
            narrow: Narrow::new(fs, dial_hz + MIDDLE_HZ - center_hz, rate, BEFORE_S),
            rate,
            reach_hz: (30e-6 * dial_hz).min(0.45 * rate as f64 - (TO_HZ - MIDDLE_HZ) - mode.tones as f64 * mode.tone_hz),
            next: 0,
            slot: None,
            job: None,
            whole: plan.plan_fft_forward(piece),
            tones: plan.plan_fft_forward(2 * symbol),
            own: plan.plan_fft_inverse(piece / (symbol / OWN_SYMBOL)),
        }
    }

    /// Whether all of it is in a stream of `fs` around `center_hz`.
    pub fn fits(fs: f64, center_hz: f64, dial_hz: f64) -> bool {
        let off = dial_hz + MIDDLE_HZ - center_hz;
        off.abs() + 1600.0 < 0.46 * fs
    }

    /// All that are in a stream.
    pub fn all(mode: &'static Mode, fs: f64, center_hz: f64) -> Vec<Self> {
        mode.dials_hz.iter().filter(|&&d| Self::fits(fs, center_hz, d)).map(|&d| Self::new(mode, fs, center_hz, d)).collect()
    }

    /// New samples, then work on those that are there; `steps` limits it, so that it doesn't hold up what comes in.
    pub fn push(&mut self, iq: &[Complex32], steps: usize, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.push(iq);
        self.work(steps, calls, out);
    }

    /// What is left at the end of a recording.
    pub fn finish(&mut self, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.silence(self.mode.slot_s);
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
        // starts are looked for in a third of a slot at a time
        let turn = (self.mode.slot_s / 3.0 * rate) as u64;
        let end = match self.slot {
            // signals start in the middle of a turn
            Some(slot) => {
                let first = self.narrow.sample(slot) as u64 + turn / 2;
                let least = self.next + turn * 3 / 5;
                first + least.saturating_sub(first).div_ceil(turn) * turn
            }
            None => self.next + turn,
        };
        if self.narrow.all() < end + ((self.mode.symbols as f64 * self.mode.symbol_s + 0.2) * rate) as u64 {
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
        ((hz - MIDDLE_HZ) / (self.mode.tone_hz / 2.0)).round() as i32
    }

    /// Where signals may be in the piece, the likeliest at the end.
    fn look(&self, job: &mut Job) {
        job.pass += 1;
        job.found = 0;
        let mode = self.mode;
        let mut x = self.narrow.piece(job.from, self.whole.len());
        let symbol = self.tones.len() / 2;
        let step = symbol / 4;
        let (low, high) = (self.bin(FROM_HZ - self.reach_hz), self.bin(TO_HZ + self.reach_hz));
        let width = (high - low + 16) as usize;
        let last = job.starts.1 + mode.symbols * symbol;
        let times = (last - job.starts.0) / step;
        // the strength of each half tone, and of all the tones from it on
        let mut power = vec![0f32; times * width];
        let mut every = vec![0f32; times * width];
        let mut z = vec![Complex32::default(); 2 * symbol];
        for (k, (p, e)) in power.chunks_exact_mut(width).zip(every.chunks_exact_mut(width)).enumerate() {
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
                e[i] = (0..mode.tones).map(|t| p[i + 2 * t]).sum();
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
                for (a, array) in mode.arrays {
                    for (k, &c) in array.iter().enumerate() {
                        let at = (t + 4 * (a + k)) * width + f;
                        right += power[at + 2 * c as usize];
                        all += every[at];
                    }
                }
                *s = (mode.tones - 1) as f32 * right / (all - right).max(f32::MIN_POSITIVE);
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
        let (piece_s, tone_hz) = (self.mode.piece_s, self.mode.tone_hz);
        let middle = (hz * piece_s).round();
        let mut z = vec![Complex32::default(); self.own.len()];
        // all of its tones, and an edge that falls softly
        let half = self.mode.tones as f64 / 2.0 + 1.0;
        let (flat, end) = ((half * tone_hz * piece_s) as i64, ((half + 3.0) * tone_hz * piece_s) as i64);
        for k in -end..=end {
            let fall = ((k.abs() - flat).max(0) as f32 / (end - flat) as f32 * std::f32::consts::PI).cos() * 0.5 + 0.5;
            z[k.rem_euclid(self.own.len() as i64) as usize] = job.spectrum[(middle as i64 + k).rem_euclid(n) as usize] * (fall / n as f32);
        }
        self.own.process(&mut z);
        (z, middle / piece_s)
    }

    fn read(&mut self, job: &mut Job, c: Candidate, calls: &mut Calls) -> Option<Decode> {
        let mode = self.mode;
        let hz = c.bin as f64 * mode.tone_hz / 2.0;
        // the lowest tone is so far below the middle of them all
        let below = (mode.tones - 1) as f64 / 2.0 * mode.tone_hz;
        let (z, middle) = self.own_stream(job, hz + below);
        let per = self.tones.len() / 2 / OWN_SYMBOL;
        let coarse = (c.at / per) as i32;
        // exactly when and where
        let mut best = (0.0, 0, 0.0);
        let turns = |off: f64| -> Vec<[Complex32; OWN_SYMBOL]> {
            let step = mode.symbol_s / OWN_SYMBOL as f64;
            (0..mode.tones).map(|t| std::array::from_fn(|n| Complex64::from_polar(1.0, -TAU * (off + t as f64 * mode.tone_hz) * n as f64 * step)).map(|v: Complex64| Complex32::new(v.re as f32, v.im as f32))).collect()
        };
        // how far the phase of a symbol is when it begins at `off`
        let on = |off: f64, k: usize| {
            let v = Complex64::from_polar(1.0, -TAU * off * k as f64 * mode.symbol_s);
            Complex32::new(v.re as f32, v.im as f32)
        };
        for step in -8..=8 {
            let off = hz - middle + 0.04 * mode.tone_hz * step as f64;
            let turn = turns(off);
            for at in coarse - 8..=coarse + 8 {
                // the phase goes on within an array, so its symbols add up before their strength is taken
                let sum: f32 = mode
                    .arrays
                    .iter()
                    .map(|(a, array)| {
                        let all: Complex32 = array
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
        let heard: Vec<Heard> = (0..mode.symbols)
            .map(|k| std::array::from_fn(|t| turn.get(t).map_or(Complex32::default(), |turn| tone(&z, at + (k * OWN_SYMBOL) as i32, turn) * on(off, k))))
            .collect();
        let strongest = |s: &Heard| (0..mode.tones).max_by(|&a: &usize, &b: &usize| s[a].norm_sqr().total_cmp(&s[b].norm_sqr())).unwrap() as u8;
        let arrays = mode.arrays.iter().flat_map(|(a, array)| array.iter().enumerate().map(move |(k, &t)| (a + k, t))).filter(|&(k, t)| strongest(&heard[k]) == t).count();
        if arrays < mode.arrays_heard {
            return None;
        }
        let sure = mode.together.map(|n| bits(mode, &heard, n));
        // how much of all there is, is on the tones of a word
        let share = |bits: &[u8]| {
            let (on, all) = heard.iter().zip(symbols(mode, bits)).fold((0.0, 0.0), |(on, all), (s, t)| (on + s[t as usize].norm_sqr(), all + s.iter().map(|v| v.norm_sqr()).sum::<f32>()));
            on / all
        };
        let near = || sure.iter().find_map(|s| mode.code.decode_hard(s, NEAR)).filter(|bits| share(bits) > mode.least);
        let bits = sure.iter().find_map(|s| mode.code.decode(s)).or_else(near)?;
        let tones = symbols(mode, &bits);
        let start = at as f64 * per as f64;
        // over half a second
        self.narrow.subtract(job.from as f64 + start, &wave(mode, &tones, middle + off, self.rate as f64), self.rate / 4);
        if job.seen.contains(&bits) {
            return None;
        }
        let message = (mode.read)(&mixed(mode, &bits), calls);
        job.seen.push(bits);
        let message = message?;
        let hz = middle + off;
        // its power, and that of the noise in one hertz
        let power = heard.iter().zip(&tones).map(|(s, &t)| s[t as usize].norm_sqr()).sum::<f32>() / mode.symbols as f32 / (OWN_SYMBOL * OWN_SYMBOL) as f32;
        let place = ((c.bin - self.bin(FROM_HZ - self.reach_hz)) as usize / 8).min(job.floor.len() - 1);
        let noise = (job.floor[place] / (mode.symbol_s * self.rate as f64) as f32 / self.rate as f32).max(f32::MIN_POSITIVE);
        let db = 10.0 * ((power / noise - mode.tone_hz as f32).max(1.0) / 2500.0).log10();
        let at_s = self.narrow.seconds(job.from as f64 + start);
        let since = self.slot.map_or(0.0, |s| (at_s - s + mode.slot_s / 2.0).rem_euclid(mode.slot_s) - mode.slot_s / 2.0);
        // most start together; one whose clock is wrong moves it a little
        self.slot = Some(self.slot.map_or(at_s, |s| s + since.clamp(-0.1, 0.1)).rem_euclid(mode.slot_s));
        Some(Decode { at_s, mode, dial_hz: self.dial_hz, audio_hz: hz + MIDDLE_HZ, db, message })
    }
}

/// How much of each tone there is in a symbol; FT4 has only the first four.
type Heard = [Complex32; 8];

/// How much of what was heard may speak against a word that was found by trying the nearest ones.
const NEAR: f32 = 0.12;

/// A symbol from `at` on against one of the tones.
fn tone(z: &[Complex32], at: i32, turn: &[Complex32; OWN_SYMBOL]) -> Complex32 {
    let Some(x) = usize::try_from(at).ok().and_then(|a| z.get(a..a + OWN_SYMBOL)) else { return Complex32::default() };
    x.iter().zip(turn).map(|(a, b)| a * b).sum()
}

/// How sure each bit is, from `n` symbols at a time: the strongest of all they could be with a 0 there against the
/// strongest with a 1.
fn bits(mode: &Mode, heard: &[Heard], n: usize) -> [f32; WORD] {
    let each = mode.bits;
    let mut soft = [0f32; WORD];
    for (b, block) in mode.blocks.iter().enumerate() {
        for first in (0..BLOCK).step_by(n) {
            // the last ones reach back, for symbols that were done already
            let at = first.min(BLOCK - n);
            let mut best = [[0f32; 2]; 9];
            for all in 0..1usize << (each * n) {
                let sum: Complex32 = (0..n).map(|k| heard[block + at + k][mode.gray[all >> (each * (n - 1 - k)) & ((1 << each) - 1)] as usize]).sum();
                let strength = sum.norm_sqr();
                for (i, best) in best[..each * n].iter_mut().enumerate() {
                    let v = &mut best[all >> (each * n - 1 - i) & 1];
                    *v = v.max(strength);
                }
            }
            for i in each * (first - at)..each * n {
                soft[each * (b * BLOCK + at) + i] = best[i][0].sqrt() - best[i][1].sqrt();
            }
        }
    }
    let rms = (soft.iter().map(|s| s * s).sum::<f32>() / WORD as f32).sqrt().max(f32::MIN_POSITIVE);
    soft.map(|s| s * 2.83 / rms)
}

/// The message as it is mixed for sending, and back.
fn mixed(mode: &Mode, message: &[u8]) -> Vec<u8> {
    message.iter().enumerate().map(|(i, b)| b ^ mode.mixed.map_or(0, |m| m[i])).collect()
}

/// The symbols of a message.
pub fn tones(mode: &Mode, message: &[u8]) -> Vec<u8> {
    symbols(mode, &mixed(mode, message))
}

/// The symbols of a message that is mixed already.
fn symbols(mode: &Mode, message: &[u8]) -> Vec<u8> {
    let word = mode.code.encode(message);
    let mut t = vec![0; mode.symbols];
    for (a, array) in mode.arrays {
        t[*a..a + array.len()].copy_from_slice(array);
    }
    for (k, b) in word.chunks_exact(mode.bits).enumerate() {
        t[mode.blocks[k / BLOCK] + k % BLOCK] = mode.gray[b.iter().fold(0, |v, &b| v << 1 | b as usize)];
    }
    t
}

fn erf(x: f64) -> f64 {
    // Abramowitz and Stegun 7.1.26
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let y = 1.0 - t * (0.254_829_592 + t * (-0.284_496_736 + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429)))) * (-x * x).exp();
    y * x.signum()
}

/// A transmission of strength 1, its lowest tone at `hz`. The frequency goes from tone to tone along a Gaussian.
pub fn wave(mode: &Mode, tones: &[u8], hz: f64, rate: f64) -> Vec<Complex32> {
    let symbol = mode.symbol_s * rate;
    let n = (tones.len() as f64 * symbol).round() as usize;
    let k = std::f64::consts::PI * (2.0 / std::f64::consts::LN_2).sqrt() * mode.bt;
    let pulse = |t: f64| 0.5 * (erf(k * (t + 0.5)) - erf(k * (t - 0.5)));
    let ramp = symbol * mode.ramp;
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
            phase = (phase + TAU * (hz + b * mode.tone_hz) / rate) % TAU;
            Complex32::new(v.re as f32, v.im as f32)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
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

    pub const FS: f64 = 48_000.0;
    pub const CENTER: f64 = 14.085e6;

    fn dial(mode: &Mode) -> f64 {
        *mode.dials_hz.iter().find(|d| (14e6..15e6).contains(*d)).unwrap()
    }

    /// Signals in noise of 1 in 2500 Hz: text, start, audio frequency, dB.
    fn air(mode: &Mode, seconds: f64, signals: &[(&str, f64, f64, f64)], seed: u32) -> Vec<Complex32> {
        let signals: Vec<_> = signals.iter().map(|&(text, at, hz, db)| (message::write(text).unwrap().to_vec(), at, hz, db)).collect();
        air_of(mode, seconds, &signals, seed)
    }

    /// The same with the bits of messages.
    pub fn air_of(mode: &Mode, seconds: f64, signals: &[(Vec<u8>, f64, f64, f64)], seed: u32) -> Vec<Complex32> {
        let mut r = Noise(seed);
        let mut x: Vec<Complex32> = (0..(seconds * FS) as usize).map(|_| r.sample((FS / 2500.0).sqrt())).collect();
        for (bits, at, hz, db) in signals {
            let w = wave(mode, &tones(mode, bits), dial(mode) + hz - CENTER, FS);
            let a = 10f64.powf(db / 20.0) as f32;
            let turn = Complex32::from_polar(a, (r.next() * TAU) as f32);
            w.iter().enumerate().for_each(|(k, w)| if let Some(x) = x.get_mut((at * FS) as usize + k) { *x += w * turn });
        }
        x
    }

    pub fn hear(mode: &'static Mode, x: &[Complex32]) -> Vec<Decode> {
        let (mut c, mut calls, mut out) = (Channel::new(mode, FS, CENTER, dial(mode)), Calls::default(), Vec::new());
        x.chunks(12_000).for_each(|p| c.push(p, usize::MAX, &mut calls, &mut out));
        c.finish(&mut calls, &mut out);
        out
    }

    pub fn texts(d: &[Decode]) -> Vec<&str> {
        d.iter().map(|d| d.message.text.as_str()).collect()
    }

    #[test]
    fn a_call_and_an_answer() {
        for (mode, second) in [(&FT8, 18.7), (&FT4, 11.2)] {
            let d = hear(mode, &air(mode, 35.0, &[("CQ K1ABC FN42", 3.5, 1234.0, -10.0), ("K1ABC G0XYZ IO91", second, 2100.5, -13.0)], 1));
            assert_eq!(texts(&d), ["CQ K1ABC FN42", "K1ABC G0XYZ IO91"], "{}", mode.name);
            for (d, (at, hz, db)) in d.iter().zip([(3.5, 1234.0, -10.0), (second, 2100.5, -13.0)]) {
                assert!((d.at_s - at).abs() < 0.02 && (d.audio_hz - hz).abs() < 0.1 * mode.tone_hz && (d.db - db).abs() < 1.5, "{} {} {} {}", mode.name, d.at_s, d.audio_hz, d.db);
            }
        }
    }

    /// A contest: many at once, some on top of others, and none of them read as the other mode.
    #[test]
    fn a_full_channel_of_ft4() {
        let own: Vec<String> = (0..12).map(|k| format!("CQ K{}ABC FN4{}", k % 10, k % 7)).collect();
        let signals: Vec<_> = own.iter().enumerate().map(|(k, t)| (t.as_str(), 1.3 + 0.04 * k as f64, 250.0 + (k / 2) as f64 * 420.0 + (k % 2) as f64 * 55.0, [-3.0, -11.0][k % 2])).collect();
        let d = hear(&FT4, &air(&FT4, 9.0, &signals, 7));
        for t in &own {
            assert!(texts(&d).contains(&t.as_str()), "{t}: {:?}", texts(&d));
        }
        assert_eq!(d.len(), own.len());
        let mut near = air(&FT4, 20.0, &signals, 8);
        near.iter_mut().enumerate().for_each(|(i, x)| *x *= Complex32::from_polar(1.0, (TAU * ((dial(&FT8) - dial(&FT4)) * i as f64 / FS).fract()) as f32));
        assert!(hear(&FT8, &near).is_empty());
    }

    /// `cargo test --profile ci --lib ft8::tests::how_it_does -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_it_does() {
        for (mode, levels) in [(&FT8, [-18.0, -19.0, -20.0, -21.0, -22.0]), (&FT4, [-14.0, -15.0, -16.0, -17.0, -18.0])] {
            for db in levels {
                let (mut read, mut wrong) = (0, 0);
                for seed in 0..5 {
                    // the same message at many places counts at each, so they are given their own
                    let own: Vec<String> = (0..10).map(|k| format!("CQ K{k}ABC FN4{k}")).collect();
                    let signals: Vec<_> = own.iter().enumerate().map(|(k, t)| (t.as_str(), 2.5 + 0.13 * k as f64, 300.0 + 251.3 * k as f64, db)).collect();
                    let d = hear(mode, &air(mode, 17.0, &signals, 100 + seed));
                    read += texts(&d).iter().filter(|t| own.iter().any(|o| o == *t)).count();
                    wrong += texts(&d).iter().filter(|t| !own.iter().any(|o| o == *t)).count();
                }
                println!("{} at {db} dB: {read} of 50, {wrong} wrong", mode.name);
            }
            let t = std::time::Instant::now();
            let d = hear(mode, &air(mode, 600.0, &[], 5));
            println!("ten minutes of noise in {:?}: {:?}", t.elapsed(), texts(&d));
        }
    }
}
