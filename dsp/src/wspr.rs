//! WSPR: beacons of radio amateurs that say who sends, from where and with what power, in two minutes and 6 Hz. A watt, or
//! much less, is heard across an ocean so. The mode is defined by Joe Taylor's program (WSJT-X).
//!
//! Four tones 1.46 Hz apart, 162 of them 683 ms each. The lower bit of every symbol is known, the upper one carries the
//! message. A sender's frequency drifts in two minutes, and a cheap radio's more.
//!
//! The way in is that of `ft8.rs`: the strength of all tones at all times, the places and drifts where the known bits fit,
//! a narrow stream around each and its exact place in it, how sure each bit is from one, two and three symbols together,
//! the code, and what was read taken out before looking again. A start is looked for at any time.

use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};

use crate::narrow::Narrow;
use crate::wspr_message::{self as message, Calls, Report, SYMBOLS, SYNC};

/// The frequency a radio for one sideband is set to, by the table of WSJT-X; the beacons are 1400–1600 Hz above it. It
/// has none for 60 m.
pub const DIALS_HZ: [f64; 16] = [
    136e3, 474.2e3, 1.8366e6, 3.5686e6, 7.0386e6, 10.1387e6, 14.0956e6, 18.1046e6, 21.0946e6, 24.9246e6, 28.1246e6, 50.293e6, 70.091e6,
    144.489e6, 432.3e6, 1296.5e6,
];

const TONE_HZ: f64 = 12_000.0 / 8192.0;
const SYMBOL_S: f64 = 1.0 / TONE_HZ;
const MIDDLE_HZ: f64 = 1500.0;
const HALF_HZ: f64 = 110.0;
const WIDTH_HZ: f64 = 4.0 * TONE_HZ;

/// Samples of a symbol in the stream of a beacon alone.
const OWN_SYMBOL: usize = 32;
/// Symbols in the piece that is looked through at a time.
const PIECE: usize = 240;
const BEFORE_S: f64 = 2.0;
/// Starts are looked for in so much at a time, a whole part of a slot, so a beacon is read within 10 s of its end.
const TURN_S: f64 = 8.0;
/// Once it is known when they are due, the look is so long after that: they are read 4 s after their end, and those whose
/// clock is later by more than this in the next turn.
const LATE_S: f64 = 2.5;
const SLOT_S: f64 = 120.0;
/// How far from what noise does the known bits have to fit, in its standard deviations.
const STANDS_OUT: f32 = 5.0;
const CANDIDATES: usize = 60;
const PASSES: usize = 2;
/// From the beginning to the end of a transmission, Hz.
const DRIFTS_HZ: [f64; 7] = [0.0, -1.0, 1.0, -2.0, 2.0, -3.0, 3.0];
/// What part of what was heard may speak against the message that is read. In eight hours of noise it was never less than
/// 0.117.
const NEAR: f32 = 0.1;

pub struct Decode {
    pub at_s: f64,
    pub dial_hz: f64,
    pub audio_hz: f64,
    /// Against the noise in 2500 Hz.
    pub db: f32,
    pub drift_hz: f64,
    pub report: Report,
}

struct Job {
    from: u64,
    starts: (usize, usize),
    pass: usize,
    found: usize,
    spectrum: Vec<Complex32>,
    floor: Vec<f32>,
    candidates: Vec<Candidate>,
    seen: Vec<u64>,
}

#[derive(Clone, Copy)]
struct Candidate {
    at: usize,
    bin: i32,
    drift_hz: f64,
    score: f32,
}

/// Where a beacon is in its own stream: its first sample, its lowest tone in the middle of it, its drift.
#[derive(Clone, Copy)]
struct Place {
    at: i32,
    off: f64,
    drift: f64,
}

pub struct Channel {
    pub dial_hz: f64,
    narrow: Narrow,
    /// Samples in a symbol.
    symbol: usize,
    reach_hz: f64,
    next: u64,
    slot: Option<f64>,
    /// The same by the computer's clock. Only when to look goes by it, so it may be wrong.
    due: Option<f64>,
    job: Option<Job>,
    whole: Arc<dyn Fft<f32>>,
    tones: Arc<dyn Fft<f32>>,
    own: Arc<dyn Fft<f32>>,
}

impl Channel {
    pub fn new(fs: f64, center_hz: f64, dial_hz: f64) -> Self {
        let reach_hz = 30e-6 * dial_hz;
        // 1500 S/s, or as many times more as the radio's clock may need
        let rate = (0..).map(|k| 1500usize << k).find(|&r| 0.45 * r as f64 > HALF_HZ + 8.0 + reach_hz).unwrap();
        let symbol = (rate as f64 * SYMBOL_S) as usize;
        let plan = &mut FftPlanner::new();
        Self {
            dial_hz,
            narrow: Narrow::new(fs, dial_hz + MIDDLE_HZ - center_hz, rate, BEFORE_S),
            symbol,
            reach_hz,
            next: 0,
            slot: None,
            due: None,
            job: None,
            whole: plan.plan_fft_forward(PIECE * symbol),
            tones: plan.plan_fft_forward(2 * symbol),
            own: plan.plan_fft_inverse(PIECE * OWN_SYMBOL),
        }
    }

    pub fn fits(fs: f64, center_hz: f64, dial_hz: f64) -> bool {
        (dial_hz + MIDDLE_HZ - center_hz).abs() + 2.0 * HALF_HZ < 0.46 * fs
    }

    /// The computer's clock: the next beacons that are on time start `s` seconds from the beginning of the stream.
    pub fn due(&mut self, s: f64) {
        self.due = Some(s);
    }

    /// New samples, then at most `steps` pieces of work on what is there.
    pub fn push(&mut self, iq: &[Complex32], steps: usize, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.push(iq);
        self.work(steps, calls, out);
    }

    /// What is left at the end of a recording.
    pub fn finish(&mut self, calls: &mut Calls, out: &mut Vec<Decode>) {
        self.narrow.silence(TURN_S);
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
                    // what is seen beside it may be only its edge, and is looked for again once it is out
                    let beside = (2.0 * WIDTH_HZ / TONE_HZ) as i32 * 2;
                    job.candidates.retain(|o| (o.bin - c.bin).abs() > beside);
                    out.push(d);
                }
                self.job = Some(job);
            } else if job.pass < PASSES && (job.pass == 0 || job.found > 0) {
                self.look(&mut job);
                self.job = Some(job);
            } else {
                self.narrow.drop_before((job.from + job.starts.1 as u64).saturating_sub((BEFORE_S * self.narrow.rate as f64) as u64));
            }
        }
    }

    fn begin(&mut self) -> bool {
        let rate = self.narrow.rate as f64;
        let turn = (TURN_S * rate) as u64;
        let end = match self.slot.or(self.due) {
            Some(slot) => {
                let first = self.narrow.sample((slot + LATE_S).rem_euclid(TURN_S)) as u64;
                let least = self.next + turn * 3 / 5;
                first + least.saturating_sub(first).div_ceil(turn) * turn
            }
            None => self.next + turn,
        };
        if self.narrow.all() < end + ((SYMBOLS + 2) * self.symbol) as u64 {
            return false;
        }
        let from = self.next.saturating_sub((BEFORE_S * rate) as u64).max(self.narrow.gone);
        let starts = ((self.next - from) as usize, (end - from) as usize);
        self.next = end;
        self.job = Some(Job { from, starts, pass: 0, found: 0, spectrum: Vec::new(), floor: Vec::new(), candidates: Vec::new(), seen: Vec::new() });
        true
    }

    /// Bins of half a tone.
    fn lowest(&self) -> i32 {
        (-(HALF_HZ + self.reach_hz) / (TONE_HZ / 2.0)).round() as i32
    }

    fn look(&self, job: &mut Job) {
        job.pass += 1;
        job.found = 0;
        let mut x = self.narrow.piece(job.from, self.whole.len());
        let (symbol, step) = (self.symbol, self.symbol / 4);
        let low = self.lowest();
        let width = (2 * -low + 8) as usize;
        let times = (job.starts.1 - job.starts.0) / step + 4 * SYMBOLS;
        let mut power = vec![0f32; times * width];
        let mut z = vec![Complex32::default(); 2 * symbol];
        for (k, row) in power.chunks_exact_mut(width).enumerate() {
            let at = job.starts.0 + k * step;
            z.fill(Complex32::default());
            if at + symbol <= x.len() {
                z[..symbol].copy_from_slice(&x[at..at + symbol]);
                self.tones.process(&mut z);
            }
            for (i, p) in row.iter_mut().enumerate() {
                *p = z[(low + i as i32).rem_euclid(2 * symbol as i32) as usize].norm_sqr();
            }
        }
        job.floor = (0..width)
            .step_by(8)
            .map(|i| {
                let mut v: Vec<f32> = (0..times).step_by(4).flat_map(|t| power[t * width + i.saturating_sub(48)..t * width + (i + 48).min(width)].iter().copied()).collect();
                let third = v.len() / 3;
                (*v.select_nth_unstable_by(third, f32::total_cmp).1 / 0.405).max(f32::MIN_POSITIVE)
            })
            .collect();
        // how much stronger the two tones with the lower bit 1 are than the two without
        let mut lean = vec![0f32; times * width];
        for (lean, p) in lean.chunks_exact_mut(width).zip(power.chunks_exact(width)) {
            for i in 0..width - 6 {
                // the standard deviation of a sum of such over a transmission of noise comes to 1
                lean[i] = (p[i + 2].sqrt() + p[i + 6].sqrt() - p[i].sqrt() - p[i + 4].sqrt()) / (139.0 * job.floor[i / 8]).sqrt();
            }
        }
        let starts = (job.starts.1 - job.starts.0) / step;
        let mut best = vec![(0f32, 0f32); starts * width];
        let mut sum = vec![0f32; width];
        for (t, best) in best.chunks_exact_mut(width).enumerate() {
            for drift in DRIFTS_HZ {
                sum.fill(0.0);
                for (k, &s) in SYNC.iter().enumerate() {
                    let shift = (drift * (k as f64 / SYMBOLS as f64 - 0.5) / (TONE_HZ / 2.0)).round() as i32;
                    let row = &lean[(t + 4 * k) * width..][..width];
                    let (a, b) = (shift.max(0) as usize, (-shift).max(0) as usize);
                    let n = width - a - b;
                    let sign = if s == 1 { 1.0 } else { -1.0 };
                    sum[b..b + n].iter_mut().zip(&row[a..a + n]).for_each(|(s, l)| *s += sign * l);
                }
                best.iter_mut().zip(&sum).filter(|(b, s)| **s > b.0).for_each(|(b, s)| *b = (*s, drift as f32));
            }
        }
        let highest = |t: usize, f: usize| {
            let s = best[t * width + f].0;
            (t.saturating_sub(2)..(t + 3).min(starts)).all(|u| (f.saturating_sub(2)..(f + 3).min(width)).all(|g| best[u * width + g].0 <= s))
        };
        job.candidates = (0..starts * width)
            .filter(|&i| best[i].0 > STANDS_OUT && highest(i / width, i % width))
            .map(|i| Candidate { at: job.starts.0 + i / width * step, bin: low + (i % width) as i32, drift_hz: best[i].1 as f64, score: best[i].0 })
            .collect();
        job.candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        job.candidates.truncate(CANDIDATES);
        job.candidates.reverse();
        self.whole.process(&mut x);
        job.spectrum = x;
    }

    /// A narrow stream around `hz` of the channel, and where exactly its middle is.
    fn own_stream(&self, job: &Job, hz: f64) -> (Vec<Complex32>, f64) {
        let n = self.whole.len() as i64;
        let piece_s = PIECE as f64 * SYMBOL_S;
        let middle = (hz * piece_s).round();
        let mut z = vec![Complex32::default(); self.own.len()];
        let (flat, end) = ((9.0 * piece_s) as i64, (20.0 * piece_s) as i64);
        for k in -end..=end {
            let fall = ((k.abs() - flat).max(0) as f32 / (end - flat) as f32 * std::f32::consts::PI).cos() * 0.5 + 0.5;
            z[k.rem_euclid(self.own.len() as i64) as usize] = job.spectrum[(middle as i64 + k).rem_euclid(n) as usize] * (fall / n as f32);
        }
        self.own.process(&mut z);
        (z, middle / piece_s)
    }

    fn read(&mut self, job: &mut Job, c: Candidate, calls: &mut Calls) -> Option<Decode> {
        let hz = c.bin as f64 * TONE_HZ / 2.0;
        let (z, middle) = self.own_stream(job, hz + 1.5 * TONE_HZ);
        let per = self.symbol / OWN_SYMBOL;
        let mut p = Place { at: (c.at / per) as i32, off: hz - middle, drift: c.drift_hz };
        let mut score = fits(&heard(&z, p), 1);
        // closer and closer, one thing at a time
        for (n, at, off, drift) in [(1, 4, 0.25, 0.5), (1, 2, 0.12, 0.25), (2, 1, 0.06, 0.25), (3, 1, 0.03, 0.12)] {
            if n > 1 {
                score = fits(&heard(&z, p), n);
            }
            for _ in 0..2 {
                let before = score;
                for side in [-1.0, 1.0] {
                    for change in [(at as f64, 0.0, 0.0), (0.0, off, 0.0), (0.0, 0.0, drift)] {
                        let q = Place { at: p.at + (side * change.0) as i32, off: p.off + side * change.1, drift: p.drift + side * change.2 };
                        let s = fits(&heard(&z, q), n);
                        if s > score {
                            (score, p) = (s, q);
                        }
                    }
                }
                if score <= before {
                    break;
                }
            }
        }
        let tones = heard(&z, p);
        let (bits, _) = (1..=3).filter_map(|n| message::decode(&soft(&tones, n), NEAR)).min_by(|a, b| a.1.total_cmp(&b.1))?;
        let symbols = message::symbols(bits);
        let start = p.at as f64 * per as f64;
        let report = message::read(bits, calls)?;
        self.narrow.subtract(job.from as f64 + start, &wave(&symbols, middle + p.off, p.drift, self.narrow.rate as f64), self.narrow.rate);
        if job.seen.contains(&bits) {
            return None;
        }
        job.seen.push(bits);
        let power = tones.iter().zip(&symbols).map(|(t, &s)| t[s as usize].norm_sqr()).sum::<f32>() / SYMBOLS as f32 / (OWN_SYMBOL * OWN_SYMBOL) as f32;
        let place = ((c.bin - self.lowest()) as usize / 8).min(job.floor.len() - 1);
        let noise = job.floor[place] / self.symbol as f32 / self.narrow.rate as f32;
        let db = 10.0 * ((power / noise - TONE_HZ as f32).max(0.5) / 2500.0).log10();
        let at_s = self.narrow.seconds(job.from as f64 + start);
        let since = self.slot.map_or(0.0, |s| (at_s - s + SLOT_S / 2.0).rem_euclid(SLOT_S) - SLOT_S / 2.0);
        self.slot = Some(self.slot.map_or(at_s, |s| s + since.clamp(-0.5, 0.5)).rem_euclid(SLOT_S));
        // its middle: the tones and the drift go both ways from there
        Some(Decode { at_s, dial_hz: self.dial_hz, audio_hz: MIDDLE_HZ + middle + p.off + 1.5 * TONE_HZ, db, drift_hz: p.drift, report })
    }
}

/// The four tones of each symbol.
fn heard(z: &[Complex32], p: Place) -> Vec<[Complex32; 4]> {
    let rate = OWN_SYMBOL as f64 / SYMBOL_S;
    let all = (SYMBOLS * OWN_SYMBOL) as f64;
    // the frequency at the first sample, and how much it grows with each
    let grows = p.drift / all;
    let mut step = Complex64::from_polar(1.0, -TAU * (p.off - p.drift / 2.0) / rate);
    let more = Complex64::from_polar(1.0, -TAU * grows / rate);
    let mut turn = Complex64::new(1.0, 0.0);
    let quarter: [[Complex32; OWN_SYMBOL]; 4] = std::array::from_fn(|t| {
        std::array::from_fn(|n| {
            let v = Complex64::from_polar(1.0, -TAU * (t * n) as f64 / OWN_SYMBOL as f64);
            Complex32::new(v.re as f32, v.im as f32)
        })
    });
    (0..SYMBOLS)
        .map(|k| {
            let own: [Complex32; OWN_SYMBOL] = std::array::from_fn(|n| {
                let at = p.at + (k * OWN_SYMBOL + n) as i32;
                let x = usize::try_from(at).ok().and_then(|a| z.get(a)).copied().unwrap_or_default();
                let v = x * Complex32::new(turn.re as f32, turn.im as f32);
                turn *= step;
                step *= more;
                v
            });
            quarter.map(|q| own.iter().zip(&q).map(|(a, b)| a * b).sum())
        })
        .collect()
}

/// How well the known bits fit, whatever the others are, `n` symbols at a time.
fn fits(tones: &[[Complex32; 4]], n: usize) -> f32 {
    if n == 1 {
        return tones.iter().zip(SYNC).map(|(t, s)| {
            let of = |b: u8| t[b as usize].norm() + t[b as usize + 2].norm();
            of(s) - of(1 - s)
        }).sum();
    }
    tones.chunks(n).zip(SYNC.chunks(n)).map(|(t, s)| (0..1usize << t.len()).map(|all| together(t, s, all).norm()).fold(0.0, f32::max)).sum()
}

/// Symbols next to one another added up as if their upper bits were those of `all`: the phase goes on from one to the next.
fn together(tones: &[[Complex32; 4]], sync: &[u8], all: usize) -> Complex32 {
    tones.iter().zip(sync).enumerate().map(|(k, (t, &s))| t[s as usize + 2 * (all >> k & 1)]).sum()
}

/// How sure the upper bit of each symbol is, from `n` at a time.
fn soft(tones: &[[Complex32; 4]], n: usize) -> [f32; SYMBOLS] {
    let mut soft = [0f32; SYMBOLS];
    for ((t, s), soft) in tones.chunks(n).zip(SYNC.chunks(n)).zip(soft.chunks_mut(n)) {
        let mut best = [[0f32; 2]; 3];
        for all in 0..1usize << t.len() {
            let strength = together(t, s, all).norm();
            best.iter_mut().enumerate().take(t.len()).for_each(|(k, b)| b[all >> k & 1] = b[all >> k & 1].max(strength));
        }
        soft.iter_mut().zip(&best).for_each(|(s, b)| *s = b[0] - b[1]);
    }
    // a crackle or a strong neighbour may be in a few symbols, and they shall not decide
    let mean = soft.iter().map(|s| s.abs()).sum::<f32>() / SYMBOLS as f32;
    let most = 2.0 * mean;
    soft.map(|s| s.clamp(-most, most))
}

/// A transmission of strength 1, its lowest tone at `hz` in the middle of it.
pub fn wave(symbols: &[u8; SYMBOLS], hz: f64, drift_hz: f64, rate: f64) -> Vec<Complex32> {
    let n = (SYMBOLS as f64 * SYMBOL_S * rate).round() as usize;
    let mut phase = 0.0f64;
    (0..n)
        .map(|i| {
            let s = symbols[((i as f64 / rate / SYMBOL_S) as usize).min(SYMBOLS - 1)];
            let v = Complex64::from_polar(1.0, phase);
            phase = (phase + TAU * (hz + drift_hz * (i as f64 / n as f64 - 0.5) + s as f64 * TONE_HZ) / rate) % TAU;
            Complex32::new(v.re as f32, v.im as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 12_000.0;
    const CENTER: f64 = 14.098e6;
    const DIAL: f64 = 14.0956e6;

    fn uniform(r: &mut u32) -> f64 {
        *r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((*r >> 8) as f64 + 0.5) / 16_777_216.0
    }

    /// Beacons in noise of 1 in 2500 Hz: text, start, audio frequency of the middle, drift, dB.
    fn air(seconds: f64, beacons: &[(&str, f64, f64, f64, f64)], seed: u32) -> Vec<Complex32> {
        let r = &mut { seed };
        let noise = (FS / 2500.0).sqrt();
        let mut x: Vec<Complex32> = (0..(seconds * FS) as usize)
            .map(|_| {
                let v = Complex64::from_polar(noise * (-uniform(r).ln()).sqrt(), TAU * uniform(r));
                Complex32::new(v.re as f32, v.im as f32)
            })
            .collect();
        for &(text, at, hz, drift, db) in beacons {
            let w = wave(&message::symbols(message::write(text).unwrap()), DIAL + hz - 1.5 * TONE_HZ - CENTER, drift, FS);
            let turn = Complex32::from_polar(10f32.powf(db as f32 / 20.0), (uniform(r) * TAU) as f32);
            w.iter().enumerate().for_each(|(k, w)| if let Some(x) = x.get_mut((at * FS) as usize + k) { *x += w * turn });
        }
        x
    }

    fn hear(x: &[Complex32]) -> Vec<Decode> {
        let (mut c, mut calls, mut out) = (Channel::new(FS, CENTER, DIAL), Calls::default(), Vec::new());
        x.chunks(3000).for_each(|p| c.push(p, usize::MAX, &mut calls, &mut out));
        c.finish(&mut calls, &mut out);
        out
    }

    #[test]
    fn beacons_side_by_side() {
        let sent = [("K1ABC FN42 37", 11.0, 1460.0, 0.0, -20.0), ("PJ4/K1ABC 30", 10.2, 1530.4, 1.6, -24.0), ("G0XYZ IO91 23", 11.5, 1471.0, -0.7, -10.0)];
        let d = hear(&air(125.0, &sent, 3));
        assert_eq!(d.len(), 3);
        for (_, at, hz, drift, db) in sent {
            let Some(d) = d.iter().find(|d| (d.audio_hz - hz).abs() < 0.3) else { panic!("{hz}") };
            println!("{:?} at {:.2}, drift {:.2}, {:.1} dB", d.report, d.at_s, d.drift_hz, d.db);
            assert!((d.at_s - at).abs() < 0.1 && (d.drift_hz - drift).abs() < 0.4 && (d.db - db as f32).abs() < 2.0);
        }
    }

    /// `cargo test --profile ci --lib wspr::tests::how_it_does -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn how_it_does() {
        for db in [-28.0, -29.0, -30.0, -31.0, -32.0] {
            let (mut read, mut wrong) = (0, 0);
            for seed in 0..3 {
                let own: Vec<String> = (0..10).map(|k| format!("K{k}ABC FN4{k} 37")).collect();
                let sent: Vec<_> = own.iter().enumerate().map(|(k, t)| (t.as_str(), 9.5 + 0.21 * k as f64, 1405.0 + 20.13 * k as f64, 0.3 * (k as f64 - 4.0), db)).collect();
                for d in hear(&air(125.0, &sent, 40 + seed)) {
                    let text = format!("{} {} {}", d.report.call.unwrap_or_default(), d.report.locator.unwrap_or_default(), d.report.power);
                    if own.contains(&text) { read += 1 } else { wrong += 1 }
                }
            }
            println!("{db} dB: {read} of 30, {wrong} wrong");
        }
        let t = std::time::Instant::now();
        let d = hear(&air(3600.0 * 8.0, &[], 5));
        println!("eight hours of noise in {:?}: {:?}", t.elapsed(), d.iter().map(|d| (&d.report, d.db)).collect::<Vec<_>>());
    }
}
