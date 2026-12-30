//! Meteors, by the echoes of a transmitter too far away to be heard itself. A meteor leaves a trail of ionised air some
//! 100 km up. For a moment, or for some seconds, it is a mirror for VHF, and the steady carrier of a radar beyond the
//! horizon comes back from it: a line in the spectrum within a few tens of hertz of where the radar sends.
//!
//! Nothing in an echo says that it is one, so this doesn't recognise a signal. It counts what comes and goes the way
//! echoes do, where the listener knows such a carrier is. What it leaves out: lines that stay (the radio's own, a direct
//! path), lines that drift for longer than a trail lasts (satellites, aircraft), clicks and speech, and what comes back
//! by the clock.

use std::collections::VecDeque;
use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::narrow::Narrow;

const RATE: usize = 8000;
/// 64 ms, about as long as a short echo lasts: longer ones would thin it out.
const N: usize = 512;
const HOP: usize = N / 4;
const HOP_S: f64 = HOP as f64 / RATE as f64;
const BIN_HZ: f64 = RATE as f64 / N as f64;
/// Bins on either side of the middle, ±3.5 kHz: a HackRF's clock may be 20 ppm off, and that is 2.9 kHz at 143 MHz.
const SIDE: usize = 224;
const BINS: usize = 2 * SIDE;
/// How far over the noise's mean a line has to be to begin an echo: noise alone gets there once in 30 hours.
const BEGINS: f32 = 22.0;
/// And to go on with one, near where it was.
const GOES_ON: f32 = 7.0;
/// Bins that a line may move from one step to the next.
const REACH: usize = 3;
/// A trail fades and comes back while the wind bends it; so long a pause is still the same one.
const PAUSE_S: f64 = 1.0;
/// The echo of the meteor's head comes first, shifted by kilohertz, and the trail's right after it.
const HEAD_S: f64 = 0.3;
const SAME_HZ: f64 = 100.0;
/// Trails that last longer are rare, aeroplanes and lines of the radio's own are not.
const LONGEST_S: f64 = 30.0;
/// What comes back there within this after one of those is a piece of it.
const RETURNS_S: f64 = 10.0;
/// And a line that lasts this long is part of the noise.
const STAYS_S: f64 = 300.0;
/// A satellite's line runs through hundreds of hertz a second, a trail in the wind through a few.
const DRIFT_HZ_S: f64 = 12.0;
const DRIFT_HZ: f64 = 60.0;
/// Speech and data fill the spectrum, and leave a bare carrier when they pause or end: a second with so many steps in it
/// that hold more than this times what the quietest quarter does, beside the two strongest lines. A fast head smears over
/// as much, but not for so long.
const FULL: f32 = 1.5;
const FULL_STEPS: usize = 20;
const FULL_S: f64 = 1.0;
/// Bins that a strong line takes up.
const LINE: usize = 12;
/// Seconds in which the noise's mean follows a change.
const FOLLOWS_S: f64 = 15.0;
/// What the first noise is taken from.
const WARM: usize = 64;
/// Echoes at even times: this many in a row, each within this part of the period.
const BEATS: usize = 5;
const EVEN: f64 = 0.04;

/// The spectrum as it goes, for the eye: a column every 64 ms, from the lowest frequency up, 62.5 Hz a row.
pub const ROWS: usize = BINS / 4;
pub const COLUMN_S: f64 = 4.0 * HOP_S;
pub const SPAN_HZ: f64 = BINS as f64 * BIN_HZ;

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Echo {
    /// Seconds of the stream.
    pub at_s: f64,
    pub for_s: f64,
    /// Where most of it was.
    pub hz: f64,
    /// Over the noise in 23 Hz at its strongest.
    pub db: f32,
}

/// What is new since the last one.
#[derive(Clone, Debug, Default, Serialize)]
pub struct News {
    pub echoes: Vec<Echo>,
    /// Echoes given before, by when they began, that turned out to come by the clock.
    pub gone: Vec<f64>,
}

/// A line while it lasts.
struct Line {
    first: u64,
    last: u64,
    bin: usize,
    /// Where it was and how strong, step by step.
    path: Vec<(u64, f64, f32)>,
    /// Steps with other lines beside it.
    crowded: usize,
}

/// Something at even times.
struct Beat {
    hz: f64,
    every_s: f64,
    last_s: f64,
}

pub struct Listener {
    fs: f64,
    samples: u64,
    near_hz: f64,
    narrow: Narrow,
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// Steps done.
    step: u64,
    warm: Vec<Vec<f32>>,
    floor: Vec<f32>,
    level: f32,
    lines: Vec<Line>,
    /// Ended, but the trail may come back or the head's trail may still come.
    ended: Vec<Echo>,
    /// Where something was for too long, and when it was last.
    long: Vec<(f64, f64)>,
    /// When the spectrum was full.
    full: VecDeque<f64>,
    past: VecDeque<Echo>,
    beats: Vec<Beat>,
    news: News,
    column: Vec<f32>,
    strip: Vec<u8>,
}

fn median(x: &[f32]) -> f32 {
    let mut v = x.to_vec();
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

impl Listener {
    /// Echoes of a carrier at `hz`, from a stream tuned to `center_hz`.
    pub fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        let window = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * (i as f32 + 0.5) / N as f32).cos()).collect();
        Self {
            fs,
            samples: 0,
            near_hz: hz,
            narrow: Narrow::new(fs, hz - center_hz, RATE, 0.0),
            fft: FftPlanner::new().plan_fft_forward(N),
            window,
            step: 0,
            warm: Vec::new(),
            floor: Vec::new(),
            level: 0.0,
            lines: Vec::new(),
            ended: Vec::new(),
            long: Vec::new(),
            full: VecDeque::new(),
            past: VecDeque::new(),
            beats: Vec::new(),
            news: News::default(),
            column: vec![0.0; ROWS],
            strip: Vec::new(),
        }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.samples += iq.len() as u64;
        self.narrow.push(iq);
        while self.narrow.all() >= self.step * HOP as u64 + N as u64 {
            let mut x = self.narrow.piece(self.step * HOP as u64, N);
            for (v, w) in x.iter_mut().zip(&self.window) {
                *v *= *w;
            }
            self.fft.process(&mut x);
            let power: Vec<f32> = (0..BINS).map(|i| x[(i + N - SIDE) % N].norm_sqr() + 1e-20).collect();
            self.look(&power);
            self.step += 1;
        }
        self.narrow.drop_before(self.step * HOP as u64);
    }

    pub fn take(&mut self) -> News {
        std::mem::take(&mut self.news)
    }

    /// Columns since the last time, `ROWS` bytes each, a quarter of a decibel over the noise a step.
    pub fn strip(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.strip)
    }

    /// An echo that is on the air right now.
    pub fn hearing(&self) -> bool {
        self.lines.iter().any(|l| self.step - l.last < 4)
    }

    fn at(&self, step: u64) -> f64 {
        self.narrow.seconds((step * HOP as u64 + N as u64 / 2) as f64)
    }

    fn hz(&self, bin: f64) -> f64 {
        self.near_hz + (bin - SIDE as f64) * BIN_HZ
    }

    fn look(&mut self, power: &[f32]) {
        if self.floor.is_empty() {
            self.warm.push(power.to_vec());
            if self.warm.len() == WARM {
                self.begin();
            }
            return;
        }
        // a click, or more gain, lifts all of it at once
        let level = median(power) / std::f32::consts::LN_2;
        let lift = (level / self.level).max(1.0);
        let over: Vec<f32> = power.iter().zip(&self.floor).map(|(p, f)| p / (f * lift)).collect();
        self.draw(&over);
        self.follow(&over);

        let part = (HOP_S / FOLLOWS_S) as f32;
        self.level += part * (level.min(4.0 * self.level) - self.level);
        // where a line is, the noise stays as it was before
        let busy: Vec<usize> = self.lines.iter().map(|l| l.bin).collect();
        for (i, f) in self.floor.iter_mut().enumerate() {
            if !busy.iter().any(|b| b.abs_diff(i) <= 2 * REACH) {
                *f += part * (power[i].min(4.0 * *f) - *f);
            }
        }
    }

    /// The noise of every bin, and what was there from the beginning.
    fn begin(&mut self) {
        let of = |i: usize| median(&self.warm.iter().map(|p| p[i]).collect::<Vec<f32>>()) / std::f32::consts::LN_2;
        let each: Vec<f32> = (0..BINS).map(of).collect();
        self.level = median(&each);
        // a second says little about one bin's noise: only what stands well out of it counts as a line
        self.floor = each.iter().map(|&f| if f > 3.0 * self.level { f } else { self.level }).collect();
        self.warm = Vec::new();
    }

    fn draw(&mut self, over: &[f32]) {
        for (c, four) in self.column.iter_mut().zip(over.chunks_exact(4)) {
            *c = four.iter().fold(*c, |a, &b| a.max(b));
        }
        if self.step % 4 == 3 {
            self.strip.extend(self.column.iter().map(|c| (40.0 * c.max(1.0).log10()).min(255.0) as u8));
            self.column.fill(0.0);
        }
    }

    fn follow(&mut self, over: &[f32]) {
        // lines: the tops of the spectrum. One that begins within the 64 ms spreads to its sides, and isn't many
        let top = |i: usize| over[i] > GOES_ON && (i.saturating_sub(2)..=(i + 2).min(BINS - 1)).all(|k| over[k] <= over[i]);
        let mut tops: Vec<usize> = (0..BINS).filter(|&i| top(i)).collect();
        tops.sort_by(|&a, &b| over[b].total_cmp(&over[a]));
        let mut own: Vec<usize> = Vec::new();
        for t in tops {
            let beside = own.iter().any(|&o| over[t] < over[o] * 6.0 / (std::f32::consts::PI * o.abs_diff(t) as f32).powi(2));
            if !beside {
                own.push(t);
            }
        }
        let crowd = own.len();
        let mut beside: Vec<f32> = (0..BINS).filter(|i| own.iter().take(2).all(|o| o.abs_diff(*i) > LINE)).map(|i| over[i]).collect();
        let (mean, part) = (beside.iter().sum::<f32>() / beside.len() as f32, beside.len() / 4);
        // a quarter of noise is below this times its mean
        let quiet = *beside.select_nth_unstable_by(part, f32::total_cmp).1 / 0.2877;
        if mean > FULL * quiet {
            self.full.push_back(self.at(self.step));
        }
        for l in &mut self.lines {
            let next = own.iter().copied().filter(|o| o.abs_diff(l.bin) <= REACH).max_by(|&a, &b| over[a].total_cmp(&over[b]));
            if let Some(o) = next {
                own.retain(|k| k.abs_diff(o) > REACH);
                (l.bin, l.last) = (o, self.step);
                l.path.push((self.step, fine(over, o), over[o]));
                l.crowded += (crowd > 3) as usize;
            }
        }
        for o in own {
            if over[o] > BEGINS {
                self.lines.push(Line { first: self.step, last: self.step, bin: o, path: vec![(self.step, fine(over, o), over[o])], crowded: (crowd > 3) as usize });
            }
        }
        for i in (0..self.lines.len()).rev() {
            let l = &self.lines[i];
            let (lasts, quiet) = ((self.step - l.first) as f64 * HOP_S, (self.step - l.last) as f64 * HOP_S);
            if lasts > STAYS_S {
                let l = self.lines.swap_remove(i);
                let lately = &l.path[l.path.len() / 2..];
                let mean = lately.iter().map(|p| p.2).sum::<f32>() / lately.len() as f32;
                for k in l.bin.saturating_sub(REACH)..=(l.bin + REACH).min(BINS - 1) {
                    self.floor[k] *= mean;
                }
            } else if quiet > HEAD_S {
                let l = self.lines.swap_remove(i);
                if lasts > LONGEST_S {
                    self.long.push((self.hz(l.bin as f64), self.at(l.last)));
                } else if let Some(e) = self.echo(&l) {
                    self.end(e);
                }
            }
        }
        self.settle();
    }

    /// A line that ended, unless it can't be an echo.
    fn echo(&self, l: &Line) -> Option<Echo> {
        // three steps share samples: that much of one echo is in all of them
        if l.path.len() < 3 || 2 * l.crowded > l.path.len() {
            return None;
        }
        let for_s = (l.last - l.first + 1) as f64 * HOP_S;
        let all: f64 = l.path.iter().map(|p| p.2 as f64).sum();
        let mean = |f: &dyn Fn(&(u64, f64, f32)) -> f64| l.path.iter().map(|p| f(p) * p.2 as f64).sum::<f64>() / all;
        let (t, b) = (mean(&|p| p.0 as f64), mean(&|p| p.1));
        let var = mean(&|p| (p.0 as f64 - t).powi(2));
        let run = mean(&|p| (p.0 as f64 - t) * (p.1 - b)) / var.max(1e-9) * BIN_HZ / HOP_S;
        if for_s > 0.8 && run.abs() > DRIFT_HZ_S && run.abs() * for_s > DRIFT_HZ {
            return None;
        }
        let most = l.path.iter().fold(0f32, |a, p| a.max(p.2));
        Some(Echo { at_s: self.at(l.first), for_s, hz: self.hz(b), db: 10.0 * most.log10() })
    }

    /// Joins it to what ended just before it, or began beside it: the same trail, or its meteor's head.
    fn end(&mut self, mut e: Echo) {
        while let Some(i) = self.ended.iter().position(|o| {
            let (a, b) = if o.at_s <= e.at_s { (o, &e) } else { (&e, o) };
            let pause = b.at_s - a.at_s - a.for_s;
            pause < if (o.hz - e.hz).abs() < SAME_HZ { PAUSE_S } else { HEAD_S }
        }) {
            let o = self.ended.swap_remove(i);
            let (from, to) = (o.at_s.min(e.at_s), (o.at_s + o.for_s).max(e.at_s + e.for_s));
            // the longer one says where it was: the head runs through
            let main = if o.for_s > e.for_s { o } else { e };
            e = Echo { at_s: from, for_s: to - from, hz: main.hz, db: o.db.max(e.db) };
        }
        self.ended.push(e);
    }

    /// Gives away the echoes that nothing can join any more.
    fn settle(&mut self) {
        let now = self.at(self.step);
        // a line that may still turn out to be the trail of what ended
        let open = self.lines.iter().map(|l| self.at(l.first)).filter(|t| now - t < LONGEST_S + 1.0).fold(now, f64::min);
        let mut done: Vec<Echo> = Vec::new();
        self.ended.retain(|e| {
            let over = open - e.at_s - e.for_s > PAUSE_S + HEAD_S;
            if over {
                done.push(*e);
            }
            !over
        });
        done.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
        self.long.retain(|l| open - l.1 < RETURNS_S + PAUSE_S + HEAD_S);
        while self.full.front().is_some_and(|t| now - t > 2.0 * LONGEST_S) {
            self.full.pop_front();
        }
        for e in done {
            let ends = e.at_s + e.for_s;
            if let Some(l) = self.long.iter_mut().find(|l| (l.0 - e.hz).abs() < SAME_HZ && e.at_s - l.1 < RETURNS_S) {
                *l = (e.hz, l.1.max(ends));
            } else if e.for_s > LONGEST_S {
                // pieces of a line that never stayed away long enough to end
                self.long.push((e.hz, ends));
            } else if self.full.iter().filter(|t| (e.at_s - FULL_S..ends + FULL_S).contains(*t)).count() < FULL_STEPS && !self.by_the_clock(&e) {
                self.news.echoes.push(e);
            }
        }
    }

    /// Meteors come at any time. A switching power supply, a thermostat's radio or a beacon comes at even ones.
    fn by_the_clock(&mut self, e: &Echo) -> bool {
        self.beats.retain(|b| e.at_s - b.last_s < 10.0 * b.every_s);
        if let Some(b) = self.beats.iter_mut().find(|b| (b.hz - e.hz).abs() < SAME_HZ / 2.0) {
            let n = (e.at_s - b.last_s) / b.every_s;
            if n > 0.5 && (n - n.round()).abs() < 2.0 * EVEN {
                b.last_s = e.at_s;
                return true;
            }
        }
        self.past.push_back(*e);
        if self.past.len() > 40 {
            self.past.pop_front();
        }
        let near: Vec<f64> = self.past.iter().filter(|p| (p.hz - e.hz).abs() < SAME_HZ / 2.0).map(|p| p.at_s).collect();
        let Some(last) = near.len().checked_sub(BEATS).map(|i| &near[i..]) else { return false };
        let every_s = (last[BEATS - 1] - last[0]) / (BEATS - 1) as f64;
        if last.windows(2).any(|w| (w[1] - w[0] - every_s).abs() > EVEN * every_s) {
            return false;
        }
        self.beats.push(Beat { hz: e.hz, every_s, last_s: e.at_s });
        // the ones before this one were given away already, or are about to be
        let on_it = |x: &Echo| {
            let n = (e.at_s - x.at_s) / every_s;
            (x.hz - e.hz).abs() < SAME_HZ / 2.0 && (n - n.round()).abs() < 2.0 * EVEN
        };
        self.news.gone.extend(self.past.iter().filter(|p| on_it(p)).map(|p| p.at_s));
        self.news.echoes.retain(|x| !on_it(x));
        self.past.retain(|p| !on_it(p));
        true
    }
}

/// Where between the bins a top is, by the logarithms of the three around it.
fn fine(over: &[f32], i: usize) -> f64 {
    if i == 0 || i + 1 == BINS {
        return i as f64;
    }
    let [a, b, c] = [over[i - 1], over[i], over[i + 1]].map(|v| v.max(1e-6).ln() as f64);
    let bend = a - 2.0 * b + c;
    i as f64 + if bend < 0.0 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 }
}

// ---------- made-up echoes ----------

/// An echo to make: strength against full scale, how long it holds before it dies away, where it is beside the carrier,
/// and the speed of the head (Hz it is shifted by 0.15 s before the trail), if that is heard.
#[derive(Clone, Copy, Debug)]
pub struct Made {
    pub at_s: f64,
    pub amp: f32,
    pub holds_s: f64,
    pub decay_s: f64,
    pub shift_hz: f64,
    pub head_hz: f64,
}

/// Adds one to a stream whose first sample is at `from_s`; `carrier_hz` counts from the stream's middle.
pub fn add(x: &mut [Complex32], fs: f64, carrier_hz: f64, from_s: f64, m: &Made) {
    const HEAD: f64 = 0.15;
    let start = m.at_s - if m.head_hz != 0.0 { HEAD } else { 0.0 };
    let end = m.at_s + m.holds_s + 8.0 * m.decay_s;
    let first = ((start - from_s) * fs).ceil().max(0.0) as usize;
    let last = (((end - from_s) * fs).ceil().max(0.0) as usize).min(x.len());
    for (i, v) in x.iter_mut().enumerate().take(last).skip(first) {
        let t = from_s + i as f64 / fs - m.at_s;
        let (amp, cycles) = if t < 0.0 {
            // the shift falls evenly to the trail's
            (0.3, m.shift_hz * t - m.head_hz * t * t / (2.0 * HEAD))
        } else {
            let rises = (t / 0.01).min(1.0);
            // a long trail bends in the wind, and its parts beat against each other
            let fades = if m.holds_s > 0.5 { 0.6 + 0.4 * (std::f64::consts::TAU * 0.7 * t).cos() } else { 1.0 };
            (rises * fades * (-(t - m.holds_s).max(0.0) / m.decay_s).exp(), m.shift_hz * t)
        };
        let turn = std::f64::consts::TAU * (cycles + carrier_hz * (t + m.at_s)).fract();
        *v += Complex32::from_polar(m.amp * amp as f32, turn as f32);
    }
}

/// The demo's shower: what comes in each ten seconds of it, about one meteor in six.
pub fn demo(tens: u64) -> Vec<Made> {
    let mut r = crate::voice::Lcg(tens.wrapping_mul(0x9e37_79b9_7f4a_7c15) + 7);
    let mut any = || r.next() as f64 + 0.5;
    for _ in 0..4 {
        any();
    }
    let n = [0, 1, 1, 2, 2, 3][(any() * 5.99) as usize];
    (0..n)
        .map(|_| {
            let (at_s, long, fast) = (10.0 * tens as f64 + 9.0 * any(), any() > 0.8, any() > 0.7);
            let amp = 0.0045 + 0.03 * any().powi(3) as f32;
            Made { at_s, amp, holds_s: if long { 0.5 + 4.0 * any() } else { 0.0 }, decay_s: 0.04 + 0.2 * any(), shift_hz: 60.0 * (any() - 0.5), head_hz: if fast { 2500.0 * any() } else { 0.0 } }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    const FS: f64 = 240e3;
    const AT: f64 = 143.05e6;
    const CENTRE: f64 = AT - 30e3;

    /// A stream with noise of 0.05, second by second, through whatever `on` adds to it.
    fn heard(seconds: usize, seed: u64, mut on: impl FnMut(&mut [Complex32], f64)) -> (Vec<Echo>, Listener) {
        let mut l = Listener::new(FS, CENTRE, AT);
        let mut r = Lcg(seed);
        let mut all: Vec<Echo> = Vec::new();
        for s in 0..seconds {
            let mut x: Vec<Complex32> = (0..FS as usize).map(|_| Complex32::new(0.05 * r.next(), 0.05 * r.next())).collect();
            on(&mut x, s as f64);
            l.push(&x);
            let n = l.take();
            all.extend(n.echoes);
            all.retain(|e| !n.gone.contains(&e.at_s));
        }
        (all, l)
    }

    fn made(at_s: f64, amp: f32) -> Made {
        Made { at_s, amp, holds_s: 0.0, decay_s: 0.08, shift_hz: 10.0, head_hz: 0.0 }
    }

    #[test]
    fn short_and_long_echoes() {
        let echoes = [
            made(4.0, 0.006),
            Made { holds_s: 5.0, ..made(9.0, 0.006) },
            Made { head_hz: 1500.0, shift_hz: -25.0, ..made(20.3, 0.02) },
            // two that are close, but not one
            made(25.0, 0.006),
            made(27.5, 0.006),
        ];
        // and a clock that is 15 ppm off
        let (all, _) = heard(32, 3, |x, from| echoes.iter().for_each(|m| add(x, FS, AT - CENTRE + 2150.0, from, m)));
        assert_eq!(all.len(), 5, "{all:#?}");
        for (e, m) in all.iter().zip(&echoes) {
            assert!((e.at_s - m.at_s).abs() < 0.2, "{e:?} for {m:?}");
            assert!((e.hz - AT - 2150.0 - m.shift_hz).abs() < 12.0, "{e:?} for {m:?}");
        }
        assert!(all[0].for_s < 0.6 && (4.5..6.5).contains(&all[1].for_s), "{all:#?}");
        assert!(all[2].db > all[0].db + 8.0);
    }

    #[test]
    fn noise_has_no_meteors() {
        let (all, _) = heard(1200, 11, |_, _| {});
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn lines_that_are_not_echoes() {
        let tone = |x: &mut [Complex32], from: f64, amp: f32, hz: &dyn Fn(f64) -> f64| {
            for (i, v) in x.iter_mut().enumerate() {
                let t = from + i as f64 / FS;
                *v += Complex32::from_polar(amp, (std::f64::consts::TAU * ((AT - CENTRE) * t + hz(t)).fract()) as f32);
            }
        };
        // one that was there all the time and one that is switched on, with echoes beside them
        let (all, _) = heard(90, 5, |x, from| {
            tone(x, from, 0.02, &|t| 700.0 * t);
            if from >= 10.0 {
                tone(x, from, 0.01, &|t| -300.0 * t);
            }
            add(x, FS, AT - CENTRE, from, &made(20.4, 0.006));
            add(x, FS, AT - CENTRE, from, &made(80.4, 0.006));
        });
        assert_eq!(all.len(), 2, "{all:?}");
        // a satellite in a beam for three seconds, its shift falling by 120 Hz a second
        let (all, _) = heard(12, 6, |x, from| {
            if (4.0..7.0).contains(&from) {
                tone(x, from, 0.01, &|t| 1500.0 * t - 60.0 * t * t);
            }
        });
        assert!(all.is_empty(), "{all:?}");
        // an aeroplane's reflection, a minute and more
        let (all, _) = heard(100, 7, |x, from| {
            if (5.0..85.0).contains(&from) {
                tone(x, from, 0.008, &|t| 80.0 * t - 0.5 * t * t);
            }
        });
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn clicks_speech_and_more_gain() {
        let mut r = Lcg(9);
        // a click every second or so, all over the spectrum
        let (all, _) = heard(60, 8, |x, _| {
            let at = ((r.next() + 0.5) * FS as f32) as usize;
            for v in x.iter_mut().skip(at).take(400) {
                *v += Complex32::new(0.8 * r.next(), 0.8 * r.next());
            }
        });
        assert!(all.is_empty(), "{all:?}");
        // somebody talks on the frequency
        let voice = crate::nfm::synth(FS, AT - CENTRE, 6.0, 0.0, 6.0, true, crate::nfm::Squelch::None, 0.0, 0.0, 4);
        assert!(voice.iter().all(|v| v.norm() > 0.2));
        for level in [1.0, 0.1, 0.03] {
            let (all, _) = heard(20, 12, |x, from| {
                if (6.0..12.0).contains(&from) {
                    let at = ((from - 6.0) * FS) as usize;
                    x.iter_mut().zip(&voice[at..]).for_each(|(a, b)| *a += *b * level);
                }
            });
            assert!(all.is_empty(), "{level}: {all:?}");
        }
        // the radio turns its gain up and down again
        let (all, _) = heard(60, 13, |x, from| {
            let gain = if (20.0..40.0).contains(&from) { 6.0 } else { 1.0 };
            x.iter_mut().for_each(|v| *v *= gain);
        });
        assert!(all.is_empty(), "{all:?}");
    }

    #[test]
    fn what_comes_by_the_clock_is_no_meteor() {
        let (all, _) = heard(120, 14, |x, from| {
            for k in 0..14 {
                add(x, FS, AT - CENTRE, from, &made(5.0 + 8.0 * k as f64, 0.006));
            }
            // and two real ones among them
            add(x, FS, AT - CENTRE, from, &Made { shift_hz: 30.0, ..made(24.2, 0.006) });
            add(x, FS, AT - CENTRE, from, &made(88.2, 0.006));
        });
        assert_eq!(all.len(), 2, "{all:?}");
    }

    /// How weak an echo may be. Run it alone: cargo test --profile ci --lib trails -- --ignored --nocapture
    #[test]
    #[ignore]
    fn how_weak() {
        for amp in [0.002f32, 0.0025, 0.003, 0.0035, 0.004, 0.005, 0.006] {
            for decay_s in [0.03, 0.08, 0.3] {
                let (all, _) = heard(205, 21, |x, from| (0..50).for_each(|k| add(x, FS, AT - CENTRE, from, &Made { decay_s, ..made(3.0 + 4.0 * k as f64 + 1.2 * (1.7 * (k * k) as f64).sin(), amp) })));
                // the noise in a hertz: 2 * 0.05² * (1/3) / fs
                let dbhz = 10.0 * (amp * amp / (2.0 * 0.05f32.powi(2) / 3.0 / FS as f32)).log10();
                println!("{dbhz:5.1} dBHz, {:3.0} ms: {} of 50", decay_s * 1e3, all.len());
            }
        }
    }

    #[test]
    fn the_strip_shows_an_echo_where_it_is() {
        let (_, mut l) = heard(6, 15, |x, from| add(x, FS, AT - CENTRE, from, &Made { shift_hz: 1000.0, holds_s: 1.0, ..made(4.0, 0.02) }));
        let strip = l.strip();
        let columns: Vec<&[u8]> = strip.chunks_exact(ROWS).collect();
        assert!((columns.len() as f64 * COLUMN_S - 5.0).abs() < 0.3, "{}", columns.len());
        let at = columns.iter().enumerate().max_by_key(|(_, c)| *c.iter().max().unwrap()).unwrap();
        let row = at.1.iter().enumerate().max_by_key(|(_, v)| **v).unwrap().0;
        assert_eq!(row, ROWS / 2 + 16, "{}", at.0);
    }
}
