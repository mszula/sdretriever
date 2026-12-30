//! Morse in the sound of what is being listened to: radio amateurs, beacons, and the names of stations that send one tone
//! on and off. All of the stations in the sound at once, each with its own tone and speed.
//!
//! A tone that is there now and then is taken for a station, and the most likely text is looked for as a whole: a path
//! through the letters of the code (ITU-R M.1677), dot by dot, each as long as it should be or somewhat longer or shorter,
//! that goes through the strong places of the tone and leaves out the weak ones. A dash counts with its phase, over all of
//! its length, which is what an ear can't do. The code has nothing to say that a letter is wrong, so a station has to keep
//! to its own speed, and to be silent between the dots, before anything is written.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};

use crate::filter::{ComplexDecimator, RealDecimator, lowpass};
use crate::written::Text;

/// The sound is brought down to about this, and has its tones between these.
const RATE: f64 = 8_000.0;
const LOWEST_HZ: f64 = 250.0;
const HIGHEST_HZ: f64 = 3_000.0;
/// One tone is brought down to this many times less, and this wide.
const DOWN: usize = 16;
const WIDE_HZ: f64 = 70.0;
/// What is kept for a station that is found later, and how often one is looked for.
const KEPT_S: f64 = 10.0;
const LOOK_S: f64 = 2.0;
const FFT: usize = 1024;
/// So many times stronger than what is around it is a tone, and so many are tried at a time.
const STRONG: f32 = 2.5;
/// A tone this much weaker than one near it comes from its keying.
const OWN: f32 = 1e-3;
const TRIED: usize = 3;
/// How many stations at once, and how far apart they have to be.
const STATIONS: usize = 6;
const APART_HZ: f64 = 40.0;
/// How long a dot may last: from 46 words a minute to 6.
const DOT_S: (f64, f64) = (0.026, 0.2);
/// Steps in a dot.
const STEPS: usize = 6;
/// After this many dots of silence the path is certain up to there.
const LATE: usize = 20 * STEPS;
/// Up to here a filter spreads a dot.
const EDGE_S: f64 = 0.008;
/// So many steps are kept at least, and so many letters to judge a station by.
const MANY: usize = 250 * STEPS;
const LAST: usize = 16;
/// A station is lost after so long without a letter. A little later the text is over; at this length another one begins.
const IDLE_S: f64 = 8.0;
const OVER_S: f64 = 20.0;
const LONGEST: usize = 6_000;
/// A pause this long begins a new line.
const LINE_S: f64 = 3.0;

/// ITU-R M.1677-1, 1.1.
const CODE: [(&str, char); 53] = [
    (".-", 'A'), ("-...", 'B'), ("-.-.", 'C'), ("-..", 'D'), (".", 'E'), ("..-.", 'F'), ("--.", 'G'), ("....", 'H'),
    ("..", 'I'), (".---", 'J'), ("-.-", 'K'), (".-..", 'L'), ("--", 'M'), ("-.", 'N'), ("---", 'O'), (".--.", 'P'),
    ("--.-", 'Q'), (".-.", 'R'), ("...", 'S'), ("-", 'T'), ("..-", 'U'), ("...-", 'V'), (".--", 'W'), ("-..-", 'X'),
    ("-.--", 'Y'), ("--..", 'Z'), ("-----", '0'), (".----", '1'), ("..---", '2'), ("...--", '3'), ("....-", '4'),
    (".....", '5'), ("-....", '6'), ("--...", '7'), ("---..", '8'), ("----.", '9'), (".-.-.-", '.'), ("--..--", ','),
    ("---...", ':'), ("..--..", '?'), (".----.", '\''), ("-....-", '-'), ("-..-.", '/'), ("-.--.", '('), ("-.--.-", ')'),
    (".-..-.", '"'), ("-...-", '='), (".-.-.", '+'), (".--.-.", '@'), ("..-..", 'É'),
    // understood, the end of the work, and wait
    ("...-.", '~'), ("...-.-", '#'), (".-...", '&'),
];

/// The places on the way through the letters: 0 before the first dot, then after each.
struct Tree {
    /// By dot and by dash.
    next: Vec<[Option<u8>; 2]>,
    letter: Vec<Option<char>>,
}

impl Tree {
    fn new() -> Tree {
        let mut t = Tree { next: vec![[None; 2]], letter: vec![None] };
        for (code, c) in CODE {
            let mut at = 0;
            for e in code.bytes() {
                let way = usize::from(e == b'-');
                at = match t.next[at][way] {
                    Some(n) => n as usize,
                    None => {
                        t.next.push([None; 2]);
                        t.letter.push(None);
                        t.next[at][way] = Some(t.next.len() as u8 - 1);
                        t.next.len() - 1
                    }
                };
            }
            t.letter[at] = Some(c);
        }
        debug_assert!(t.next.len() < LONG);
        t
    }
}

/// So many places are there at most.
const PLACES: usize = 64;
/// The last of them is for a tone that is longer than a dash. Beacons send some, for a receiver to measure.
const LONG: usize = PLACES - 1;
/// How long each may last, in steps: a dot, a dash, the silence within a letter and the one after it. After one between
/// words comes what may, for as long as it likes.
const DOT: [usize; 8] = [3, 4, 5, 6, 7, 8, 9, 10];
const DASH: [usize; 9] = [11, 13, 15, 17, 19, 21, 23, 25, 27];
const WITHIN: [usize; 9] = [2, 3, 4, 5, 6, 7, 8, 9, 10];
const BETWEEN: [usize; 10] = [11, 13, 15, 17, 19, 21, 23, 25, 27, 29];
const WORD: usize = 5 * STEPS;
const PIECE: usize = 8;
const LONGER: [usize; 28] = {
    let mut all = [4 * PIECE; 28];
    let mut i = 1;
    while i < 28 {
        all[i] = all[i - 1] + PIECE;
        i += 1;
    }
    all
};
/// How much a hand differs from what it should be, as a logarithm.
const KEYING: f64 = 0.25;
const PAUSING: f64 = 0.35;
/// What every dot and dash has to win over the noise, and every rare sign.
const PRICE: f32 = 3.0;
const RARE: f32 = 3.0;
/// A letter is not told when its dots and dashes won less than this.
const CLEAR: f32 = 4.0;
const DEAR: f32 = 20.0;
const HALVED: f32 = 1.0;
/// How strong a station is shows in so many steps before and after, more than the silence between two words, where the
/// strongest dot has at least so much of its strength. It is not looked for under a quarter of what it was.
const AROUND: usize = 9 * STEPS / 2;
const ALIGNED: f64 = 0.9;
const FAINT: f64 = 0.25;
/// No dot is surer than this, or nothing that differs from the rule would find a way.
const SUREST: f64 = 16.0;

/// The paths up to one step.
#[derive(Clone)]
struct Step {
    at: f64,
    sum: Complex64,
    /// A dot or a dash that leads to a place ends here, and how many steps it took.
    mark: [f32; PLACES],
    mark_took: [u8; PLACES],
    /// The silence after it ends here; for place 0 the one after a letter, or a longer one when it took 0.
    gap: [f32; PLACES],
    gap_took: [u8; PLACES],
    /// A silence of any length, and whether it goes on here.
    idle: f32,
    goes_on: bool,
    /// The best letter that ends here.
    letter: (f32, u8),
    /// What a tone wins that lasts, piece by piece: this one's steps and those in whole pieces before it.
    lasts: f32,
}

const NEVER: f32 = -1e9;

fn off(steps: usize, dots: f64, spread: f64) -> f32 {
    (-0.5 * ((steps as f64 / (dots * STEPS as f64)).ln() / spread).powi(2)) as f32
}

/// ln I0(x)
fn ln_i0(x: f64) -> f64 {
    if x < 3.75 {
        let t = (x / 3.75).powi(2);
        (1.0 + t * (3.5156229 + t * (3.0899424 + t * (1.2067492 + t * (0.2659732 + t * (0.0360768 + t * 0.0045813)))))).ln()
    } else {
        x - 0.5 * (TAU * x).ln() + 0.125 / x
    }
}

/// From and to, in samples of its tone, and how many dots it should last; 0 for one that is longer than a dash.
type Mark = (f64, f64, u8);

/// A letter with its dots and dashes.
#[derive(Clone, Debug)]
struct Letter {
    c: char,
    marks: Vec<Mark>,
    /// The silence before it, in dots.
    before: f64,
    /// The steps where it ends.
    end: usize,
    won: f32,
}

/// What a station's last letters look like.
#[derive(Clone, Copy, Debug, Default)]
struct Look {
    letters: usize,
    marks: usize,
    /// What a dot or a dash won over the noise, on average.
    won: f64,
    /// How much of all that there is on the tone is in them.
    share: f64,
    /// How far they are from their lengths, as a logarithm.
    differ: f64,
    /// The same for the silence between letters, which a hand makes as it likes.
    apart: f64,
    /// How many tones and silences are neither as long as a dot nor as a dash.
    neither: f64,
    /// How much there is beside the tone when it is silent, more than when it is there: another tone.
    beside: f64,
    /// How many of them are dots.
    dots: f64,
}

/// One tone, and what may be written with it.
struct Reader {
    hz: f64,
    rate: f64,
    turn: Complex64,
    phase: Complex64,
    down: ComplexDecimator,
    narrow: ComplexDecimator,
    /// The tone from sample `gone` on: its sum, its power, and the power beside it.
    sum: Vec<Complex64>,
    power: Vec<f64>,
    beside: Vec<f64>,
    gone: usize,
    wide: Vec<Complex32>,
    /// The length of a dot in samples, the strength of the tone, and of the noise in a sample if it were white.
    dot: f64,
    strength: f64,
    noise: f64,
    /// The length that is as sure as anything can be: a dot, once it is known.
    sure: f64,
    /// Where its first sample is in the sound.
    began: u64,
    /// Power of the noise after the filter to that.
    white: f64,
    steps: Vec<Step>,
    /// Up to this step the text is written.
    written: usize,
    /// The length of its dots is known, so that a fade may be told from a wrong one.
    known: bool,
    /// How strong the tone is in the dots around the last step.
    around: VecDeque<f64>,
    /// Where the last of them ended, in samples.
    told: f64,
    last: VecDeque<Letter>,
}

impl Reader {
    fn new(hz: f64, sound_rate: f64, began: u64) -> Reader {
        let rate = sound_rate / DOWN as f64;
        let h = lowpass(33, WIDE_HZ, rate);
        let white = 1.0 / h.iter().map(|&t| (t * t) as f64).sum::<f64>();
        Reader {
            hz, rate, turn: Complex64::from_polar(1.0, -TAU * hz / sound_rate), phase: Complex64::new(1.0, 0.0),
            down: ComplexDecimator::new(lowpass(8 * DOWN + 1, 0.42 * rate, sound_rate), DOWN),
            narrow: ComplexDecimator::new(h, 1),
            sum: vec![Complex64::default()], power: vec![0.0], beside: vec![0.0], gone: 0, wide: Vec::new(),
            dot: 0.0, strength: 0.0, noise: 0.0, sure: 0.0, began, white, steps: Vec::new(), written: 0, told: f64::MIN, known: false,
            around: VecDeque::new(), last: VecDeque::new(),
        }
    }

    /// More of the sound, down to the tone.
    fn tune(&mut self, sound: &[f32]) {
        let x: Vec<Complex32> = sound
            .iter()
            .map(|&v| {
                self.phase *= self.turn;
                let p = self.phase * v as f64;
                Complex32::new(p.re as f32, p.im as f32)
            })
            .collect();
        self.phase /= self.phase.norm();
        let (mut wide, mut z) = (Vec::new(), Vec::new());
        self.down.process(&x, &mut wide);
        self.narrow.process(&wide, &mut z);
        // the filter is late by half of its length
        self.wide.extend(&wide);
        let late = 16.min(self.wide.len());
        let ready = z.len().min(self.wide.len() - late.min(self.wide.len()));
        for (v, w) in z.iter().zip(self.wide.iter().take(ready).chain(std::iter::repeat(&Complex32::default()))) {
            let v64 = Complex64::new(v.re as f64, v.im as f64);
            self.sum.push(self.sum.last().unwrap() + v64);
            self.power.push(self.power.last().unwrap() + v64.norm_sqr());
            self.beside.push(self.beside.last().unwrap() + (w - v).norm_sqr() as f64);
        }
        self.wide.drain(..z.len().min(self.wide.len()));
    }

    fn end(&self) -> usize {
        self.gone + self.sum.len() - 1
    }

    fn between<T>(&self, of: &[T], at: f64) -> T
    where
        T: Copy + std::ops::Add<Output = T> + std::ops::Sub<Output = T> + std::ops::Mul<f64, Output = T>,
    {
        let at = (at - self.gone as f64).clamp(0.0, (of.len() - 1) as f64);
        let i = (at as usize).min(of.len().saturating_sub(2));
        if of.len() < 2 { of[0] } else { of[i] + (of[i + 1] - of[i]) * (at - i as f64) }
    }

    /// Takes the paths as far as the sound goes, less what is needed `after`.
    fn follow(&mut self, tree: &Tree, after: f64) {
        let step = self.dot / STEPS as f64;
        loop {
            let at = self.steps.last().map_or(self.gone as f64, |s| s.at + step);
            if at > self.end() as f64 - after {
                return;
            }
            let k = self.steps.len();
            let mut s = Step {
                at, sum: self.between(&self.sum, at),
                mark: [NEVER; PLACES], mark_took: [0; PLACES], gap: [NEVER; PLACES], gap_took: [0; PLACES],
                idle: if k == 0 { 0.0 } else { self.steps[k - 1].idle }, goes_on: true, letter: (NEVER, 0), lasts: 0.0,
            };
            // in a fade it is weaker than it was, though never so weak that the noise would do
            let mut strong = self.strength;
            if self.known {
                let one = |ahead: usize| {
                    let from = at + (ahead as f64 - AROUND as f64) * step;
                    (self.between(&self.sum, from + self.dot) - self.between(&self.sum, from)).norm() / self.dot
                };
                let known = self.around.len().saturating_sub(1);
                let more: Vec<f64> = (known..2 * AROUND - STEPS).map(one).collect();
                self.around.drain(..self.around.len() - known);
                self.around.extend(more);
                strong = (self.around.iter().copied().fold(0.0, f64::max) / ALIGNED).clamp(FAINT * self.strength, self.strength);
            }
            let noise = self.noise.max(strong * strong * self.sure / SUREST);
            let a = 0.8 * strong;
            let win = |d: usize| {
                let from = &self.steps[k - d];
                (ln_i0(2.0 * a * (s.sum - from.sum).norm() / noise) - a * a * (s.at - from.at) / noise) as f32 - PRICE
            };
            // a station that is a few Hz away turns too far in a dash to be taken as one
            let halves = |d: usize| {
                let (from, half) = (&self.steps[k - d], &self.steps[k - d / 2]);
                let of = |x: Complex64| ln_i0(2.0 * a * x.norm() / noise);
                (of(s.sum - half.sum) + of(half.sum - from.sum) - a * a * (s.at - from.at) / noise) as f32 - PRICE - HALVED
            };
            for (way, lengths, dots) in [(0, &DOT[..], 1.0), (1, &DASH[..], 3.0)] {
                for &d in lengths.iter().filter(|&&d| d <= k) {
                    let won = if way == 1 { win(d).max(halves(d)) } else { win(d) } + off(d, dots, KEYING);
                    let from = &self.steps[k - d].gap;
                    for (n, next) in tree.next.iter().enumerate() {
                        if let Some(m) = next[way] {
                            let v = from[n] + won;
                            if v > s.mark[m as usize] {
                                (s.mark[m as usize], s.mark_took[m as usize]) = (v, d as u8);
                            }
                        }
                    }
                }
            }
            // the next beacon is on a frequency that differs by a Hz or two, which matters in a second
            if k >= PIECE {
                s.lasts = self.steps[k - PIECE].lasts + win(PIECE) + PRICE;
            }
            for &d in LONGER.iter().filter(|&&d| d <= k) {
                let v = self.steps[k - d].gap[0] + s.lasts - self.steps[k - d].lasts - PRICE - DEAR;
                if v > s.mark[LONG] {
                    (s.mark[LONG], s.mark_took[LONG]) = (v, d as u8);
                }
            }
            s.letter = (s.mark[LONG], LONG as u8);
            for (n, c) in tree.letter.iter().enumerate() {
                if let Some(c) = c {
                    let v = s.mark[n] - if c.is_ascii_alphanumeric() || "=?/".contains(*c) { 0.0 } else { RARE };
                    if v > s.letter.0 {
                        s.letter = (v, n as u8);
                    }
                }
            }
            for &d in WITHIN.iter().filter(|&&d| d <= k) {
                let cost = off(d, 1.0, PAUSING);
                let from = &self.steps[k - d].mark;
                for n in 1..tree.next.len() {
                    let v = from[n] + cost;
                    if v > s.gap[n] {
                        (s.gap[n], s.gap_took[n]) = (v, d as u8);
                    }
                }
            }
            for &d in BETWEEN.iter().filter(|&&d| d <= k) {
                let v = self.steps[k - d].letter.0 + off(d, 3.0, PAUSING);
                if v > s.gap[0] {
                    (s.gap[0], s.gap_took[0]) = (v, d as u8);
                }
            }
            if k >= WORD && self.steps[k - WORD].letter.0 - 1.5 > s.idle {
                (s.idle, s.goes_on) = (self.steps[k - WORD].letter.0 - 1.5, false);
            }
            if s.idle >= s.gap[0] {
                (s.gap[0], s.gap_took[0]) = (s.idle, 0);
            }
            self.steps.push(s);
        }
    }

    /// The letters of the best path to the last step, and what it won.
    fn path(&self, tree: &Tree) -> (Vec<Letter>, f32) {
        let mut out: Vec<Letter> = Vec::new();
        let Some(last) = self.steps.last() else { return (out, 0.0) };
        // up to a silence, or into the middle of a letter
        let best = |v: &[f32; PLACES]| v.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        let (mark, gap) = (best(&last.mark), best(&last.gap));
        let mut k = self.steps.len() - 1;
        let (mut n, mut in_gap) = if mark.1 > gap.1 { (mark.0, false) } else { (gap.0, true) };
        let won = mark.1.max(gap.1);
        let mut parent = [(0u8, 0u8); PLACES];
        for (a, next) in tree.next.iter().enumerate() {
            for (b, units) in next.iter().zip([1, 3]) {
                if let Some(b) = b {
                    parent[*b as usize] = (a as u8, units);
                }
            }
        }
        let mut marks: Vec<Mark> = Vec::new();
        let mut open: Option<(char, usize, f32)> = None;
        loop {
            let s = &self.steps[k];
            if in_gap && n == 0 {
                // a letter began here
                marks.reverse();
                if let Some((c, end, won)) = open.take() {
                    let from = s.gap[0];
                    out.push(Letter { c, marks: std::mem::take(&mut marks), before: 0.0, end, won: won - from });
                }
                marks.clear();
                // the way begins with the first step there is
                let ended = if s.gap_took[0] > 0 {
                    let Some(j) = k.checked_sub(s.gap_took[0] as usize) else { break };
                    j
                } else {
                    let mut j = k;
                    while j > 0 && self.steps[j].goes_on {
                        j -= 1;
                    }
                    if j < WORD || self.steps[j].goes_on {
                        break;
                    }
                    j - WORD
                };
                if let Some(l) = out.last_mut() {
                    l.before = (k - ended) as f64 / STEPS as f64;
                }
                k = ended;
                n = self.steps[k].letter.1 as usize;
                open = Some((if n == LONG { '—' } else { tree.letter[n].unwrap_or('*') }, k, self.steps[k].letter.0));
                in_gap = false;
            } else if in_gap {
                let Some(j) = k.checked_sub(s.gap_took[n] as usize) else { break };
                (k, in_gap) = (j, false);
            } else {
                let Some(from) = k.checked_sub(s.mark_took[n] as usize) else { break };
                marks.push((self.steps[from].at, s.at, parent[n].1));
                (k, n, in_gap) = (from, parent[n].0 as usize, true);
            }
        }
        out.reverse();
        (out, won)
    }

    /// What some letters look like.
    fn look<'a>(&self, letters: impl Iterator<Item = &'a Letter> + Clone) -> Look {
        let letters = letters.filter(|l| l.marks[0].0 >= self.gone as f64);
        let marks: Vec<Mark> = letters.clone().flat_map(|l| l.marks.iter().copied()).collect();
        let (Some(first), Some(last)) = (marks.first(), marks.last()) else { return Look::default() };
        let count = letters.clone().filter(|l| l.c != '—').count();
        let all = self.between(&self.power, last.1) - self.between(&self.power, first.0);
        let mut there = 0.0;
        let (mut on, mut long) = (0.0, 0.0);
        let (mut differ, mut apart): (Vec<f64>, Vec<f64>) = Default::default();
        let mut neither = 0;
        for (i, &(a, b, units)) in marks.iter().enumerate() {
            // in pieces no longer than a dash, as the tone may be a Hz or two away
            let pieces = ((b - a) / self.dot / 3.5).ceil().max(1.0);
            let piece = (b - a) / pieces;
            for from in (0..pieces as usize).map(|i| a + i as f64 * piece) {
                there += (self.between(&self.sum, from + piece) - self.between(&self.sum, from)).norm_sqr() / piece;
            }
            on += self.between(&self.beside, b) - self.between(&self.beside, a);
            long += b - a;
            if units > 0 {
                differ.push(((b - a) / self.dot / units as f64).ln().powi(2));
            }
            neither += usize::from(NEITHER.contains(&((b - a) / self.dot)));
            if let Some(next) = marks.get(i + 1) {
                let gap = (next.0 - b) / self.dot;
                neither += usize::from(NEITHER.contains(&gap));
                if gap < 1.8 {
                    differ.push(gap.max(0.1).ln().powi(2));
                } else if gap < 5.0 {
                    apart.push((gap / 3.0).ln().powi(2));
                }
            }
        }
        let silent = (last.1 - first.0 - long).max(1.0);
        let off = self.between(&self.beside, last.1) - self.between(&self.beside, first.0) - on;
        let noise = self.noise / self.white * (last.1 - first.0);
        Look {
            letters: count,
            marks: marks.len(),
            won: letters.clone().map(|l| l.won as f64).sum::<f64>() / marks.len() as f64,
            share: there / (all - noise + self.noise * marks.len() as f64).max(1e-12),
            differ: (differ.iter().sum::<f64>() / differ.len().max(1) as f64).sqrt(),
            neither: neither as f64 / (2 * marks.len()) as f64,
            apart: (apart.iter().sum::<f64>() / apart.len().max(1) as f64).sqrt(),
            beside: (off / silent - on / long.max(1.0)) / (self.strength * self.strength).max(1e-12),
            dots: marks.iter().filter(|m| m.2 == 1).count() as f64 / marks.len() as f64,
        }
    }
}

/// So much of a station has to be there before it is followed, and so much before anything of it is told.
const FIRST: (usize, usize) = (4, 10);
const ENOUGH: (usize, usize) = (10, 24);
/// Other sounds may be cut into dots and dashes too, but they differ more in length: data and voices by 0.18 and more, a
/// good hand by 0.1 and a bad one by 0.15. And most of theirs are dashes.
const DIFFER: f64 = 0.165;
const DOTS: (f64, f64) = (0.15, 0.9);
/// Other data has as many tones of two units as of one and three together, or nearly.
const NEITHER: std::ops::Range<f64> = 1.6..2.3;
const FEW: f64 = 0.08;
/// A machine keeps to the length so well that a call sign is enough.
const MACHINE: f64 = 0.1;

impl Look {
    fn believable(&self, (letters, marks): (usize, usize)) -> bool {
        let enough = self.letters >= letters && self.marks >= marks && self.won > 14.0;
        enough && self.differ < DIFFER && self.dots > DOTS.0 && self.dots < DOTS.1 && self.keyed()
    }

    fn certain(&self) -> bool {
        let machine = self.differ < MACHINE && self.apart < MACHINE;
        self.neither < FEW && self.believable(if machine { FIRST } else { ENOUGH })
    }

    /// The tone is there in the dots and dashes, and nothing takes its place between them.
    fn keyed(&self) -> bool {
        self.share > 0.75 && self.beside < 0.5
    }

    fn lost(&self) -> bool {
        self.marks >= FIRST.1 && (self.won < 9.0 || self.differ > 1.6 * DIFFER || !self.keyed())
    }
}

impl Reader {
    /// How strong the tone and the noise are, before anything is known of it.
    fn measure(&mut self) {
        let n = (0.03 * self.rate).round() as usize;
        let mut tone: Vec<f64> = self.sum.windows(n + 1).map(|w| (w[n] - w[0]).norm() / n as f64).collect();
        let mut power: Vec<f64> = self.power.windows(2).map(|w| w[1] - w[0]).collect();
        if tone.is_empty() {
            return;
        }
        tone.sort_by(f64::total_cmp);
        power.sort_by(f64::total_cmp);
        // a fifth of noise is below 0.22 of its mean
        self.noise = power[power.len() / 5] / 0.223 * self.white;
        self.strength = (tone[tone.len() * 9 / 10].powi(2) - self.noise / n as f64).max(0.0).sqrt();
    }

    /// The same sound again with another dot.
    fn again(&mut self, dot: f64, sure: f64, tree: &Tree) -> (Vec<Letter>, f32) {
        (self.dot, self.sure) = (dot, sure);
        self.steps.clear();
        self.around.clear();
        let after = if self.known { AROUND as f64 * self.dot / STEPS as f64 } else { 0.0 };
        self.follow(tree, after);
        self.path(tree)
    }

    /// The tone's place to a fraction of a Hz.
    fn exactly(&self) -> f64 {
        const N: usize = 1024;
        let n = (0.5 * self.rate) as usize;
        let z: Vec<Complex64> = self.sum.windows(2).map(|w| w[1] - w[0]).collect();
        let fft = FftPlanner::new().plan_fft_forward(N);
        let mut all = vec![0f64; N];
        for part in z.chunks(n) {
            let mut x: Vec<Complex64> = part.to_vec();
            x.resize(N, Complex64::default());
            fft.process(&mut x);
            all.iter_mut().zip(&x).for_each(|(a, x)| *a += x.norm_sqr());
        }
        let bin = self.rate / N as f64;
        let reach = (12.0 / bin) as i64;
        let at = |i: i64| all[i.rem_euclid(N as i64) as usize];
        let top = (-reach..=reach).max_by(|&a, &b| at(a).total_cmp(&at(b))).unwrap_or(0);
        let (a, b, c) = (at(top - 1), at(top), at(top + 1));
        self.hz + (top as f64 + 0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-12)) * bin
    }

    /// Of the letters on the best path those that nothing will change, and that were not told before.
    fn certain(&mut self, letters: Vec<Letter>) -> Vec<Letter> {
        let sure = self.steps.len().saturating_sub(LATE);
        // the end of a long tone still moves by a step, and would make another of it
        let is_new = |l: &Letter| l.end > self.written && l.end <= sure && l.marks[0].0 > self.told;
        let new: Vec<Letter> = letters.into_iter().filter(is_new).collect();
        if let Some(l) = new.last() {
            (self.written, self.told) = (l.end, l.marks[l.marks.len() - 1].1);
        }
        self.last.extend(new.iter().cloned());
        while self.last.len() > LAST {
            self.last.pop_front();
        }
        new
    }

    /// More of the sound, and the letters in it.
    fn push(&mut self, sound: &[f32], tree: &Tree) -> Vec<Letter> {
        self.tune(sound);
        self.follow(tree, AROUND as f64 * self.dot / STEPS as f64);
        let letters = self.path(tree).0;
        let new = self.certain(letters);
        for (a, b, units) in new.iter().flat_map(|l| l.marks.iter().copied()) {
            let of = |a: f64, b: f64| self.between(&self.sum, b) - self.between(&self.sum, a);
            // the station fades, a hand changes its speed, and a transmitter drifts
            let (long, middle) = (b - a, (a + b) / 2.0);
            let (whole, turned) = (of(a, b).norm() / long, (of(middle, b) * of(a, middle).conj()).arg());
            self.strength += 0.1 * (whole - self.strength);
            self.dot += 0.02 * (long - units as f64 * self.dot) * f64::from(units > 0);
            self.dot = self.dot.clamp(DOT_S.0 * self.rate, DOT_S.1 * self.rate);
            self.sure = self.dot;
            if units == 3 {
                self.hz += 0.05 * turned / (TAU * long / 2.0) * self.rate;
                self.turn = Complex64::from_polar(1.0, -TAU * self.hz / (self.rate * DOWN as f64));
            }
        }
        let marks: Vec<_> = self.last.iter().flat_map(|l| l.marks.iter().copied()).filter(|m| m.0 >= self.gone as f64).collect();
        if let Some(noise) = self.silence(&marks).filter(|_| !new.is_empty()) {
            self.noise += 0.2 * (noise - self.noise);
        }
        self.forget();
        new
    }

    /// What is left when there is no more sound.
    fn rest(&mut self, tree: &Tree) -> Vec<Letter> {
        self.follow(tree, 0.0);
        self.path(tree).0.into_iter().filter(|l| l.end > self.written && l.won > PRICE * l.marks.len() as f32).collect()
    }

    /// Drops what nobody will ask for again.
    fn forget(&mut self) {
        let old = self.steps.len().saturating_sub(MANY);
        if old < MANY {
            return;
        }
        // scores only matter against each other
        let base = self.steps.last().unwrap().idle;
        self.steps.drain(..old);
        for s in &mut self.steps {
            s.idle -= base;
            s.letter.0 -= base;
            s.mark.iter_mut().chain(s.gap.iter_mut()).for_each(|v| *v -= base);
        }
        self.written = self.written.saturating_sub(old);
        self.last.iter_mut().for_each(|l| l.end = l.end.saturating_sub(old));
        let gone = (self.steps[0].at as usize).saturating_sub(self.gone + 1);
        self.sum.drain(..gone);
        self.power.drain(..gone);
        self.beside.drain(..gone);
        self.gone += gone;
    }

    /// The likeliest text of a tone, when it is one at all.
    fn find(hz: f64, sound: &[f32], sound_rate: f64, began: u64, tree: &Tree) -> Option<(Reader, Vec<Letter>, Look)> {
        let mut r = Reader::new(hz, sound_rate, began);
        r.tune(sound);
        let mut r = Reader::new(r.exactly(), sound_rate, began);
        r.tune(sound);
        r.measure();
        let grid = std::iter::successors(Some(DOT_S.0), |d| Some(d * 1.12)).take_while(|&d| d <= DOT_S.1);
        // any dot finds the strong places; the right one finds them as long as they should be
        let tried: Vec<(f32, f64, f64)> = grid
            .filter_map(|dot| {
                let (letters, won) = r.again(dot * r.rate, 0.06 * r.rate, tree);
                let look = r.look(letters.iter());
                (look.dots > DOTS.0).then_some((won, look.differ, dot * r.rate))
            })
            .collect();
        let most = tried.iter().map(|t| t.0).fold(0.0, f32::max);
        let mut dot = tried.iter().filter(|t| t.0 > 0.0 && t.0 >= 0.6 * most).min_by(|a, b| a.1.total_cmp(&b.1))?.2;
        // then all as its dots and dashes say, and the silence between them, twice
        for _ in 0..2 {
            let (letters, _) = r.again(dot, dot, tree);
            let marks: Vec<_> = letters.iter().flat_map(|l| l.marks.iter().copied()).collect();
            if marks.len() < 2 {
                return None;
            }
            let long = marks.iter().map(|m| m.1 - m.0).sum::<f64>();
            let (known, units) = marks.iter().filter(|m| m.2 > 0).fold((0.0, 0.0), |(l, u), m| (l + m.1 - m.0, u + m.2 as f64));
            if units == 0.0 {
                return None;
            }
            dot = known / units;
            r.strength = marks.iter().map(|m| (r.between(&r.sum, m.1) - r.between(&r.sum, m.0)).norm()).sum::<f64>() / long;
            if let Some(noise) = r.silence(&marks) {
                r.noise = noise;
            }
        }
        r.known = true;
        let (letters, _) = r.again(dot, dot, tree);
        let look = r.look(letters.iter());
        Some((r, letters, look))
    }

    /// The noise between some dots and dashes, away from their edges; None when there is no such place.
    fn silence(&self, marks: &[Mark]) -> Option<f64> {
        let (mut power, mut long) = (0.0, 0.0);
        for m in marks.windows(2) {
            let (a, b) = (m[0].1 + EDGE_S * self.rate, m[1].0 - EDGE_S * self.rate);
            if b > a {
                power += self.between(&self.power, b) - self.between(&self.power, a);
                long += b - a;
            }
        }
        (long > 0.0).then(|| power / long * self.white)
    }
}

/// A station that is followed.
struct Station {
    reader: Reader,
    /// When its last letter came.
    last: u64,
    /// Its letters, until there are enough of them to believe in it.
    held: Option<Vec<Letter>>,
}

struct Open {
    text: Text,
    began: u64,
    last: u64,
    /// The sound up to here is written: a station that is found again was partly read before.
    written: u64,
}

pub struct Decoder {
    low: RealDecimator,
    rate: f64,
    tree: Tree,
    /// The latest sound, how many samples were before it, and when a station was looked for.
    sound: Vec<f32>,
    gone: u64,
    looked: u64,
    /// Tones that were no Morse, when that was, and how many times in a row.
    tried: Vec<(f64, u64, u32)>,
    stations: Vec<Station>,
    open: Vec<Open>,
    done: Vec<Text>,
    next_id: u32,
}

impl Decoder {
    pub fn new(fs: f64) -> Decoder {
        let step = ((fs / RATE).round() as usize).max(1);
        Decoder {
            low: RealDecimator::new(lowpass(12 * step + 1, HIGHEST_HZ + 300.0, fs), step), rate: fs / step as f64,
            tree: Tree::new(), sound: Vec::new(), gone: 0, looked: 0, tried: Vec::new(), stations: Vec::new(),
            open: Vec::new(), done: Vec::new(), next_id: 0,
        }
    }

    /// Tones in the latest sound that are stronger than what is around them, now and then or always, the strongest first.
    /// Keying makes tones beside a station too, much weaker ones.
    fn tones(&self) -> Vec<f64> {
        let fft = FftPlanner::new().plan_fft_forward(FFT);
        let window: Vec<f32> = (0..FFT).map(|i| (0.5 - 0.5 * (TAU * i as f64 / FFT as f64).cos()) as f32).collect();
        let mut at_bin: Vec<Vec<f32>> = vec![Vec::new(); FFT / 2];
        for part in self.sound.windows(FFT).step_by(FFT / 2) {
            let mut x: Vec<Complex32> = part.iter().zip(&window).map(|(v, w)| Complex32::new(v * w, 0.0)).collect();
            fft.process(&mut x);
            at_bin.iter_mut().zip(&x).for_each(|(b, v)| b.push(v.norm_sqr()));
        }
        // the louder half of the time
        let loud: Vec<f32> = at_bin
            .iter_mut()
            .map(|b| {
                b.sort_by(f32::total_cmp);
                let half = &b[b.len() / 2..];
                half.iter().sum::<f32>() / half.len().max(1) as f32
            })
            .collect();
        let bin = self.rate / FFT as f64;
        let (lo, hi) = ((LOWEST_HZ / bin) as usize, (HIGHEST_HZ / bin) as usize);
        let (around, own) = ((150.0 / bin) as usize, (300.0 / bin) as usize);
        let most = |i: usize| loud[i.saturating_sub(own)..(i + own).min(loud.len())].iter().copied().fold(0.0, f32::max);
        let mut out: Vec<(f32, f64)> = (lo..hi)
            .filter(|&i| loud[i] >= loud[i - 1] && loud[i] > loud[i + 1] && loud[i] > OWN * most(i))
            .filter_map(|i| {
                let mut near = loud[i.saturating_sub(around)..(i + around).min(loud.len())].to_vec();
                near.sort_by(f32::total_cmp);
                let over = loud[i] / near[near.len() / 2].max(1e-20);
                (over > STRONG).then_some((loud[i], i as f64 * bin))
            })
            .collect();
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.into_iter().map(|t| t.1).collect()
    }

    fn now(&self) -> u64 {
        self.gone + self.sound.len() as u64
    }

    pub fn push(&mut self, sound: &[f32]) {
        let begun = self.sound.len();
        self.low.process(sound, &mut self.sound);
        let now = self.now();
        let mut stations = std::mem::take(&mut self.stations);
        stations.retain_mut(|s| {
            let letters = s.reader.push(&self.sound[begun..], &self.tree);
            if !letters.is_empty() {
                s.last = now;
                self.told(s, letters);
            }
            (now - s.last) as f64 <= IDLE_S * self.rate && !s.reader.look(s.reader.last.iter()).lost()
        });
        self.stations = stations;
        if (now - self.looked) as f64 > LOOK_S * self.rate {
            self.looked = now;
            self.look();
        }
        while let Some(i) = self.open.iter().position(|o| (now - o.last) as f64 > OVER_S * self.rate) {
            self.over(i);
        }
        let extra = self.sound.len().saturating_sub((KEPT_S * self.rate) as usize);
        self.sound.drain(..extra);
        self.gone += extra as u64;
    }

    fn look(&mut self) {
        if self.sound.len() < (4.0 * self.rate) as usize {
            return;
        }
        let free = |hz: f64, stations: &[Station]| stations.iter().all(|s| (s.reader.hz - hz).abs() > APART_HZ);
        // the sound is kept for longer than a tone waits, so nothing is lost by it
        let (now, second) = (self.now(), self.rate);
        self.tried.retain(|t| ((now - t.1) as f64) < 2.0 * KEPT_S * second);
        let waits = |hz: f64| {
            let again = |times: u32| (times as f64 * LOOK_S).min(0.7 * KEPT_S) * second;
            self.tried.iter().any(|t| (t.0 - hz).abs() < APART_HZ && ((now - t.1) as f64) < again(t.2))
        };
        let new: Vec<f64> = self.tones().into_iter().filter(|&hz| free(hz, &self.stations) && !waits(hz)).take(TRIED).collect();
        for hz in new {
            if self.stations.len() == STATIONS || !free(hz, &self.stations) {
                continue;
            }
            let found = Reader::find(hz, &self.sound, self.rate, self.gone, &self.tree).filter(|f| f.2.believable(FIRST));
            let times = self.tried.iter().position(|t| (t.0 - hz).abs() < APART_HZ).map_or(0, |i| self.tried.remove(i).2);
            let Some((mut reader, letters, _)) = found else {
                self.tried.push((hz, now, times + 1));
                continue;
            };
            if free(reader.hz, &self.stations) {
                let letters = reader.certain(letters);
                let mut s = Station { reader, last: self.now(), held: Some(Vec::new()) };
                self.told(&mut s, letters);
                self.stations.push(s);
            }
        }
    }

    /// New letters of a station: held back until it is certain that it is one.
    fn told(&mut self, s: &mut Station, letters: Vec<Letter>) {
        let known = self.open.iter().any(|o| (o.text.middle_hz - s.reader.hz).abs() < APART_HZ);
        let Some(mut held) = s.held.take() else { return self.write(&s.reader, letters) };
        held.extend(letters);
        if known || s.reader.look(s.reader.last.iter()).certain() {
            self.write(&s.reader, held);
        } else {
            s.held = Some(held);
        }
    }

    fn write(&mut self, r: &Reader, letters: Vec<Letter>) {
        let now = self.now();
        let i = self.open.iter().position(|o| (o.text.middle_hz - r.hz).abs() < APART_HZ).unwrap_or_else(|| {
            self.next_id += 1;
            let baud = r.rate / r.dot;
            let (id, text) = (self.next_id, String::new());
            let text = Text { id, kind: "morse", baud, shift_hz: 0.0, middle_hz: r.hz, text, lost: 0, age_s: 0.0, open: true };
            self.open.push(Open { text, began: now, last: now, written: 0 });
            self.open.len() - 1
        });
        let o = &mut self.open[i];
        (o.last, o.text.baud) = (now, r.rate / r.dot);
        let mut word = false;
        for l in letters {
            // in a fade a dot is easily made of noise
            word |= l.before >= 5.0;
            if l.won < CLEAR * l.marks.len() as f32 {
                continue;
            }
            let (from, to) = (l.marks[0].0, l.marks[l.marks.len() - 1].1);
            let place = |at: f64| r.began + (at * DOWN as f64) as u64;
            if place((from + to) / 2.0) < o.written {
                continue;
            }
            o.written = place(to);
            if std::mem::take(&mut word) && !o.text.text.is_empty() {
                o.text.text.push(if l.before * r.dot > LINE_S * r.rate { '\n' } else { ' ' });
            }
            match l.c {
                '~' => o.text.text.push_str("<SN>"),
                '#' => o.text.text.push_str("<SK>"),
                '&' => o.text.text.push_str("<AS>"),
                c => o.text.text.push(c),
            }
        }
        if o.text.text.len() > LONGEST {
            self.over(i);
        }
    }

    /// A text as it stands.
    fn stands(&self, o: &Open) -> Text {
        Text { age_s: (self.now() - o.began) as f64 / self.rate, ..o.text.clone() }
    }

    fn over(&mut self, i: usize) {
        let o = self.open.remove(i);
        self.done.push(Text { open: false, ..self.stands(&o) });
    }

    /// The texts that have ended.
    pub fn take(&mut self) -> Vec<Text> {
        std::mem::take(&mut self.done)
    }

    /// Those that are coming in, as they stand.
    pub fn texts(&self) -> Vec<Text> {
        self.open.iter().map(|o| self.stands(o)).collect()
    }

    /// The listening is over: so are the texts, with what was not certain yet.
    pub fn end(&mut self) {
        for mut s in std::mem::take(&mut self.stations) {
            let rest = s.reader.rest(&self.tree);
            s.reader.last.extend(rest.iter().cloned());
            self.told(&mut s, rest);
        }
        while !self.open.is_empty() {
            self.over(0);
        }
    }
}

/// Keys a tone, for the demo and the tests.
pub struct Sender {
    /// Seconds from one change to the next, beginning with the tone.
    keys: Vec<f64>,
    fs: f64,
    n: u64,
    all: f64,
}

impl Sender {
    /// The text again and again, `words` a minute; `—` is a tone of a second. A hand is off by about `hand` of a length,
    /// given by `chance` (normal).
    pub fn new(text: &str, words: f64, fs: f64, hand: f64, mut chance: impl FnMut() -> f64) -> Sender {
        let dot = 1.2 / words;
        let mut keys: Vec<f64> = Vec::new();
        for c in text.to_uppercase().chars() {
            if c == '—' {
                keys.extend([1.0, 3.0 * dot]);
                continue;
            }
            let Some((code, _)) = CODE.iter().find(|x| x.1 == c) else {
                // a word's silence is seven dots, three of which are there after its last letter
                if let Some(l) = keys.last_mut() {
                    *l += if c == '\n' { 40.0 } else { 4.0 } * dot;
                }
                continue;
            };
            for e in code.bytes() {
                keys.push(dot * if e == b'-' { 3.0 } else { 1.0 } * (hand * chance()).exp());
                keys.push(dot * (hand * chance()).exp());
            }
            *keys.last_mut().unwrap() += 2.0 * dot * (hand * chance()).exp();
        }
        let all = keys.iter().sum();
        Sender { keys, fs, n: 0, all }
    }

    pub fn seconds(&self) -> f64 {
        self.all
    }

    /// How strong the next samples are, 0 to 1, with edges of 5 ms.
    pub fn next(&mut self, n: usize) -> Vec<f32> {
        let begun = self.n as f64 / self.fs % self.all;
        let (mut k, mut from) = (0, 0.0);
        while from + self.keys[k] <= begun && k + 1 < self.keys.len() {
            from += self.keys[k];
            k += 1;
        }
        self.n += n as u64;
        (0..n)
            .map(|i| {
                let mut t = begun + i as f64 / self.fs;
                while t >= from + self.keys[k] {
                    from += self.keys[k];
                    k = (k + 1) % self.keys.len();
                    if from > t {
                        t = from;
                    }
                }
                if k % 2 == 1 {
                    return 0.0;
                }
                let edge = (t - from).min(from + self.keys[k] - t) / 0.005;
                (0.5 - 0.5 * (std::f64::consts::PI * edge.clamp(0.0, 1.0)).cos()) as f32
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;

    const FS: f64 = 24e3;
    const CALL: &str = "CQ CQ DE Q0TEST Q0TEST PSE K = UR RST 599 5NN NAME MAX, WX SUNNY 21C? 73 # ";

    /// A tone of 0.3 that is keyed, in noise so far under it in 3 kHz.
    fn keyed(tx: &mut Sender, hz: f64, seconds: f64, snr_db: f32, seed: u64) -> Vec<f32> {
        let mut g = Rng(seed);
        let sigma = 0.3 * 10f32.powf(-snr_db / 20.0) / 2f32.sqrt() * (FS / 2.0 / 3e3).sqrt() as f32;
        let n = (seconds * FS) as usize;
        tx.next(n).iter().enumerate().map(|(i, v)| 0.3 * v * (TAU * hz * i as f64 / FS).sin() as f32 + sigma * g.gauss()).collect()
    }

    fn heard(x: &[f32], chunk: usize) -> Vec<Text> {
        let mut d = Decoder::new(FS);
        x.chunks(chunk).for_each(|c| d.push(c));
        d.end();
        d.take()
    }

    #[test]
    #[ignore = "how weak it may be, by hand"]
    fn how_weak() {
        for (words, hand) in [(12.0, 0.1), (20.0, 0.1), (28.0, 0.15), (40.0, 0.0)] {
            for snr in [10.0, 0.0, -6.0, -8.0, -10.0, -12.0] {
                let mut g = Rng(5);
                let mut tx = Sender::new(CALL, words, FS, hand, || g.gauss() as f64);
                let all = tx.seconds();
                let got = heard(&keyed(&mut tx, 713.0, all + 1.0, snr, 3), 2_400);
                let text = got.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" | ");
                println!("{words} words, hand {hand}, {snr} dB: {:.0} %  {text}", 100.0 * crate::rtty::right(CALL, &text));
            }
        }
    }

    /// The International Beacon Project: every ten seconds another call sign on the same frequency, a Hz or two away, and
    /// four long tones after it, each ten times weaker than the last.
    #[test]
    fn beacons_take_turns() {
        let names = ["Q0AA", "Q1BBB", "Q2CC", "4Q3D"];
        let each = (10.0 * FS) as usize;
        for heard_of in [4, 1] {
            let mut g = Rng(8);
            let mut x: Vec<f32> = (0..5 * each).map(|_| 0.03 * g.gauss()).collect();
            for (k, name) in names.iter().enumerate().take(heard_of) {
                let mut tx = Sender::new(&format!("{name} ————"), 22.0, FS, 0.0, || 0.0);
                let n = ((tx.seconds() * FS) as usize).min(each);
                let last = n as f64 / FS;
                for (i, v) in tx.next(n).into_iter().enumerate() {
                    let t = i as f64 / FS;
                    // the tones are 1.16 s apart
                    let weaker = (3.0 - ((last - t) / (1.0 + 3.6 / 22.0)).floor()).max(0.0);
                    x[k * each + i] += (0.2 * v as f64 * 10f64.powf(-weaker / 2.0) * (TAU * (700.0 + 1.5 * k as f64) * t).sin()) as f32;
                }
            }
            let got = heard(&x, 2_400);
            assert_eq!(got.len(), 1, "{got:?}");
            for name in names.iter().take(heard_of) {
                assert!(got[0].text.contains(&format!("{name} —")), "{:?}", got[0].text);
            }
        }
    }

    fn sine(hz: f64, i: usize) -> f64 {
        (TAU * hz * i as f64 / FS).sin()
    }

    #[test]
    fn reads_a_hand_in_noise() {
        let mut g = Rng(5);
        let mut tx = Sender::new(CALL, 20.0, FS, 0.1, || g.gauss() as f64);
        let all = tx.seconds();
        let got = heard(&keyed(&mut tx, 713.0, all + 1.0, 0.0, 3), 2_400);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(crate::rtty::right(CALL, &got[0].text) > 0.97, "{:?}", got[0].text);
        // 20 words a minute are 16.7 dots a second
        assert!(got[0].kind == "morse" && (got[0].baud - 16.7).abs() < 0.6 && (got[0].middle_hz - 713.0).abs() < 1.0, "{got:?}");
    }

    #[test]
    fn follows_several_at_once() {
        let texts = ["CQ CQ DE Q0TEST Q0TEST K ", "Q1TEST DE Q2TEST = TU 5NN 73 ", "VVV DE Q3TEST/B LOC AA00 "];
        let mut g = Rng(6);
        let mut x: Vec<f32> = (0..(40.0 * FS) as usize).map(|_| 0.03 * g.gauss()).collect();
        for (k, (text, (hz, words))) in texts.iter().zip([(480.0, 15.0), (700.0, 22.0), (1_310.0, 30.0)]).enumerate() {
            let mut tx = Sender::new(text, words, FS, 0.05, || g.gauss() as f64);
            let strong = [0.3, 0.1, 0.05][k];
            x.iter_mut().zip(tx.next((40.0 * FS) as usize)).enumerate().for_each(|(i, (x, v))| *x += strong * v * sine(hz, i) as f32);
        }
        let got = heard(&x, 4_096);
        assert_eq!(got.len(), 3, "{got:?}");
        for text in texts {
            assert!(got.iter().any(|t| t.text.contains(text.trim())), "{text}: {got:?}");
        }
    }

    /// It fades to a quarter and comes back, drifts by 6 Hz, and goes from 18 to 23 words a minute.
    #[test]
    fn keeps_to_a_station_that_changes() {
        let mut g = Rng(7);
        let mut keys: Vec<f32> = Vec::new();
        for words in [18.0, 19.0, 20.0, 21.0, 22.0, 23.0] {
            let mut tx = Sender::new("DE Q0TEST ", words, FS, 0.05, || g.gauss() as f64);
            let n = (tx.seconds() * FS) as usize;
            keys.extend(tx.next(n));
        }
        let all = keys.len() as f64;
        let mut turned = 0.0;
        let x: Vec<f32> = keys
            .iter()
            .enumerate()
            .map(|(i, v)| {
                turned += TAU * (650.0 + 6.0 * i as f64 / all) / FS;
                let strong = 0.3 * (0.625 + 0.375 * (TAU * 3.0 * i as f64 / all).cos());
                (strong * *v as f64 * turned.sin()) as f32 + 0.05 * g.gauss()
            })
            .collect();
        let got = heard(&x, 2_400);
        assert_eq!(got.len(), 1, "{got:?}");
        assert!(crate::rtty::right(&"DE Q0TEST ".repeat(6), &got[0].text) > 0.95, "{:?}", got[0].text);
    }

    /// A clean signal has its own sidebands and nothing else around it.
    #[test]
    fn through_the_receiver() {
        use crate::receiver::{Mode, Receiver, Squelch};
        let fs = 48e3;
        let ways = [(Mode::Cw, 500.0, 800.0), (Mode::Cw, 250.0, 700.0), (Mode::Usb, 2_700.0, 1_500.0), (Mode::Lsb, 2_700.0, 1_500.0)];
        for (mode, width, tone) in ways {
            let away = match mode {
                Mode::Cw => tone - 700.0,
                Mode::Lsb => -tone,
                _ => tone,
            };
            let mut tx = Sender::new("CQ CQ DE Q0TEST Q0TEST K\n", 22.0, fs, 0.0, || 0.0);
            let mut rx = Receiver::new(fs, 11e3, mode, width, Squelch::Off);
            let mut d = Decoder::new(rx.audio_rate);
            let n = (25.0 * fs) as usize;
            let turned = |i: usize| (TAU * (11e3 + away) * i as f64 / fs % TAU) as f32;
            let iq: Vec<Complex32> = tx.next(n).iter().enumerate().map(|(i, v)| Complex32::from_polar(0.3 * v, turned(i))).collect();
            for part in iq.chunks(48_000) {
                d.push(&rx.process(part));
            }
            let got = d.texts();
            assert_eq!(got.len(), 1, "{mode:?} {width}: {got:?}");
            let Text { text, middle_hz, baud, .. } = &got[0];
            assert!(text.contains("CQ DE Q0TEST Q0TEST K"), "{mode:?} {width}: {text}");
            assert!((middle_hz - tone).abs() < 2.0 && (1.2 * baud - 22.0).abs() < 0.4, "{mode:?} {width}: {got:?}");
        }
    }

    /// Nothing is made of what isn't Morse.
    #[test]
    fn hears_no_letters_in_other_sounds() {
        let mut g = Rng(9);
        let n = (40.0 * FS) as usize;
        let silent = |name: &str, x: Vec<f32>| {
            let got = heard(&x, 2_400);
            assert!(got.is_empty(), "{name}: {got:?}");
        };
        silent("noise", (0..n).map(|_| 0.2 * g.gauss()).collect());
        silent("a carrier", (0..n).map(|i| 0.2 * sine(800.0, i) as f32 + 0.02 * g.gauss()).collect());
        let voice = |t: f64| {
            let (pitch, mouth) = (130.0 + 25.0 * (TAU * 0.7 * t).sin(), 700.0 + 400.0 * (TAU * 1.9 * t).sin());
            let tone: f64 = (1..20).map(|k| (TAU * pitch * k as f64 * t).sin() / (1.0 + ((k as f64 * pitch - mouth) / 200.0).powi(2))).sum();
            tone * (TAU * 2.6 * t).sin().max(0.0)
        };
        silent("a voice", (0..n).map(|i| 0.2 * voice(i as f64 / FS) as f32 + 0.01 * g.gauss()).collect());
        for each_s in [0.02, 0.06, 0.15] {
            let keys: Vec<bool> = (0..(40.0 / each_s) as usize + 1).map(|_| g.gauss() > 0.0).collect();
            let on = |i: usize| keys[(i as f64 / FS / each_s) as usize];
            let one = (0..n).map(|i| if on(i) { 0.3 * sine(700.0, i) as f32 } else { 0.0 } + 0.01 * g.gauss()).collect();
            silent("a tone that comes and goes", one);
            let mut turned = 0.0;
            let two: Vec<f32> = (0..n)
                .map(|i| {
                    turned += TAU * if on(i) { 1_585.0 } else { 1_415.0 } / FS;
                    0.3 * turned.sin() as f32 + 0.02 * g.gauss()
                })
                .collect();
            silent("two tones", two);
        }
    }

    #[test]
    fn every_sign_has_its_own_code() {
        let tree = Tree::new();
        assert_eq!(tree.letter.iter().flatten().count(), CODE.len());
        assert!(tree.next.len() <= LONG);
    }
}
