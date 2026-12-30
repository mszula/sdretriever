//! SSTV: the still pictures that radio amateurs send as sound, on short waves in SSB and from the space station in FM.
//! A picture takes from half a minute to four, a line at a time.
//!
//! The pitch is the shade: 1500 Hz black, 2300 Hz white, and every line has a pulse of 1200 Hz. Before a picture 1900 Hz
//! for 0.6 s and seven bits with a parity say its mode (VIS). The modes differ in how long a line is and in what order it
//! has its colours: Martin and Scottie send green, blue and red, Robot and PD a grey picture and two of colour differences,
//! coarser ones. The times are those of colaclanth/sstv (`spec.py`) for the first three, and add up to Wikipedia's for PD.
//!
//! The way in is the sound of whatever is being listened to. A picture that was missed the beginning of is found by its
//! pulses: no two modes have them equally far apart. The pulses also say how the sender's clock differs from ours, or the
//! picture would lean.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::{ComplexDecimator, RealDecimator, lowpass};
use crate::fm::Mixer;

const BLACK_HZ: f64 = 1500.0;
const WHITE_HZ: f64 = 2300.0;
const SYNC_HZ: f64 = 1200.0;
const LEADER_HZ: f64 = 1900.0;
/// A bit of the header, s, and the pitches of a one and a nought.
const BIT_S: f64 = 0.03;
const ONE_HZ: f64 = 1100.0;
const NOUGHT_HZ: f64 = 1300.0;

/// What the pitch is measured at, about, and the band around `MIDDLE_HZ` that it is measured in.
const RATE: f64 = 12_000.0;
const MIDDLE_HZ: f64 = 1750.0;
const HALF_WIDTH_HZ: f64 = 850.0;
/// Pictures have nothing below this. What is there counts against a pulse: a tone has a weak copy at twice its pitch.
const LOW_HZ: f64 = 650.0;
/// The pitches a pulse is looked for at (a radio a bit off its frequency moves everything), over so long a time, and how
/// much of the sound has to be in one of them.
const PULSES_HZ: [f64; 3] = [SYNC_HZ - 60.0, SYNC_HZ, SYNC_HZ + 60.0];
const PULSE_S: f64 = 0.004;
const CLEAR: f32 = 0.5;
/// So much shorter than it is a pulse looks then.
const SHORTER_S: f64 = 0.4 * PULSE_S;
/// How often a header is looked for, s, and pulses.
const STEP_S: f64 = 0.002;
const LOOK_S: f64 = 0.5;
/// So much is kept when there is no picture: eight lines of the slowest mode.
const KEPT_S: f64 = 10.0;
/// Lines whose pulses have to be in their places, and how many of them, for a picture without a header.
const LINES: usize = 8;
const GOOD_LINES: usize = 7;
/// A pulse is looked for this far from its place, s, and one this far from the line through the others is left out.
const NEAR_S: f64 = 0.004;
const ASTRAY_S: f64 = 0.0008;
/// A dot is measured over this at least, s: the filter lets no more detail through.
const DOT_S: f64 = 0.0003;
/// The filter carries a jump of the pitch on for a while: the first and the last dots keep so far off what is beside their
/// scan, s. In a colour difference nobody sees it.
const GREY_S: f64 = 0.0005;
const COLOUR_S: f64 = 0.0012;
/// A picture is over when so many lines came without a pulse.
const LOST_LINES: usize = 12;
/// Fewer lines are no picture.
const LEAST_LINES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Colours {
    /// Green, blue, red, each `scan` long.
    Gbr,
    /// Grey, then both colour differences in half the time (Robot 72).
    Yuv,
    /// Grey, then one of the two by turns; the pitch between them says which (Robot 36).
    ByTurns,
    /// Grey, both differences, and grey of the next line (PD).
    Pairs,
}

#[derive(Debug)]
pub struct Mode {
    pub name: &'static str,
    vis: u8,
    pub width: usize,
    pub height: usize,
    /// From one pulse to the next, s, and how long a pulse is.
    line: f64,
    pulse: f64,
    /// Where in a line the pulse is, and where each scan begins, s.
    pulse_at: f64,
    scans: [f64; 4],
    /// How long the scan of a colour is, or of grey.
    scan: f64,
    colours: Colours,
}

const fn martin(name: &'static str, vis: u8, scan: f64) -> Mode {
    let (p, s) = (0.004862, 0.000572);
    let line = p + s + 3.0 * (scan + s);
    Mode {
        name, vis, width: 320, height: 256, line, pulse: p, pulse_at: 0.0, scan, colours: Colours::Gbr,
        scans: [p + s, p + 2.0 * s + scan, p + 3.0 * s + 2.0 * scan, 0.0],
    }
}

const fn scottie(name: &'static str, vis: u8, scan: f64) -> Mode {
    let (p, s) = (0.009, 0.0015);
    let line = p + 3.0 * (s + scan);
    Mode {
        name, vis, width: 320, height: 256, line, pulse: p, pulse_at: 2.0 * (s + scan), scan, colours: Colours::Gbr,
        scans: [s, 2.0 * s + scan, p + 3.0 * s + 2.0 * scan, 0.0],
    }
}

const fn pd(name: &'static str, vis: u8, width: usize, height: usize, scan: f64) -> Mode {
    let first = 0.02208;
    Mode {
        name, vis, width, height, line: first + 4.0 * scan, pulse: 0.02, pulse_at: 0.0, scan, colours: Colours::Pairs,
        scans: [first, first + scan, first + 2.0 * scan, first + 3.0 * scan],
    }
}

pub static MODES: [Mode; 14] = [
    martin("Martin 1", 44, 0.146432),
    martin("Martin 2", 40, 0.073216),
    scottie("Scottie 1", 60, 0.138240),
    scottie("Scottie 2", 56, 0.088064),
    scottie("Scottie DX", 76, 0.345600),
    Mode {
        name: "Robot 36", vis: 8, width: 320, height: 240, line: 0.15, pulse: 0.009, pulse_at: 0.0, scan: 0.088, colours: Colours::ByTurns,
        scans: [0.012, 0.106, 0.0, 0.0],
    },
    Mode {
        name: "Robot 72", vis: 12, width: 320, height: 240, line: 0.3, pulse: 0.009, pulse_at: 0.0, scan: 0.138, colours: Colours::Yuv,
        scans: [0.012, 0.156, 0.231, 0.0],
    },
    pd("PD 50", 93, 320, 256, 0.091520),
    pd("PD 90", 99, 320, 256, 0.170240),
    pd("PD 120", 95, 640, 496, 0.121600),
    pd("PD 160", 98, 512, 400, 0.195584),
    pd("PD 180", 96, 640, 496, 0.183040),
    pd("PD 240", 97, 640, 496, 0.244480),
    pd("PD 290", 94, 800, 616, 0.228800),
];

impl Mode {
    /// Rows of the picture that come with one pulse.
    fn rows(&self) -> usize {
        if self.colours == Colours::Pairs { 2 } else { 1 }
    }

    fn lines(&self) -> usize {
        self.height / self.rows()
    }

    /// Without its header, s.
    pub fn seconds(&self) -> f64 {
        self.lines() as f64 * self.line
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    /// Counts up within a decoder.
    pub id: u32,
    pub mode: &'static str,
    pub width: usize,
    /// Rows so far.
    pub height: usize,
    /// How long ago it began, s.
    pub age_s: f64,
    pub open: bool,
    /// From its first line to its last.
    pub whole: bool,
}

/// What is kept of the sound, sample by sample.
#[derive(Clone, Default)]
struct Sound {
    /// How the phase turns, as strong as the sound is: the pitch of a stretch is the angle of the sum.
    turns: Vec<Complex32>,
    /// How much of what is around is a pulse's pitch, 0 to 1. The last ones wait for what comes after them.
    pulses: Vec<f32>,
}

impl Sound {
    fn pulse(&self, i: isize) -> f32 {
        if i < 0 { 0.0 } else { self.pulses.get(i as usize).copied().unwrap_or(0.0) }
    }

    fn drop_first(&mut self, n: usize) {
        self.turns.drain(..n);
        self.pulses.drain(..n.min(self.pulses.len()));
    }

    fn from(&self, i: usize) -> Sound {
        Sound { turns: self.turns[i..].to_vec(), pulses: self.pulses[i.min(self.pulses.len())..].to_vec() }
    }
}

/// How much of the sound is a pulse's pitch, over `PULSE_S`.
struct Pulses {
    mixers: Vec<Mixer>,
    /// The last samples as each of the mixers leaves them, and their sums; the power.
    held: VecDeque<([Complex32; 3], f32)>,
    sums: [Complex64; 3],
    power: f64,
    long: usize,
}

impl Pulses {
    fn new(rate: f64) -> Self {
        Self {
            mixers: PULSES_HZ.iter().map(|hz| Mixer::new(hz - MIDDLE_HZ, rate)).collect(),
            held: VecDeque::new(),
            sums: [Complex64::default(); 3],
            power: 0.0,
            long: (PULSE_S * rate) as usize,
        }
    }

    /// `low`: the sound below that of pictures.
    fn process(&mut self, z: &[Complex32], low: &[f32], out: &mut Vec<f32>) {
        let moved: Vec<Vec<Complex32>> = self
            .mixers
            .iter_mut()
            .map(|m| {
                let mut x = z.to_vec();
                m.process(&mut x);
                x
            })
            .collect();
        let wide = |v: Complex32| Complex64::new(v.re as f64, v.im as f64);
        for (i, v) in z.iter().enumerate() {
            let now = ([moved[0][i], moved[1][i], moved[2][i]], v.norm_sqr() + low[i] * low[i] / 2.0);
            self.held.push_back(now);
            (0..3).for_each(|k| self.sums[k] += wide(now.0[k]));
            self.power += now.1 as f64;
            if self.held.len() <= self.long {
                // the first ones are for before the beginning
                if self.held.len() > self.long / 2 {
                    out.push(0.0);
                }
                continue;
            }
            let old = self.held.pop_front().unwrap();
            (0..3).for_each(|k| self.sums[k] -= wide(old.0[k]));
            self.power -= old.1 as f64;
            let best = self.sums.iter().map(|s| s.norm_sqr()).fold(0.0, f64::max);
            out.push(if self.power > 1e-9 { (best / (self.long as f64 * self.power)) as f32 } else { 0.0 });
        }
    }
}

/// A picture that is coming in.
struct Draft {
    id: u32,
    mode: &'static Mode,
    /// Where its first line begins, and how much longer than it should be a line is, both in samples.
    first: f64,
    longer: f64,
    /// How far off all pitches are, Hz.
    off: f64,
    /// What is kept of the sound begins with this sample.
    from: u64,
    sound: Sound,
    /// Lines looked at, and how far from their places the pulses were, in samples.
    lines: usize,
    pulses: Vec<(usize, f64)>,
    headed: bool,
    open: bool,
    whole: bool,
}

pub struct Decoder {
    mixer: Mixer,
    filter: ComplexDecimator,
    low: RealDecimator,
    rate: f64,
    before: Complex32,
    pulses: Pulses,
    /// The latest, and how many samples were before.
    sound: Sound,
    gone: u64,
    stepped: u64,
    looked: u64,
    /// The best end of a header so far: how well it fits, where, its mode and how far off.
    header: Option<(f64, f64, &'static Mode, f64)>,
    draft: Option<Draft>,
    /// Those that are over, and where the last one ended.
    done: VecDeque<(Picture, Vec<u8>)>,
    over: f64,
    next_id: u32,
}

impl Decoder {
    pub fn new(fs: f64) -> Self {
        let step = ((fs / RATE).round() as usize).max(1);
        let long = (3.3 * fs / 1000.0) as usize;
        Self {
            mixer: Mixer::new(MIDDLE_HZ, fs),
            filter: ComplexDecimator::new(lowpass(long, HALF_WIDTH_HZ + 250.0, fs), step),
            low: RealDecimator::new(lowpass(long, LOW_HZ, fs), step),
            rate: fs / step as f64,
            before: Complex32::default(),
            pulses: Pulses::new(fs / step as f64),
            sound: Sound::default(),
            gone: 0,
            stepped: 0,
            looked: 0,
            header: None,
            draft: None,
            done: VecDeque::new(),
            over: 0.0,
            next_id: 0,
        }
    }

    fn now(&self) -> u64 {
        self.gone + self.sound.turns.len() as u64
    }

    /// The picture that is coming in.
    pub fn picture(&self) -> Option<Picture> {
        self.draft.as_ref().and_then(|d| self.about(d))
    }

    /// The same as RGBA.
    pub fn image(&self) -> Vec<u8> {
        self.draft.as_ref().map(|d| d.image(self.rate)).unwrap_or_default()
    }

    /// The pictures that have ended since the last call, as RGBA.
    pub fn take(&mut self) -> Vec<(Picture, Vec<u8>)> {
        self.done.drain(..).collect()
    }

    /// The first of them.
    pub fn take_one(&mut self) -> Option<(Picture, Vec<u8>)> {
        self.done.pop_front()
    }

    fn about(&self, d: &Draft) -> Option<Picture> {
        // one found by its pulses has them in most lines
        (d.lines >= LEAST_LINES && (d.headed || 2 * d.pulses.len() >= d.lines)).then(|| Picture {
            id: d.id,
            mode: d.mode.name,
            width: d.mode.width,
            height: d.lines * d.mode.rows(),
            age_s: (self.now() as f64 - d.first) / self.rate,
            open: d.open,
            whole: d.whole,
        })
    }

    /// The listening is over: a picture that is coming in ends here.
    pub fn end(&mut self) {
        let Some(mut d) = self.draft.take() else { return };
        if !d.whole {
            d.lines = d.seen();
        }
        d.open = false;
        self.over = d.from as f64 + d.at(d.lines, 0.0, self.rate);
        if let Some(p) = self.about(&d) {
            self.done.push_back((p, d.image(self.rate)));
        }
    }

    pub fn push(&mut self, sound: &[f32]) {
        let mut x: Vec<Complex32> = sound.iter().map(|&v| Complex32::new(v, 0.0)).collect();
        self.mixer.process(&mut x);
        let mut z = Vec::new();
        self.filter.process(&x, &mut z);
        let mut low = Vec::new();
        self.low.process(sound, &mut low);
        let (begun, pulses) = (self.sound.turns.len(), self.sound.pulses.len());
        self.pulses.process(&z, &low, &mut self.sound.pulses);
        for v in z {
            self.sound.turns.push(v * self.before.conj());
            self.before = v;
        }
        if let Some(d) = &mut self.draft {
            d.sound.turns.extend_from_slice(&self.sound.turns[begun..]);
            d.sound.pulses.extend_from_slice(&self.sound.pulses[pulses..]);
            d.follow(self.rate);
            if !d.open {
                self.end();
            }
        }
        self.look_for_header();
        if (self.now() - self.looked) as f64 >= LOOK_S * self.rate {
            self.looked = self.now();
            if self.draft.is_none() {
                self.look_for_pulses();
            }
        }
        let extra = self.sound.turns.len().saturating_sub((KEPT_S * self.rate) as usize);
        self.sound.drop_first(extra);
        self.gone += extra as u64;
    }

    fn begin(&mut self, mode: &'static Mode, first: f64, off: f64, headed: bool) {
        self.end();
        self.next_id += 1;
        let from = (first as u64).saturating_sub((0.02 * self.rate) as u64).max(self.gone);
        let mut d = Draft {
            id: self.next_id, mode, first, longer: 0.0, off, from, sound: self.sound.from((from - self.gone) as usize),
            lines: 0, pulses: Vec::new(), headed, open: true, whole: false,
        };
        d.follow(self.rate);
        self.draft = Some(d);
    }

    /// Steps along the sound and asks whether a header ends there.
    fn look_for_header(&mut self) {
        let step = (STEP_S * self.rate) as u64;
        let long = (0.62 * self.rate) as u64;
        self.stepped = self.stepped.max(self.gone + long);
        while self.stepped <= self.now() {
            let end = (self.stepped - self.gone) as usize;
            match header_in(&self.sound.turns[end - long as usize..end], self.rate) {
                Some((fit, mode, off)) => {
                    if self.header.is_none_or(|h| fit > h.0) {
                        self.header = Some((fit, self.stepped as f64, mode, off));
                    }
                }
                None => {
                    if let Some((_, end, mode, off)) = self.header.take() {
                        // Scottie has a pulse before its first line, which has its own in the middle
                        let first = if mode.pulse_at > 0.0 { end + mode.pulse * self.rate } else { end };
                        self.begin(mode, first, off, true);
                    }
                }
            }
            self.stepped += step;
        }
    }

    /// Pulses as far apart as those of one of the modes.
    fn look_for_pulses(&mut self) {
        // the middle of each, how long it is, and its pitch
        let mut pulses: Vec<(f64, f64, f64)> = Vec::new();
        let mut from = None;
        // not those of the picture before
        let skip = (self.over as u64).saturating_sub(self.gone) as usize;
        for (i, &p) in self.sound.pulses.iter().enumerate().skip(skip) {
            if p > CLEAR {
                from.get_or_insert(i);
            } else if let Some(a) = from.take() {
                let long = (i - a) as f64 / self.rate;
                if long > 0.0015 {
                    pulses.push(((a + i) as f64 / 2.0 / self.rate, long + SHORTER_S, pitch(&self.sound.turns[a..i], self.rate)));
                }
            }
        }
        let Some(&last) = pulses.last() else { return };
        let mut modes: Vec<&'static Mode> = MODES.iter().collect();
        modes.sort_by(|a, b| a.line.total_cmp(&b.line));
        for mode in modes {
            let fits = |p: &(f64, f64, f64)| (0.6..1.4).contains(&(p.1 / mode.pulse));
            let there: Vec<&(f64, f64, f64)> = (0..LINES)
                .filter_map(|k| {
                    let at = last.0 - k as f64 * mode.line;
                    pulses.iter().find(|p| (p.0 - at).abs() < 0.001 + 0.0006 * k as f64 * mode.line && fits(p))
                })
                .collect();
            if there.len() < GOOD_LINES {
                continue;
            }
            let off = there.iter().map(|p| p.2).sum::<f64>() / there.len() as f64 - SYNC_HZ;
            let mut first = there.iter().map(|p| p.0).fold(f64::MAX, f64::min) - mode.pulse_at - mode.pulse / 2.0;
            // a line that begins before what is kept, or in the picture before
            if first * self.rate < skip as f64 {
                first += mode.line;
            }
            self.begin(mode, self.gone as f64 + first * self.rate, off, false);
            return;
        }
    }
}

/// The mean pitch of a stretch, Hz.
fn pitch(turns: &[Complex32], rate: f64) -> f64 {
    turns.iter().sum::<Complex32>().arg() as f64 * rate / TAU + MIDDLE_HZ
}

/// How well a header fits that ends where `turns` do, the mode that it says, and how far off its pitches are.
fn header_in(turns: &[Complex32], rate: f64) -> Option<(f64, &'static Mode, f64)> {
    let n = turns.len();
    let cell = |k: usize| &turns[n - ((10 - k) as f64 * BIT_S * rate) as usize..n - ((9 - k) as f64 * BIT_S * rate) as usize];
    let inner = |k: usize| {
        let c = cell(k);
        pitch(&c[c.len() / 5..c.len() - c.len() / 5], rate)
    };
    let near = |v: f64, hz: f64| (v - hz).abs() < 80.0;
    // the cheapest first: this is asked five hundred times a second
    if (inner(9) - SYNC_HZ).abs() > 230.0 {
        return None;
    }
    let leader = &turns[n - (0.56 * rate) as usize..n - (0.31 * rate) as usize];
    let off = pitch(leader, rate) - LEADER_HZ;
    let pieces = leader.chunks_exact((0.01 * rate) as usize).map(|c| (pitch(c, rate) - off - LEADER_HZ).abs() < 60.0);
    if off.abs() > 150.0 || pieces.clone().filter(|p| *p).count() * 10 < pieces.count() * 8 {
        return None;
    }
    if !near(inner(0) - off, SYNC_HZ) || !near(inner(9) - off, SYNC_HZ) {
        return None;
    }
    let mut byte = 0u8;
    for k in 0..8 {
        let v = inner(k + 1) - off;
        if near(v, ONE_HZ) && v < SYNC_HZ {
            byte |= 1 << k;
        } else if !near(v, NOUGHT_HZ) {
            return None;
        }
    }
    if byte.count_ones() % 2 != 0 {
        return None;
    }
    let mode = MODES.iter().find(|m| m.vis == byte & 0x7f)?;
    // best where the edges are in their places: beside them a cell has some of another pitch
    let astray = |turns: &[Complex32], hz: f64| {
        let turn = Complex32::from_polar(1.0, (-TAU * (hz + off - MIDDLE_HZ) / rate) as f32);
        (turns.iter().sum::<Complex32>() * turn).im.abs() as f64
    };
    let fit = (0..10)
        .map(|k| astray(cell(k), if k == 0 || k == 9 { SYNC_HZ } else if byte >> (k - 1) & 1 == 1 { ONE_HZ } else { NOUGHT_HZ }))
        .sum::<f64>()
        + astray(&turns[n - (0.32 * rate) as usize..n - (0.3 * rate) as usize], LEADER_HZ);
    Some((-fit, mode, off))
}

impl Draft {
    /// Where a moment of a line is, in the samples kept.
    fn at(&self, line: usize, s: f64, rate: f64) -> f64 {
        self.first - self.from as f64 + line as f64 * (self.mode.line * rate + self.longer) + s * rate
    }

    /// Takes the lines that are there whole.
    fn follow(&mut self, rate: f64) {
        while self.open && self.at(self.lines + 1, 3.0 * NEAR_S, rate) < self.sound.pulses.len() as f64 {
            if let Some(off) = self.pulse_of(self.lines, rate) {
                let lean = self.lines as f64 * self.longer;
                self.pulses.push((self.lines, off + lean));
                self.fit(rate);
            }
            self.lines += 1;
            if self.lines >= self.mode.lines() {
                // one with few pulses in it was not there to its end
                (self.open, self.whole) = (false, self.headed && self.lines - self.seen() < LOST_LINES);
            } else if self.lines - self.seen() >= LOST_LINES {
                self.open = false;
            }
        }
    }

    /// Lines up to the last one with a pulse.
    fn seen(&self) -> usize {
        self.pulses.last().map_or(0, |p| p.0 + 1)
    }

    /// How far from its place the pulse of a line is, samples.
    fn pulse_of(&self, line: usize, rate: f64) -> Option<f64> {
        let middle = self.at(line, self.mode.pulse_at + self.mode.pulse / 2.0, rate);
        let seen = (self.mode.pulse - SHORTER_S) * rate;
        // as long as it looks, less what is beside it
        let (half, beside) = ((seen / 2.0) as isize, (0.0015 * rate) as isize);
        let mean = |a: isize, b: isize| (a..b).map(|i| self.sound.pulse(i)).sum::<f32>() / (b - a) as f32;
        // a header's end is not known as well as the place of a line after others
        let near = (if self.pulses.len() < 5 { 2.0 * NEAR_S } else { NEAR_S } * rate) as isize;
        let at = middle.round() as isize;
        let (score, inside, s) = (-near..=near)
            .map(|s| {
                let (a, b) = (at + s - half, at + s + half + 1);
                let inside = mean(a, b);
                (inside - (mean(a - beside, a) + mean(b, b + beside)) / 2.0, inside, s)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        (inside > CLEAR && score > 0.2).then_some((at + s) as f64 - middle)
    }

    /// Lays a line through the places of the pulses: how much longer than it should be a line is, and where the first began.
    fn fit(&mut self, rate: f64) {
        if self.pulses.len() < 10 {
            // a header's end is known to a few milliseconds, the pulses are better
            if self.pulses.len() == 5 {
                let mut off: Vec<f64> = self.pulses.iter().map(|p| p.1).collect();
                off.sort_by(f64::total_cmp);
                self.first += off[2];
                self.pulses.iter_mut().for_each(|p| p.1 -= off[2]);
            }
            return;
        }
        let through = |places: &[(usize, f64)]| {
            let n = places.len() as f64;
            let (sx, sy) = places.iter().fold((0.0, 0.0), |s, p| (s.0 + p.0 as f64, s.1 + p.1));
            let (mx, my) = (sx / n, sy / n);
            let (xx, xy) = places.iter().fold((0.0, 0.0), |s, p| {
                let x = p.0 as f64 - mx;
                (s.0 + x * x, s.1 + x * (p.1 - my))
            });
            (xy / xx, my - xy / xx * mx)
        };
        let (mut longer, mut begin) = through(&self.pulses);
        for _ in 0..2 {
            let good: Vec<(usize, f64)> =
                self.pulses.iter().filter(|p| (p.1 - begin - longer * p.0 as f64).abs() < ASTRAY_S * rate).copied().collect();
            if good.len() >= 8 {
                (longer, begin) = through(&good);
            }
        }
        self.longer = longer;
        self.first += begin;
        self.pulses.iter_mut().for_each(|p| p.1 -= begin);
    }

    fn image(&self, rate: f64) -> Vec<u8> {
        let mode = self.mode;
        let (width, rows) = (mode.width, mode.rows());
        // the pitch of any stretch from the sums up to its ends
        let mut run = Vec::with_capacity(self.sound.turns.len() + 1);
        run.push(Complex64::default());
        for v in &self.sound.turns {
            run.push(run[run.len() - 1] + Complex64::new(v.re as f64, v.im as f64));
        }
        let upto = |t: f64| {
            let t = t.clamp(0.0, (run.len() - 1) as f64);
            let i = t as usize;
            run[i] + (run[(i + 1).min(run.len() - 1)] - run[i]) * t.fract()
        };
        let pitch = |a: f64, b: f64| (upto(b) - upto(a)).arg() * rate / TAU + MIDDLE_HZ;
        let scan = |line: usize, from: f64, long: f64, beside: f64| -> Vec<f64> {
            let (a, step) = (self.at(line, from, rate), long * rate / width as f64);
            let half = step.max(DOT_S * rate) / 2.0;
            let edge = half + beside * rate;
            (0..width)
                .map(|x| {
                    let middle = (a + (x as f64 + 0.5) * step).clamp(a + edge, a + long * rate - edge);
                    (pitch(middle - half, middle + half) - self.off - BLACK_HZ) / (WHITE_HZ - BLACK_HZ) * 255.0
                })
                .collect()
        };
        let mut out = vec![255u8; 4 * width * self.lines * rows];
        let mut put = |row: usize, x: usize, r: f64, g: f64, b: f64| {
            let o = 4 * (row * width + x);
            for (k, v) in [r, g, b].into_iter().enumerate() {
                out[o + k] = v.clamp(0.0, 255.0) as u8;
            }
        };
        let rgb = |y: f64, red: f64, blue: f64| {
            let (r, b) = (red - 128.0, blue - 128.0);
            (y + 1.402 * r, y - 0.714 * r - 0.344 * b, y + 1.772 * b)
        };
        let [a, b, c, d] = mode.scans;
        // Robot 36: whether lines with an even number have the red difference, as they do from its beginning
        let red_first = mode.colours != Colours::ByTurns || {
            let votes = (0..self.lines).filter(|&l| {
                let blue = pitch(self.at(l, 0.101, rate), self.at(l, 0.104, rate)) - self.off > 1900.0;
                blue == (l % 2 == 1)
            });
            votes.count() * 2 >= self.lines
        };
        let mut before: Option<Vec<f64>> = None;
        for l in 0..self.lines {
            match mode.colours {
                Colours::Gbr => {
                    let (g, b, r) = (scan(l, a, mode.scan, GREY_S), scan(l, b, mode.scan, GREY_S), scan(l, c, mode.scan, GREY_S));
                    (0..width).for_each(|x| put(l, x, r[x], g[x], b[x]));
                }
                Colours::Yuv => {
                    let y = scan(l, a, mode.scan, GREY_S);
                    let (red, blue) = (scan(l, b, mode.scan / 2.0, COLOUR_S), scan(l, c, mode.scan / 2.0, COLOUR_S));
                    for x in 0..width {
                        let (r, g, b) = rgb(y[x], red[x], blue[x]);
                        put(l, x, r, g, b);
                    }
                }
                Colours::ByTurns => {
                    let (y, one) = (scan(l, a, mode.scan, GREY_S), scan(l, b, mode.scan / 2.0, COLOUR_S));
                    let other = before.take().unwrap_or_else(|| if self.lines > 1 { scan(1, b, mode.scan / 2.0, COLOUR_S) } else { one.clone() });
                    let (red, blue) = if (l % 2 == 0) == red_first { (&one, &other) } else { (&other, &one) };
                    for x in 0..width {
                        let (r, g, b) = rgb(y[x], red[x], blue[x]);
                        put(l, x, r, g, b);
                    }
                    before = Some(one);
                }
                Colours::Pairs => {
                    let (red, blue) = (scan(l, b, mode.scan, COLOUR_S), scan(l, c, mode.scan, COLOUR_S));
                    for (k, from) in [a, d].into_iter().enumerate() {
                        let y = scan(l, from, mode.scan, GREY_S);
                        for x in 0..width {
                            let (r, g, b) = rgb(y[x], red[x], blue[x]);
                            put(2 * l + k, x, r, g, b);
                        }
                    }
                }
            }
        }
        out
    }
}

// ---------- a sender, for tests and the demo ----------

/// A picture that nobody took: a sunset over a sea, bars of colour under it. `x` and `y` from 0 to 1.
pub fn sunset(x: f64, y: f64) -> [f64; 3] {
    const BARS: [[f64; 3]; 8] = [
        [235.0, 235.0, 235.0], [235.0, 235.0, 16.0], [16.0, 235.0, 235.0], [16.0, 235.0, 16.0],
        [235.0, 16.0, 235.0], [235.0, 16.0, 16.0], [16.0, 16.0, 235.0], [16.0, 16.0, 16.0],
    ];
    if y > 0.85 {
        return BARS[((x * 8.0) as usize).min(7)];
    }
    let (dx, dy) = (x - 0.62, (y - 0.5) * 0.8);
    let far = (dx * dx + dy * dy).sqrt();
    if y < 0.55 {
        if far < 0.09 {
            return [255.0, 226.0, 120.0];
        }
        let t = y / 0.55;
        return [40.0 + 200.0 * t, 40.0 + 80.0 * t, 110.0 - 20.0 * t];
    }
    let glitter = (1.0 - (dx.abs() / (0.05 + 0.5 * (y - 0.55))).min(1.0)) * (0.5 + 0.5 * (y * 190.0).sin());
    [20.0 + 210.0 * glitter, 40.0 + 130.0 * glitter, 80.0 + 30.0 * glitter]
}

/// Sends pictures as sound, one after another.
pub struct Sender {
    mode: &'static Mode,
    picture: fn(f64, f64) -> [f64; 3],
    fs: f64,
    /// Seconds of silence after each.
    pause: f64,
    ppm: f64,
    off_hz: f64,
    samples: u64,
    phase: f64,
}

const HEADER_S: f64 = 0.91;

impl Sender {
    pub fn new(mode: &str, picture: fn(f64, f64) -> [f64; 3], fs: f64, pause: f64, ppm: f64, off_hz: f64) -> Self {
        let mode = MODES.iter().find(|m| m.name == mode).unwrap_or(&MODES[0]);
        Self { mode, picture, fs, pause, ppm, off_hz, samples: 0, phase: 0.0 }
    }

    /// How long one takes with its pause, s.
    pub fn every(&self) -> f64 {
        0.1 + HEADER_S + 0.009 + self.mode.seconds() + self.pause
    }

    pub fn skip(&mut self, seconds: f64) {
        self.samples += (seconds * self.fs) as u64;
    }

    /// The next `n` samples, full scale 1.
    pub fn next(&mut self, n: usize) -> Vec<f32> {
        (0..n)
            .map(|_| {
                let t = self.samples as f64 / self.fs * (1.0 + self.ppm * 1e-6);
                self.samples += 1;
                let Some(hz) = self.pitch(t % self.every()) else { return 0.0 };
                self.phase = (self.phase + TAU * (hz + self.off_hz) / self.fs) % TAU;
                self.phase.sin() as f32
            })
            .collect()
    }

    fn pitch(&self, t: f64) -> Option<f64> {
        let m = self.mode;
        let t = t - 0.1;
        if t < 0.0 {
            return None;
        }
        if t < 0.61 {
            return Some(if (0.3..0.31).contains(&t) { SYNC_HZ } else { LEADER_HZ });
        }
        let bit = ((t - 0.61) / BIT_S) as u32;
        if bit < 10 {
            let byte = m.vis | ((m.vis.count_ones() % 2) as u8) << 7;
            return Some(if bit == 0 || bit == 9 { SYNC_HZ } else if byte >> (bit - 1) & 1 == 1 { ONE_HZ } else { NOUGHT_HZ });
        }
        let mut t = t - HEADER_S;
        if m.pulse_at > 0.0 {
            if t < m.pulse {
                return Some(SYNC_HZ);
            }
            t -= m.pulse;
        }
        let line = (t / m.line) as usize;
        if line >= m.lines() {
            return None;
        }
        let s = t - line as f64 * m.line;
        if s >= m.pulse_at && s < m.pulse_at + m.pulse {
            return Some(SYNC_HZ);
        }
        let shade = |v: f64| BLACK_HZ + v / 255.0 * (WHITE_HZ - BLACK_HZ);
        let place = |k: usize, long: f64| {
            let p = (s - m.scans[k]) / long;
            (0.0..1.0).contains(&p).then(|| ((p * m.width as f64).floor() + 0.5) / m.width as f64)
        };
        let colour = |x: f64, row: usize| (self.picture)(x, (row as f64 + 0.5) / m.height as f64);
        let grey = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
        let red = |c: [f64; 3]| 128.0 + 0.713 * (c[0] - grey(c));
        let blue = |c: [f64; 3]| 128.0 + 0.564 * (c[2] - grey(c));
        Some(match m.colours {
            Colours::Gbr => (0..3).find_map(|k| place(k, m.scan).map(|x| shade(colour(x, line)[[1, 2, 0][k]]))).unwrap_or(BLACK_HZ),
            Colours::Yuv => {
                if let Some(x) = place(0, m.scan) {
                    shade(grey(colour(x, line)))
                } else if let Some(x) = place(1, m.scan / 2.0) {
                    shade(red(colour(x, line)))
                } else {
                    place(2, m.scan / 2.0).map_or(BLACK_HZ, |x| shade(blue(colour(x, line))))
                }
            }
            Colours::ByTurns => {
                if let Some(x) = place(0, m.scan) {
                    shade(grey(colour(x, line)))
                } else if let Some(x) = place(1, m.scan / 2.0) {
                    let c = colour(x, line);
                    shade(if line % 2 == 0 { red(c) } else { blue(c) })
                } else if (0.1..0.1045).contains(&s) && line % 2 == 1 {
                    WHITE_HZ
                } else if s >= 0.1045 {
                    LEADER_HZ
                } else {
                    BLACK_HZ
                }
            }
            Colours::Pairs => (0..4)
                .find_map(|k| {
                    place(k, m.scan).map(|x| {
                        let c = colour(x, 2 * line + (k == 3) as usize);
                        shade(match k {
                            1 => red(c),
                            2 => blue(c),
                            _ => grey(c),
                        })
                    })
                })
                .unwrap_or(BLACK_HZ),
        })
    }
}

/// One on the air: in FM, or in SSB (USB), where the sound moves the carrier itself. With noise, as IQ.
pub struct Transmitter {
    sender: Sender,
    fs: f64,
    offset_hz: f64,
    fm: bool,
    /// The sound's sample that is on, and its pitch.
    sound: f32,
    pitch: Option<f64>,
    heard: Option<u64>,
    /// Samples sent, and phase.
    sent: u64,
    phase: f64,
    noise: crate::voice::Lcg,
}

const SOUND_FS: f64 = 24e3;
const DEVIATION_HZ: f64 = 3e3;

impl Transmitter {
    pub fn new(mode: &str, fm: bool, fs: f64, offset_hz: f64, pause: f64) -> Self {
        let sender = Sender::new(mode, sunset, SOUND_FS, pause, 40.0, 20.0);
        Self { sender, fs, offset_hz, fm, sound: 0.0, pitch: None, heard: None, sent: 0, phase: 0.0, noise: crate::voice::Lcg(77) }
    }

    pub fn next(&mut self, n: usize) -> Vec<Complex32> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let now = Some((self.sent as f64 * SOUND_FS / self.fs) as u64);
            if now != self.heard {
                self.heard = now;
                let t = self.sender.samples as f64 / SOUND_FS * (1.0 + self.sender.ppm * 1e-6);
                self.pitch = self.sender.pitch(t % self.sender.every()).map(|hz| hz + self.sender.off_hz);
                self.sound = self.sender.next(1)[0];
            }
            self.sent += 1;
            let hz = self.offset_hz + if self.fm { DEVIATION_HZ * self.sound as f64 } else { self.pitch.unwrap_or(0.0) };
            self.phase = (self.phase + TAU * hz / self.fs) % TAU;
            let strong = if self.fm || self.pitch.is_some() { 0.3 } else { 0.0 };
            let noise = Complex32::new(self.noise.next(), self.noise.next()) * 0.05;
            out.push(Complex32::from_polar(strong, self.phase as f32) + noise);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 24e3;

    fn hear(d: &mut Decoder, s: &mut Sender, seconds: f64, noise: f32, seed: u64) {
        let mut g = crate::ofdm::synth::Rng(seed);
        for _ in 0..(seconds * 10.0).ceil() as usize {
            let x: Vec<f32> = s.next(FS as usize / 10).iter().map(|v| 0.3 * v + noise * g.gauss()).collect();
            d.push(&x);
        }
    }

    /// How far the picture is from the one sent, its first row being `row` of that, over all colours.
    fn away(rgba: &[u8], m: &Mode, row: usize) -> f64 {
        let (mut sum, mut n) = (0f64, 0f64);
        for (k, px) in rgba.chunks_exact(4).enumerate() {
            let (x, y) = (k % m.width, k / m.width + row);
            let c = sunset((x as f64 + 0.5) / m.width as f64, (y as f64 + 0.5) / m.height as f64);
            sum += (0..3).map(|i| (px[i] as f64 - c[i]).abs()).sum::<f64>();
            n += 3.0;
        }
        sum / n
    }

    #[test]
    fn the_modes_take_as_long_as_they_should() {
        let seconds = |name: &str| MODES.iter().find(|m| m.name == name).unwrap().seconds();
        for (name, s) in [
            ("Martin 1", 114.3), ("Martin 2", 58.1), ("Scottie 1", 109.6), ("Scottie 2", 71.1), ("Scottie DX", 268.9), ("Robot 36", 36.0),
            ("Robot 72", 72.0), ("PD 50", 49.7), ("PD 90", 90.0), ("PD 120", 126.1), ("PD 160", 160.9), ("PD 180", 187.1),
            ("PD 240", 248.0), ("PD 290", 288.7),
        ] {
            assert!((seconds(name) - s).abs() < 0.06, "{name}: {}", seconds(name));
        }
    }

    #[test]
    fn every_mode_from_its_header() {
        for (k, m) in MODES.iter().enumerate() {
            let ppm = [180.0, -120.0, 0.0][k % 3];
            let mut s = Sender::new(m.name, sunset, FS, 1.0, ppm, [40.0, -60.0, 100.0, 0.0, -100.0][k % 5]);
            let mut d = Decoder::new(FS);
            let every = s.every();
            hear(&mut d, &mut s, every, 0.02, k as u64 + 1);
            let all = d.take();
            let (p, image) = all.first().unwrap_or_else(|| panic!("{} not found", m.name));
            assert!((p.mode, p.whole, p.open, p.height, p.id, all.len()) == (m.name, true, false, m.height, 1, 1), "{p:?}");
            let far = away(image, m, 0);
            println!("{} {far:.1}", m.name);
            assert!(far < 14.0, "{}: {far}", m.name);
        }
    }

    #[test]
    fn where_a_header_ends() {
        for seed in 0..40 {
            let mode = &MODES[seed as usize % MODES.len()];
            let mut s = Sender::new(mode.name, sunset, FS, 1.0, 0.0, [-100.0, -40.0, 0.0, 30.0, 90.0][seed as usize % 5]);
            // not in step with ours
            s.skip(seed as f64 * 0.00037);
            let mut d = Decoder::new(FS);
            hear(&mut d, &mut s, 1.4, 0.04, seed);
            let began = d.draft.as_ref().filter(|d| d.headed && d.mode.vis == mode.vis).map(|d| d.first / d_rate());
            let late = began.unwrap_or_else(|| panic!("{} {seed}", mode.name)) - (1.01 - seed as f64 * 0.00037) - mode.pulse_at.min(mode.pulse);
            // the filter's delay is in it
            assert!((-0.001..0.004).contains(&late), "{} {seed}: {late}", mode.name);
        }
    }

    fn d_rate() -> f64 {
        Decoder::new(FS).rate
    }

    #[test]
    fn from_the_middle_by_the_pulses() {
        for (name, from) in [("Martin 1", 30.3), ("Scottie 2", 20.1), ("Robot 36", 9.07), ("Robot 72", 20.0), ("PD 120", 50.0), ("PD 180", 61.0)] {
            let m = MODES.iter().find(|m| m.name == name).unwrap();
            let mut s = Sender::new(name, sunset, FS, 1.0, 90.0, 30.0);
            s.skip(from);
            let mut d = Decoder::new(FS);
            let left = s.every() - from;
            hear(&mut d, &mut s, left + 6.0, 0.02, 5);
            let all = d.take();
            let (p, image) = all.first().unwrap_or_else(|| panic!("{name} not found"));
            assert!(p.mode == name && !p.whole && !p.open && all.len() == 1, "{p:?}");
            // it ends with the last line
            let row = m.height - p.height;
            assert!((row as f64 / m.rows() as f64 * m.line - (from - 1.0)).abs() < 2.0 * m.line, "{name}: {row}");
            let far = away(image, m, row);
            println!("{name} {far:.1}");
            assert!(far < 16.0, "{name}: {far}");
        }
    }

    /// `cargo test --profile ci --lib -- sstv::tests::how_weak --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_weak() {
        for db in [20.0, 15.0, 12.0, 10.0, 8.0, 6.0, 4.0, 2.0, 0.0f32] {
            // the noise in 3 kHz of the 12 that the sound has, the sender's power being 0.045
            let noise = (0.045 * 4.0 / 10f32.powf(db / 10.0)).sqrt();
            for name in ["Martin 1", "Scottie 1", "Robot 36", "PD 120"] {
                let m = MODES.iter().find(|m| m.name == name).unwrap();
                let mut s = Sender::new(name, sunset, FS, 1.0, 60.0, 30.0);
                let mut d = Decoder::new(FS);
                let every = s.every();
                hear(&mut d, &mut s, every, noise, 3);
                d.end();
                let all = d.take();
                let far: Vec<(bool, usize, i32)> = all.iter().map(|(p, i)| (p.whole, p.height, away(i, m, 0) as i32)).collect();
                println!("{db} dB {name}: {far:?}");
            }
        }
    }

    #[test]
    fn through_the_receiver_in_fm_and_ssb() {
        use crate::receiver::{Mode as Listen, Receiver, Squelch};
        let fs = 240e3;
        for (fm, mode, wide) in [(true, Listen::Nfm, 12.5e3), (false, Listen::Usb, 2.8e3)] {
            let mut tx = Transmitter::new("Robot 36", fm, fs, 50e3, 1.0);
            let mut rx = Receiver::new(fs, 50e3, mode, wide, Squelch::Off);
            let mut d = Decoder::new(rx.audio_rate);
            let mut coming = 0;
            for _ in 0..390 {
                d.push(&rx.process(&tx.next(24_000)));
                coming += d.picture().is_some_and(|p| p.open) as usize;
            }
            let all = d.take();
            assert!(all.len() == 1 && all[0].0.whole && all[0].0.mode == "Robot 36" && coming > 300, "{fm} {coming} {:?}", all.first().map(|p| &p.0));
            let far = away(&all[0].1, &MODES[5], 0);
            println!("Robot 36 through the receiver {far:.1}");
            assert!(far < 6.0, "{far}");
            // no dash in the even sky, and nothing at the edges
            for (k, px) in all[0].1.chunks_exact(4).enumerate().take(320 * 80) {
                let c = sunset((k % 320) as f64 / 320.0, (k / 320) as f64 / 240.0);
                assert!((0..3).all(|i| (px[i] as f64 - c[i]).abs() < 25.0), "{} {}: {px:?} {c:?}", k % 320, k / 320);
            }
        }
    }

    #[test]
    fn nothing_from_a_time_station() {
        // WWV's pause before a minute has only its code of 100 Hz, and the steps of eight bits make a weak copy of it at the
        // pitch of the pulses
        let fs = 2.28e6;
        let mut tx = crate::wwv::Transmitter::new("WWV", fs, 300e3, 1_798_597_900);
        let mut rx = crate::receiver::Receiver::new(fs, 300e3, crate::receiver::Mode::Am, 8e3, crate::receiver::Squelch::Off);
        let mut d = Decoder::new(rx.audio_rate);
        for _ in 0..140 {
            let step = |v: f32| (v * 128.0).round() / 128.0;
            let x: Vec<Complex32> = tx.next(228_000).iter().map(|v| Complex32::new(step(v.re), step(v.im))).collect();
            d.push(&rx.process(&x));
            assert!(d.draft.is_none());
        }
    }

    #[test]
    fn nothing_from_noise_tones_or_speech() {
        let mut g = crate::ofdm::synth::Rng(9);
        let mut d = Decoder::new(FS);
        let mut phase = 0f64;
        for i in 0..(120.0 * FS) as usize / 2400 {
            let t = i as f64 / 10.0;
            let x: Vec<f32> = (0..2400)
                .map(|k| {
                    let s = t + k as f64 / FS;
                    // noise, whistles that slide, pips of 1200 Hz twice a second, something like syllables
                    let hz = match (t / 30.0) as usize {
                        0 => 0.0,
                        1 => 1500.0 + 700.0 * (TAU * 1.3 * s).sin(),
                        2 => if (s * 2.0).fract() < 0.02 { 1200.0 } else { 0.0 },
                        _ => 1200.0 + 500.0 * (TAU * 4.1 * s).sin() * (TAU * 0.37 * s).cos(),
                    };
                    phase = (phase + TAU * hz / FS) % TAU;
                    0.3 * phase.sin() as f32 + 0.05 * g.gauss()
                })
                .collect();
            d.push(&x);
            assert!(d.draft.is_none(), "{t} s");
        }
    }
}
