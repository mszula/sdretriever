//! Television from satellites, and that of radio amateurs: DVB-S (ETSI EN 300 421) and DVB-S2 (`dvbs2.rs`), on carriers
//! of any symbol rate a capture holds whole.
//!
//! Neither the symbol rate nor the carrier is known, least of all behind a dish's converter (LNB), which is off by
//! hundreds of kHz. The spectrum of such a carrier is flat with steep edges, half its power at half the symbol rate
//! from the middle, so the edges give both to a hundredth or so. The band around each edge repeats that around the
//! other one, a symbol rate away: multiplied with each other they give a line at the exact symbol rate, which noise and
//! the carriers of OFDM do not. Only a signal with that line is looked at further.
//!
//! The channel goes through the receiver's half of the filter (a root raised cosine), and the clock comes from the line
//! that the power of the samples has at the symbol rate. In DVB-S2 frames say everything else. DVB-S has none: the
//! carrier's frequency comes from the fourth power of the symbols, a loop follows its phase, and the five code rates,
//! where each one's pattern begins and how the constellation is turned are tried one by one on a short stretch, as a wrong one
//! leaves the Viterbi decoder with far more to correct. From there it is DVB-T's outer code (`dvbt_data.rs`).

use rustfft::num_complex::Complex32;
use rustfft::FftPlanner;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::dvbs2::{self, Frames, Header, Loop, Mode, Plane};
use crate::dvbt2_data::Packets;
use crate::dvbt_data::{PUNCTURE, Stream, TRACEBACK, depuncture, encode};
use crate::mpeg_ts::{self, Demux, PACKET};
use crate::viterbi::Viterbi;

/// A capture: how long it is, its rate, and its samples from a place on.
#[derive(Clone, Copy)]
pub struct Iq<'a> {
    pub len: usize,
    pub fs: f64,
    pub read: &'a dyn Fn(usize, &mut [Complex32]),
}

/// A carrier that is keyed in phase at one symbol rate.
#[derive(Clone, Copy, Debug)]
pub struct Carrier {
    pub symbol_rate: f64,
    /// Its middle, from the capture's.
    pub offset_hz: f64,
    /// The filter's roll-off as the edges of the spectrum show it.
    pub roll_off: f64,
    /// The capture's constant part, which the converters add in its middle.
    dc: Complex32,
}

/// What a carrier turned out to be.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// "DVB-S" or "DVB-S2"
    pub system: &'static str,
    pub symbol_rate: f64,
    /// The middle of the carrier, from the capture's middle.
    #[serde(skip)]
    pub offset_hz: f64,
    pub modulation: &'static str,
    pub code_rate: &'static str,
    /// The filter's roll-off: what the stream says, or 0.35, the only one DVB-S has.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll_off: Option<f32>,
    /// DVB-S2: short frames, pilots, and whether the modulation or the code rate changes from frame to frame.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub short_frames: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pilots: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub varies: bool,
    /// The spectrum came upside down, as from an LNB whose oscillator lies above the band.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inverted: bool,
    pub mer_db: f32,
    /// Useful bits a second, where the mode does not change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bitrate_mbps: Option<f64>,
    /// DVB-S2's frames whose BCH code held, or DVB-S's packets whose RS code did, and those lost.
    pub good: u32,
    pub bad: u32,
    /// It carries other data than a transport stream (IP, as a rule), which is not read.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub generic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ts: Option<mpeg_ts::Summary>,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

impl Report {
    /// The band it takes, edges and all.
    pub fn width_hz(&self) -> f64 {
        self.symbol_rate * (1.0 + self.roll_off.unwrap_or(0.35) as f64)
    }
}

/// The slowest carrier looked at. Amateurs go down to 25 kBd, but there a frame of DVB-S2 takes more than a second.
const SLOWEST: f64 = 60e3;
/// At most this many samples go into the look at the spectrum.
const MOST: usize = 1 << 20;
/// How far the line at the symbol rate has to stand over what lies around it (power): noise reaches 17 in a hundred
/// thousand places once in a few hundred looks.
const LINE: f32 = 25.0;
/// DVB-S2's roll-offs, with those that DVB-S2X added.
const ROLL_OFFS: [f64; 6] = [0.35, 0.25, 0.20, 0.15, 0.10, 0.05];

/// The carrier around `offset_hz`, about `width_hz` wide, if its spectrum has the shape and the line of one.
pub fn find(iq: &Iq, offset_hz: f64, width_hz: f64) -> Option<Carrier> {
    if iq.len < 1 << 14 || width_hz < SLOWEST {
        return None;
    }
    let n = MOST.min(1 << iq.len.ilog2());
    let mut x = vec![Complex32::default(); n];
    (iq.read)(0, &mut x);
    let mut planner = FftPlanner::new();
    planner.plan_fft_forward(n).process(&mut x);
    let bin = iq.fs / n as f64;
    let dc = x[0] / n as f32;
    x[0] = Complex32::default();
    // power in steps of a hundredth of the width
    let step = ((width_hz / 100.0 / bin).round() as usize).max(4);
    let half = (n / 2 / step) as i64 - 1;
    let at = |k: i64| x[k.rem_euclid(n as i64) as usize];
    let power: Vec<f32> = (-half..half).map(|i| (0..step as i64).map(|j| at(i * step as i64 + j).norm_sqr()).sum::<f32>() / step as f32).collect();
    let hz = |i: f64| (i - half as f64 + 0.5) * step as f64 * bin;
    let place = |f: f64| (f / (step as f64 * bin) + half as f64 - 0.5).round().clamp(0.0, power.len() as f64 - 1.0) as usize;
    let quantile = |v: &[f32], q: f64| {
        let mut v = v.to_vec();
        v.sort_by(f32::total_cmp);
        v[((v.len() - 1) as f64 * q) as usize]
    };
    // the floor from the quietest part of the capture, whose very edges the radio's own filter takes away
    let floor = quantile(&power[place(-0.45 * iq.fs)..=place(0.45 * iq.fs)], 0.05);
    let middle = place(offset_hz);
    let level = quantile(&power[place(offset_hz - 0.25 * width_hz)..=place(offset_hz + 0.25 * width_hz)], 0.5);
    if !(level > 1.5 * floor) {
        return None;
    }
    // where the power has fallen by half, on each side
    let smooth = |i: usize| power[i.max(1) - 1..(i + 2).min(power.len())].iter().sum::<f32>() / 3.0;
    let line = floor + 0.5 * (level - floor);
    let edge = |up: bool| {
        let mut i = middle;
        loop {
            let j = if up { i + 1 } else { i.checked_sub(1)? };
            if j + 1 >= power.len() {
                return None;
            }
            let (a, b) = (smooth(i), smooth(j));
            if b < line {
                let part = ((a - line) / (a - b).max(1e-20)).clamp(0.0, 1.0) as f64;
                return Some(hz(if up { i as f64 + part } else { i as f64 - part }));
            }
            i = j;
        }
    };
    let (lo, hi) = (edge(false)?, edge(true)?);
    let (rough, center) = (hi - lo, (hi + lo) / 2.0);
    if rough < SLOWEST || rough > 0.85 * iq.fs {
        return None;
    }
    // flat across most of it: the tenth part lowest and the tenth highest lie within a few dB
    let inside = &power[place(center - 0.35 * rough)..=place(center + 0.35 * rough)];
    if quantile(inside, 0.9) > 6.0 * (quantile(inside, 0.1) - 0.5 * floor).max(1e-20) {
        return None;
    }
    // the band around each edge, brought to zero, and one times the other
    let wide = (0.5 * rough / bin) as i64;
    let k = (2 * wide as usize).next_power_of_two();
    let (a, b) = (((center - rough / 2.0) / bin).round() as i64, ((center + rough / 2.0) / bin).round() as i64);
    let back = planner.plan_fft_inverse(k);
    let band = |around: i64| {
        let mut y = vec![Complex32::default(); k];
        (-wide / 2..wide / 2).for_each(|j| y[j.rem_euclid(k as i64) as usize] = at(around + j));
        back.process(&mut y);
        y
    };
    let mut y: Vec<Complex32> = band(b).iter().zip(band(a)).map(|(p, q)| p * q.conj()).collect();
    planner.plan_fft_forward(k).process(&mut y);
    let reach = (0.08 * rough / bin) as i64;
    let line: Vec<f32> = (-reach..=reach).map(|j| y[j.rem_euclid(k as i64) as usize].norm_sqr()).collect();
    let top = (1..line.len().checked_sub(1)?).max_by(|&i, &j| line[i].total_cmp(&line[j]))?;
    if line[top] < LINE * quantile(&line, 0.5) {
        return None;
    }
    let (p, q, r) = (line[top - 1].sqrt() as f64, line[top].sqrt() as f64, line[top + 1].sqrt() as f64);
    let part = 0.5 * (p - r) / (p - 2.0 * q + r).min(-1e-20);
    let symbol_rate = ((b - a) as f64 + top as f64 - reach as f64 + part) * bin;
    // the roll-off whose edges fit best
    let off = |alpha: f64| {
        let places = place(center - 0.75 * symbol_rate)..=place(center + 0.75 * symbol_rate);
        places
            .map(|i| {
                let want = raised_cosine((hz(i as f64) - center) / symbol_rate, alpha) as f32 * (level - floor);
                ((power[i] - floor - want) / level).clamp(-1.0, 1.0).powi(2)
            })
            .sum::<f32>()
    };
    let roll_off = ROLL_OFFS.into_iter().min_by(|&a, &b| off(a).total_cmp(&off(b)))?;
    Some(Carrier { symbol_rate, offset_hz: center, roll_off, dc })
}

/// The power of a raised cosine's spectrum `f` symbol rates from its middle.
fn raised_cosine(f: f64, alpha: f64) -> f64 {
    let f = f.abs();
    let edge = (1.0 - alpha) / 2.0;
    match f {
        _ if f <= edge => 1.0,
        _ if f >= 1.0 - edge => 0.0,
        _ => 0.5 + 0.5 * (std::f64::consts::PI * (f - edge) / alpha).cos(),
    }
}

/// The carrier's channel, through the receiver's half of the filter, between 2.3 and 4.6 samples a symbol: a power of two
/// from the capture's rate, by FFTs over blocks that overlap by a quarter.
fn channel(iq: &Iq, c: &Carrier) -> (Vec<Complex32>, f64) {
    let octaves = (4.6 * c.symbol_rate / iq.fs).log2().floor() as i32;
    let ratio = 2f64.powi(octaves);
    // an eighth of a block, spoiled at each end, holds some fifty symbols of the filter
    let m = 2048usize;
    let n = (m as f64 / ratio).round() as usize;
    let bin = iq.fs / n as f64;
    let first = (c.offset_hz / bin).round() as i64;
    let left = c.offset_hz - first as f64 * bin;
    let mut planner = FftPlanner::new();
    let (forward, back) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(m));
    let most = (m.min(n) / 2) as i64 - 1;
    let gains: Vec<(usize, i64, f32)> = (-most..=most)
        .filter_map(|j| {
            let g = raised_cosine((j as f64 * bin - left) / c.symbol_rate, c.roll_off).sqrt();
            (g > 0.0).then(|| (j.rem_euclid(m as i64) as usize, j, (g / n as f64) as f32))
        })
        .collect();
    let total = (iq.len as f64 * ratio) as usize;
    let mut out = Vec::with_capacity(total + m);
    let (mut x, mut y) = (vec![Complex32::default(); n], vec![Complex32::default(); m]);
    let mut scratch = vec![Complex32::default(); forward.get_inplace_scratch_len().max(back.get_inplace_scratch_len())];
    let mut b = 0i64;
    while out.len() < total {
        let from = b * (n as i64 / 4 * 3) - n as i64 / 8;
        let (lo, hi) = (from.clamp(0, iq.len as i64), (from + n as i64).clamp(0, iq.len as i64));
        x.fill(Complex32::default());
        if hi > lo {
            let part = &mut x[(lo - from) as usize..(hi - from) as usize];
            (iq.read)(lo as usize, part);
            part.iter_mut().for_each(|v| *v -= c.dc);
        }
        forward.process_with_scratch(&mut x, &mut scratch);
        // the shift to zero, as if it had gone on since the first sample
        let turn = Complex32::from_polar(1.0, (-std::f64::consts::TAU * (first * (6 * b - 1)).rem_euclid(8) as f64 / 8.0) as f32);
        y.fill(Complex32::default());
        for &(to, j, g) in &gains {
            y[to] = x[(j + first).rem_euclid(n as i64) as usize] * turn * g;
        }
        back.process_with_scratch(&mut y, &mut scratch);
        out.extend_from_slice(&y[m / 8..m / 8 * 7]);
        b += 1;
    }
    out.truncate(total);
    crate::fm::Mixer::new(left, iq.fs * ratio).process(&mut out);
    (out, ratio)
}

/// Symbols between two looks at the clock.
const BLOCK: usize = 1024;

/// A carrier's symbols, and when each was sent.
pub struct Symbols {
    pub s: Vec<Complex32>,
    /// Samples of the capture a symbol, and how late the clock is in the middle of each block (symbols).
    per_symbol: f64,
    late: Vec<f64>,
}

impl Symbols {
    fn late(late: &[f64], k: f64) -> f64 {
        let at = (k / BLOCK as f64 - 0.5).clamp(0.0, (late.len() - 1) as f64);
        let i = (at as usize).min(late.len().saturating_sub(2));
        let next = late.get(i + 1).copied().unwrap_or(late[i]);
        late[i] + (next - late[i]) * (at - i as f64)
    }

    /// The sample of the capture at which symbol `k` was sent.
    pub fn at(&self, k: f64) -> f64 {
        (k + Self::late(&self.late, k)) * self.per_symbol
    }
}

/// Between two samples: eight of them, weighted for each of so many places.
const TAPS: usize = 8;
const PLACES: usize = 256;

/// The symbols of a carrier, at their instants.
pub fn symbols(iq: &Iq, c: &Carrier) -> Option<Symbols> {
    let (y, ratio) = channel(iq, c);
    let per_symbol = iq.fs / c.symbol_rate;
    let sps = per_symbol * ratio;
    let blocks = (y.len() as f64 / (sps * BLOCK as f64)) as usize;
    if blocks < 2 {
        return None;
    }
    // the phase of the line that the power has at the symbol rate, for each block
    let mut late: Vec<f64> = (0..blocks)
        .map(|b| {
            let (from, to) = ((b as f64 * BLOCK as f64 * sps) as usize, ((b + 1) as f64 * BLOCK as f64 * sps) as usize);
            let step = Complex32::from_polar(1.0, (-std::f64::consts::TAU / sps) as f32);
            let mut turn = Complex32::from_polar(1.0, (-std::f64::consts::TAU * (from as f64 / sps).fract()) as f32);
            let mut sum = Complex32::default();
            for v in &y[from..to.min(y.len())] {
                sum += turn * v.norm_sqr();
                turn *= step;
            }
            -sum.arg() as f64 / std::f64::consts::TAU
        })
        .collect();
    for b in 1..blocks {
        late[b] -= (late[b] - late[b - 1]).round();
    }
    // a line through the blocks around each
    let late: Vec<f64> = (0..blocks)
        .map(|b| {
            let near = b.saturating_sub(8)..(b + 9).min(blocks);
            let n = near.len() as f64;
            let (mx, my) = (near.clone().map(|i| i as f64).sum::<f64>() / n, near.clone().map(|i| late[i]).sum::<f64>() / n);
            let (mut xy, mut xx) = (0.0, 0.0);
            near.for_each(|i| {
                xy += (i as f64 - mx) * (late[i] - my);
                xx += (i as f64 - mx).powi(2);
            });
            my + xy / xx * (b as f64 - mx)
        })
        .collect();
    let window = crate::filter::kaiser(TAPS * PLACES + 1, 5.0);
    let taps: Vec<[f32; TAPS]> = (0..PLACES)
        .map(|p| {
            std::array::from_fn(|i| {
                let x = i as f64 - (TAPS / 2 - 1) as f64 - p as f64 / PLACES as f64;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                (sinc * window[(((x + TAPS as f64 / 2.0) * PLACES as f64).round() as usize).min(TAPS * PLACES)]) as f32
            })
        })
        .collect();
    let count = (y.len() as f64 / sps) as usize;
    let mut s = Vec::with_capacity(count);
    for k in (0..count).step_by(64) {
        let place = |k: usize| (k as f64 + Symbols::late(&late, k as f64)) * sps;
        let (from, to) = (place(k), place(k + 64));
        for j in 0..64.min(count - k) {
            let at = from + (to - from) * j as f64 / 64.0;
            let i = at.floor();
            let first = i as isize - (TAPS / 2 - 1) as isize;
            let near = usize::try_from(first).ok().and_then(|f| y.get(f..f + TAPS));
            // at the very ends there is nothing to put between
            s.push(near.map_or(Complex32::default(), |near| {
                near.iter().zip(&taps[((at - i) * PLACES as f64) as usize & (PLACES - 1)]).map(|(v, &h)| v * h).sum()
            }));
        }
    }
    let power = s.iter().map(|v| v.norm_sqr()).sum::<f32>() / s.len() as f32;
    let gain = 1.0 / power.max(1e-20).sqrt();
    s.iter_mut().for_each(|v| *v *= gain);
    Some(Symbols { s, per_symbol, late })
}

// ---------- DVB-S ----------

/// How a DVB-S carrier's symbols are read.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reading {
    rate: usize,
    /// Symbols before the code's pattern begins.
    skip: usize,
    /// Quarter turns of the constellation, and whether it is mirrored.
    turned: bool,
    mirrored: bool,
}

/// DVB-S's code rates, in the order of `PUNCTURE`.
const RATES: [&str; 5] = ["1/2", "2/3", "3/4", "5/6", "7/8"];
/// The share of coded bits the Viterbi decoder has to change to make a codeword of noise, for each rate.
const OF_NOISE: [f32; 5] = [0.180, 0.123, 0.094, 0.068, 0.058];
/// Symbols each reading is tried on.
const TRIED: usize = 1_536;

impl Reading {
    /// The bits of a symbol, as soft as they came.
    fn bits(self, v: Complex32) -> [f32; 2] {
        let v = if self.turned { Complex32::new(-v.im, v.re) } else { v };
        [v.re, if self.mirrored { -v.im } else { v.im }]
    }

    /// The share of the coded bits that disagree with the nearest codeword, against what noise would have.
    fn error(self, s: &[Complex32], gain: f32) -> f32 {
        let soft: Vec<f32> = s[self.skip..].iter().flat_map(|&v| self.bits(v)).map(|l| l * gain).collect();
        let whole = soft.len() / PUNCTURE[self.rate].0.len() * PUNCTURE[self.rate].0.len();
        let mut viterbi = Viterbi::new();
        depuncture(&soft[..whole], self.rate, &mut viterbi);
        let (mut bits, mut coded) = (Vec::new(), Vec::new());
        viterbi.release(0, &mut bits);
        encode(&mut 0, &bits, self.rate, &mut coded);
        // the encoder starts from nothing, the stream did not
        let wrong = coded.iter().zip(&soft).skip(16).filter(|(b, l)| (**b == 1) != (**l < 0.0)).count();
        wrong as f32 / (whole - 16) as f32 / OF_NOISE[self.rate]
    }

    /// The same, seen in a mirror.
    fn twin(self) -> Reading {
        Reading { mirrored: !self.mirrored, ..self }
    }

    /// The best of all, when it stands out. At 5/6 the code reads as well in a mirror: only the sync bytes tell.
    fn search(s: &[Complex32], gain: f32) -> Option<Reading> {
        let s = s.get(..TRIED)?;
        let mut all: Vec<(f32, Reading)> = Vec::new();
        for rate in 0..5 {
            let len = PUNCTURE[rate].0.len();
            for skip in 0..if len % 2 == 0 { len / 2 } else { len } {
                for (turned, mirrored) in [(false, false), (true, false), (false, true), (true, true)] {
                    let r = Reading { rate, skip, turned, mirrored };
                    all.push((r.error(s, gain), r));
                }
            }
        }
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (error, best) = all[0];
        let next = all[1..].iter().find(|a| best.rate != 3 || a.1 != best.twin())?.0;
        (error < 0.6 && error < 0.75 * next).then_some(best)
    }
}

/// The turn a symbol of a QPSK carrier, from the line its fourth power has; none when it has none.
fn fourth_power(s: &[Complex32]) -> Option<f32> {
    const N: usize = 4096;
    let fft = FftPlanner::new().plan_fft_forward(2 * N);
    let mut sum = vec![0f32; 2 * N];
    let windows = (s.len() / N).min(24);
    for w in 0..windows {
        let mut x: Vec<Complex32> = s[w * N..(w + 1) * N].iter().map(|v| v * v).map(|v| v * v).collect();
        x.resize(2 * N, Complex32::default());
        fft.process(&mut x);
        sum.iter_mut().zip(&x).for_each(|(a, b)| *a += b.norm_sqr());
    }
    let mean = sum.iter().sum::<f32>() / sum.len() as f32;
    let top = (0..sum.len()).max_by(|&a, &b| sum[a].total_cmp(&sum[b]))?;
    // the mean of a few windows of noise stays below this
    if windows == 0 || sum[top] < mean * (4.0 + 12.0 / windows as f32) {
        return None;
    }
    let (p, q, r) = (sum[(top + 2 * N - 1) % (2 * N)].sqrt(), sum[top].sqrt(), sum[(top + 1) % (2 * N)].sqrt());
    let at = top as f32 + 0.5 * (p - r) / (p - 2.0 * q + r).min(-1e-20);
    let at = if at > N as f32 { at - 2.0 * N as f32 } else { at };
    Some(at / (2 * N) as f32 * std::f32::consts::TAU / 4.0)
}

/// QPSK's signal over the noise, from the second and fourth moments of its symbols.
fn qpsk_snr(s: &[Complex32]) -> f32 {
    let n = s.len() as f32;
    let (m2, m4) = (s.iter().map(|v| v.norm_sqr()).sum::<f32>() / n, s.iter().map(|v| v.norm_sqr().powi(2)).sum::<f32>() / n);
    let signal = (2.0 * m2 * m2 - m4).max(0.0).sqrt();
    (signal / (m2 - signal).max(1e-3 * m2)).clamp(0.3, 300.0)
}

/// A packet of a stream with the sample of the capture it began at; none for one the codes could not put right.
pub type Place = (f64, Option<[u8; PACKET]>);

struct Dvbs {
    reading: Reading,
    points: Vec<Complex32>,
    snr: f32,
    good: u32,
    bad: u32,
}

/// DVB-S's packets out of a carrier's symbols. `sink` gets them in their order and says whether to go on.
fn dvbs(sy: &Symbols, sink: &mut dyn FnMut(Place) -> bool) -> Option<Dvbs> {
    let freq = fourth_power(&sy.s)?;
    let snr = qpsk_snr(&sy.s);
    // a loop that follows the phase, let run backwards over the start first so that it begins where it should
    let plane = Plane::new(Mode { modcod: 4, short: false, pilots: false }, 1.0 / snr);
    let amplitude = (1.0 + 1.0 / snr).sqrt();
    let mut z: Vec<Complex32> = sy
        .s
        .iter()
        .enumerate()
        .map(|(k, v)| v * Complex32::from_polar(amplitude, -((freq as f64 * k as f64) % std::f64::consts::TAU) as f32))
        .collect();
    let mut phase = vec![0f32; z.len()];
    let start = z.len().min(4_096);
    let mut state = Loop::default();
    let pace = dvbs2::pace(&[(&z[..z.len().min(16_384)], state, None)], &plane);
    dvbs2::follow(&z[..start], true, &plane, pace, &mut state, &mut phase[..start]);
    state.freq = -state.freq;
    dvbs2::follow(&z, false, &plane, pace, &mut state, &mut phase);
    z.iter_mut().zip(&phase).for_each(|(v, p)| *v *= Complex32::from_polar(1.0, -p));
    // the decoder counts in quarters of a log-likelihood ratio
    let gain = (2.0 * std::f32::consts::SQRT_2 * snr).min(12.0);
    let mut out: Option<Dvbs> = None;
    let (mut from, mut tries) = (0, 0);
    let mut mirror: Option<Reading> = None;
    while from + TRIED <= z.len() && tries < 12 {
        tries += 1;
        let again = mirror.take();
        let Some(reading) = again.or_else(|| Reading::search(&z[from..], gain)) else {
            from += 2 * TRIED;
            continue;
        };
        let first = from + reading.skip;
        let (pattern, period) = PUNCTURE[reading.rate];
        let per_bit = pattern.len() as f64 / period as f64 / 2.0;
        // whole patterns at a time
        let chunk = 840 * pattern.len();
        let mut viterbi = Viterbi::new();
        let (mut stream, mut bits, mut held) = (Stream::default(), Vec::new(), Vec::new());
        let mut flip: Option<u8> = None;
        let (mut lost, mut at) = (0, first);
        let mut going = true;
        while going && lost < 24 && at < z.len() {
            let to = (at + chunk).min(z.len());
            let soft: Vec<f32> = z[at..to].iter().flat_map(|&v| reading.bits(v)).map(|l| l * gain).collect();
            depuncture(&soft, reading.rate, &mut viterbi);
            viterbi.release(TRACEBACK, &mut bits);
            at = to;
            // the code reads as well upside down: which way it is, only the sync bytes say
            let flip = match flip {
                Some(f) => f,
                None => {
                    held.append(&mut bits);
                    if held.len() < 16 * 1_632 && at < z.len() {
                        continue;
                    }
                    let Some(f) = upside_down(&held) else {
                        mirror = (reading.rate == 3 && again.is_none()).then_some(reading.twin());
                        break;
                    };
                    flip = Some(f);
                    bits.append(&mut held);
                    f
                }
            };
            bits.iter_mut().for_each(|b| *b ^= flip);
            stream.push(&bits);
            bits.clear();
            for p in stream.take() {
                let d = out.get_or_insert_with(|| Dvbs { reading, points: Vec::new(), snr, good: 0, bad: 0 });
                (d.good, d.bad, lost) = if p.good { (d.good + 1, d.bad, 0) } else { (d.good, d.bad + 1, lost + 1) };
                if going && !sink((sy.at(first as f64 + p.at as f64 * per_bit), p.good.then_some(p.data))) {
                    going = false;
                }
            }
        }
        if mirror.is_some() {
            continue;
        }
        if !going || at >= z.len() {
            break;
        }
        // the loop slipped, or samples are missing: from here on it reads differently
        from = at.max(from + 2 * TRIED);
    }
    let mut out = out.filter(|d| d.good > 0)?;
    out.points = z.iter().step_by((z.len() / 4_000).max(1)).copied().collect();
    Some(out)
}

/// Whether decoded bits have to be turned over: seven of eight sync bytes are 0x47 and one its opposite, 204 bytes apart.
fn upside_down(bits: &[u8]) -> Option<u8> {
    const PERIOD: usize = 1_632;
    let looks = (bits.len().checked_sub(8)? / PERIOD).min(40);
    let byte = |p: usize| bits[p..p + 8].iter().fold(0u8, |v, &x| v << 1 | x);
    let count = |p: usize| (0..looks).fold((0, 0), |(a, b), i| (a + (byte(p + i * PERIOD) == 0x47) as usize, b + (byte(p + i * PERIOD) == 0xB8) as usize));
    let (a, b) = (0..PERIOD).map(count).max_by_key(|c| c.0 + c.1)?;
    (looks >= 6 && a + b >= looks * 3 / 4).then_some((b > a) as u8)
}

// ---------- the whole way ----------

/// What a carrier gave, with every packet.
struct Read {
    report: Report,
    /// How far the middle was from where it was taken for, Hz.
    off_hz: f64,
}

/// The carrier `c` read: `sink` gets the packets of its transport stream and says whether to go on.
fn read(iq: &Iq, c: &Carrier, frames: &mut Frames, sink: &mut dyn FnMut(Place) -> bool) -> Option<Read> {
    let mut sy = symbols(iq, c)?;
    let (headers, inverted) = dvbs2::frames(&mut sy.s);
    let turn = |per_symbol: f32| per_symbol as f64 / std::f64::consts::TAU * c.symbol_rate;
    let empty = Report {
        system: "DVB-S",
        symbol_rate: c.symbol_rate,
        offset_hz: c.offset_hz,
        modulation: "QPSK",
        code_rate: "",
        roll_off: None,
        short_frames: false,
        pilots: false,
        varies: false,
        inverted,
        mer_db: 0.0,
        bitrate_mbps: None,
        good: 0,
        bad: 0,
        generic: false,
        ts: None,
        constellation: None,
    };
    if headers.is_empty() {
        let d = dvbs(&sy, sink)?;
        let mut points = constellation::measure("qpsk", 2, &d.points, &constellation::phases(4, std::f32::consts::FRAC_PI_4));
        // under strong noise many symbols lie nearest to a wrong point, and what lies nearest looks better than it is
        let mer_db = 10.0 * d.snr.log10();
        points.iter_mut().for_each(|p| p.mer_db = mer_db);
        let (pattern, period) = PUNCTURE[d.reading.rate];
        let report = Report {
            code_rate: RATES[d.reading.rate],
            roll_off: Some(0.35),
            inverted: d.reading.mirrored,
            mer_db,
            bitrate_mbps: Some(2.0 * c.symbol_rate * period as f64 / pattern.len() as f64 * 188.0 / 204.0 / 1e6),
            good: d.good,
            bad: d.bad,
            constellation: points,
            ..empty
        };
        return Some(Read { report, off_hz: fourth_power(&sy.s).map_or(0.0, turn) });
    }
    let (freq, noise) = dvbs2::carrier(&headers)?;
    let mut shown = Vec::new();
    let mut packets = Packets::default();
    let (mut good, mut bad, mut generic) = (0, 0, 0);
    let mut first: Option<(Mode, [u8; 2])> = None;
    let mut spacing = None;
    frames.decode(&sy.s, &headers, &mut shown, &mut |f| {
        let h: &Header = &headers[f.frame];
        let (start, end) = (sy.at(h.at as f64), sy.at((h.at + h.mode.len()) as f64));
        let Some(bb) = f.bb else {
            bad += 1;
            packets.lost(&mut |_| {});
            // as many packets lost as the last frame had
            let apart: f64 = spacing.unwrap_or(f64::INFINITY);
            let n = ((end - start) / apart) as usize;
            return (0..n).all(|i| sink((end - (n - i) as f64 * apart, None)));
        };
        good += 1;
        let (_, kind) = *first.get_or_insert((h.mode, [bb[0], bb[1]]));
        // of several streams in one carrier the first one is read
        if bb[0] >> 5 & 1 == 0 && bb[1] != kind[1] {
            return true;
        }
        let mut new: Vec<[u8; PACKET]> = Vec::new();
        packets.frame(&bb, &mut |p| new.push(p.try_into().unwrap()));
        if bb[0] >> 6 != 3 {
            generic += 1;
            return true;
        }
        let field = |i: usize| u16::from_be_bytes([bb[i], bb[i + 1]]) as f64;
        let apart = (end - start) * field(2).max(1_504.0) / field(4).max(1_504.0);
        spacing = Some(apart);
        let n = new.len();
        new.iter().enumerate().all(|(i, p)| sink((end - (n - i) as f64 * apart, (p[1] & 0x80 == 0).then_some(*p))))
    });
    let (mode, kind) = first?;
    let varies = headers.iter().any(|h| h.mode.modcod != 0 && h.mode != mode);
    let name = ["", "", "qpsk", "psk8", "apsk16", "apsk32"][mode.bits().unwrap_or(2)];
    let mut points = if varies { None } else { constellation::measure(name, 2, &shown, &dvbs2::points(mode)) };
    // the known symbols of the headers say it better than decisions, some of which are wrong
    let mer_db = -10.0 * noise.log10();
    points.iter_mut().for_each(|p| p.mer_db = mer_db);
    let report = Report {
        system: "DVB-S2",
        modulation: mode.modulation(),
        code_rate: mode.code_rate(),
        roll_off: roll_off(kind[0], c.roll_off),
        short_frames: mode.short,
        pilots: mode.pilots,
        varies,
        mer_db,
        bitrate_mbps: (!varies).then(|| c.symbol_rate / mode.len() as f64 * mode.useful_bits() as f64 / 1e6),
        good,
        bad,
        generic: generic > 0,
        constellation: points,
        ..empty
    };
    let off_hz = turn(if inverted { -freq } else { freq });
    Some(Read { report, off_hz })
}

/// The roll-off a base-band header gives. DVB-S2X's narrower ones come as the fourth value in turn with one of the others, so
/// for that the spectrum has the last word.
fn roll_off(matype: u8, seen: f64) -> Option<f32> {
    match matype & 3 {
        3 => (seen < 0.18).then_some(seen as f32),
        r => Some([0.35, 0.25, 0.20][r as usize]),
    }
}

/// What the carrier around `offset_hz` is, about `width_hz` wide. It decodes at most about `max_bits` coded bits, and stops when
/// every service has its name. None unless its codes held: BCH over a frame, or RS over a packet.
pub fn report(iq: &Iq, offset_hz: f64, width_hz: f64, max_bits: usize) -> Option<Report> {
    let c = find(iq, offset_hz, width_hz)?;
    let mut demux = Demux::new();
    let mut any = false;
    let most = max_bits / (8 * PACKET);
    let mut n = 0;
    let r = read(iq, &c, &mut Frames::default(), &mut |(_, p)| {
        if let Some(p) = p {
            any = true;
            demux.push(&p);
        }
        n += 1;
        n < most && !demux.complete()
    })?;
    let ts = any.then(|| demux.summary());
    Some(Report { ts, offset_hz: c.offset_hz + r.off_hz, ..r.report })
}

/// Packets from a stretch of a carrier whose symbol rate is known, for watching live. What it found stays for the next one.
#[derive(Default)]
pub struct Receiver {
    carrier: Option<Carrier>,
    frames: Frames,
}

impl Receiver {
    /// The packets of a stretch that begin before sample `limit`, and the modulation error ratio. `width_hz` is the
    /// carrier's, in the middle of the capture.
    pub fn stretch(&mut self, iq: &Iq, width_hz: f64, limit: f64) -> Option<(f32, Vec<Place>)> {
        let known = self.carrier.take();
        for c in [known, None] {
            let Some(c) = c.or_else(|| find(iq, 0.0, width_hz)) else { continue };
            let mut packets: Vec<Place> = Vec::new();
            let r = read(iq, &c, &mut self.frames, &mut |p| {
                packets.push(p);
                p.0 < limit
            });
            if let Some(r) = r.filter(|_| packets.iter().any(|p| p.1.is_some())) {
                // converters drift: the next stretch looks where this one was
                self.carrier = Some(Carrier { offset_hz: c.offset_hz + r.off_hz, ..c });
                return Some((r.report.mer_db, packets));
            }
        }
        None
    }
}

// ---------- the transmitter (the synthesis) ----------

pub mod synth {
    use std::collections::VecDeque;

    use super::*;
    use crate::dvbt_data::Outer;
    use crate::mpeg_ts::synth::{Mux, Service};
    use crate::ofdm::synth::Rng;

    /// Where symbols come from.
    pub enum Source {
        /// DVB-S: the outer code's bits, the inner one's register and rate.
        S { outer: Box<Outer>, reg: u32, rate: usize },
        S2(Box<dvbs2::synth::Transmitter>),
    }

    impl Source {
        /// DVB-S at a code rate of [`RATES`].
        pub fn dvbs(mux: Mux, rate: usize) -> Source {
            Source::S { outer: Box::new(Outer::new(mux)), reg: 0, rate }
        }

        /// DVB-S2 with frames of these MODCODs in turn, each with whether they are short and have pilots.
        pub fn dvbs2(mux: Mux, modes: &[(u8, bool, bool)], roll_off: u8) -> Source {
            Source::S2(Box::new(dvbs2::synth::Transmitter::new(mux, modes, roll_off)))
        }

        fn symbols(&mut self) -> Vec<Complex32> {
            match self {
                Source::S2(tx) => tx.frame(),
                Source::S { outer, reg, rate } => {
                    let (_, period) = PUNCTURE[*rate];
                    let bits = outer.bits(period * 840);
                    let mut coded = Vec::new();
                    encode(reg, &bits, *rate, &mut coded);
                    let axis = |b: u8| (1.0 - 2.0 * b as f32) * std::f32::consts::FRAC_1_SQRT_2;
                    coded.chunks_exact(2).map(|b| Complex32::new(axis(b[0]), axis(b[1]))).collect()
                }
            }
        }
    }

    /// How a carrier is heard.
    #[derive(Clone, Copy, Debug)]
    pub struct Air {
        pub fs: f64,
        pub symbol_rate: f64,
        pub roll_off: f64,
        pub offset_hz: f64,
        /// How much the carrier drifts in a second, and how fast the receiver's clock runs.
        pub drift_hz_s: f64,
        pub ppm: f64,
        /// Signal over noise at the symbols (Es/N0).
        pub snr_db: f64,
        /// The converter's phase noise: how far the phase wanders in a second (radians, RMS).
        pub wander: f64,
        pub inverted: bool,
    }

    /// A carrier on the air for as long as one likes.
    pub struct Live {
        source: Source,
        air: Air,
        /// The pulse, `SPAN` symbols long, for each of `PHASES` places between two samples.
        pulse: Vec<[f32; SPAN]>,
        waiting: VecDeque<Complex32>,
        /// Where the next sample lies between the symbols, and the carrier's phase and frequency.
        at: f64,
        phase: f64,
        hz: f64,
        rng: Rng,
    }

    const SPAN: usize = 32;
    const PHASES: usize = 512;

    impl Live {
        pub fn new(source: Source, air: Air, seed: u64) -> Live {
            let h = crate::blind::rrc(air.roll_off, PHASES as f64, SPAN / 2);
            let middle = h.len() / 2;
            let gain = (PHASES as f32 / h.iter().map(|v| v * v).sum::<f32>()).sqrt();
            let pulse = (0..PHASES)
                .map(|p| std::array::from_fn(|i| h.get((middle + p + SPAN / 2 * PHASES).wrapping_sub((i + 1) * PHASES)).map_or(0.0, |v| v * gain)))
                .collect();
            Live { source, air, pulse, waiting: VecDeque::new(), at: 0.0, phase: 0.0, hz: air.offset_hz, rng: Rng(seed) }
        }

        /// The next samples, the carrier with a power of one.
        pub fn next(&mut self, samples: usize) -> Vec<Complex32> {
            let step = self.air.symbol_rate / self.air.fs * (1.0 - self.air.ppm * 1e-6);
            // the noise in the carrier's symbol rate is spread over the whole capture
            let sigma = (10f64.powf(-self.air.snr_db / 10.0) * self.air.fs / self.air.symbol_rate / 2.0).sqrt() as f32;
            let jitter = self.air.wander / self.air.fs.sqrt();
            (0..samples)
                .map(|_| {
                    while self.waiting.len() < SPAN + 1 {
                        let more = self.source.symbols();
                        self.waiting.extend(more);
                    }
                    let h = &self.pulse[((self.at * PHASES as f64) as usize).min(PHASES - 1)];
                    let v: Complex32 = self.waiting.iter().zip(h).map(|(s, &c)| s * c).sum();
                    self.at += step;
                    if self.at >= 1.0 {
                        self.at -= 1.0;
                        self.waiting.pop_front();
                    }
                    self.phase = (self.phase + std::f64::consts::TAU * self.hz / self.air.fs + jitter * self.rng.gauss() as f64) % std::f64::consts::TAU;
                    self.hz += self.air.drift_hz_s / self.air.fs;
                    let v = if self.air.inverted { v.conj() } else { v } * Complex32::from_polar(1.0, self.phase as f32);
                    v + Complex32::new(sigma * self.rng.gauss(), sigma * self.rng.gauss())
                })
                .collect()
        }
    }

    /// The demo's carrier: a radio amateurs' television repeater, one programme in DVB-S2 at 1 MBd.
    pub struct Demo(Live);

    impl Demo {
        pub const SYMBOL_RATE: f64 = 1e6;

        /// Heard at `fs`, `offset_hz` from the middle. The programme plays `video` (access units of H.264, 25 a second) and
        /// `sound` (Layer II frames) over and over; without them it has none.
        pub fn new(fs: f64, offset_hz: f64, video: Vec<Vec<u8>>, sound: Vec<Vec<u8>>, seed: u64) -> Demo {
            let mode = Mode { modcod: 7, short: false, pilots: true };
            let service = Service { id: 1, name: "Demo ATV".into(), provider: "Demo".into(), kind: 0x01, streams: vec![(0x1B, 0x100), (0x03, 0x101)], now: String::new() };
            let mut mux = Mux::new(1, 1, "", vec![service], 200, 1_797_942_896);
            let packets_per_s = Self::SYMBOL_RATE / mode.len() as f64 * mode.useful_bits() as f64 / (8.0 * PACKET as f64);
            if !video.is_empty() && !sound.is_empty() {
                mux.feed(0x100, video, 25.0, packets_per_s);
                mux.feed_sound(0x101, sound, 48_000.0 / 1152.0, packets_per_s);
            }
            let air = Air { fs, symbol_rate: Self::SYMBOL_RATE, roll_off: 0.25, offset_hz: offset_hz + 3_400.0, drift_hz_s: 0.0, ppm: 6.0, snr_db: 14.0, wander: 3.0, inverted: false };
            Demo(Live::new(Source::dvbs2(mux, &[(mode.modcod, mode.short, mode.pilots)], 1), air, seed))
        }

        /// The next samples, cs8.
        pub fn next(&mut self, samples: usize) -> Vec<u8> {
            let part = |v: f32| (v * 22.0).round().clamp(-127.0, 127.0) as i8 as u8;
            self.0.next(samples).iter().flat_map(|v| [part(v.re), part(v.im)]).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;
    use crate::mpeg_ts::synth::Mux;

    fn mux(every: usize) -> Mux {
        let mut mux = Mux::example_dvbt();
        mux.every = every;
        mux
    }

    const AIR: Air = Air { fs: 2.4e6, symbol_rate: 333e3, roll_off: 0.35, offset_hz: 61_234.0, drift_hz_s: 300.0, ppm: 12.0, snr_db: 12.0, wander: 3.0, inverted: false };

    fn heard(source: Source, air: Air, seconds: f64) -> Vec<Complex32> {
        heard_again(source, air, seconds, 7)
    }

    fn heard_again(source: Source, air: Air, seconds: f64, seed: u64) -> Vec<Complex32> {
        Live::new(source, air, seed).next((seconds * air.fs) as usize)
    }

    fn look(x: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64) -> Option<Report> {
        let read = |at: usize, out: &mut [Complex32]| out.copy_from_slice(&x[at..at + out.len()]);
        report(&Iq { len: x.len(), fs, read: &read }, offset_hz, width_hz, usize::MAX)
    }

    #[test]
    fn the_symbol_rate_is_found_exactly() {
        for (symbol_rate, roll_off, snr_db) in [(333e3, 0.35, 12.0), (1.5e6, 0.20, 4.0), (125e3, 0.25, 8.0), (66e3, 0.35, 10.0), (1.0e6, 0.05, 15.0)] {
            let air = Air { symbol_rate, roll_off, snr_db, ppm: 0.0, ..AIR };
            let x = heard(Source::dvbs2(mux(100), &[(4, true, false)], 0), air, 0.25);
            let read = |at: usize, out: &mut [Complex32]| out.copy_from_slice(&x[at..at + out.len()]);
            // the detector's idea of it: a fifth off in width, a tenth in its middle
            let c = find(&Iq { len: x.len(), fs: air.fs, read: &read }, air.offset_hz + 0.1 * symbol_rate, 1.2 * symbol_rate).expect("a carrier");
            assert!((c.symbol_rate / symbol_rate - 1.0).abs() < 2e-5, "{symbol_rate}: {}", c.symbol_rate);
            assert!((c.offset_hz - air.offset_hz).abs() < 0.03 * symbol_rate, "{symbol_rate}: {}", c.offset_hz);
            assert!((c.roll_off - roll_off).abs() < 0.11, "{symbol_rate}: {} for {roll_off}", c.roll_off);
        }
    }

    #[test]
    fn dvbs2_through_a_converter_that_drifts_and_wanders() {
        for (modcod, short, pilots, inverted, snr_db, name, rate) in [(8, false, false, false, 12.0, "QPSK", "4/5"), (4, true, false, true, 6.0, "QPSK", "1/2"), (14, false, true, false, 12.0, "8PSK", "3/4"), (19, true, true, false, 12.0, "16APSK", "3/4"), (12, false, false, false, 8.0, "8PSK", "3/5")] {
            let air = Air { inverted, snr_db, ..AIR };
            let x = heard(Source::dvbs2(mux(60), &[(modcod, short, pilots)], 0), air, 0.6);
            let r = look(&x, air.fs, 50_000.0, 430e3).expect("a report");
            assert_eq!((r.system, r.modulation, r.code_rate, r.roll_off), ("DVB-S2", name, rate, Some(0.35)));
            assert_eq!((r.short_frames, r.pilots, r.varies, r.inverted), (short, pilots, false, inverted));
            assert!(r.good >= 1 && r.bad == 0, "{name} {rate}: {} {}", r.good, r.bad);
            assert!((r.mer_db as f64 - snr_db).abs() < 1.0, "{name} {rate}: {} dB", r.mer_db);
            assert!((r.offset_hz - air.offset_hz - 90.0).abs() < 200.0, "{}", r.offset_hz);
            assert_eq!(r.ts.unwrap().services.len(), 3);
        }
    }

    #[test]
    fn dvbs_at_every_code_rate_and_either_way_up() {
        for rate in 0..5 {
            let air = Air { symbol_rate: 500e3, snr_db: [4.5, 6.5, 7.5, 8.5, 9.5][rate], inverted: rate % 2 == 1, ..AIR };
            let x = heard(Source::dvbs(mux(60), rate), air, 0.35);
            let r = look(&x, air.fs, 50_000.0, 600e3).unwrap_or_else(|| panic!("rate {rate}"));
            assert_eq!((r.system, r.modulation, r.code_rate, r.inverted), ("DVB-S", "QPSK", RATES[rate], air.inverted));
            assert!(r.good > 60 && r.bad <= r.good / 50, "{rate}: {} {}", r.good, r.bad);
            assert!((r.mer_db as f64 - air.snr_db).abs() < 1.0, "{rate}: {} dB", r.mer_db);
            assert_eq!(r.ts.unwrap().services.len(), 3);
        }
    }

    #[test]
    fn a_wide_carrier_in_the_widest_capture() {
        let air = Air { fs: 20e6, symbol_rate: 12e6, roll_off: 0.2, offset_hz: -900e3, snr_db: 10.0, ..AIR };
        let x = heard(Source::dvbs2(mux(100), &[(13, false, true)], 2), air, 0.05);
        let r = look(&x, air.fs, -1e6, 13e6).expect("a report");
        assert_eq!((r.modulation, r.code_rate, r.roll_off), ("8PSK", "2/3", Some(0.2)));
        assert!(r.good >= 1 && r.bad == 0, "{} {}", r.good, r.bad);
    }

    #[test]
    fn other_signals_and_noise_are_no_carriers() {
        let mut g = crate::ofdm::synth::Rng(4);
        let noise: Vec<Complex32> = (0..600_000).map(|_| Complex32::new(g.gauss(), g.gauss())).collect();
        assert!(find(&Iq { len: noise.len(), fs: 2.4e6, read: &|at, out| out.copy_from_slice(&noise[at..at + out.len()]) }, 0.0, 400e3).is_none());
        // a band of noise, as flat and as steep
        let shaped = crate::psk::filtered(&noise, &crate::filter::lowpass(301, 200e3, 2.4e6));
        assert!(look(&shaped, 2.4e6, 0.0, 400e3).is_none());
        // DVB-T
        let p = crate::dvbt::synth::Params { mode: 0, constellation: 0, hierarchy: 0, cr_hp: 0, cr_lp: 0, guard: 0, cell_id: None };
        assert!(look(&crate::dvbt::synth::signal(&p, 8.0, 0.1, 1), 64e6 / 7.0, 0.0, 7.6e6).is_none());
    }

    /// Under strong noise something passes for a header now and then. When it came first it used to say which way up the
    /// spectrum was, and with these seeds nothing at all was read.
    #[test]
    fn a_false_header_does_not_turn_the_spectrum_over() {
        for (modcod, pilots, snr_db) in [(4, true, 2.5), (1, false, 1.5)] {
            for seed in 1..4 {
                let x = heard_again(Source::dvbs2(mux(3_000), &[(modcod, false, pilots)], 0), Air { snr_db, ..AIR }, 1.5, seed);
                let r = look(&x, AIR.fs, 50_000.0, 400e3).unwrap_or_else(|| panic!("{modcod}, seed {seed}"));
                assert!(r.good >= 13 && r.bad == 0 && !r.inverted, "{modcod}, seed {seed}: {} {}", r.good, r.bad);
            }
        }
    }

    /// How low it goes: `cargo test --profile ci --lib -- dvbs::tests::thresholds --ignored --nocapture`. Every frame
    /// counts of four captures as long as a radio's and of one as long as a recording's, as the names of this multiplex come
    /// so rarely that none ends early.
    #[test]
    #[ignore]
    fn thresholds() {
        let try_all = |name: &str, source: &dyn Fn() -> Source, from: f64| {
            for step in 0..8 {
                let snr_db = from + 0.5 * step as f64;
                let air = Air { snr_db, ..AIR };
                let one = |seconds: f64, seed: u64| look(&heard_again(source(), air, seconds, seed), air.fs, 50_000.0, 400e3).map_or((0, 0), |r| (r.good, r.bad));
                let radio: Vec<_> = (1..5).map(|seed| one(1.5, seed)).collect();
                println!("{name} at {snr_db:.1} dB: {radio:?}, {:?}", one(3.0, 5));
            }
        };
        for (modcod, from) in [(1, -2.0), (4, 0.5), (8, 4.5), (12, 5.5), (14, 7.5), (18, 9.5), (24, 13.0)] {
            for pilots in [true, false] {
                try_all(&format!("S2 {modcod} pilots {pilots}"), &|| Source::dvbs2(mux(3_000), &[(modcod, false, pilots)], 0), from);
            }
        }
        for rate in 0..5 {
            try_all(&format!("S {}", RATES[rate]), &|| Source::dvbs(mux(3_000), rate), [2.0, 3.5, 4.5, 5.5, 6.0][rate]);
        }
    }

    /// What random symbols leave for each rate to correct: the numbers in `OF_NOISE`.
    #[test]
    fn noise_leaves_the_decoder_this_much() {
        let mut g = crate::ofdm::synth::Rng(9);
        let s: Vec<Complex32> = (0..40_000).map(|_| Complex32::new(g.gauss(), g.gauss())).collect();
        let all: Vec<f32> = (0..5).map(|rate| Reading { rate, skip: 0, turned: false, mirrored: false }.error(&s, 2.0)).collect();
        assert!(all.iter().all(|e| (e - 1.0).abs() < 0.12), "{all:?}");
    }
}
