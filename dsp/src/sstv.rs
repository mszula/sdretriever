//! SSTV: pictures that radio amateurs send as sound, a line at a time, and that the space station sends on 145.8 MHz on
//! special days. The pitch is the brightness, 1500 Hz black and 2300 Hz white, and each line has a pulse of 1200 Hz. After
//! J. Barber's "Proposal for SSTV Mode Specifications" (Dayton, 2000), with the codes and Martin's, Scottie's and MMSSTV's
//! other modes from M. Bruchanov's "Image Communication on Short Waves", chapters 4 and 5.
//!
//! A picture is found by its header (VIS: a tone of 1900 Hz, then the mode as bits) or, when that was missed, by its
//! pulses: they come back at an interval that no two modes share. A picture is one only once its pulses are where the mode
//! has them. They also give the sender's clock, which would make the picture lean, and its tuning, which would change the
//! colours: single sideband has no carrier to go by.
//!
//! The pitch is the angle between a sample and the next, weighed by their strength and summed over a pixel, or over more
//! than one where the noise asks for it.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::{Arc, OnceLock};

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::narrow::Narrow;

const SYNC_HZ: f64 = 1200.0;
const BLACK_HZ: f64 = 1500.0;
const WHITE_HZ: f64 = 2300.0;
const LEADER_HZ: f64 = 1900.0;
/// The middle of what a picture takes, and how far it reaches from there.
const MIDDLE_HZ: f64 = 1750.0;
const HALF_HZ: f64 = 850.0;

/// How a channel is modulated: a voice channel in FM, or one sideband, whose pitch goes up or down with the frequency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Fm,
    Usb,
    Lsb,
}

/// Where pictures are sent: the middle of a stretch of single sideband that takes in the dials in use, or an FM channel.
/// 145.8 MHz is the space station's.
pub const CHANNELS: [(f64, Way); 11] = [
    (3.733e6, Way::Lsb), (3.845e6, Way::Lsb), (7.043e6, Way::Usb), (7.168e6, Way::Lsb), (14.232e6, Way::Usb), (21.340e6, Way::Usb),
    (28.680e6, Way::Usb), (144.5e6, Way::Fm), (145.5e6, Way::Fm), (145.8e6, Way::Fm), (433.4e6, Way::Fm),
];
/// How far from its middle a stretch of single sideband has dials.
const DIALS_HZ: f64 = 5500.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Red,
    Green,
    Blue,
    Luma,
    /// The second row's, in the modes that send two at once.
    Luma2,
    Cr,
    Cb,
    /// Cr in even lines and Cb in odd ones, each for both rows.
    Chroma,
}

#[derive(Clone, Copy, Debug)]
struct Scan {
    part: Part,
    /// From the beginning of the line's pulse, s. Scottie has two of the three before it.
    from: f64,
    to: f64,
}

#[derive(Debug)]
pub struct Mode {
    pub name: &'static str,
    /// The seven bits of the header, or all sixteen of MMSSTV's.
    vis: u16,
    pub width: usize,
    pub height: usize,
    /// From a pulse to the next, s.
    period: f64,
    pulse: f64,
    /// From the end of the header to the first line's pulse.
    first: f64,
    /// Rows sent with one pulse.
    rows: usize,
    scans: Vec<Scan>,
}

fn mode(name: &'static str, vis: u16, (width, height): (usize, usize), pulse_ms: f64, parts: &[(Part, f64, f64)], tail_ms: f64) -> Mode {
    let mut at = pulse_ms;
    let mut scans = Vec::new();
    for &(part, before, ms) in parts {
        at += before;
        scans.push(Scan { part, from: at / 1e3, to: (at + ms) / 1e3 });
        at += ms;
    }
    let rows = 1 + parts.iter().any(|p| p.0 == Part::Luma2) as usize;
    Mode { name, vis, width, height, period: (at + tail_ms) / 1e3, pulse: pulse_ms / 1e3, first: 0.0, rows, scans }
}

/// The pulse is before red: green and blue come first.
fn scottie(name: &'static str, vis: u16, size: (usize, usize), ms: f64) -> Mode {
    let mut m = mode(name, vis, size, 9.0, &[(Part::Red, 1.5, ms), (Part::Green, 1.5, ms), (Part::Blue, 1.5, ms)], 0.0);
    // the other two belong to the line whose red follows them, and the first line has a pulse of its own before all
    for s in &mut m.scans[1..] {
        s.from -= m.period;
        s.to -= m.period;
    }
    m.first = 0.009 + 2.0 * (1.5 + ms) / 1e3;
    m
}

fn modes() -> &'static [Mode] {
    static MODES: OnceLock<Vec<Mode>> = OnceLock::new();
    use Part::*;
    MODES.get_or_init(|| {
        let martin = |name, vis, size, ms| mode(name, vis, size, 4.862, &[(Green, 0.572, ms), (Blue, 0.572, ms), (Red, 0.572, ms)], 0.572);
        let pd = |name, vis, size, ms| mode(name, vis, size, 20.0, &[(Luma, 2.08, ms), (Cr, 0.0, ms), (Cb, 0.0, ms), (Luma2, 0.0, ms)], 0.0);
        let mp = |name, vis, ms| mode(name, vis, (320, 256), 9.0, &[(Luma, 1.0, ms), (Cr, 0.0, ms), (Cb, 0.0, ms), (Luma2, 0.0, ms)], 0.0);
        let pasokon = |name, vis, clock: f64| {
            let unit = 1e3 / clock;
            mode(name, vis, (640, 496), 25.0 * unit, &[(Red, 5.0 * unit, 640.0 * unit), (Green, 5.0 * unit, 640.0 * unit), (Blue, 5.0 * unit, 640.0 * unit)], 5.0 * unit)
        };
        vec![
            martin("Martin M1", 44, (320, 256), 146.432),
            martin("Martin M2", 40, (320, 256), 73.216),
            martin("Martin M3", 36, (320, 128), 146.432),
            martin("Martin M4", 32, (320, 128), 73.216),
            scottie("Scottie S1", 60, (320, 256), 138.24),
            scottie("Scottie S2", 56, (320, 256), 88.064),
            scottie("Scottie S3", 52, (320, 128), 138.24),
            scottie("Scottie S4", 48, (320, 128), 88.064),
            scottie("Scottie DX", 76, (320, 256), 345.6),
            mode("Robot 36", 8, (320, 240), 9.0, &[(Luma, 3.0, 88.0), (Chroma, 6.0, 44.0)], 0.0),
            mode("Robot 72", 12, (320, 240), 9.0, &[(Luma, 3.0, 138.0), (Cr, 6.0, 69.0), (Cb, 6.0, 69.0)], 0.0),
            mode("Wraase SC2-180", 55, (320, 256), 5.5225, &[(Red, 0.5, 235.0), (Green, 0.0, 235.0), (Blue, 0.0, 235.0)], 0.0),
            pasokon("Pasokon P3", 113, 4800.0),
            pasokon("Pasokon P5", 114, 3200.0),
            pasokon("Pasokon P7", 115, 2400.0),
            pd("PD50", 93, (320, 256), 91.52),
            pd("PD90", 99, (320, 256), 170.24),
            pd("PD120", 95, (640, 496), 121.6),
            pd("PD160", 98, (512, 400), 195.584),
            pd("PD180", 96, (640, 496), 183.04),
            pd("PD240", 97, (640, 496), 244.48),
            pd("PD290", 94, (800, 616), 228.8),
            mp("MP73", 0x2523, 140.0),
            mp("MP115", 0x2923, 223.0),
            mp("MP140", 0x2A23, 270.0),
            mp("MP175", 0x2C23, 340.0),
        ]
    })
}

/// The mode of a name, for the tests and the demo.
pub fn mode_of(name: &str) -> Option<&'static Mode> {
    modes().iter().find(|m| m.name == name)
}

// ---------- finding a picture ----------

/// The header's spectra: how often, over how long, and how far apart their bins are.
const STEP_S: f64 = 0.01;
const BIT_S: f64 = 0.03;
const BIN_HZ: f64 = 25.0;
/// Rows in a bit.
const ROWS: usize = 3;
/// Bits' worth of the leader that is looked at: what comes after the break in it.
const LEADER: usize = 9;
/// Bits' worth from the start bit to the stop bit of the longer code, both with it.
const LONG: usize = 18;
/// What part of the strength around it a tone of the header has on average. Noise gives 0.03, and a tone as strong as the
/// noise 0.5. The weakest of the headers received from satellites so far had 0.2 in its leader; what follows has to be a
/// code, and pulses where its mode has them.
const HEADER: f32 = 0.18;

/// The pulses' spectra.
const FINE_S: f64 = 0.002;
const PULSE_S: f64 = 0.005;
const PULSE_BIN_HZ: f64 = 62.5;
/// The pulses are added up over this long. A strong picture shows in the shorter time.
const LOOKS_S: [f64; 2] = [3.0, 9.0];
const LOOK_EVERY_S: f64 = 0.5;
const LEAST_PULSES: f64 = 4.0;
/// How far the pulses have to stand out of what is between them, as a part of the strength and against what noise does.
const CONTRAST: f32 = 0.2;
const SIGMAS: f32 = 8.0;

/// Spectra of a stream at an interval, in which a sound's 0 Hz may be anywhere.
struct Spectra {
    fft: Arc<dyn Fft<f32>>,
    window: usize,
    step: f64,
    bin_hz: f64,
    n: u64,
}

impl Spectra {
    fn new(rate: f64, window_s: f64, step_s: f64, bin_hz: f64) -> Self {
        Self { fft: FftPlanner::new().plan_fft_forward((rate / bin_hz).round() as usize), window: (window_s * rate).round() as usize, step: step_s * rate, bin_hz, n: 0 }
    }

    /// The first sample of a row.
    fn at(&self, row: u64) -> u64 {
        (row as f64 * self.step).round() as u64
    }

    /// The next one, once the stream has it.
    fn next(&mut self, stream: &VecDeque<Complex32>, gone: u64) -> Option<Row> {
        let from = (self.at(self.n) - gone) as usize;
        if from + self.window > stream.len() {
            return None;
        }
        let size = self.fft.len();
        let mut x: Vec<Complex32> = stream.range(from..from + self.window).copied().collect();
        x.resize(size, Complex32::default());
        self.fft.process(&mut x);
        self.n += 1;
        // so that a steady tone in the middle of its bin has all of the strength
        let scale = size as f32 / self.window as f32;
        let power: Vec<f32> = x.iter().map(|v| v.norm_sqr()).collect();
        let mut sum = 0.0;
        let sums = std::iter::once(0.0).chain(power.iter().map(|p| { sum += *p as f64; sum })).collect();
        Some(Row { power, sums, scale, bin_hz: self.bin_hz })
    }
}

struct Row {
    power: Vec<f32>,
    sums: Vec<f64>,
    scale: f32,
    bin_hz: f64,
}

impl Row {
    fn bin(&self, hz: f64) -> usize {
        (hz / self.bin_hz).round().rem_euclid(self.power.len() as f64) as usize
    }

    /// The part that a tone has of the strength from 1000 to 2400 Hz, in a sound whose 0 Hz is at `zero`.
    fn share(&self, zero: f64, hz: f64) -> f32 {
        let (a, b) = (self.bin(zero + 1000.0), self.bin(zero + 2400.0));
        let all = if a <= b { self.sums[b + 1] - self.sums[a] } else { self.sums[self.power.len()] - self.sums[a] + self.sums[b + 1] };
        self.scale * self.power[self.bin(zero + hz)] / (all as f32 + 1e-20)
    }
}

/// A header, or pulses without one.
#[derive(Clone, Copy, Debug)]
struct Found {
    mode: &'static Mode,
    /// Where the sound's 0 Hz is in the stream.
    zero: f64,
    /// When the pulse of the first line begins, s from the stream's beginning.
    first: f64,
    header: bool,
    score: f32,
}

/// Looks for pictures in a stream with the sound's band around its middle (FM), or with a stretch of dials.
struct Finder {
    rate: f64,
    /// Where the sound's 0 Hz may be, by the header's bins and by the pulses'.
    zeros: Vec<f64>,
    coarse: Vec<f64>,
    headers: Spectra,
    rows: VecDeque<Row>,
    pulses: Spectra,
    /// For each of `coarse`, what part of the strength the pulse's tone has.
    shares: Vec<VecDeque<f32>>,
    /// The best header of the last few rows, and the row it was found at.
    best: Option<(Found, u64)>,
    looked: u64,
}

impl Finder {
    fn new(rate: f64, from: f64, to: f64) -> Self {
        let grid = |step: f64| ((from / step).round() as i64..=(to / step).round() as i64).map(|k| k as f64 * step).collect::<Vec<_>>();
        let coarse = grid(PULSE_BIN_HZ);
        Self {
            rate,
            zeros: grid(BIN_HZ),
            headers: Spectra::new(rate, BIT_S, STEP_S, BIN_HZ),
            rows: VecDeque::new(),
            pulses: Spectra::new(rate, PULSE_S, FINE_S, PULSE_BIN_HZ),
            shares: vec![VecDeque::new(); coarse.len()],
            coarse,
            best: None,
            looked: 0,
        }
    }

    /// `busy`: a sound around there is being received already.
    fn push(&mut self, stream: &VecDeque<Complex32>, gone: u64, busy: impl Fn(f64) -> bool, out: &mut Vec<Found>) {
        while let Some(row) = self.headers.next(stream, gone) {
            self.rows.push_back(row);
            let need = (LEADER + LONG) * ROWS;
            if self.rows.len() > need {
                self.rows.pop_front();
            }
            if self.rows.len() < need {
                continue;
            }
            let now = self.headers.n;
            for &zero in &self.zeros {
                let Some((mode, bits, score)) = self.header(zero) else { continue };
                if self.best.is_none_or(|(b, _)| score > b.score) {
                    let start = self.headers.at(now - (LONG * ROWS) as u64) as f64 / self.rate;
                    self.best = Some((Found { mode, zero, first: start + bits as f64 * BIT_S, header: true, score }, now));
                }
            }
            if let Some((found, at)) = self.best && now >= at + 6 {
                self.best = None;
                out.push(self.settle(found, stream, gone));
            }
        }
        // what a header has just begun has pulses, too
        let begun: Vec<f64> = out.iter().map(|f| f.zero).collect();
        while let Some(row) = self.pulses.next(stream, gone) {
            for (all, &zero) in self.shares.iter_mut().zip(&self.coarse) {
                all.push_back(row.share(zero, SYNC_HZ));
                if all.len() > ((LOOKS_S[1] + 1.0) / FINE_S) as usize {
                    all.pop_front();
                }
            }
            if self.pulses.n >= self.looked + (LOOK_EVERY_S / FINE_S) as u64 {
                self.looked = self.pulses.n;
                let found = self.shares.iter().zip(&self.coarse).filter(|(_, zero)| !busy(**zero) && !begun.iter().any(|b| (b - *zero).abs() < 2.0 * HALF_HZ)).filter_map(|(all, &zero)| self.pulsing(all, zero));
                out.extend(found.max_by(|a, b| a.score.total_cmp(&b.score)));
            }
        }
    }

    /// The pulses around `zero` until now belonged to a picture that is over.
    fn forget(&mut self, zero: f64) {
        for (all, _) in self.shares.iter_mut().zip(&self.coarse).filter(|(_, z)| (*z - zero).abs() < 2.0 * HALF_HZ) {
            all.iter_mut().for_each(|v| *v = 0.0);
        }
    }

    /// Whether a header's start bit begins `LEADER` bits into the rows: the mode, and how many bits it has with the start
    /// and the stop.
    fn header(&self, zero: f64) -> Option<(&'static Mode, usize, f32)> {
        let share = |bit: usize, hz: f64| self.rows[bit * ROWS].share(zero, hz);
        if share(LEADER - 1, LEADER_HZ) < HEADER / 2.0 || share(LEADER, SYNC_HZ) < HEADER / 2.0 {
            return None;
        }
        let leader = (0..LEADER).map(|b| share(b, LEADER_HZ)).sum::<f32>();
        if leader < HEADER * LEADER as f32 {
            return None;
        }
        let bits: Vec<(bool, f32)> = (1..=16).map(|b| (share(LEADER + b, 1100.0), share(LEADER + b, 1300.0))).map(|(one, zero)| (one > zero, (one - zero).abs())).collect();
        let word = |n: usize| bits[..n].iter().enumerate().fold(0u16, |w, (i, b)| w | (b.0 as u16) << i);
        let (code, n) = match word(8) {
            0x23 => (word(16), 16),
            w if w.count_ones() % 2 == 0 => (w & 0x7F, 8),
            _ => return None,
        };
        let sum = share(LEADER, SYNC_HZ) + bits[..n].iter().map(|b| b.1).sum::<f32>() + share(LEADER + n + 1, SYNC_HZ);
        let mode = modes().iter().find(|m| m.vis == code)?;
        (sum > HEADER * (n + 2) as f32).then_some((mode, n + 2, (leader + sum) / (LEADER + n + 2) as f32))
    }

    /// The time and the pitch of a header, finer than the spectra have them.
    fn settle(&self, found: Found, stream: &VecDeque<Complex32>, gone: u64) -> Found {
        let n = if found.mode.vis > 0xFF { 16 } else { 8 };
        let code = found.mode.vis | if n == 8 { ((found.mode.vis.count_ones() % 2) as u16) << 7 } else { 0 };
        let start = found.first - (n + 2) as f64 * BIT_S;
        let tones: Vec<f64> = (0..n + 2).map(|b| if b == 0 || b == n + 1 { SYNC_HZ } else if code >> (b - 1) & 1 == 1 { 1100.0 } else { 1300.0 }).collect();
        let len = (BIT_S * self.rate) as usize;
        let score = |t: f64, zero: f64| -> f32 {
            let bit = |(b, hz): (usize, &f64)| {
                let Some(from) = (((t + b as f64 * BIT_S) * self.rate).round() as u64).checked_sub(gone).map(|v| v as usize) else { return 0.0 };
                let turn = Complex32::from_polar(1.0, (-TAU * (zero + hz) / self.rate) as f32);
                let mut z = Complex32::new(1.0, 0.0);
                stream.range(from.min(stream.len())..(from + len).min(stream.len())).map(|v| { let w = *v * z; z *= turn; w }).sum::<Complex32>().norm()
            };
            tones.iter().enumerate().map(bit).sum()
        };
        let mut best = (0.0, start, found.zero);
        for t in (-15..=15).map(|k| start + k as f64 * 1e-3) {
            for zero in (-3..=3).map(|k| found.zero + k as f64 * 5.0) {
                let s = score(t, zero);
                if s > best.0 {
                    best = (s, t, zero);
                }
            }
        }
        Found { zero: best.2, first: best.1 + (n + 2) as f64 * BIT_S + found.mode.first, ..found }
    }

    /// The mode whose interval the pulses come back at, if any.
    fn pulsing(&self, all: &VecDeque<f32>, zero: f64) -> Option<Found> {
        let mut best: Option<Found> = None;
        for span in LOOKS_S {
            let n = (span / FINE_S) as usize;
            if all.len() < n {
                break;
            }
            // the last rows, the first of them at `from`
            let (skip, from) = (all.len() - n, self.pulses.n - n as u64);
            // of two modes with one interval, the one with more lines is the one in use
            for mode in modes().iter().filter(|m| m.height > 128 && span / m.period >= LEAST_PULSES) {
                let bins = (mode.period / FINE_S).ceil() as usize;
                let (mut sums, mut counts) = (vec![0f32; bins], vec![0f32; bins]);
                let step = FINE_S / mode.period;
                let mut phase = 0.0;
                for v in all.range(skip..) {
                    let k = (phase * bins as f64) as usize;
                    sums[k] += v;
                    counts[k] += 1.0;
                    phase += step;
                    if phase >= 1.0 {
                        phase -= 1.0;
                    }
                }
                let mean: Vec<f32> = sums.iter().zip(&counts).map(|(s, c)| s / c.max(1.0)).collect();
                // spectra that lie in the pulse whole, and those that touch it
                let wide = ((mode.pulse - PULSE_S) / FINE_S).round().max(0.0) as usize + 1;
                let touch = (PULSE_S / FINE_S).ceil() as usize + 1;
                let over = |k: usize| (0..wide).map(|i| mean[(k + i) % bins]).sum::<f32>() / wide as f32;
                let peak = (0..bins).max_by(|&a, &b| over(a).total_cmp(&over(b))).unwrap();
                let away: Vec<usize> = (wide + touch..bins - touch).map(|i| (peak + i) % bins).collect();
                let floor = away.iter().map(|&k| mean[k]).sum::<f32>() / away.len() as f32;
                let next = away[..away.len() - wide].iter().map(|&k| over(k)).fold(0.0, f32::max);
                let contrast = over(peak) - floor;
                let noise = 0.14 / ((span / mode.period) * (mode.pulse / PULSE_S).max(1.0)).sqrt() as f32;
                if contrast < CONTRAST || contrast < SIGMAS * noise || next - floor > 0.5 * contrast || best.is_some_and(|b| b.score >= contrast) {
                    continue;
                }
                // back to the first of them that is still there
                let middle = (peak as f64 + wide as f64 / 2.0) / bins as f64 * mode.period + PULSE_S / 2.0;
                let there = |line: i64| {
                    let row = ((middle + line as f64 * mode.period - PULSE_S / 2.0) / FINE_S).round() as i64 + skip as i64;
                    (row - 1..=row + 1).filter_map(|r| all.get(usize::try_from(r).ok()?)).fold(0.0, |a, b| f32::max(a, *b)) > floor + 0.5 * contrast
                };
                let earliest = -((skip as f64 * FINE_S + mode.scans.iter().map(|s| s.from).fold(0.0, f64::min)) / mode.period).floor() as i64;
                let Some(line) = (earliest..(span / mode.period) as i64).find(|&k| there(k) && there(k + 1) as u8 + there(k + 2) as u8 + there(k + 3) as u8 > 1) else { continue };
                let first = self.pulses.at(from) as f64 / self.rate + middle - mode.pulse / 2.0 + line as f64 * mode.period;
                best = Some(Found { mode, zero, first, header: false, score: contrast });
            }
            if best.is_some() {
                break;
            }
        }
        best
    }
}

// ---------- receiving one ----------

/// The rate a picture is kept at.
const RATE: f64 = 8000.0;
/// How far a line's pulse is looked for from where it should be, before enough of them have shown the sender's clock, and
/// after.
const FAR_S: [f64; 2] = [0.006, 0.003];
/// The sender's clock is off by less than this.
const CLOCK: f64 = 3e-3;
/// Most clocks are off by no more than this, and noise moves a pulse by so much: a few pulses say little about the clock.
const USUAL_CLOCK: f64 = 2e-4;
const JITTER_S: f64 = 0.5e-3;
/// A pulse with this part of the strength counts for the clock and the tuning.
const CLEAR: f32 = 0.35;
/// So many of the pulses are within a millisecond of their time in a picture without a header.
const ON_TIME: f32 = 0.7;
/// After this long without pulses a picture is over.
const LOST_S: f64 = 6.0;
/// But one with a header, whose end is known, waits this much longer: a satellite that tumbles fades and comes back.
const AWAY_S: f64 = 20.0;

#[derive(Clone, Copy)]
struct Pulse {
    /// When it began, s, and its part of the strength there.
    at: f64,
    share: f32,
    /// The same where it should be.
    due: f32,
    /// How far its pitch is from 1200 Hz.
    off: f64,
}

struct Picture {
    id: u32,
    dial_hz: f64,
    mode: &'static Mode,
    zero: f64,
    header: bool,
    /// Its lines have been where the mode has them.
    sure: bool,
    over: bool,
    /// The sound around MIDDLE_HZ, and when its first sample was, s.
    z: Vec<Complex32>,
    z_at: f64,
    mixer: Mixer,
    filter: ComplexDecimator,
    /// Samples of the stream that went in.
    fed: u64,
    first: f64,
    period: f64,
    pulses: Vec<Pulse>,
    /// So many lines had come when its pulses were last there.
    heard: usize,
}

/// The sum of everything before each.
fn sums(x: impl Iterator<Item = Complex32>) -> Vec<Complex64> {
    let mut sum = Complex64::default();
    std::iter::once(sum).chain(x.map(|v| { sum += Complex64::new(v.re as f64, v.im as f64); sum })).collect()
}

/// How strong the sound is against the noise in its band by the pulses of some lines, dB.
fn strength(pulses: &[Pulse]) -> f64 {
    let mut all: Vec<f32> = pulses.iter().map(|p| p.share).collect();
    all.sort_by(f32::total_cmp);
    let share = all.get(all.len() / 2).map_or(0.5, |v| *v as f64).clamp(0.05, 0.995);
    10.0 * (share / (1.0 - share)).log10()
}

/// The filters smear what comes before and after a scan over its ends, a pulse above all: the pixels there take the
/// pitch from this far inside. Colour shows it more and has less to lose.
const EDGE_S: [f64; 2] = [0.7e-3, 1.3e-3];

impl Picture {
    fn new(id: u32, dial_hz: f64, found: Found, rate: f64, stream: &VecDeque<Complex32>, gone: u64) -> Self {
        let by = (rate / RATE).round() as usize;
        let taps = lowpass(64 * by, HALF_HZ, rate);
        let before = found.mode.scans.iter().map(|s| s.from).fold(0.0, f64::min);
        let from = (((found.first + before - 0.02) * rate).max(0.0) as u64).clamp(gone, gone + stream.len() as u64);
        Self {
            id,
            dial_hz,
            mode: found.mode,
            zero: found.zero,
            header: found.header,
            sure: false,
            over: false,
            z: Vec::new(),
            z_at: from as f64 / rate - (taps.len() - 1) as f64 / 2.0 / rate,
            mixer: Mixer::new(found.zero + MIDDLE_HZ, rate),
            filter: ComplexDecimator::new(taps, by),
            fed: from,
            first: found.first,
            period: found.mode.period,
            pulses: Vec::new(),
            heard: 0,
        }
    }

    fn push(&mut self, stream: &VecDeque<Complex32>, gone: u64) {
        let mut x: Vec<Complex32> = stream.range((self.fed - gone) as usize..).copied().collect();
        self.fed += x.len() as u64;
        self.mixer.process(&mut x);
        self.filter.process(&x, &mut self.z);
        while !self.over && (self.due(self.pulses.len() + 1) + 0.01 - self.z_at) * RATE < self.z.len() as f64 {
            let p = self.pulse(self.pulses.len());
            self.pulses.push(p);
            self.keep_time();
            self.judge();
        }
    }

    fn due(&self, line: usize) -> f64 {
        self.first + line as f64 * self.period
    }

    fn lines(&self) -> usize {
        self.mode.height / self.mode.rows
    }

    fn pulse(&self, line: usize) -> Pulse {
        let len = (self.mode.pulse * RATE).round() as usize;
        let clear = self.pulses.iter().filter(|p| p.share > CLEAR).count();
        let far = (FAR_S[(clear >= 6) as usize] * RATE) as i64;
        let due = (self.due(line) - self.z_at) * RATE;
        let from = due.round() as i64 - far;
        let x: Vec<Complex32> = (from..from + 2 * far + len as i64).map(|i| usize::try_from(i).ok().and_then(|i| self.z.get(i)).copied().unwrap_or_default()).collect();
        let turn = -TAU * (SYNC_HZ - MIDDLE_HZ) / RATE;
        let tone = sums(x.iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, (turn * i as f64) as f32)));
        let all = sums(x.iter().map(|v| Complex32::new(v.norm_sqr(), 0.0)));
        let share: Vec<f32> = (0..=2 * far as usize).map(|k| ((tone[k + len] - tone[k]).norm_sqr() / (len as f64 * (all[k + len].re - all[k].re) + 1e-20)) as f32).collect();
        let k = (0..share.len()).max_by(|&a, &b| share[a].total_cmp(&share[b])).unwrap();
        // the peak between samples
        let (a, b, c) = (share[k.saturating_sub(1)], share[k], share[(k + 1).min(share.len() - 1)]);
        let bend = (a - 2.0 * b + c) as f64;
        let finer = if bend < 0.0 { (0.5 * (a - c) as f64 / bend).clamp(-0.5, 0.5) } else { 0.0 };
        let inside = &x[k + len / 8..k + len - len / 8];
        let turned = inside.windows(2).map(|w| w[1] * w[0].conj()).sum::<Complex32>();
        let near = (0.0005 * RATE) as usize;
        Pulse {
            at: self.z_at + (from as f64 + k as f64 + finer) / RATE,
            share: b,
            due: share[far as usize - near..=far as usize + near].iter().copied().fold(0.0, f32::max),
            off: turned.arg() as f64 / TAU * RATE + MIDDLE_HZ - SYNC_HZ,
        }
    }

    /// The first line's time and the lines' interval by all clear pulses: a straight line through them, then again without
    /// those far off it.
    fn keep_time(&mut self) {
        let clear: Vec<(f64, f64, f64)> = self.pulses.iter().enumerate().filter(|(_, p)| p.share > CLEAR).map(|(i, p)| (i as f64, p.at, (p.share * p.share) as f64)).collect();
        if clear.is_empty() {
            return;
        }
        for far in [2.5e-3, 0.7e-3] {
            let near: Vec<_> = clear.iter().filter(|(i, at, _)| (at - self.first - i * self.period).abs() < if self.pulses.len() < 6 { FAR_S[0] } else { far }).collect();
            let w: f64 = near.iter().map(|p| p.2).sum();
            if w == 0.0 {
                return;
            }
            let (mi, mt) = (near.iter().map(|p| p.0 * p.2).sum::<f64>() / w, near.iter().map(|p| p.1 * p.2).sum::<f64>() / w);
            let spread: f64 = near.iter().map(|p| p.2 * (p.0 - mi).powi(2)).sum();
            if near.len() >= 6 {
                let doubt = (JITTER_S / (USUAL_CLOCK * self.mode.period)).powi(2);
                let slope = (near.iter().map(|p| p.2 * (p.0 - mi) * (p.1 - mt)).sum::<f64>() + doubt * self.mode.period) / (spread + doubt);
                self.period = slope.clamp(self.mode.period * (1.0 - CLOCK), self.mode.period * (1.0 + CLOCK));
            }
            self.first = mt - mi * self.period;
        }
    }

    /// Whether there is a picture still, or at all.
    fn judge(&mut self) {
        let n = self.pulses.len();
        let enough = ((LOST_S / self.mode.period).round() as usize).clamp(4, 24);
        // what noise alone gives, and more
        let least = 1.5 / (self.mode.pulse * 2.0 * HALF_HZ) as f32 + 0.12;
        let there = |k: usize| self.pulses[n - k..].iter().map(|p| p.due).sum::<f32>() / k as f32 > least;
        if !self.sure && self.header && n >= (enough / 2).max(4) && there(n.min(enough)) {
            self.sure = true;
        }
        // without a header there is only their beat to go by: sounds that come back at an interval aren't as exact
        if !self.sure && n >= enough && there(enough) {
            let on_time = self.pulses.iter().enumerate().filter(|(i, p)| p.share > CLEAR && (p.at - self.due(*i)).abs() < 1e-3).count();
            self.sure = on_time as f32 > ON_TIME * n as f32;
        }
        if n < enough || there(enough) {
            self.heard = n;
        } else if !self.header || (n - self.heard) as f64 * self.period > AWAY_S {
            self.over = true;
        }
        if n >= self.lines() {
            self.over = true;
        }
        if self.over {
            self.pulses.truncate(self.received());
        }
    }

    /// Lines without what came after the last one that was heard.
    fn received(&self) -> usize {
        if self.heard >= self.pulses.len() {
            return self.pulses.len();
        }
        self.pulses[..self.heard].iter().rposition(|p| p.due > CLEAR).map_or(0, |i| i + 1)
    }

    /// Whether its pulses are gone for now.
    fn away(&self) -> bool {
        self.heard < self.pulses.len()
    }

    /// It is over since the next one began, whose first line was at `next`.
    fn end(&mut self, next: f64) {
        self.over = true;
        self.pulses.truncate(((next - self.first) / self.period).max(0.0) as usize);
        self.pulses.truncate(self.received());
    }

    /// Goes on with pulses found anew, if they are its own that are back after a while: they are where its lines are, and
    /// give the clock better than the few from before.
    fn resume(&mut self, found: &Found) -> bool {
        let lines = ((found.first - self.first) / self.period).round();
        let own = found.mode.name == self.mode.name && lines > 0.0 && (found.first - self.first - lines * self.period).abs() < FAR_S[0];
        if own {
            self.period = ((found.first - self.first) / lines).clamp(self.mode.period * (1.0 - CLOCK), self.mode.period * (1.0 + CLOCK));
        }
        own
    }

    fn rows(&self) -> usize {
        self.received() * self.mode.rows
    }

    /// The strength of the sound against the noise in its band, dB.
    fn db(&self) -> f64 {
        strength(&self.pulses[..self.received()])
    }

    /// How far the pitch is off in a line, from the pulses around it.
    fn off(&self, line: usize) -> f64 {
        let near = &self.pulses[line.saturating_sub(12)..(line + 13).min(self.pulses.len())];
        let mut off: Vec<f64> = near.iter().filter(|p| p.share > CLEAR && p.off.abs() < 150.0).map(|p| p.off).collect();
        off.sort_by(f64::total_cmp);
        off.get(off.len() / 2).copied().unwrap_or(0.0)
    }

    /// The rows received, as RGBA.
    fn draw(&self) -> Vec<u8> {
        let (m, w) = (self.mode, self.mode.width);
        let lines = self.received();
        let mut planes = vec![[vec![0f32; w], vec![0f32; w], vec![0f32; w], vec![0f32; w]]; lines];
        let mut odd = 0.0;
        for (line, planes) in planes.iter_mut().enumerate() {
            let (from, to) = m.scans.iter().fold((0.0, 0.0), |(a, b), s| (f64::min(a, s.from), f64::max(b, s.to)));
            let start = (((self.due(line) + from - self.z_at) * RATE).floor() as i64 - 4).max(1) as usize;
            let end = (((self.due(line) + to - self.z_at) * RATE).ceil() as i64 + 4).clamp(start as i64, self.z.len() as i64) as usize;
            let turned = sums((start..end).map(|i| self.z[i] * self.z[i - 1].conj()));
            let off = self.off(line);
            // the noise asks for more than a pixel at a time, by how much of it there is around the line
            let near = &self.pulses[line.saturating_sub(5)..(line + 6).min(lines)];
            let least = 0.4e-3 * 10f64.powf((20.0 - strength(near)) / 11.0);
            // noise alone would be green: it has no colour where the pulses aren't in their places
            let mut due: Vec<f32> = near.iter().map(|p| p.due).collect();
            due.sort_by(f32::total_cmp);
            let colour = ((due[due.len() / 2] - 0.2) / 0.3).clamp(0.0, 1.0);
            // the mean pitch from one time to another; the angle at i lies between i - 1 and i
            let upto = |t: f64| {
                let x = ((self.due(line) + t - self.z_at) * RATE + 0.5 - start as f64).clamp(0.0, (turned.len() - 1) as f64);
                let i = (x as usize).min(turned.len().saturating_sub(2));
                turned[i] + (turned[(i + 1).min(turned.len() - 1)] - turned[i]) * (x - i as f64)
            };
            let pitch = |a: f64, b: f64| (upto(b) - upto(a)).arg() / TAU * RATE + MIDDLE_HZ - off;
            for s in &m.scans {
                let pixel = (s.to - s.from) / w as f64;
                let half = (pixel.max(least).min(8e-3)) / 2.0;
                let edge = EDGE_S[matches!(s.part, Part::Cr | Part::Cb | Part::Chroma) as usize];
                let (first, last) = (s.from + edge, s.to - edge);
                let plane = match s.part {
                    Part::Red | Part::Luma => 0,
                    Part::Green | Part::Cr | Part::Chroma => 1,
                    Part::Blue | Part::Cb => 2,
                    Part::Luma2 => 3,
                };
                for (x, v) in planes[plane].iter_mut().enumerate() {
                    let t = (s.from + (x as f64 + 0.5) * pixel).clamp(first + pixel / 2.0, last - pixel / 2.0);
                    *v = ((pitch((t - half).max(first), (t + half).min(last)) - BLACK_HZ) / (WHITE_HZ - BLACK_HZ) * 255.0) as f32;
                    if matches!(s.part, Part::Cr | Part::Cb | Part::Chroma) {
                        *v = 128.0 + (*v - 128.0) * colour;
                    }
                }
                if s.part == Part::Chroma {
                    // the gap before it says which of the two it is
                    let high = pitch(s.from - 5.5e-3, s.from - 2e-3) > LEADER_HZ;
                    odd += if high == (line % 2 == 1) { 1.0 } else { -1.0 };
                }
            }
        }
        let shift = (!self.header && odd < 0.0) as usize;
        let mut out = Vec::with_capacity(self.rows() * w * 4);
        let mut put = |rgb: [f32; 3]| out.extend(rgb.map(|v| v.round().clamp(0.0, 255.0) as u8).into_iter().chain([255]));
        let ycc = |y: f32, cr: f32, cb: f32| {
            let (y, cr, cb) = (298.082 * (y - 16.0), cr - 128.0, cb - 128.0);
            [y + 408.583 * cr, y - 100.291 * cb - 208.12 * cr, y + 516.411 * cb].map(|v| v / 256.0)
        };
        for (line, p) in planes.iter().enumerate() {
            match m.scans[1].part {
                Part::Chroma => {
                    // of the pair, the even line has Cr
                    let even = (line + shift) & !1;
                    let of = |k: usize| k.checked_sub(shift).and_then(|k| planes.get(k)).map(|p| &p[1]);
                    let grey = vec![128.0; w];
                    let (cr, cb) = (of(even).or(of(even + 2)).unwrap_or(&grey), of(even + 1).or(even.checked_sub(1).and_then(of)).unwrap_or(&grey));
                    (0..w).for_each(|x| put(ycc(p[0][x], cr[x], cb[x])));
                }
                Part::Cr => {
                    (0..w).for_each(|x| put(ycc(p[0][x], p[1][x], p[2][x])));
                    if m.rows == 2 {
                        (0..w).for_each(|x| put(ycc(p[3][x], p[1][x], p[2][x])));
                    }
                }
                _ => (0..w).for_each(|x| put([p[0][x], p[1][x], p[2][x]])),
            }
        }
        out
    }
}

// ---------- listening ----------

/// A picture, or as much of it as there is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shown {
    pub id: u32,
    /// The FM channel, or the dial of a single sideband receiver.
    pub hz: f64,
    pub mode: &'static str,
    pub width: usize,
    /// Rows received, of all that the mode has.
    pub rows: usize,
    pub height: usize,
    /// Its header was heard, so the first row is the first one sent.
    pub header: bool,
    pub over: bool,
    /// The sound against the noise in its band, dB.
    pub db: f32,
    pub at_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// The latest at the end, those still coming included.
    pub pictures: Vec<Shown>,
}

/// As many finished ones are kept for the app to take.
const KEPT: usize = 4;
/// How far back the stream goes, s: to the first of the pulses that a picture is found by.
const BACK_S: f64 = LOOKS_S[1] + 3.0;

/// One channel, or a stretch of dials.
struct Channel {
    middle_hz: f64,
    way: Way,
    narrow: Narrow,
    chase: Option<Chase>,
    last: Complex32,
    sound: Mixer,
    filter: ComplexDecimator,
    rate: f64,
    stream: VecDeque<Complex32>,
    gone: u64,
    finder: Finder,
    pictures: Vec<Picture>,
}

/// The rate of an FM channel before its sound is taken out, and of a stretch of dials.
const FM_RATE: f64 = 24_000.0;
const SSB_RATE: f64 = 16_000.0;

/// How fast a satellite in a low orbit comes or goes at most, against the speed of light.
const FASTEST: f64 = 2.7e-5;
/// Doppler that an FM channel has room for as it is.
const ROOM_HZ: f64 = 4000.0;
/// What an FM channel takes around its carrier, each way.
const CARRIER_HZ: f64 = 7000.0;

/// Goes after the carrier of a satellite, which its speed moves about by more than an FM channel is wide.
struct Chase {
    reach: f64,
    fft: Arc<dyn Fft<f32>>,
    /// The mean power by frequency, and what came since the last spectrum.
    power: Vec<f32>,
    block: Vec<Complex32>,
    /// Where the carrier is, from the middle of the channel; none before there was one.
    at: Option<f64>,
    turn: f64,
    narrow: ComplexDecimator,
}

impl Chase {
    const RATE: f64 = 2.0 * FM_RATE;
    const N: usize = 1024;

    fn new(reach: f64) -> Self {
        Self {
            reach,
            fft: FftPlanner::new().plan_fft_forward(Self::N),
            power: vec![0.0; Self::N],
            block: Vec::new(),
            at: None,
            turn: 0.0,
            narrow: ComplexDecimator::new(lowpass(65, CARRIER_HZ + 2000.0, Self::RATE), 2),
        }
    }

    fn process(&mut self, x: &[Complex32]) -> Vec<Complex32> {
        let mut out = Vec::new();
        for part in x.chunks(Self::N) {
            self.look(part);
            let step = self.at.unwrap_or(0.0) / Self::RATE;
            let turned: Vec<Complex32> = part
                .iter()
                .map(|v| {
                    self.turn = (self.turn - step).fract();
                    v * Complex32::from_polar(1.0, (TAU * self.turn) as f32)
                })
                .collect();
            self.narrow.process(&turned, &mut out);
        }
        out
    }

    /// The carrier is in the middle of the stretch as wide as a channel that has the most power.
    fn look(&mut self, part: &[Complex32]) {
        self.block.extend_from_slice(part);
        if self.block.len() < Self::N {
            return;
        }
        let mut x: Vec<Complex32> = self.block.drain(..).take(Self::N).collect();
        self.fft.process(&mut x);
        for (p, v) in self.power.iter_mut().zip(&x) {
            *p += (v.norm_sqr() - *p) * 0.08;
        }
        let bin = Self::RATE / Self::N as f64;
        let power = |hz: f64| self.power[((hz / bin).round() as i64).rem_euclid(Self::N as i64) as usize] as f64;
        let (reach, half) = ((self.reach / bin) as i64, (CARRIER_HZ / bin) as i64);
        let sum = |k: i64| (k - half..=k + half).map(|i| power(i as f64 * bin)).sum::<f64>();
        let (mut now, mut sums) = (sum(-reach), Vec::new());
        for k in -reach..=reach {
            sums.push(now);
            now += power((k + half + 1) as f64 * bin) - power((k - half) as f64 * bin);
        }
        let best = (0..sums.len()).max_by(|&a, &b| sums[a].total_cmp(&sums[b])).unwrap() as i64 - reach;
        // the noise is what the emptiest places have; the weight of what stands over it is the carrier's middle
        let mut floor: Vec<f64> = (-reach - half..=reach + half).map(|k| power(k as f64 * bin)).collect();
        floor.sort_by(f64::total_cmp);
        let floor = floor[floor.len() / 4];
        let over = |k: i64| (power(k as f64 * bin) - floor).max(0.0);
        let all: f64 = (best - half..=best + half).map(over).sum();
        if all < 1.5 * floor * (2 * half + 1) as f64 {
            return;
        }
        let middle = (best - half..=best + half).map(|k| k as f64 * bin * over(k)).sum::<f64>() / all;
        // a new transmission begins where it is, one that goes on moves slowly
        self.at = Some(match self.at {
            Some(at) if (at - middle).abs() < 2500.0 => at + (middle - at) * 0.1,
            _ => middle,
        });
    }
}

impl Channel {
    /// `far`: how far off its middle an FM channel's carrier may be, Hz.
    fn new(fs: f64, center_hz: f64, middle_hz: f64, way: Way, far: f64) -> Self {
        let side = match way {
            Way::Fm => 0.0,
            Way::Usb => MIDDLE_HZ,
            Way::Lsb => -MIDDLE_HZ,
        };
        let (narrow, rate, reach) = if way == Way::Fm { (FM_RATE, RATE, 75.0) } else { (SSB_RATE, SSB_RATE, DIALS_HZ) };
        let chase = (way == Way::Fm && far > ROOM_HZ).then(|| Chase::new(far));
        let narrow = if chase.is_some() { Chase::RATE } else { narrow };
        Self {
            middle_hz,
            way,
            narrow: Narrow::new(fs, middle_hz + side - center_hz, narrow as usize, 0.0),
            chase,
            last: Complex32::default(),
            sound: Mixer::new(MIDDLE_HZ, FM_RATE),
            filter: ComplexDecimator::new(lowpass(129, 1.4 * HALF_HZ, FM_RATE), (FM_RATE / RATE) as usize),
            rate,
            stream: VecDeque::new(),
            gone: 0,
            finder: Finder::new(rate, -MIDDLE_HZ - reach, -MIDDLE_HZ + reach),
            pictures: Vec::new(),
        }
    }

    fn fits(fs: f64, center_hz: f64, middle_hz: f64, way: Way) -> bool {
        (middle_hz - center_hz).abs() + if way == Way::Fm { FM_RATE / 2.0 } else { SSB_RATE / 2.0 + MIDDLE_HZ } < 0.48 * fs
    }

    /// The dial of a sound whose 0 Hz is at `zero`, to 10 Hz.
    fn dial(&self, zero: f64) -> f64 {
        let up = zero + MIDDLE_HZ;
        let hz = self.middle_hz + match self.way {
            Way::Fm => 0.0,
            Way::Usb => up,
            Way::Lsb => -up,
        };
        (hz / 10.0).round() * 10.0
    }

    /// The sound of an FM channel, on the end of the stream.
    fn sound_of(&mut self, x: &[Complex32]) {
        let mut y: Vec<Complex32> = x.iter().map(|&v| Complex32::new((v * std::mem::replace(&mut self.last, v).conj()).arg(), 0.0)).collect();
        self.sound.process(&mut y);
        let mut out = Vec::new();
        self.filter.process(&y, &mut out);
        self.stream.extend(out);
    }

    fn push(&mut self, iq: &[Complex32], next: &mut u32) {
        self.narrow.push(iq);
        let mut x = std::mem::take(&mut self.narrow.stream);
        if let Some(chase) = &mut self.chase {
            x = chase.process(&x);
        }
        match self.way {
            Way::Fm => self.sound_of(&x),
            Way::Usb => self.stream.extend(x),
            Way::Lsb => self.stream.extend(x.iter().map(|v| v.conj())),
        }
        let mut found = Vec::new();
        let busy: Vec<f64> = self.pictures.iter().filter(|p| !p.away()).map(|p| p.zero).collect();
        let near = |a: f64, b: f64| (a - b).abs() < 2.0 * HALF_HZ;
        self.finder.push(&self.stream, self.gone, |zero| busy.iter().any(|&b| near(zero, b)), &mut found);
        for f in found {
            if !f.header && self.pictures.iter_mut().any(|p| near(p.zero, f.zero) && p.resume(&f)) {
                continue;
            }
            *next += 1;
            self.pictures.push(Picture::new(*next, self.dial(f.zero), f, self.rate, &self.stream, self.gone));
        }
        for p in &mut self.pictures {
            p.push(&self.stream, self.gone);
        }
        // a new one ends what came before it on its frequency, once it is sure to be one
        let begun: Vec<(u32, f64, f64)> = self.pictures.iter().filter(|p| p.sure).map(|p| (p.id, p.zero, p.first)).collect();
        for p in &mut self.pictures {
            if let Some(b) = begun.iter().find(|b| b.0 > p.id && near(b.1, p.zero)) {
                p.end(b.2);
            }
        }
        let extra = self.stream.len().saturating_sub((BACK_S * self.rate) as usize);
        self.stream.drain(..extra);
        self.gone += extra as u64;
    }
}

pub struct Listener {
    fs: f64,
    samples: u64,
    channels: Vec<Channel>,
    next: u32,
    /// Finished ones, drawn.
    done: VecDeque<(Shown, Vec<u8>)>,
    pub summary: Summary,
}

impl Listener {
    /// Every channel for pictures that a stream has, and `more_hz` in FM, which may be a satellite's.
    pub fn new(fs: f64, center_hz: f64, more_hz: Option<f64>) -> Self {
        let more = more_hz.filter(|hz| !CHANNELS.iter().any(|c| c.1 == Way::Fm && (c.0 - hz).abs() < 6e3)).map(|hz| (hz, Way::Fm));
        let channels = CHANNELS.into_iter().chain(more).filter(|&(hz, way)| Channel::fits(fs, center_hz, hz, way)).map(|(hz, way)| Channel::new(fs, center_hz, hz, way, if more == Some((hz, way)) { FASTEST * hz } else { 0.0 })).collect();
        Self { fs, samples: 0, channels, next: 0, done: VecDeque::new(), summary: Summary::default() }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        self.samples += iq.len() as u64;
        for c in &mut self.channels {
            c.push(iq, &mut self.next);
            for p in c.pictures.extract_if(.., |p| p.over) {
                c.finder.forget(p.zero);
                if p.sure && !p.pulses.is_empty() {
                    self.done.push_back((shown(&p), p.draw()));
                }
            }
        }
        while self.done.len() > KEPT {
            self.done.pop_front();
        }
        let coming = self.channels.iter().flat_map(|c| &c.pictures).filter(|p| p.sure).map(shown);
        self.summary.pictures = self.done.iter().map(|d| d.0.clone()).chain(coming).collect();
        self.summary.pictures.sort_by_key(|p| p.id);
    }

    /// What there is of a picture so far, as RGBA: its rows, all as wide as the mode has them.
    pub fn picture(&self, id: u32) -> Option<Vec<u8>> {
        let coming = || self.channels.iter().flat_map(|c| &c.pictures).find(|p| p.id == id).map(Picture::draw);
        self.done.iter().find(|d| d.0.id == id).map(|d| d.1.clone()).or_else(coming)
    }
}

fn shown(p: &Picture) -> Shown {
    Shown {
        id: p.id,
        hz: p.dial_hz,
        mode: p.mode.name,
        width: p.mode.width,
        rows: p.rows(),
        height: p.mode.height,
        header: p.header,
        over: p.over,
        db: p.db() as f32,
        at_s: p.first,
    }
}

// ---------- a short capture ----------

/// A picture that was on the air during a capture, too short to hold a header or more than a few lines.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub mode: &'static str,
    /// Pulses at the mode's interval.
    pub pulses: usize,
    /// What the channel takes, by how far the sound swings it (Carson's rule), Hz.
    pub width_hz: f64,
}

/// How much of the strength a tone takes for the sound to be a tone at all, whatever its pitch.
const TONE: f32 = 0.6;

/// Whether an FM channel carries a picture: a sound that is one tone from black to white and nothing else, broken by pulses
/// as long and as far apart as one of the modes has them, each of them there.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let mut c = Channel::new(fs, 0.0, offset_hz, Way::Fm, 0.0);
    c.narrow.push(iq);
    let x = std::mem::take(&mut c.narrow.stream);
    c.sound_of(&x);
    // a sound of one tone swings by its root mean square times the root of two
    let turns: Vec<f64> = x.windows(2).map(|w| (w[1] * w[0].conj()).arg() as f64 / TAU * FM_RATE).collect();
    let mean = turns.iter().sum::<f64>() / turns.len().max(1) as f64;
    let swing = (2.0 * turns.iter().map(|t| (t - mean).powi(2)).sum::<f64>() / turns.len().max(1) as f64).sqrt();
    let mut spectra = Spectra::new(RATE, PULSE_S, FINE_S, PULSE_BIN_HZ);
    let rows: Vec<(f32, f32)> = std::iter::from_fn(|| spectra.next(&c.stream, 0))
        .map(|r| (r.share(-MIDDLE_HZ, SYNC_HZ), (0..=16).map(|k| r.share(-MIDDLE_HZ, 1400.0 + k as f64 * PULSE_BIN_HZ)).fold(0.0, f32::max)))
        .collect();
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, _) in rows.iter().enumerate().filter(|(_, r)| r.0 > 0.5) {
        match runs.last_mut() {
            Some(run) if run.1 + 1 >= i => run.1 = i,
            _ => runs.push((i, i)),
        }
    }
    let toned = rows.iter().filter(|r| r.0.max(r.1) > TONE).count();
    if runs.len() < 2 || (toned as f32) < 0.8 * rows.len() as f32 {
        return None;
    }
    // the middle of each pulse, by the strength of its tone around it
    let middle = |&(a, b): &(usize, usize)| {
        let near = a.saturating_sub(2)..(b + 3).min(rows.len());
        near.clone().map(|i| i as f64 * rows[i].0 as f64).sum::<f64>() / near.map(|i| rows[i].0 as f64).sum::<f64>() * FINE_S
    };
    let at: Vec<f64> = runs.iter().map(middle).collect();
    let far = |m: &Mode| at.windows(2).map(|w| (w[1] - w[0] - m.period).abs()).fold(0.0, f64::max);
    let mode = modes().iter().filter(|m| m.height > 128).min_by(|a, b| far(a).total_cmp(&far(b)))?;
    // one at the edge of the capture may be cut; two say enough only when they are as long as no other mode has them
    let long = |&(a, b): &(usize, usize)| (b - a) as f64 * FINE_S;
    let fits = runs[1..runs.len() - (runs.len() > 2) as usize].iter().all(|r| (mode.pulse - PULSE_S - 2e-3..mode.pulse + 2e-3).contains(&long(r)));
    (far(mode) < 1.5e-3 && fits && (runs.len() > 2 || mode.pulse > 0.015)).then_some(Report { mode: mode.name, pulses: runs.len(), width_hz: 2.0 * (swing + WHITE_HZ) })
}

// ---------- synthesis (tests and the demo) ----------

/// A sender: the pitch of a picture's sound from moment to moment, its header first. `clock`: how many times faster than
/// it should its clock runs.
pub struct Sender {
    mode: &'static Mode,
    /// RGB of `width` x `height`.
    image: Vec<u8>,
    clock: f64,
}

/// The header with its leader, s.
fn header_s(m: &Mode) -> f64 {
    0.61 + if m.vis > 0xFF { 18.0 } else { 10.0 } * BIT_S
}

impl Sender {
    pub fn new(mode: &'static Mode, image: Vec<u8>, clock: f64) -> Self {
        assert_eq!(image.len(), mode.width * mode.height * 3);
        Self { mode, image, clock }
    }

    /// How long it takes, s.
    pub fn seconds(&self) -> f64 {
        let m = self.mode;
        let end = m.first + (m.height / m.rows) as f64 * m.period + m.scans.iter().map(|s| s.to - m.period).fold(0.0, f64::max);
        (header_s(m) + end) / self.clock
    }

    /// The pitch at `t` seconds, None before the picture and after it.
    pub fn pitch(&self, t: f64) -> Option<f64> {
        let m = self.mode;
        let t = t * self.clock;
        if t < 0.0 || t >= self.seconds() * self.clock {
            return None;
        }
        if t < 0.61 {
            return Some(if (0.3..0.31).contains(&t) { SYNC_HZ } else { LEADER_HZ });
        }
        let t = t - 0.61;
        let bits = if m.vis > 0xFF { 16 } else { 8 };
        let bit = (t / BIT_S) as usize;
        if bit < bits + 2 {
            let code = m.vis | if bits == 8 { ((m.vis.count_ones() % 2) as u16) << 7 } else { 0 };
            return Some(if bit == 0 || bit == bits + 1 { SYNC_HZ } else if code >> (bit - 1) & 1 == 1 { 1100.0 } else { 1300.0 });
        }
        let t = t - (bits + 2) as f64 * BIT_S;
        // the pulse of its own that Scottie's first line has
        if m.first > 0.0 && t < 0.009 {
            return Some(SYNC_HZ);
        }
        let t = t - m.first;
        let line = (t / m.period).floor();
        let at = t - line * m.period;
        if line >= 0.0 && (line as usize) < m.height / m.rows && at < m.pulse {
            return Some(SYNC_HZ);
        }
        for s in &m.scans {
            let ahead = (s.from < 0.0) as usize as f64;
            let at = at - ahead * m.period;
            let line = (line + ahead) as i64;
            if at >= s.from && at < s.to && line >= 0 && (line as usize) < m.height / m.rows {
                let x = ((at - s.from) / (s.to - s.from) * m.width as f64) as usize;
                return Some(BLACK_HZ + (WHITE_HZ - BLACK_HZ) / 255.0 * self.value(s.part, line as usize, x.min(m.width - 1)));
            }
            if s.part == Part::Chroma && at >= s.from - 0.006 && at < s.from {
                return Some(if at >= s.from - 0.0015 { LEADER_HZ } else if line % 2 == 0 { BLACK_HZ } else { WHITE_HZ });
            }
        }
        Some(BLACK_HZ)
    }

    fn value(&self, part: Part, line: usize, x: usize) -> f64 {
        let (m, w) = (self.mode, self.mode.width);
        let rgb = |row: usize| -> [f64; 3] { std::array::from_fn(|c| self.image[(row.min(m.height - 1) * w + x) * 3 + c] as f64) };
        let row = line * m.rows;
        let mean = |a: usize| { let (p, q) = (rgb(a), rgb(a + 1)); std::array::from_fn::<f64, 3, _>(|c| (p[c] + q[c]) / 2.0) };
        let luma = |[r, g, b]: [f64; 3]| 16.0 + (65.738 * r + 129.057 * g + 25.064 * b) / 256.0;
        let cr = |[r, g, b]: [f64; 3]| 128.0 + (112.439 * r - 94.154 * g - 18.285 * b) / 256.0;
        let cb = |[r, g, b]: [f64; 3]| 128.0 + (-37.945 * r - 74.494 * g + 112.439 * b) / 256.0;
        let colour = || if m.rows == 2 { mean(row) } else { rgb(row) };
        match part {
            Part::Red => rgb(row)[0],
            Part::Green => rgb(row)[1],
            Part::Blue => rgb(row)[2],
            Part::Luma => luma(rgb(row)),
            Part::Luma2 => luma(rgb(row + 1)),
            Part::Cr => cr(colour()),
            Part::Cb => cb(colour()),
            Part::Chroma => if row % 2 == 0 { cr(mean(row)) } else { cb(mean(row - 1)) },
        }
    }
}

/// A picture to send: the sky from dark to light, the sun, hills, and bars of colour at the bottom.
pub fn view(width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 3);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let sun = ((u - 0.7) * width as f32 / height as f32).hypot(v - 0.3);
            let hill = 0.62 + 0.08 * (u * 9.0).sin() + 0.04 * (u * 23.0 + 1.0).sin();
            let bars = [[255, 255, 255], [255, 220, 0], [0, 200, 220], [0, 170, 60], [200, 40, 160], [210, 40, 30], [30, 50, 190], [0, 0, 0]];
            out.extend(if v > 0.88 {
                bars[((u * 8.0) as usize).min(7)]
            } else if v > hill {
                [(30.0 + 60.0 * v) as u8, (90.0 + 50.0 * (u * 40.0).sin().abs()) as u8, 50]
            } else if sun < 0.12 {
                [255, 230, 120]
            } else {
                [(40.0 + 200.0 * v) as u8, (70.0 + 170.0 * v) as u8, (140.0 + 100.0 * v) as u8]
            });
        }
    }
    out
}

/// A sender's sound on the air, a piece at a time: in FM with 3 kHz of deviation, or in single sideband.
pub struct Transmitter {
    sender: Sender,
    way: Way,
    fs: f64,
    offset_hz: f64,
    /// Before the picture begins, s. It begins again after `every` seconds.
    wait: f64,
    every: f64,
    n: u64,
    sound: f64,
    carrier: f64,
}

impl Transmitter {
    pub fn new(sender: Sender, way: Way, fs: f64, offset_hz: f64, wait: f64, every: f64) -> Self {
        Self { sender, way, fs, offset_hz, wait, every, n: 0, sound: 0.0, carrier: 0.0 }
    }

    pub fn next(&mut self, n: usize) -> Vec<Complex32> {
        (0..n)
            .map(|_| {
                let t = (self.n as f64 / self.fs - self.wait).rem_euclid(self.every);
                self.n += 1;
                let pitch = self.sender.pitch(t);
                self.sound = (self.sound + pitch.unwrap_or(0.0) / self.fs).fract();
                let hz = self.offset_hz + match self.way {
                    Way::Fm => 3000.0 * if pitch.is_some() { (TAU * self.sound).sin() } else { 0.0 },
                    Way::Usb => pitch.unwrap_or(0.0),
                    Way::Lsb => -pitch.unwrap_or(0.0),
                };
                self.carrier = (self.carrier + hz / self.fs).fract();
                let on = if self.way == Way::Fm || pitch.is_some() { 1.0 } else { 0.0 };
                Complex32::from_polar(on, (TAU * self.carrier) as f32)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::Lcg;

    /// Noise with a power of `p` in the whole stream, close enough to normal.
    fn add_noise(x: &mut [Complex32], p: f64, seed: u64) {
        let mut g = Lcg(seed);
        // six of them, each a twelfth when squared
        let a = p.sqrt() as f32;
        x.iter_mut().for_each(|v| *v += Complex32::new((0..6).map(|_| g.next()).sum::<f32>(), (0..6).map(|_| g.next()).sum::<f32>()) * a);
    }

    /// The signal against the noise in `band` Hz, dB, as the noise's power in all of `fs`.
    fn noise_at(db: f64, band: f64, fs: f64) -> f64 {
        10f64.powf(-db / 10.0) * fs / band
    }

    struct On {
        way: Way,
        center: f64,
        dial: f64,
        clock: f64,
        /// What of it the radio missed, and when it stops, s.
        from: f64,
        to: f64,
        noise: f64,
    }

    const FS: f64 = 48e3;
    const ISS: On = On { way: Way::Fm, center: 145.79e6, dial: 145.8e6, clock: 1.0, from: 0.0, to: 1e3, noise: 0.0 };

    /// Receives a picture, and gives what was sent with it.
    fn receive(name: &str, on: On) -> (Listener, Vec<u8>) {
        let mode = mode_of(name).unwrap();
        let image = view(mode.width, mode.height);
        let sender = Sender::new(mode, image.clone(), on.clock);
        let to = on.to.min(sender.seconds() + 9.0);
        let mut t = Transmitter::new(sender, on.way, FS, on.dial - on.center, 1.0, 1e6);
        t.n = (on.from * FS) as u64;
        let mut l = Listener::new(FS, on.center, None);
        for k in 0..((to - on.from) * 4.0) as u64 {
            let mut x = t.next((FS / 4.0) as usize);
            if on.noise > 0.0 {
                add_noise(&mut x, on.noise, k + 7);
            }
            l.push(&x);
        }
        (l, image)
    }

    /// How close two pictures are: PSNR, dB. `skip`: rows of the one sent that weren't received.
    fn close(got: &[u8], sent: &[u8], width: usize, skip: usize) -> f64 {
        let rows = (got.len() / 4 / width).min(sent.len() / 3 / width - skip);
        let e: f64 = (0..rows * width).map(|i| (0..3).map(|c| (got[i * 4 + c] as f64 - sent[(skip * width + i) * 3 + c] as f64).powi(2)).sum::<f64>()).sum();
        10.0 * (255.0 * 255.0 / (e / (rows * width * 3) as f64)).log10()
    }

    fn only(l: &Listener) -> Shown {
        let [p] = &l.summary.pictures[..] else { panic!("{:?}", l.summary) };
        p.clone()
    }

    #[test]
    fn every_mode_by_its_header() {
        for m in modes() {
            let (l, sent) = receive(m.name, On { to: 22.0, ..ISS });
            let p = only(&l);
            assert_eq!((p.mode, p.header, p.over, p.hz), (m.name, true, false, 145.8e6));
            let due = ((22.0 - 1.0 - header_s(m)) / m.period) as usize * m.rows;
            assert!(p.rows + 2 * m.rows >= due && p.rows <= due, "{}: {} of {due}", m.name, p.rows);
            let q = close(&l.picture(p.id).unwrap(), &sent, m.width, 0);
            assert!(q > 27.0, "{} {q}", m.name);
        }
    }

    /// To its end, from a sender whose clock is off, with the noise of a pass low over the horizon.
    #[test]
    fn a_whole_one() {
        // a radio may bring a whole second at once
        let mut t = Transmitter::new(Sender::new(mode_of("Robot 36").unwrap(), view(320, 240), 1.0), Way::Fm, FS, 10e3, 2.0, 46.0);
        let mut l = Listener::new(FS, 145.79e6, None);
        (0..88).for_each(|_| l.push(&t.next(FS as usize)));
        assert_eq!(l.summary.pictures.iter().map(|p| (p.header, p.rows, p.over)).collect::<Vec<_>>(), [(true, 240, true); 2]);

        let (l, sent) = receive("Robot 36", On { clock: 1.0008, noise: noise_at(10.0, 12.5e3, FS), ..ISS });
        let p = only(&l);
        assert_eq!((p.mode, p.rows, p.header, p.over), ("Robot 36", 240, true, true));
        // the pulse after the colour doesn't show at the edge
        let got = l.picture(p.id).unwrap();
        let edge: Vec<u8> = (0..240).flat_map(|y| got[(y * 320 + 319) * 4..][..3].to_vec()).collect();
        let due: Vec<u8> = (0..240).flat_map(|y| sent[(y * 320 + 319) * 3..][..3].to_vec()).collect();
        let off = edge.iter().zip(&due).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / edge.len() as f64;
        assert!(off < 25.0, "{off}");
        let q = close(&l.picture(p.id).unwrap(), &sent, 320, 0);
        assert!(q > 18.0, "{q}");
    }

    /// From satellites on 437 MHz: one that comes up over the horizon, and one that passes overhead.
    #[test]
    fn with_doppler() {
        let fs = 96e3;
        for (name, from, slide) in [("Robot 36", 10.6e3, -60.0), ("Robot 36", 3.0e3, -150.0), ("Martin M1", -7.5e3, -25.0)] {
            let mode = mode_of(name).unwrap();
            let sent = view(mode.width, mode.height);
            let mut t = Transmitter::new(Sender::new(mode, sent.clone(), 1.0001), Way::Fm, fs, 20e3, 2.0, 1e6);
            let mut l = Listener::new(fs, 437.605e6, Some(437.625e6));
            let mut turn = 0f64;
            for k in 0..(t.sender.seconds() + 10.0) as u64 * 4 {
                let mut x = t.next((fs / 4.0) as usize);
                for (i, v) in x.iter_mut().enumerate() {
                    turn = (turn + (from + slide * (k as f64 / 4.0 + i as f64 / fs)) / fs).fract();
                    *v *= Complex32::from_polar(1.0, (TAU * turn) as f32);
                }
                add_noise(&mut x, noise_at(9.0, 12.5e3, fs), k + 3);
                l.push(&x);
            }
            let p = only(&l);
            assert_eq!((p.mode, p.header, p.over, p.rows, p.hz), (name, true, true, mode.height, 437.625e6), "{from}");
            let q = close(&l.picture(p.id).unwrap(), &sent, mode.width, 0);
            assert!(q > 17.0, "{name} from {from}: {q}");
        }
    }

    /// A satellite that tumbles is gone for a while, and may not come back. Or it is hardly there when it begins.
    #[test]
    fn a_fade() {
        let sent = view(320, 240);
        // how strong it is from when on, dB
        for (levels, rows) in [
            ([(0.0, 12.0), (12.0, -40.0), (26.0, 12.0)], 240..=240),
            ([(0.0, 12.0), (12.0, -40.0), (50.0, -40.0)], 60..=72),
            ([(0.0, 2.0), (2.6, -40.0), (18.0, 12.0)], 240..=240),
        ] {
            let mut t = Transmitter::new(Sender::new(mode_of("Robot 36").unwrap(), sent.clone(), 1.0002), Way::Fm, FS, 10e3, 1.0, 1e6);
            let mut l = Listener::new(FS, 145.79e6, None);
            for k in 0..200 {
                let mut x = t.next((FS / 4.0) as usize);
                let db = levels.iter().rfind(|v| v.0 <= k as f64 / 4.0).unwrap().1;
                let by = 10f32.powf((db - 12.0) as f32 / 20.0);
                x.iter_mut().for_each(|v| *v *= by);
                add_noise(&mut x, noise_at(12.0, 12.5e3, FS), k + 7);
                l.push(&x);
            }
            let p = only(&l);
            assert!(p.header && p.over && rows.contains(&p.rows), "{levels:?}: {p:?}");
            if p.rows == 240 {
                let q = close(&l.picture(p.id).unwrap()[190 * 320 * 4..], &sent, 320, 190);
                assert!(q > 18.0, "{levels:?}: {q}");
            }
        }
    }

    /// In single sideband the dial is off, and one sideband is the other way round.
    #[test]
    fn single_sideband() {
        for (way, center, dial) in [(Way::Usb, 14.222e6, 14.230_040e6), (Way::Lsb, 7.18e6, 7.165_970e6)] {
            let (l, sent) = receive("Martin M2", On { way, center, dial, clock: 0.9996, noise: noise_at(9.0, 2500.0, FS), to: 40.0, ..ISS });
            let p = only(&l);
            assert_eq!((p.mode, p.header), ("Martin M2", true));
            assert!((p.hz - dial).abs() <= 10.0, "{}", p.hz);
            let q = close(&l.picture(p.id).unwrap(), &sent, 320, 0);
            assert!(q > 17.0, "{q}");
        }
    }

    /// Without the header: by the pulses, from the first row that is still whole.
    #[test]
    fn a_late_start() {
        for (name, to) in [("Scottie S1", 34.0), ("Robot 36", 48.0), ("PD120", 34.0)] {
            let m = mode_of(name).unwrap();
            let (l, sent) = receive(name, On { from: 20.3, to, noise: noise_at(15.0, 12.5e3, FS), ..ISS });
            let p = only(&l);
            assert_eq!((p.mode, p.header, p.over), (name, false, to > 40.0));
            let skip = ((20.3 - 1.0 - header_s(m)) / m.period).ceil() as usize * m.rows;
            let got = l.picture(p.id).unwrap();
            let q = [skip, skip + m.rows].map(|s| close(&got, &sent, m.width, s));
            assert!(q.iter().any(|&q| q > 20.0), "{name} {q:?}");
        }
    }

    /// As recognition hears it: a second and a half from somewhere in the picture.
    #[test]
    fn in_a_capture() {
        let mut missed = Vec::new();
        for m in modes().iter().filter(|m| m.height > 128) {
            for (k, from) in [9.0, 14.3, 21.1].into_iter().enumerate() {
                let mut t = Transmitter::new(Sender::new(m, view(m.width, m.height), 1.0001), Way::Fm, 240e3, 31e3, 0.0, 1e6);
                t.n = (from * 240e3) as u64;
                let mut x = t.next(360_000);
                add_noise(&mut x, noise_at(15.0, 12.5e3, 240e3), k as u64);
                match report(&x, 240e3, 30.4e3) {
                    Some(r) => {
                        assert_eq!(r.mode, m.name);
                        assert!((9e3..14e3).contains(&r.width_hz), "{r:?}");
                    }
                    None => missed.push(m.name),
                }
            }
        }
        // the slow ones have a pulse a second or fewer
        assert!(missed.iter().all(|n| mode_of(n).unwrap().period > 0.38), "{missed:?}");
        for seed in 0..20 {
            let speech = crate::nfm::synth(240e3, 30e3, 1.5, 1.4, 0.1, true, crate::nfm::Squelch::None, 0.05, 0.0, seed);
            assert_eq!(report(&speech, 240e3, 30e3), None);
        }
    }

    /// Speech, a tone, data of the same two pitches, and noise.
    #[test]
    fn nothing_else() {
        let quiet = |l: &Listener| assert!(l.summary.pictures.is_empty() && l.channels.iter().all(|c| c.pictures.is_empty()), "{:?}", l.summary);
        let speech = crate::am::synth_voice(FS, 40.0, 3);
        for kind in 0..4 {
            let mut l = Listener::new(FS, 145.79e6, None);
            let (mut turn, mut sound) = (0f64, 0f64);
            for k in 0..160u64 {
                let mut x: Vec<Complex32> = (0..12_000)
                    .map(|i| {
                        let n = k as usize * 12_000 + i;
                        sound += match kind {
                            0 => 0.0,
                            1 => 1200.0,
                            _ if (n / 40).wrapping_mul(0x9E37_79B9) >> 13 & 1 == 0 => 1200.0,
                            _ => 2200.0,
                        } / FS;
                        let v = if kind == 0 { speech[n % speech.len()] as f64 } else { (TAU * sound).sin() };
                        turn += (10e3 + 3000.0 * v) / FS;
                        if kind == 3 { Complex32::default() } else { Complex32::from_polar(1.0, (TAU * turn.fract()) as f32) }
                    })
                    .collect();
                add_noise(&mut x, noise_at(15.0, 12.5e3, FS), k + 1);
                l.push(&x);
            }
            quiet(&l);
        }
        let mut l = Listener::new(FS, 14.222e6, None);
        for k in 0..40 {
            let mut x = vec![Complex32::default(); FS as usize];
            add_noise(&mut x, 1.0, k);
            l.push(&x);
        }
        quiet(&l);
    }

    /// What noise does to pictures, for the thresholds and the smoothing.
    #[test]
    #[ignore]
    fn measure() {
        for name in ["Martin M1", "Scottie S1", "Robot 36", "PD120"] {
            for db in [15.0, 9.0, 6.0, 3.0, 0.0, -3.0] {
                let (l, sent) = receive(name, On { way: Way::Usb, center: 14.222e6, dial: 14.23e6, clock: 1.0002, noise: noise_at(db, 2500.0, FS), ..ISS });
                let all: Vec<String> = l.summary.pictures.iter().map(|p| format!("{} {}/{} {:.1} dB, {:.1}", p.mode, p.rows, p.height, p.db, close(&l.picture(p.id).unwrap(), &sent, p.width, 0))).collect();
                println!("{name} at {db:+} dB in 2500 Hz: {all:?}");
            }
        }
    }
}
