//! Radiofax: weather charts that coast stations send to ships on short waves, a line at a time. After WMO-No. 386 (the
//! speeds, the index of cooperation, the signals before and after a picture) and NOAA's list of the world's schedules.
//!
//! The carrier's frequency is the brightness: 400 Hz above the middle white, 400 Hz below it black. Mostly 120 lines a
//! minute, each π times the index of cooperation (576) points long, so ten minutes a chart. Before one, the station
//! switches between black and white 300 times a second (675 times for an index of 288) for a few seconds, then for half
//! a minute sends lines that are black but for a short white pulse (or the other way round) whose middle is where a line
//! begins. After it, 450 changes a second.
//!
//! A picture is also found from its middle, by a line looking like the one before it. Where its lines begin isn't known
//! then, so it is cut where a chart has its margin: at the columns that change least all the way down.
//!
//! The clocks of the radio and the station differ, and the lines would drift sideways: 20 millionths are 45 points in ten
//! minutes. The slant that makes the columns sharpest is taken out.

use std::f64::consts::{PI, TAU};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

/// From the middle to black and to white. Germany's stations go 425 Hz.
const SHIFT_HZ: f64 = 400.0;
/// What a channel is brought down to, about.
const RATE: f64 = 8000.0;
const MIDDLE_RATE: f64 = 64_000.0;
/// Half of what is kept of a channel: the finest detail that the shift leaves room for.
const HALF_WIDTH_HZ: f64 = 1700.0;

/// Lines a minute, the usual one first.
const SPEEDS: [f64; 4] = [120.0, 60.0, 90.0, 240.0];
/// Points in a line, for an index of cooperation of 576 and of 288.
pub const WIDE: usize = 1810;
const NARROW: usize = 905;

/// How often the channel is looked at, s.
const LOOK_S: f64 = 0.5;
/// Looks in a row that have to hear the lines before a picture, and while another one is coming in.
const PHASING_LOOKS: [u32; 2] = [4, 9];
/// How much of it is kept, s: ten lines at the slowest speed.
const KEPT_S: f64 = 12.0;
/// How long lines have to be like the ones before them, s.
const ALIKE_S: f64 = 10.0;
/// A picture ends when its station hasn't been there for this long, or has sent one shade for this long, s.
const LOST_S: f64 = 25.0;
const STILL_S: f64 = 60.0;
/// Fewer lines than this are no picture, and more don't come.
const LEAST_LINES: usize = 24;
const MOST_LINES: usize = 4000;
/// Ended pictures kept for whoever asks.
const KEEP: usize = 4;

/// A picture, coming in or ended. Times in seconds of the stream.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Picture {
    /// Counts up within a listener.
    pub id: u32,
    pub hz: f64,
    pub at_s: f64,
    pub last_s: f64,
    /// Points in a line.
    pub width: usize,
    pub lines: usize,
    pub lines_a_minute: f64,
    pub open: bool,
    /// From its first line to its last.
    pub whole: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// The channels with a station on: a picture, or the signals before one.
    pub on_air: Vec<f64>,
    pub pictures: Vec<Picture>,
}

pub struct Listener {
    fs: f64,
    samples: u64,
    channels: Vec<Channel>,
    ended: Vec<(Picture, Vec<u8>)>,
    next_id: u32,
}

impl Listener {
    /// `channels`: the middles of the ones to listen to (Hz); those outside the stream are left out.
    pub fn new(fs: f64, center_hz: f64, channels: &[f64]) -> Self {
        let channels = channels.iter().filter(|hz| (*hz - center_hz).abs() < 0.46 * fs).map(|&hz| Channel::new(fs, center_hz, hz)).collect();
        Self { fs, samples: 0, channels, ended: Vec::new(), next_id: 0 }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.samples += iq.len() as u64;
        for c in &mut self.channels {
            c.push(iq, &mut self.next_id, &mut self.ended);
        }
        let extra = self.ended.len().saturating_sub(KEEP);
        self.ended.drain(..extra);
    }

    pub fn summary(&self) -> Summary {
        let mut pictures: Vec<Picture> = self.ended.iter().map(|(p, _)| p.clone()).collect();
        pictures.extend(self.channels.iter().filter_map(|c| c.draft.as_ref().and_then(|d| d.about(c.hz, c.rate, c.late_s))));
        pictures.sort_by_key(|p| p.id);
        Summary { on_air: self.channels.iter().filter(|c| c.on_air()).map(|c| c.hz).collect(), pictures }
    }

    /// A picture as it stands: `Picture::width` shades of grey a line, 0 black.
    pub fn image(&mut self, id: u32) -> Option<Vec<u8>> {
        if let Some((_, i)) = self.ended.iter().find(|(p, _)| p.id == id) {
            return Some(i.clone());
        }
        let d = self.channels.iter_mut().filter_map(|c| c.draft.as_mut()).find(|d| d.id == id && d.rows.len() >= LEAST_LINES)?;
        Some(d.image())
    }
}

/// Lines that are one shade but for a pulse where they begin.
#[derive(Clone, Copy, Debug)]
struct Phasing {
    lines_a_minute: f64,
    /// A line begins at this sample of all.
    at: f64,
}

/// A picture that is coming in.
struct Draft {
    id: u32,
    lines_a_minute: f64,
    /// Samples in a line, and the first sample of the first one.
    line: f64,
    first: f64,
    width: usize,
    /// Where its lines begin is known.
    phased: bool,
    /// The lines before the picture are over.
    begun: bool,
    /// Lines passed over before the first one kept.
    skipped: usize,
    /// Frequencies, Hz from the middle of the channel.
    rows: Vec<Vec<i16>>,
    /// The last samples at which the station was there, and at which its shade changed.
    there: f64,
    moved: f64,
    /// The slant found last, points a line, and from how many lines.
    slant: (f64, usize),
}

struct Channel {
    hz: f64,
    piece: usize,
    mixer: Mixer,
    first: ComplexDecimator,
    second: ComplexDecimator,
    rate: f64,
    late_s: f64,
    before: Complex32,
    /// The frequency, Hz from the middle, and how many samples of it are gone.
    freq: Vec<f32>,
    gone: u64,
    looked: u64,
    /// Looks in a row that heard a tone, and which one (300, 675 or 450 Hz).
    tone: (usize, u32),
    /// Points in a line of the picture that the last tone announced.
    announced: Option<usize>,
    /// Looks in a row that heard the lines before a picture.
    phasing: u32,
    /// Looks in a row that found lines alike at this speed.
    alike: (usize, u32),
    draft: Option<Draft>,
}

impl Channel {
    fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        let a = ((fs / MIDDLE_RATE).round() as usize).max(1);
        let fs1 = fs / a as f64;
        let b = ((fs1 / RATE).round() as usize).max(1);
        let rate = fs1 / b as f64;
        let first = lowpass(4 * a, 0.5 * fs1, fs);
        let second = lowpass((3.3 * fs1 / 900.0) as usize, HALF_WIDTH_HZ, fs1);
        Self {
            hz,
            piece: (fs / 4.0) as usize,
            mixer: Mixer::new(hz - center_hz, fs),
            late_s: (first.len() - 1) as f64 / 2.0 / fs + (second.len() - 1) as f64 / 2.0 / fs1,
            first: ComplexDecimator::new(first, a),
            second: ComplexDecimator::new(second, b),
            rate,
            before: Complex32::default(),
            freq: Vec::new(),
            gone: 0,
            looked: 0,
            tone: (0, 0),
            announced: None,
            phasing: 0,
            alike: (0, 0),
            draft: None,
        }
    }

    fn now(&self) -> u64 {
        self.gone + self.freq.len() as u64
    }

    /// The frequency in the last `s` seconds.
    fn last(&self, s: f64) -> &[f32] {
        &self.freq[self.freq.len().saturating_sub((s * self.rate) as usize)..]
    }

    fn on_air(&self) -> bool {
        self.draft.is_some() || self.tone.1 > 1
    }

    fn push(&mut self, iq: &[Complex32], next_id: &mut u32, ended: &mut Vec<(Picture, Vec<u8>)>) {
        for part in iq.chunks(self.piece.max(1)) {
            let mut x = part.to_vec();
            self.mixer.process(&mut x);
            let (mut middle, mut z) = (Vec::new(), Vec::new());
            self.first.process(&x, &mut middle);
            self.second.process(&middle, &mut z);
            let to_hz = (self.rate / TAU) as f32;
            for v in z {
                self.freq.push((v * self.before.conj()).arg() * to_hz);
                self.before = v;
            }
            self.read();
            if (self.now() - self.looked) as f64 >= LOOK_S * self.rate {
                self.looked = self.now();
                self.look(next_id, ended);
                self.read();
            }
            let extra = self.freq.len().saturating_sub((KEPT_S * self.rate) as usize);
            self.freq.drain(..extra);
            self.gone += extra as u64;
        }
    }

    fn look(&mut self, next_id: &mut u32, ended: &mut Vec<(Picture, Vec<u8>)>) {
        let now = self.now();
        let tone = tone_in(self.last(1.0), self.rate);
        self.tone = match tone {
            Some(t) if t == self.tone.0 => (t, self.tone.1 + 1),
            Some(t) => (t, 1),
            None => (0, 0),
        };
        if self.tone.1 == 3 {
            // before a picture or after one: either way the one that was coming in is over
            let whole = self.tone.0 == 2;
            self.close(2.5, whole, ended);
            self.announced = (self.tone.0 != 2).then_some([WIDE, NARROW][self.tone.0.min(1)]);
        }
        let phasing = if tone.is_some() { None } else { phasing_in(self.last(4.6), self.rate) };
        self.phasing = if phasing.is_some() { self.phasing + 1 } else { 0 };
        if tone.is_some() {
            return;
        }
        // a chart's frame across the page, its margins white at both ends, looks the same for a few lines, and so does a
        // thick letter
        let looks = PHASING_LOOKS[self.draft.as_ref().is_some_and(|d| d.begun) as usize];
        if let Some(mut p) = phasing.filter(|_| self.phasing >= looks) {
            let from = now as f64 - self.last(4.6).len() as f64;
            p.at += from;
            let line = 60.0 / p.lines_a_minute * self.rate;
            // a new picture, unless this is the beginning of the one it opened already
            if self.draft.as_ref().is_none_or(|d| d.begun && d.rows.len() > 8) {
                self.close(3.0, false, ended);
                *next_id += 1;
                self.draft = Some(Draft {
                    id: *next_id, lines_a_minute: p.lines_a_minute, line, first: p.at, width: self.announced.take().unwrap_or(WIDE),
                    phased: true, begun: false, skipped: 0, rows: Vec::new(),
                    there: now as f64, moved: now as f64, slant: (0.0, 0),
                });
            } else if let Some(d) = self.draft.as_mut().filter(|d| !d.begun && d.lines_a_minute == p.lines_a_minute) {
                // the latest pulses are the nearest to the picture: put the lines by them
                let k = ((p.at - d.first) / line).round();
                d.first = p.at - k * line;
                (d.there, d.moved) = (now as f64, now as f64);
            }
            return;
        }
        // lines like the ones before them: a picture, whether its beginning was heard or not
        let found = alike_in(self.last(ALIKE_S), self.rate);
        let (there, still) = (carrier(self.last(2.0)), still(self.last(2.0)));
        if let Some(d) = &mut self.draft {
            // few lines of a chart are like the ones before where it is almost empty, but its carrier is there
            if there || found == Some(d.lines_a_minute) {
                d.there = now as f64;
            }
            if !still {
                d.moved = now as f64;
            }
            if now as f64 - d.there > LOST_S * self.rate {
                self.close(LOST_S, false, ended);
            } else if now as f64 - d.moved > STILL_S * self.rate {
                self.close(STILL_S, false, ended);
            }
        } else if let Some(speed) = found.filter(|&s| s != 60.0) {
            // time signals repeat themselves every second as well: a picture that slow has to be heard from its beginning
            let k = SPEEDS.iter().position(|&s| s == speed).unwrap_or(0);
            self.alike = (k, if self.alike.0 == k { self.alike.1 + 1 } else { 1 });
            if self.alike.1 >= 3 {
                *next_id += 1;
                self.draft = Some(Draft {
                    id: *next_id, lines_a_minute: speed, line: 60.0 / speed * self.rate, first: now as f64 - ALIKE_S * self.rate,
                    width: self.announced.take().unwrap_or(WIDE), phased: false, begun: true, skipped: 0, rows: Vec::new(), there: now as f64, moved: now as f64, slant: (0.0, 0),
                });
            }
        } else {
            self.alike = (0, 0);
        }
    }

    /// Takes the lines that are there whole.
    fn read(&mut self) {
        let Some(d) = &mut self.draft else { return };
        loop {
            let from = d.first + (d.skipped + d.rows.len()) as f64 * d.line - self.gone as f64;
            if from + d.line + 2.0 > self.freq.len() as f64 {
                return;
            }
            if from < 0.0 {
                d.skipped += 1;
                continue;
            }
            let row = line_of(&self.freq, from, d.line, d.width);
            if !d.begun {
                if pulse_only(&row) {
                    d.skipped += 1;
                    continue;
                }
                d.begun = true;
            }
            d.rows.push(row);
            if d.rows.len() >= MOST_LINES {
                return;
            }
        }
    }

    /// Ends the picture that is coming in, without its last `less_s` seconds.
    fn close(&mut self, less_s: f64, stopped: bool, ended: &mut Vec<(Picture, Vec<u8>)>) {
        let Some(mut d) = self.draft.take() else { return };
        let until = (self.now() as f64 - less_s * self.rate - d.first) / d.line - d.skipped as f64;
        d.rows.truncate(until.max(0.0) as usize);
        let Some(mut about) = d.about(self.hz, self.rate, self.late_s) else { return };
        about.open = false;
        about.whole = stopped && d.phased;
        ended.push((about, d.image()));
    }
}

/// The mean frequency over each of `width` parts of a line that begins at `from`.
fn line_of(freq: &[f32], from: f64, line: f64, width: usize) -> Vec<i16> {
    let base = from as usize;
    let mut run = vec![0f64];
    for &v in &freq[base..(from + line + 2.0) as usize] {
        run.push(run[run.len() - 1] + v.clamp(-1500.0, 1500.0) as f64);
    }
    let at = |t: f64| {
        let (i, part) = (t as usize, t.fract());
        run[i] + (run[(i + 1).min(run.len() - 1)] - run[i]) * part
    };
    let step = line / width as f64;
    let start = from - base as f64;
    (0..width).map(|k| ((at(start + (k + 1) as f64 * step) - at(start + k as f64 * step)) / step) as i16).collect()
}

/// A line of the signal before a picture: one shade, but for the pulse, half of it at either end.
fn pulse_only(row: &[i16]) -> bool {
    let n = row.len();
    let mean = |r: &[i16]| r.iter().map(|&v| v as f64).sum::<f64>() / r.len() as f64;
    let ends = (mean(&row[..n / 60]) + mean(&row[n - n / 60..])) / 2.0;
    let rest: Vec<f64> = row[n / 20..n - n / 20].chunks(n / 60).map(mean).collect();
    let shade = rest.iter().sum::<f64>() / rest.len() as f64;
    (ends - shade).abs() > SHIFT_HZ && rest.iter().filter(|v| (*v - shade).abs() < 0.5 * SHIFT_HZ).count() * 10 >= rest.len() * 9
}

/// The tone that the shade switches with: 0 for 300 Hz, 1 for 675 (a picture is about to begin), 2 for 450 (one has ended).
fn tone_in(freq: &[f32], rate: f64) -> Option<usize> {
    let part = (0.25 * rate) as usize;
    if freq.len() < 4 * part {
        return None;
    }
    let mut power = [0f64; 3];
    let mut all = 0f64;
    for p in freq.chunks_exact(part) {
        let mean = p.iter().sum::<f32>() / part as f32;
        let x: Vec<f64> = p.iter().map(|&v| (v - mean).clamp(-1500.0, 1500.0) as f64).collect();
        all += x.iter().map(|v| v * v).sum::<f64>() / part as f64;
        for (k, hz) in [300.0, 675.0, 450.0].into_iter().enumerate() {
            let (mut re, mut im) = (0f64, 0f64);
            for (i, v) in x.iter().enumerate() {
                let (s, c) = (TAU * hz * i as f64 / rate).sin_cos();
                re += v * c;
                im += v * s;
            }
            power[k] += 2.0 * (re * re + im * im) / (part * part) as f64;
        }
    }
    let parts = (freq.len() / part) as f64;
    let rms = (all / parts).sqrt();
    let k = (0..3).max_by(|&a, &b| power[a].total_cmp(&power[b]))?;
    // a square wave has 81 % of its power in the fundamental
    (power[k] > 0.5 * all && (0.4 * SHIFT_HZ..2.0 * SHIFT_HZ).contains(&rms)).then_some(k)
}

/// Four lines of one shade with a pulse in the same place; `at` counts from the first sample here.
fn phasing_in(freq: &[f32], rate: f64) -> Option<Phasing> {
    const BINS: usize = 100;
    SPEEDS.into_iter().find_map(|speed| {
        let line = 60.0 / speed * rate;
        let lines = 4;
        let from = freq.len() as f64 - lines as f64 * line;
        if from < 0.0 {
            return None;
        }
        let mean = |k: usize| {
            let (a, b) = ((from + k as f64 * line / BINS as f64) as usize, (from + (k + 1) as f64 * line / BINS as f64) as usize);
            freq[a..b].iter().map(|v| v.clamp(-1500.0, 1500.0)).sum::<f32>() / (b - a) as f32
        };
        let v: Vec<f32> = (0..lines * BINS).map(mean).collect();
        let mut sorted = v.clone();
        sorted.sort_by(f32::total_cmp);
        let shade = sorted[sorted.len() / 2];
        let other = |x: f32| (x - shade).abs() > SHIFT_HZ as f32;
        // where the pulse is in the lines laid over one another
        let over: Vec<f32> = (0..BINS).map(|b| (0..lines).map(|l| v[l * BINS + b] - shade).sum::<f32>() / lines as f32).collect();
        let at = |b: isize| over[b.rem_euclid(BINS as isize) as usize];
        let top = (0..BINS).max_by(|&a, &b| over[a].abs().total_cmp(&over[b].abs()))? as isize;
        let side = at(top).signum();
        let (mut a, mut b) = (top, top);
        while top - a < 12 && at(a - 1) * side > SHIFT_HZ as f32 {
            a -= 1;
        }
        while b - top < 12 && at(b + 1) * side > SHIFT_HZ as f32 {
            b += 1;
        }
        // a pulse of 5 %; the rest one shade, in every line
        let long = b - a + 1;
        if !(4..=7).contains(&long) {
            return None;
        }
        let inside = |k: usize| ((k % BINS) as isize - a + 1).rem_euclid(BINS as isize) <= long + 1;
        let odd = (0..v.len()).filter(|&k| !inside(k) && (v[k] - shade).abs() > 0.5 * SHIFT_HZ as f32).count();
        let pulses = (0..lines).filter(|l| other(v[l * BINS + top as usize])).count();
        if odd * 20 > v.len() || pulses < lines {
            return None;
        }
        let (mut sum, mut moment) = (0f32, 0f32);
        for k in a - 2..=b + 2 {
            let w = (at(k) * side).max(0.0);
            sum += w;
            moment += w * (k as f32 + 0.5);
        }
        let middle = (moment / sum) as f64 / BINS as f64;
        Some(Phasing { lines_a_minute: speed, at: from + middle.rem_euclid(1.0) * line })
    })
}

/// A thousandth of a second at a time, without what is far off.
fn coarse(freq: &[f32], rate: f64) -> Vec<f32> {
    let step = rate / 1000.0;
    let mut v: Vec<f32> = (0..(freq.len() as f64 / step) as usize)
        .map(|k| {
            let (a, b) = ((k as f64 * step) as usize, ((k + 1) as f64 * step) as usize);
            freq[a..b].iter().map(|v| v.clamp(-1500.0, 1500.0)).sum::<f32>() / (b - a) as f32
        })
        .collect();
    let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
    v.iter_mut().for_each(|x| *x -= mean);
    v
}

/// One shade for all this time: the empty part of a chart, or a station between two.
fn still(freq: &[f32]) -> bool {
    let mean = freq.iter().sum::<f32>() / freq.len().max(1) as f32;
    mean.abs() < 2.0 * SHIFT_HZ as f32 && freq.iter().filter(|v| (**v - mean).abs() < 0.5 * SHIFT_HZ as f32).count() * 100 > freq.len() * 97
}

/// A carrier that stays among the shades, for all but the crackles.
fn carrier(freq: &[f32]) -> bool {
    let mut some: Vec<f32> = freq.iter().step_by(5).copied().collect();
    some.sort_by(f32::total_cmp);
    let at = |part: usize| some[(some.len() - 1) * part / 100];
    some.len() > 100 && at(92) - at(8) < 3.0 * SHIFT_HZ as f32
}

/// The speed at which each line is like the one before it, and what is between two lines is not.
fn alike_in(freq: &[f32], rate: f64) -> Option<f64> {
    if (freq.len() as f64) < 0.98 * ALIKE_S * rate {
        return None;
    }
    let x = coarse(freq, rate);
    let power = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
    // the shades of a picture, and not the wide noise of an empty channel
    if !((0.15 * SHIFT_HZ as f32).powi(2)..(1.7 * SHIFT_HZ as f32).powi(2)).contains(&power) {
        return None;
    }
    let like = |lag: f64| {
        let l = lag.round() as usize;
        let sum: f32 = x.iter().zip(&x[l..]).map(|(a, b)| a * b).sum();
        sum / (x.len() - l) as f32 / power
    };
    let mut speeds = SPEEDS;
    // twice the length of a line is alike as well: the fastest that fits
    speeds.sort_by(|a, b| b.total_cmp(a));
    speeds.into_iter().find(|speed| {
        let lag = 60_000.0 / speed;
        let next = like(lag);
        let between = [0.29, 0.37, 0.44, 0.56, 0.63, 0.71].iter().map(|part| like(lag * part)).fold(f32::MIN, f32::max);
        next > 0.35 && like(2.0 * lag) > 0.2 && next > between + 0.2
    })
}

impl Draft {
    fn about(&self, hz: f64, rate: f64, late_s: f64) -> Option<Picture> {
        let begins = self.first + self.skipped as f64 * self.line;
        (self.rows.len() >= LEAST_LINES).then(|| Picture {
            id: self.id,
            hz,
            at_s: (begins / rate - late_s).max(0.0),
            last_s: (begins + self.rows.len() as f64 * self.line) / rate - late_s,
            width: self.width,
            lines: self.rows.len(),
            lines_a_minute: self.lines_a_minute,
            open: true,
            whole: false,
        })
    }

    /// The frequencies as shades, the slant taken out, cut where the lines begin.
    fn image(&mut self) -> Vec<u8> {
        let (width, height) = (self.width, self.rows.len());
        let mut some: Vec<i16> = self.rows.iter().flat_map(|r| r.iter().step_by(7).copied()).collect();
        some.sort_unstable();
        let at = |part: f64| some[((some.len() - 1) as f64 * part) as usize] as f64;
        let (mut black, mut white) = (at(0.02), at(0.98));
        if white - black < 1.2 * SHIFT_HZ {
            // hardly anything but one of the two: the other is as far from it as it should be
            let usual = at(0.5);
            (black, white) = if usual < 0.0 { (usual, usual + 2.0 * SHIFT_HZ) } else { (usual - 2.0 * SHIFT_HZ, usual) };
        }
        if height >= self.slant.1 + 64 || self.slant.1 == 0 {
            self.slant = (slant(&self.rows), height);
        }
        let slant = self.slant.0;
        let cut = if self.phased { 0 } else { margin(&self.rows, slant) };
        let mut grey = Vec::with_capacity(width * height);
        for (y, r) in self.rows.iter().enumerate() {
            let from = cut as isize + (slant * y as f64).round() as isize;
            grey.extend((0..width).map(|x| {
                let v = r[(from + x as isize).rem_euclid(width as isize) as usize] as f64;
                (255.0 * (v - black) / (white - black)).clamp(0.0, 255.0) as u8
            }));
        }
        grey
    }
}

/// Rows in columns of eight points, their sums from the left.
const COLUMNS: usize = 8;

fn columns(r: &[i16]) -> Vec<f32> {
    r.chunks_exact(COLUMNS).map(|c| c.iter().map(|&v| v as f32).sum::<f32>() / COLUMNS as f32).collect()
}

/// How far each line is to the right of the one before, points: where the edges down the picture add up best.
fn slant(rows: &[Vec<i16>]) -> f64 {
    if rows.len() < 100 {
        return 0.0;
    }
    // lines in groups, short enough for no slant to blur them
    let group = (rows.len() / 100).clamp(1, 12);
    let edges: Vec<Vec<f32>> = rows
        .chunks_exact(group)
        .map(|g| {
            let mut sum = vec![0f32; g[0].len() / COLUMNS];
            for r in g {
                sum.iter_mut().zip(columns(r)).for_each(|(s, v)| *s += v);
            }
            (0..sum.len()).map(|i| sum[(i + 1) % sum.len()] - sum[i]).collect()
        })
        .collect();
    let n = edges[0].len();
    let score = |points: f64| {
        let mut sum = vec![0f32; n];
        for (k, e) in edges.iter().enumerate() {
            let shift = points * (k * group) as f64 / COLUMNS as f64;
            let (whole, part) = (shift.floor(), (shift - shift.floor()) as f32);
            let by = (whole as isize).rem_euclid(n as isize) as usize;
            for (i, s) in sum.iter_mut().enumerate() {
                *s += e[(i + by) % n] * (1.0 - part) + e[(i + by + 1) % n] * part;
            }
        }
        sum.iter().map(|v| (v * v) as f64).sum::<f64>()
    };
    // clocks up to 60 millionths apart, in steps that move the last line by a fifth of a column
    let most = 60e-6 * rows[0].len() as f64;
    let step = (0.2 * COLUMNS as f64 / rows.len() as f64).max(most / 60.0);
    let steps = (most / step) as i32;
    let straight = score(0.0);
    let (best, how) = (-steps..=steps).map(|k| (k as f64 * step, score(k as f64 * step))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0.0, straight));
    if how > 1.05 * straight { best } else { 0.0 }
}

/// Where the lines begin, by the columns that change least from line to line: the middle of the widest margin.
fn margin(rows: &[Vec<i16>], slant: f64) -> usize {
    let width = rows[0].len();
    let n = width / COLUMNS;
    let (mut sum, mut square) = (vec![0f64; n], vec![0f64; n]);
    for (y, r) in rows.iter().enumerate() {
        let by = (slant * y as f64 / COLUMNS as f64).round() as isize;
        let c = columns(r);
        for i in 0..n {
            let v = c[(i as isize + by).rem_euclid(n as isize) as usize] as f64;
            sum[i] += v;
            square[i] += v * v;
        }
    }
    let lines = rows.len() as f64;
    let change: Vec<f64> = (0..n).map(|i| (square[i] / lines - (sum[i] / lines).powi(2)).max(0.0).sqrt()).collect();
    let mut sorted = change.clone();
    sorted.sort_by(f64::total_cmp);
    // about as calm as the calmest there are
    let calm = sorted[n / 50] * 1.5 + 0.05 * SHIFT_HZ;
    let (mut best, mut run) = ((0, 0), 0);
    for i in 0..2 * n {
        run = if change[i % n] <= calm { run + 1 } else { 0 };
        if run > best.0 && run < n {
            best = (run, i + 1 - run);
        }
    }
    (best.1 % n) * COLUMNS + best.0 * COLUMNS / 2
}

// ---------- a made-up chart and its station, for tests and the demo ----------

/// Letters of five by seven points, a row a byte.
fn letter(c: char) -> [u8; 7] {
    match c {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 21, 19, 17, 17, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        _ => [0; 7],
    }
}

/// Whether a text has ink `dx` to the right of its corner and `dy` below it, each point of a letter `size` wide.
fn written(text: &str, size: usize, dx: isize, dy: isize) -> bool {
    if dx < 0 || dy < 0 || dy as usize >= 7 * size {
        return false;
    }
    let (col, row) = (dx as usize / size, dy as usize / size);
    text.chars().nth(col / 6).is_some_and(|c| col % 6 < 5 && letter(c)[row] >> (4 - col % 6) & 1 == 1)
}

/// The air pressure over a sea that isn't there, in lines of equal pressure, and its coast.
fn weather(x: f64, y: f64) -> (f64, f64) {
    let hill = |cx: f64, cy: f64, wide: f64, high: f64| high * (-((x - cx).powi(2) + (y - cy).powi(2)) / (wide * wide)).exp();
    let pressure = hill(560.0, 330.0, 330.0, -9.0) + hill(1310.0, 260.0, 420.0, 7.0) + 0.0016 * x;
    let land = (x / 170.0).sin() * 40.0 + (x / 61.0).sin() * 16.0 + (x / 23.0).cos() * 7.0 + 470.0 - y;
    (pressure, land)
}

/// A line of the demo's chart of `height` lines: true for ink.
pub fn chart(y: usize, height: usize) -> Vec<bool> {
    let (fy, bottom) = (y as f64, height as isize - 24);
    let values: Vec<(f64, f64, f64, f64)> = (0..=WIDE)
        .map(|x| {
            let ((p, l), (below, l2)) = (weather(x as f64, fy), weather(x as f64, fy + 2.0));
            (p, l, below, l2)
        })
        .collect();
    (0..WIDE)
        .map(|x| {
            let (ix, iy) = (x as isize, y as isize);
            if !(48..WIDE as isize - 48).contains(&ix) || !(24..bottom).contains(&iy) {
                return false;
            }
            let frame = ix < 52 || ix >= WIDE as isize - 52 || iy < 28 || iy >= bottom - 4;
            // the title in a box of its own
            if ix < 760 && iy < 118 {
                return frame || ix >= 756 || iy >= 114 || written("SURFACE ANALYSIS", 6, ix - 90, iy - 40) || written("DEMO STATION", 3, ix - 90, iy - 90);
            }
            let (here, right) = (values[x], values[(x + 2).min(WIDE)]);
            let line = |a: f64, b: f64| a.floor() != b.floor();
            let isobar = line(here.0, right.0) || line(here.0, here.2);
            let coast = (here.1 > 0.0) != (right.1 > 0.0) || (here.1 > 0.0) != (here.3 > 0.0);
            let grid = (x % 300 < 2 && y % 12 < 6) || (y % 200 < 2 && x % 12 < 6);
            frame || isobar || coast || grid || written("L", 9, ix - 540, iy - 300) || written("H", 9, ix - 1290, iy - 230)
        })
        .collect()
}

/// A station that sends the chart once: the tone, the lines before it, `height` lines, the tone after them, then black.
pub struct Station {
    pub tone_s: f64,
    pub phasing_s: f64,
    pub height: usize,
}

impl Station {
    /// How long it takes, with a pause after it.
    pub fn seconds(&self) -> f64 {
        self.tone_s + self.phasing_s + self.height as f64 / 2.0 + 15.0
    }

    /// 1 for white, −1 for black, `t` seconds from its beginning. `row` keeps the line that was drawn last.
    fn shade(&self, t: f64, row: &mut (usize, Vec<bool>)) -> f64 {
        let square = |hz: f64, t: f64| if (t * hz).fract() < 0.5 { 1.0 } else { -1.0 };
        if t < self.tone_s {
            return square(300.0, t.max(0.0));
        }
        let t = t - self.tone_s;
        let place = (t * 2.0).fract();
        if t < self.phasing_s {
            return if (0.025..0.975).contains(&place) { -1.0 } else { 1.0 };
        }
        let t = t - self.phasing_s;
        let y = (t * 2.0) as usize;
        if y >= self.height {
            return if t - self.height as f64 / 2.0 < 5.0 { square(450.0, t) } else { -1.0 };
        }
        if row.0 != y || row.1.is_empty() {
            *row = (y, chart(y, self.height));
        }
        if row.1[(place * WIDE as f64) as usize] { -1.0 } else { 1.0 }
    }
}

/// A station's signal, a piece at a time.
pub struct Transmitter {
    station: Station,
    fs: f64,
    offset_hz: f64,
    /// Its clock against the receiver's, millionths.
    ppm: f64,
    samples: u64,
    phase: f64,
    row: (usize, Vec<bool>),
}

impl Transmitter {
    pub fn new(station: Station, fs: f64, offset_hz: f64, ppm: f64) -> Self {
        Self { station, fs, offset_hz, ppm, samples: 0, phase: 0.0, row: (0, Vec::new()) }
    }

    /// The next `seconds`, at a power of 1: the chart, and after a pause the same again.
    pub fn next(&mut self, seconds: f64) -> Vec<Complex32> {
        (0..(seconds * self.fs) as usize)
            .map(|_| {
                let t = self.samples as f64 / self.fs * (1.0 + self.ppm * 1e-6);
                self.samples += 1;
                let shade = self.station.shade(t % self.station.seconds(), &mut self.row);
                self.phase = (self.phase + TAU * (self.offset_hz + SHIFT_HZ * shade) / self.fs) % TAU;
                Complex32::from_polar(1.0, self.phase as f32)
            })
            .collect()
    }
}

/// The channel of the demo's station, and the station.
pub const DEMO_HZ: f64 = 7_880e3;
pub const DEMO: Station = Station { tone_s: 3.0, phasing_s: 6.0, height: 640 };

/// Points in a line for an index of cooperation.
pub fn points(index: f64) -> usize {
    (PI * index).round() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 24e3;

    struct Way {
        /// The carrier over the noise in 3 kHz, dB.
        snr_db: f64,
        off_hz: f64,
        ppm: f64,
    }

    /// The station from `from_s` to `to_s`, as a receiver hears it, and what became of it.
    fn heard(s: Station, from_s: f64, to_s: f64, way: Way) -> Listener {
        let mut l = Listener::new(FS, 7_879e3, &[7_880e3, 8_040e3]);
        let mut g = crate::ofdm::synth::Rng(7);
        let sigma = (0.5 * FS / 3e3 / 10f64.powf(way.snr_db / 10.0)).sqrt() as f32;
        let mut t = Transmitter::new(s, FS, 1e3 + way.off_hz, way.ppm);
        t.samples = (from_s * FS) as u64;
        for _ in 0..((to_s - from_s) * 4.0) as usize {
            l.push(&t.next(0.25).iter().map(|v| v + Complex32::new(sigma * g.gauss(), sigma * g.gauss())).collect::<Vec<_>>());
        }
        l
    }

    /// How much of the chart's ink is black in the picture and how much of its paper is white. Points beside an edge don't
    /// count.
    fn right(grey: &[u8], height: usize) -> (f64, f64) {
        let (mut ink, mut paper) = ((0, 0), (0, 0));
        for (y, line) in grey.chunks(WIDE).enumerate().take(height) {
            let row = chart(y, height);
            for x in 4..WIDE - 4 {
                let v = line[x];
                if row[x - 3..=x + 3].iter().all(|&b| b) {
                    ink = (ink.0 + (v < 128) as usize, ink.1 + 1);
                } else if row[x - 3..=x + 3].iter().all(|&b| !b) {
                    paper = (paper.0 + (v >= 128) as usize, paper.1 + 1);
                }
            }
        }
        (ink.0 as f64 / ink.1 as f64, paper.0 as f64 / paper.1 as f64)
    }

    #[test]
    fn a_whole_chart_with_its_beginning_and_end() {
        let s = Station { tone_s: 5.0, phasing_s: 20.0, height: 300 };
        let mut l = heard(s, 0.0, 189.0, Way { snr_db: 14.0, off_hz: 60.0, ppm: 25.0 });
        let all = l.summary();
        assert_eq!(all.pictures.len(), 1, "{all:?}");
        let p = &all.pictures[0];
        assert!(p.whole && !p.open && p.lines_a_minute == 120.0 && (297..=301).contains(&p.lines), "{p:?}");
        assert!((p.at_s - 25.0).abs() < 1.1, "{p:?}");
        let i = l.image(p.id).unwrap();
        assert_eq!((p.width, i.len()), (WIDE, WIDE * p.lines));
        let (ink, paper) = right(&i, 300);
        assert!(ink > 0.9 && paper > 0.95, "{ink} {paper}");
    }

    #[test]
    fn a_chart_from_its_middle_is_cut_at_the_margin() {
        let s = Station { tone_s: 5.0, phasing_s: 5.0, height: 700 };
        // from line 40.37 to line 440
        let mut l = heard(s, 30.185, 230.0, Way { snr_db: 12.0, off_hz: -150.0, ppm: -30.0 });
        let all = l.summary();
        assert_eq!(all.pictures.len(), 1, "{all:?}");
        let p = all.pictures[0].clone();
        assert!(p.open && !p.whole && p.lines > 380, "{p:?}");
        assert_eq!(all.on_air, vec![7_880e3]);
        let i = l.image(p.id).unwrap();
        // the frame is at the 48th point from either side
        let dark = |x: usize| i.chunks(WIDE).filter(|line| line[x] < 128).count() as f64 / p.lines as f64;
        let left = (0..200).max_by(|&a, &b| dark(a).total_cmp(&dark(b))).unwrap();
        let far = (WIDE - 200..WIDE).max_by(|&a, &b| dark(a).total_cmp(&dark(b))).unwrap();
        assert!(dark(left) > 0.9 && dark(far) > 0.9, "{} {}", dark(left), dark(far));
        assert!((left as i32 - 50).abs() <= 24 && (far as i32 - (WIDE as i32 - 50)).abs() <= 24, "{left} {far}");
    }

    #[test]
    fn two_charts_one_after_another() {
        let s = Station { tone_s: 4.0, phasing_s: 6.0, height: 60 };
        let mut l = Listener::new(FS, 7_879e3, &[7_880e3]);
        let every = s.seconds();
        let mut t = Transmitter::new(s, FS, 1e3, 0.0);
        for k in 0..2 {
            l.push(&t.next(every));
            assert_eq!(l.summary().pictures.len(), k + 1);
        }
        assert!(l.summary().pictures.iter().all(|p| p.whole && !p.open && (57..=61).contains(&p.lines)), "{:?}", l.summary());
    }

    #[test]
    fn nothing_from_anything_else() {
        let mut g = crate::ofdm::synth::Rng(3);
        let n = (40.0 * FS) as usize;
        let mut phase = 0f64;
        let mut signal = |hz: &dyn Fn(f64) -> f64, amp: f32| -> Vec<Complex32> {
            (0..n)
                .map(|i| {
                    phase = (phase + TAU * hz(i as f64 / FS) / FS) % TAU;
                    Complex32::from_polar(amp, phase as f32) + Complex32::new(0.1 * g.gauss(), 0.1 * g.gauss())
                })
                .collect()
        };
        // noise, a carrier, a warble, keyed data that repeats itself, and a tone in FM
        let bits = |t: f64| if (0x5a3c_96e1u32 >> ((t * 50.0) as u32 % 32)) & 1 == 1 { 1225.0 } else { 775.0 };
        for (name, x) in [
            ("noise", signal(&|_| 0.0, 0.0)),
            ("carrier", signal(&|_| 1300.0, 1.0)),
            ("warble", signal(&|t| 1000.0 + 400.0 * (TAU * 7.0 * t).sin(), 1.0)),
            ("teleprinter", signal(&bits, 1.0)),
            ("seconds", signal(&|t| if t.fract() < 0.2 { 700.0 } else { 1300.0 }, 1.0)),
            ("tone", signal(&|t| 1000.0 + 400.0 * (TAU * 1000.0 * t).sin(), 1.0)),
        ] {
            let mut l = Listener::new(FS, 7_879e3, &[7_880e3]);
            l.push(&x);
            assert!(l.summary().pictures.is_empty(), "{name}: {:?}", l.summary());
        }
    }

    #[test]
    #[ignore]
    fn how_long_it_takes() {
        // the busiest megahertz there is, around 8.5 MHz
        let channels = [7_795e3, 7_880e3, 8_040e3, 8_105e3, 8_412.5e3, 8_459e3, 8_503.9e3, 8_658e3, 8_677e3, 8_682e3, 8_696e3, 9_110e3, 9_165e3];
        let x = vec![Complex32::new(0.1, 0.2); 2_000_000];
        let mut l = Listener::new(2e6, 8_480e3, &channels);
        let start = std::time::Instant::now();
        (0..5).for_each(|_| l.push(&x));
        println!("{:.3} s for a second", start.elapsed().as_secs_f64() / 5.0);
    }

    #[test]
    fn the_demo_sends_a_chart() {
        let fs = 48e3;
        let mut l = Listener::new(fs, DEMO_HZ, &[DEMO_HZ]);
        l.push(&Transmitter::new(DEMO, fs, 0.0, 0.0).next(45.0));
        let all = l.summary();
        assert!(all.pictures.len() == 1 && all.pictures[0].open && all.pictures[0].lines > 50, "{all:?}");
        assert_eq!((points(576.0), points(288.0)), (WIDE, NARROW));
    }
}
