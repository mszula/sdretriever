//! Bluetooth Classic (BR/EDR, Bluetooth Core specification, volume 2 part B): how many connections are nearby and what
//! kind they are. A connection (piconet) hops over 79 channels of 1 MHz, 1600 times a second, so a capture of a few
//! channels hears some of its packets. Only the parts that are the same in every packet are read, both GFSK at
//! 1 Mb/s (h = 0.28–0.35, BT = 0.5): the access code and the header. Payloads are never looked at, only their length.
//!
//! The access code is made of 24 bits of the address of the device in charge (its LAP), spread to 64 bits by a BCH
//! code and a pseudo-random overlay (6.3.3), so 40 of the 64 bits check the other 24. The header (6.4) is 10 bits and
//! an 8-bit check seeded with 8 more bits of that address (the UAP, 7.1.1), each sent three times, whitened with six
//! bits of the clock (7.2). Neither the UAP nor the clock is sent. Every value of the clock gives some UAP for one
//! header, but the clock goes up by one every 625 µs, so over a few packets a wrong start gives one UAP here and another
//! there. That is how libbtbb does it. A few wrong starts always stay (see `settle`), and the packets' types against how
//! long they lasted on air rule them out.
//!
//! The codes follow the specification's version 1.1, where these sections were 13.2, 5.4 and 7, and the packet types and
//! sizes version 5.4 (table 6.2 and 6.5). A test compares the whitening with libbtbb's table.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::lowpass;

const CHANNELS: u8 = 79;

pub fn channel_hz(ch: u8) -> f64 {
    2402e6 + 1e6 * ch as f64
}

// ---------- codes ----------

/// The overlay of the sync word, p0 in bit 0. The specification writes it from its other end.
const OVERLAY: u64 = 0x8384_8D96_BBCC_54FC;
/// Generator polynomial of the (64,30) code, D^34 in bit 34.
const GENERATOR: u64 = 0o260_534_236_651;
/// Addresses set aside for inquiry; 9E8B33 is the general one.
const INQUIRY: std::ops::RangeInclusive<u32> = 0x9E_8B00..=0x9E_8B3F;

/// Sync word of a LAP, the first bit on air in bit 0.
fn sync_word(lap: u32) -> u64 {
    // 7 bits at the end, the LAP's highest among them, make a Barker sequence
    let info = lap as u64 | if lap >> 23 & 1 == 1 { 0b010011 } else { 0b101100 } << 24;
    let data = (info ^ OVERLAY >> 34) << 34;
    let mut rest = data;
    for i in (34..64).rev() {
        if rest >> i & 1 == 1 {
            rest ^= GENERATOR << (i - 34);
        }
    }
    (data | rest) ^ OVERLAY
}

/// Preamble, sync word and trailer: 72 bits, the first on air in bit 0.
fn access_code(lap: u32) -> u128 {
    let s = sync_word(lap);
    let alternating = |first: u64| if first == 1 { 0b0101u128 } else { 0b1010 };
    alternating(s & 1) | (s as u128) << 4 | alternating(1 ^ s >> 63) << 68
}

/// Wrong bits allowed among a sync word's 64. Any two sync words differ in 14, so the nearest is never in doubt.
const MAX_WRONG: u32 = 6;

/// Finds sync words with a few wrong bits.
struct Codes {
    base: u64,
    /// What one bit of the LAP changes in the sync word.
    bits: [u64; 24],
    /// The same for two bits, with the bits themselves, in five lists: each sorted by another eighth of the check bits,
    /// with where each of its values begins.
    pairs: [(Vec<(u64, u32)>, [u16; 257]); 5],
}

/// Eight of the 40 bits that check the LAP.
fn eighth(diff: u64, which: usize) -> usize {
    ((diff & 0x3_FFFF_FFFF | diff >> 58 << 34) >> (8 * which) & 255) as usize
}

impl Codes {
    fn new() -> Self {
        let base = sync_word(0);
        let bits: [u64; 24] = core::array::from_fn(|i| sync_word(1 << i) ^ base);
        let all: Vec<(u64, u32)> = (0..24).flat_map(|i| (0..i).map(move |j| (bits[i] ^ bits[j], 1 << i | 1 << j))).collect();
        let pairs = core::array::from_fn(|which| {
            let mut list = all.clone();
            list.sort_by_key(|p| eighth(p.0, which));
            let starts = core::array::from_fn(|v| list.iter().filter(|p| eighth(p.0, which) < v).count() as u16);
            (list, starts)
        });
        Self { base, bits, pairs }
    }

    /// The LAP whose sync word is at most MAX_WRONG bits away from `w`, and how many. Two of them can be in the LAP
    /// itself; then at most four are left for the check bits, and one of its five eighths is right.
    fn nearest(&self, w: u64) -> Option<(u32, u32)> {
        let lap = (w >> 34) as u32 & 0xFF_FFFF;
        let mut diff = w ^ self.base;
        let mut left = lap;
        while left != 0 {
            diff ^= self.bits[left.trailing_zeros() as usize];
            left &= left - 1;
        }
        if diff.count_ones() <= MAX_WRONG {
            return Some((lap, diff.count_ones()));
        }
        let wrong: [u32; 24] = self.bits.map(|b| (diff ^ b).count_ones());
        if let Some(i) = wrong.iter().position(|&n| n <= MAX_WRONG) {
            return Some((lap ^ 1 << i, wrong[i]));
        }
        self.pairs.iter().enumerate().find_map(|(which, (list, starts))| {
            let v = eighth(diff, which);
            let hit = list[starts[v] as usize..starts[v + 1] as usize].iter().find(|p| (diff ^ p.0).count_ones() <= MAX_WRONG)?;
            Some((lap ^ hit.1, (diff ^ hit.0).count_ones()))
        })
    }
}

/// One step of the header check's register (g = D^8 + D^7 + D^5 + D^2 + D + 1), position 0 in bit 0.
fn hec_step(s: u8, bit: u8) -> u8 {
    s << 1 ^ if s >> 7 ^ bit == 1 { 0xA7 } else { 0 }
}

/// A header as sent before whitening: ten bits, the lowest first, and the check from position 7 of its register.
fn header_bits(data: u16, uap: u8) -> u32 {
    let s = (0..10).fold(uap, |s, i| hec_step(s, (data >> i & 1) as u8));
    data as u32 | (s.reverse_bits() as u32) << 10
}

/// The UAP for which a header's check is right: the register run backwards from the check. Every header has one.
fn uap_of(header: u32) -> u8 {
    (0..10).rev().fold(((header >> 10) as u8).reverse_bits(), |s, i| {
        let fed = s & 1;
        let before = if fed == 1 { s ^ 0xA7 } else { s } >> 1;
        before | (fed ^ (header >> i & 1) as u8) << 7
    })
}

/// The first 18 bits of the whitening sequence for bits 1–6 of the clock: x^7 + x^4 + 1, a one above the clock.
fn whitening(clock: u8) -> u32 {
    let mut s = clock & 63 | 64;
    (0..18).fold(0, |out, i| {
        let bit = s >> 6;
        s = (s << 1 & 127) ^ if bit == 1 { 0b1_0001 } else { 0 };
        out | (bit as u32) << i
    })
}

// ---------- waveform ----------

/// Samples per bit after the filter bank.
const SPB: usize = 2;
/// Points of the phase table in one bit.
const FINE: usize = 32;

/// Phase, in units of πh, over one bit that has the neighbours of the index's outer bits (previous, this, next from
/// the highest): a unit of frequency filtered by a Gaussian of BT 0.5.
fn phase_table() -> [[f32; FINE + 1]; 8] {
    // the filter's impulse response and the rectangle of a bit: a difference of two integrals of the Gaussian
    let sigma = (2f64.ln()).sqrt() / std::f64::consts::PI;
    let sub = 16;
    let step = 1.0 / (FINE * sub) as f64;
    let gauss = |t: f64| (-0.5 * (t / sigma).powi(2)).exp() / (sigma * std::f64::consts::TAU.sqrt());
    // Φ on a grid from −4 to 4 bits
    let half = 4 * FINE * sub;
    let mut cdf = vec![0f64; 2 * half + 1];
    for i in 1..cdf.len() {
        cdf[i] = cdf[i - 1] + gauss((i as f64 - 0.5 - half as f64) * step) * step;
    }
    let at = |i: i64| cdf[(i + half as i64).clamp(0, 2 * half as i64) as usize];
    let bit = (FINE * sub) as i64;
    core::array::from_fn(|abc| {
        let level = |b: usize| if abc >> b & 1 == 1 { 1.0 } else { -1.0 };
        let mut phase = 0.0;
        core::array::from_fn(|p| {
            let value = phase as f32;
            for i in (p * sub) as i64..((p + 1) * sub) as i64 {
                // edges of the three bits; outside them the neighbours carry on
                let (e0, e1) = (at(i), at(i - bit));
                phase += (level(2) * (1.0 - e0) + level(1) * (e0 - e1) + level(0) * e1) * step;
            }
            value
        })
    })
}

/// One bit of the waveform for every pair of neighbours: samples, relative to the phase at the bit's start, and how
/// far the phase got at its end.
struct Shape {
    /// By sample, real and imaginary part, and neighbours.
    w: [[[f32; 8]; 2]; SPB],
    end: [Complex32; 8],
}

/// Modulation indices tried, and where in the bit the first sample can be.
const INDICES: [f32; 3] = [0.29, 0.32, 0.35];
const TIMINGS: [f32; 2] = [0.0, 0.25];

impl Shape {
    fn new(table: &[[f32; FINE + 1]; 8], h: f32, timing: f32) -> Self {
        let turn = |p: f32| Complex32::from_polar(1.0, std::f32::consts::PI * h * p);
        Self {
            w: core::array::from_fn(|j| {
                let at = |abc: usize| turn(table[abc][((j as f32 / SPB as f32 + timing) * FINE as f32) as usize]);
                [core::array::from_fn(|abc| at(abc).re), core::array::from_fn(|abc| at(abc).im)]
            }),
            end: core::array::from_fn(|abc| turn(table[abc][FINE])),
        }
    }
}

/// How much of the reference phase a bit passes on to the next: ten bits' worth would be better in noise, but the
/// carrier is only known to 15 kHz or so.
const MEMORY: f32 = 0.7;

/// Correlations of one bit with the eight waveforms.
type Branches = [[f32; 8]; 2];

fn branches(at: &[Complex32], shape: &Shape) -> Branches {
    let mut out = [[0f32; 8]; 2];
    for (v, w) in at.iter().zip(&shape.w) {
        for b in 0..8 {
            out[0][b] += v.re * w[0][b] + v.im * w[1][b];
            out[1][b] += v.im * w[0][b] - v.re * w[1][b];
        }
    }
    out
}

/// The likeliest `symbols` bits, each sent once or three times over (`repeat`), in `y` (which starts with the first of them): a
/// Viterbi search over the last two bits, each path carrying its own reference phase, as the start of the next bit
/// should have it. `from` is what is known at the start: the bit before and the reference.
fn viterbi(y: &[Complex32], shape: &Shape, symbols: usize, repeat: usize, from: Option<(u8, Complex32)>) -> u128 {
    // state: the bit before and this one. A branch is a state and the next bit, and its two lower bits the new state
    let start = |s: usize| from.is_none_or(|f| f.0 as usize == s >> 1);
    let reference = from.map_or(Complex32::default(), |f| f.1);
    let memory = MEMORY.powi(repeat as i32);
    let mut metric: [f32; 4] = core::array::from_fn(|s| if start(s) { 0.0 } else { -1e30 });
    let (mut re, mut im) = ([reference.re; 4], [reference.im; 4]);
    let mut size = [reference.norm(); 4];
    let mut came = [0u8; 128];
    // over a repeated bit the branches of its three parts put together
    let thirds = |b: usize| if b & 2 != 0 { (b | 1, 7, b | 6) } else { (b & 4, 0, b & 1) };
    let ends: [Complex32; 8] = core::array::from_fn(|b| {
        let (first, this, last) = thirds(b);
        if repeat == 1 { shape.end[b] } else { shape.end[first] * shape.end[this] * shape.end[last] }
    });
    for k in 0..symbols {
        let at = |r: usize| branches(&y[(k * repeat + r) * SPB..(k * repeat + r + 1) * SPB], shape);
        let sums = if repeat == 1 {
            at(0)
        } else {
            let parts: [Branches; 3] = core::array::from_fn(at);
            let mut out = [[0f32; 8]; 2];
            for b in 0..8 {
                let (first, this, last) = thirds(b);
                let part = |r: usize, b: usize| Complex32::new(parts[r][0][b], parts[r][1][b]);
                let v = part(0, first) + shape.end[first].conj() * (part(1, this) + shape.end[this].conj() * part(2, last));
                (out[0][b], out[1][b]) = (v.re, v.im);
            }
            out
        };
        let (mut a, mut b, mut n, mut m) = ([0f32; 8], [0f32; 8], [0f32; 8], [0f32; 8]);
        for i in 0..8 {
            let s = i >> 1;
            a[i] = memory * re[s] + sums[0][i];
            b[i] = memory * im[s] + sums[1][i];
            n[i] = (a[i] * a[i] + b[i] * b[i]).sqrt();
            m[i] = metric[s] - memory * size[s] + n[i];
        }
        for s in 0..4 {
            let i = if m[s + 4] > m[s] { s + 4 } else { s };
            came[k] |= ((i >> 2) as u8) << s;
            metric[s] = m[i];
            size[s] = n[i];
            re[s] = a[i] * ends[i].re - b[i] * ends[i].im;
            im[s] = a[i] * ends[i].im + b[i] * ends[i].re;
        }
    }
    let mut s = (0..4).max_by(|&a, &b| metric[a].total_cmp(&metric[b])).unwrap();
    // back from the end: the state after symbol k holds that symbol above the next one
    (0..symbols).rev().fold(0, |bits, k| {
        let this = s >> 1;
        s = ((came[k] >> s & 1) as usize) << 1 | this;
        bits | (this as u128) << k
    })
}

// ---------- filter bank ----------

/// Every Bluetooth channel of a capture at about two samples per bit, block by block: one long FFT of the input and
/// a short inverse one for each channel (overlap-save).
struct Bank {
    channels: Vec<u8>,
    /// Input and output samples of a block, and how many of the output are good.
    n: usize,
    k: usize,
    good: usize,
    /// Where each channel's middle is in the input's spectrum.
    bins: Vec<i64>,
    response: Vec<f32>,
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    /// The receiver's own offset, which sits in the middle of a channel when the capture is tuned to one.
    offset: Complex32,
    /// Output samples a second.
    rate: f64,
}

/// How far the filter reaches to either side of a channel, and for how long it rings.
const HALF_WIDTH: f64 = 0.55e6;
const RINGING_S: f64 = 10e-6;

impl Bank {
    fn new(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Self> {
        let channels: Vec<u8> = (0..CHANNELS).filter(|&c| (channel_hz(c) - center_hz).abs() + 0.6e6 <= fs / 2.0).collect();
        if channels.is_empty() {
            return None;
        }
        // the first pair of lengths that gives two samples per bit exactly, or else the nearest
        let input = |k: usize| fs * k as f64 / (SPB as f64 * 1e6);
        let miss = |k: usize| (input(k).round() / input(k) - 1.0).abs();
        const SIZES: [usize; 9] = [256, 250, 240, 200, 300, 320, 288, 270, 216];
        let nearest = || SIZES.into_iter().min_by(|&a, &b| miss(a).total_cmp(&miss(b))).unwrap();
        let k = SIZES.into_iter().find(|&k| miss(k) < 1e-7).unwrap_or_else(nearest);
        let n = input(k).round() as usize;
        let rate = fs * k as f64 / n as f64;
        // blocks should start on whole input samples where the lengths allow it
        let spare = (RINGING_S * rate).ceil() as usize;
        let gcd = |mut a: usize, mut b: usize| {
            while b != 0 {
                (a, b) = (b, a % b);
            }
            a
        };
        let unit = k / gcd(k, n);
        let good = if (k - spare) / unit > 0 { (k - spare) / unit * unit } else { k - spare };
        let good = if (k - good) % 2 == 1 && good > unit { good - unit } else { good };
        let mut planner = FftPlanner::<f32>::new();
        let (forward, inverse) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(k));
        // the filter's response at the bins kept: its taps wrapped around time zero make it real
        let taps = lowpass((RINGING_S * fs) as usize, HALF_WIDTH, fs);
        let mut h = vec![Complex32::default(); n];
        for (i, &t) in taps.iter().enumerate() {
            h[(i + n - taps.len() / 2) % n] = Complex32::new(t, 0.0);
        }
        forward.process(&mut h);
        let half = (k / 2) as i64;
        let response = (0..k as i64).map(|j| h[(if j < half { j } else { j - k as i64 }).rem_euclid(n as i64) as usize].re / n as f32).collect();
        let bins = channels.iter().map(|&c| ((channel_hz(c) - center_hz) / fs * n as f64).round() as i64).collect();
        let offset = iq.chunks(4096).map(|c| c.iter().sum::<Complex32>() / iq.len() as f32).sum();
        Some(Self { channels, n, k, good, bins, response, forward, inverse, offset, rate })
    }

    fn blocks(&self, samples: usize) -> usize {
        ((samples as f64 / self.n as f64 * self.k as f64) as usize).div_ceil(self.good)
    }

    /// Adds block `b` to each channel's samples.
    fn block(&self, iq: &[Complex32], b: usize, work: &mut [Vec<Complex32>; 3], out: &mut [Vec<Complex32>]) {
        let [x, y, scratch] = work;
        let lead = (self.k - self.good) / 2;
        let start = (((b * self.good) as f64 - lead as f64) * self.n as f64 / self.k as f64).round() as i64;
        x.clear();
        x.resize(self.n, Complex32::default());
        let (from, to) = (start.max(0), (start + self.n as i64).min(iq.len() as i64));
        if from < to {
            for (x, v) in x[(from - start) as usize..].iter_mut().zip(&iq[from as usize..to as usize]) {
                *x = v - self.offset;
            }
        }
        scratch.resize(self.forward.get_inplace_scratch_len().max(self.inverse.get_inplace_scratch_len()), Complex32::default());
        self.forward.process_with_scratch(x, scratch);
        y.resize(self.k, Complex32::default());
        // the spectrum once more after its end, so that a channel's bins are always in one piece
        x.extend_from_within(..self.k);
        let (n, half) = (self.n as i64, self.k / 2);
        for (&bin, o) in self.bins.iter().zip(out) {
            let from = (bin - half as i64).rem_euclid(n) as usize;
            let (below, above) = x[from..from + self.k].split_at(half);
            for ((v, x), h) in y.iter_mut().zip(above.iter().chain(below)).zip(&self.response) {
                *v = x * *h;
            }
            self.inverse.process_with_scratch(y, scratch);
            // the channel's carrier has turned this far by the start of the block
            let turn = Complex32::from_polar(1.0, (-std::f64::consts::TAU * ((bin * start).rem_euclid(n) as f64 / n as f64)) as f32);
            o.extend(y[lead..lead + self.good].iter().map(|v| v * turn));
        }
    }
}

// ---------- packets ----------

#[derive(Clone, Debug)]
struct Header {
    /// 18 bits as received, still whitened.
    bits: u32,
    /// How many of the 18 did not come three times alike.
    odd: u32,
}

#[derive(Clone, Debug)]
struct Packet {
    lap: u32,
    channel: u8,
    /// Start of the access code, seconds into the capture.
    at: f64,
    power: f32,
    snr_db: f32,
    /// None: the signal ended with the access code (an ID packet, sent to look for devices or to call one).
    header: Option<Header>,
    /// Time on air from the access code on, µs, and whether the end was missed: the capture was over first, or
    /// something else followed.
    air_us: f32,
    cut: bool,
}

/// Windows for the start of a burst, µs: signal after it and quiet before.
const AFTER: usize = 64;
const BEFORE: usize = 16;
/// The signal over the noise and over what was there before, at least.
const LOUDER: f32 = 2.2;
const RISE: f32 = 2.0;
/// Room kept around the part of the signal under search: before a burst, and for the longest packet (2.9 ms).
const HEAD: usize = 64;
const TAIL: usize = 3100;
const LONGEST: usize = 2900;
const SEGMENT: usize = 30_000;
/// How far the phase steps of a stretch of GFSK are from what its bits should give, radians: more is not Bluetooth.
/// A packet at 5 dB has 0.6, noise and Wi-Fi mostly more than 1.
const SPREAD: f32 = 0.9;
/// Frequency errors tried on top of the estimate, radians a sample: 15 and 30 kHz to either side.
const GUESSES: [f32; 5] = [0.0, 0.047, -0.047, 0.094, -0.094];
/// The least share of the access code's energy the known waveform has to explain. With this no access code was found
/// in 25 s of noise at 20 MS/s, or in 53 s of recordings of a busy band turned backwards or their spectrum mirrored.
const ALIKE: f32 = 0.5;
/// The most of the header's 18 bits that may come not three times alike. Chance gives 13 or 14.
const MAX_ODD: u32 = 6;

struct Receiver {
    codes: Codes,
    /// By modulation index and timing.
    shapes: [[Shape; 2]; 3],
}

impl Receiver {
    fn new() -> Self {
        let table = phase_table();
        Self { codes: Codes::new(), shapes: INDICES.map(|h| TIMINGS.map(|t| Shape::new(&table, h, t))) }
    }

    /// The packet that starts about `start` µs into a channel's samples, with its place in samples.
    fn packet(&self, y: &[Complex32], m: &[f32], start: usize, floor: f32) -> Option<(f64, Packet)> {
        // the sync word begins 4 bits into the packet, and some transmitters take a while to start
        const EARLY: usize = 6;
        const LATE: usize = 22;
        const BITS: usize = EARLY + LATE + 64;
        let first = start.checked_sub(EARLY)? * SPB;
        let len = (BITS + 1) * SPB;
        if first + len > y.len() {
            return None;
        }
        let (turn, spread) = carrier(&y[start * SPB..(start + AFTER + 8) * SPB]);
        if spread > SPREAD {
            return None;
        }
        // sync words within reach, at four timings and with a few guesses for what is left of the frequency's error
        let mut found: Vec<(u32, u32, usize)> = Vec::new();
        for guess in GUESSES {
            let x = turned(&y[first..first + len], turn + guess);
            for shape in &self.shapes[1] {
                for shift in 0..SPB {
                    let bits = viterbi(&x[shift..], shape, BITS, 1, None);
                    for at in 0..=BITS - 64 {
                        if let Some((lap, wrong)) = self.codes.nearest((bits >> at) as u64) {
                            found.push((wrong, lap, first + shift + at * SPB));
                        }
                    }
                }
            }
            if found.iter().any(|f| f.0 <= 1) {
                break;
            }
        }
        found.sort();
        found.dedup_by_key(|f| f.1);
        found.truncate(3);
        let fits = found.iter().filter_map(|&(_, lap, at)| Some((self.fit(y, at.checked_sub(4 * SPB)?, turn, access_code(lap))?, lap)));
        let (fit, lap) = fits.max_by(|a, b| a.0.alike.total_cmp(&b.0.alike)).filter(|f| f.0.alike >= ALIKE)?;
        let us = fit.at / SPB;
        let mean = |from: usize, len: usize| -> Option<f32> { m.get(from..from + len).map(|v| v.iter().sum::<f32>() / len as f32) };
        let power = mean(us, 72)?;
        let before = mean(us.checked_sub(BEFORE + 4)?, BEFORE)?.max(0.5 * floor);
        let signal = (power - before).max(0.0);
        let header = mean(us + 74, 50).is_some_and(|p| p - before > 0.3 * signal).then(|| self.header(y, &fit, access_code(lap))).flatten();
        // the end: 20 µs with little left
        let quiet = before + 0.25 * signal;
        let from = us + if header.is_some() { 118 } else { 66 };
        let end = (from..m.len().saturating_sub(20)).find(|&i| mean(i, 10).is_some_and(|p| p < quiet) && mean(i + 10, 10).is_some_and(|p| p < quiet));
        let packet = Packet {
            lap,
            channel: 0,
            at: 0.0,
            power,
            snr_db: 10.0 * ((power - floor).max(0.0) / floor).max(1e-3).log10(),
            header,
            air_us: (end.unwrap_or(m.len()) - us) as f32,
            cut: end.is_none_or(|e| e - us > LONGEST),
        };
        Some((fit.at as f64 - (TIMINGS[fit.t] * SPB as f32) as f64, packet))
    }

    /// The best place for an access code within a bit of `at`, and then the modulation index.
    fn fit(&self, y: &[Complex32], at: usize, turn: f32, code: u128) -> Option<Match> {
        let here = |at: usize, h: usize, t: usize| Some(Match { h, t, ..matched(y, at, turn, code, &self.shapes[h][t])? });
        let better = |a: Match, b: Match| if b.alike > a.alike { b } else { a };
        let places = (at.saturating_sub(SPB)..=at + SPB).flat_map(|at| (0..TIMINGS.len()).map(move |t| (at, t)));
        let place = places.filter_map(|(at, t)| here(at, 1, t)).reduce(better)?;
        let (at, t) = (place.at, place.t);
        [0, 2].into_iter().filter_map(|h| here(at, h, t)).chain([place]).reduce(better)
    }

    fn header(&self, y: &[Complex32], fit: &Match, code: u128) -> Option<Header> {
        let from = fit.at + 72 * SPB;
        let x = turned(y.get(from..from + 54 * SPB)?, fit.turn);
        let shape = &self.shapes[fit.h][fit.t];
        let known = Some(((code >> 71) as u8, fit.reference));
        let each = viterbi(&x, shape, 54, 1, known);
        let odd = (0..18).filter(|i| !matches!(each >> (3 * i) & 7, 0 | 7)).count() as u32;
        Some(Header { bits: viterbi(&x, shape, 18, 3, known) as u32, odd })
    }
}

/// An access code's waveform laid over the signal.
struct Match {
    /// The sample of its first bit, and which waveform fitted.
    at: usize,
    h: usize,
    t: usize,
    alike: f32,
    /// Frequency error, radians a sample.
    turn: f32,
    /// Phase at the end of the access code, for reading on.
    reference: Complex32,
}

/// The carrier's error in a stretch of unknown bits, radians a sample. A plain mean leans to the side of the bit that
/// is there more often, by as much as 40 kHz, so the bits are guessed first, and each phase step is compared with what
/// it should be: a bit between two others swings the frequency less than one among its like. Also how far the steps are
/// from that, which tells GFSK of this kind from the rest.
fn carrier(y: &[Complex32]) -> (f32, f32) {
    let steps: Vec<Complex32> = y.iter().zip(&y[SPB..]).map(|(a, b)| b * a.conj()).collect();
    let mean = steps.iter().sum::<Complex32>();
    let back = mean.conj() / mean.norm().max(1e-30);
    let angles: Vec<f32> = steps.iter().map(|z| (z * back).arg()).collect();
    // start halfway between the extremes
    let mut sorted = angles.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let (n, a, b) = (sorted.len(), sorted.len() / 20, sorted.len() / 7);
    let mut middle = 0.5 * (sorted[a..b].iter().sum::<f32>() + sorted[n - b..n - a].iter().sum::<f32>()) / (b - a) as f32;
    // the timing at which the steps are largest is where they span whole bits
    let swing = |phase: usize| angles[phase..].iter().step_by(SPB).map(|a| (a - middle).abs()).sum::<f32>();
    let phase = (0..SPB).max_by(|&a, &b| swing(a).total_cmp(&swing(b))).unwrap();
    let bits: Vec<f32> = angles[phase..].iter().step_by(SPB).copied().collect();
    const SWING: [f32; 3] = [0.42, 0.71, 1.0];
    let mut spread = 0.0;
    for _ in 0..3 {
        let up = |k: usize| bits[k] > middle;
        let (mut sum, mut squares) = (0f32, 0f32);
        for k in 1..bits.len() - 1 {
            let error = bits[k] - SWING[(up(k - 1) == up(k)) as usize + (up(k + 1) == up(k)) as usize] * if up(k) { 1.0 } else { -1.0 };
            sum += error;
            squares += error * error;
        }
        middle = sum / (bits.len() - 2) as f32;
        spread = (squares / (bits.len() - 2) as f32 - middle * middle).max(0.0).sqrt();
    }
    ((mean.arg() + middle) / SPB as f32, spread)
}

fn turned(y: &[Complex32], turn: f32) -> Vec<Complex32> {
    y.iter().enumerate().map(|(i, v)| v * Complex32::from_polar(1.0, -turn * i as f32)).collect()
}

/// How well 72 known bits fit the signal from sample `at` on. The frequency error left over is taken from how the
/// phase moves between eight parts of the code.
fn matched(y: &[Complex32], at: usize, turn: f32, code: u128, shape: &Shape) -> Option<Match> {
    const PART: usize = 9;
    let x = y.get(at..at + 72 * SPB)?;
    let bit = |k: usize| (code >> k & 1) as usize;
    let mut parts = [Complex32::default(); 72 / PART];
    let mut phase = Complex32::new(1.0, 0.0);
    let (step, mut spin) = (Complex32::from_polar(1.0, -turn), Complex32::new(1.0, 0.0));
    let mut energy = 0.0;
    for k in 0..72 {
        // the preamble and the trailer alternate, and what surrounds them is taken to go on so
        let abc = (if k == 0 { 1 - bit(0) } else { bit(k - 1) }) << 2 | bit(k) << 1 | if k == 71 { 1 - bit(71) } else { bit(k + 1) };
        let mut sum = Complex32::default();
        for (v, w) in x[k * SPB..(k + 1) * SPB].iter().zip(&shape.w) {
            sum += v * spin * Complex32::new(w[0][abc], -w[1][abc]);
            energy += v.norm_sqr();
            spin *= step;
        }
        parts[k / PART] += sum * phase.conj();
        phase *= shape.end[abc];
    }
    let drift = parts.windows(2).map(|p| p[1] * p[0].conj()).sum::<Complex32>().arg();
    let whole: Complex32 = parts.iter().enumerate().map(|(i, p)| p * Complex32::from_polar(1.0, -drift * i as f32)).sum();
    let alike = whole.norm_sqr() / (energy * (72 * SPB) as f32).max(1e-30);
    // the reference: the last parts, brought to the end of the code
    let extra = drift / (PART * SPB) as f32;
    let last = parts.len() - 1;
    let tail = parts[last] * Complex32::from_polar(1.0, drift / 2.0) + parts[last - 1] * Complex32::from_polar(0.3, 1.5 * drift);
    Some(Match { at, h: 0, t: 0, alike, turn: turn + extra, reference: tail * phase * spin.conj() })
}

/// Every packet of Bluetooth Classic in the capture, by time.
fn packets(iq: &[Complex32], fs: f64, center_hz: f64) -> Vec<Packet> {
    let Some(bank) = Bank::new(iq, fs, center_hz) else { return Vec::new() };
    let receiver = Receiver::new();
    let mut out: Vec<Packet> = Vec::new();
    // quiet before the capture, so that a packet at its start has something to rise from
    let mut y: Vec<Vec<Complex32>> = bank.channels.iter().map(|_| vec![Complex32::default(); HEAD * SPB]).collect();
    let mut dropped = -((HEAD * SPB) as f64);
    let mut work = [Vec::new(), Vec::new(), Vec::new()];
    let blocks = bank.blocks(iq.len());
    for b in 0..blocks {
        bank.block(iq, b, &mut work, &mut y);
        let last = b + 1 == blocks;
        if last {
            // the last block reaches past the end; silence there would look like the end of a packet
            let left = (iq.len() as f64 / fs * bank.rate - dropped) as usize;
            y.iter_mut().for_each(|v| v.truncate(left));
        }
        let us = y[0].len() / SPB;
        if !last && us < HEAD + SEGMENT + TAIL {
            continue;
        }
        let end = if last { us } else { us - TAIL };
        for (at, mut p, c) in search(&receiver, &bank.channels, &y, end) {
            (p.channel, p.at) = (bank.channels[c], (dropped + at) / bank.rate);
            out.push(p);
        }
        let drop = end.saturating_sub(HEAD) * SPB;
        for v in &mut y {
            v.drain(..drop);
        }
        dropped += drop as f64;
    }
    out.sort_by(|a, b| a.at.total_cmp(&b.at));
    // a strong packet is heard on the channels next to its own too
    let mut kept: Vec<Packet> = Vec::new();
    for p in out {
        match kept.iter_mut().rev().take_while(|q| p.at - q.at < 20e-6).find(|q| q.lap == p.lap) {
            Some(q) if q.power < p.power => *q = p,
            Some(_) => {}
            None => kept.push(p),
        }
    }
    kept
}

/// Where within 32 µs of `about` the power steps up: the likeliest place for a change between the two levels around.
fn edge(m: &[f32], about: usize) -> usize {
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let quiet = mean(&m[about.saturating_sub(48)..about - 16]).max(1e-20);
    let loud = mean(&m[(about + 16).min(m.len() - 1)..(about + 64).min(m.len())]);
    let level = (loud - quiet) / (loud / quiet).ln().max(1e-3);
    let mut sum = 0.0;
    let mut best = (0.0, about - 32);
    for (i, v) in m[about - 32..(about + 32).min(m.len())].iter().enumerate() {
        sum += v - level;
        if sum < best.0 {
            best = (sum, about - 32 + i + 1);
        }
    }
    best.1
}

/// Packets that start in the first `end` µs of the channels' samples: where, what, and the channel's place.
fn search(receiver: &Receiver, channels: &[u8], y: &[Vec<Complex32>], end: usize) -> Vec<(f64, Packet, usize)> {
    // power of each microsecond, and its running sum
    let m: Vec<Vec<f32>> = y.iter().map(|y| y.chunks_exact(SPB).map(|v| v.iter().map(|v| v.norm_sqr()).sum::<f32>()).collect()).collect();
    let running = |m: &Vec<f32>| {
        let mut sum = 0f64;
        std::iter::once(0.0)
            .chain(m.iter().map(|&v| {
                sum += v as f64;
                sum
            }))
            .collect()
    };
    let sums: Vec<Vec<f64>> = m.iter().map(running).collect();
    let mean = |c: usize, from: usize, len: usize| ((sums[c][from + len] - sums[c][from]) / len as f64) as f32;
    let end = end.min(m[0].len().saturating_sub(AFTER + 8));
    if end <= HEAD {
        return Vec::new();
    }
    let low = |mut v: Vec<f32>, share: usize| -> f32 {
        let k = v.len() / share;
        *v.select_nth_unstable_by(k, f32::total_cmp).1
    };
    let floors: Vec<f32> = (0..y.len()).map(|c| low((HEAD..end).step_by(32).map(|i| mean(c, i, AFTER)).collect(), 5).max(1e-20)).collect();
    // what all channels get louder with at once is something wider than Bluetooth
    const EVERY: usize = 8;
    let level = |c: usize, i: usize| mean(c, i, AFTER) / floors[c];
    let common: Vec<Vec<f32>> = if y.len() >= 7 {
        vec![(HEAD..end).step_by(EVERY).map(|i| low((0..y.len()).map(|c| level(c, i)).collect(), 2)).collect()]
    } else {
        // too few channels for a median: the quietest of those out of reach of this one's signal
        let far = |c: usize, i: usize| (0..y.len()).filter(|&o| channels[o].abs_diff(channels[c]) >= 2).map(|o| level(o, i)).fold(f32::MAX, f32::min);
        (0..y.len()).map(|c| (HEAD..end).step_by(EVERY).map(|i| Some(far(c, i)).filter(|&v| v < f32::MAX).unwrap_or(0.0)).collect()).collect()
    };
    let mut out = Vec::new();
    for c in 0..y.len() {
        let common = &common[c.min(common.len() - 1)];
        let mut best: Option<(usize, f32)> = None;
        for i in HEAD..=end {
            let mut rise = 0.0;
            if i < end {
                let (after, before) = (mean(c, i, AFTER), mean(c, i - BEFORE - 2, BEFORE));
                if after > LOUDER * floors[c] && after > RISE * before && after > LOUDER * floors[c] * common[(i - HEAD) / EVERY] {
                    rise = after / before.max(0.25 * floors[c]);
                }
            }
            if rise > best.map_or(0.0, |b| b.1) {
                best = Some((i, rise));
            }
            // a start is the steepest place for 32 µs around
            if let Some((at, _)) = best.filter(|b| i > b.0 + 32 || i == end) {
                best = None;
                if let Some((at, p)) = receiver.packet(&y[c], &m[c], edge(&m[c], at), floors[c]) {
                    out.push((at, p, c));
                }
            }
        }
    }
    out
}

// ---------- piconets ----------

/// Length of a slot, seconds. The bits of the clock used here go up by one every slot.
const SLOT: f64 = 625e-6;
/// Shortest and longest time on air of a packet by its type code, µs (table 6.2 and the payload sizes in 6.5): 126
/// for the access code and the header, then the payload with its own header and its check, with 5 + 11 + 2 more for
/// the guard, the sync and the trailer of the faster modulations. The widest limits of those that share a code.
const ON_AIR: [(f32, f32); 16] = [
    (126.0, 126.0),  // NULL
    (126.0, 126.0),  // POLL
    (366.0, 366.0),  // FHS
    (171.0, 366.0),  // DM1
    (150.0, 376.0),  // DH1, 2-DH1
    (366.0, 366.0),  // HV1
    (156.0, 392.0),  // HV2, 2-EV3
    (150.0, 390.0),  // HV3, EV3, 3-EV3
    (155.0, 376.0),  // DV, 3-DH1
    (142.0, 366.0),  // AUX1
    (160.0, 1628.0), // DM3, 2-DH3
    (155.0, 1627.0), // DH3, 3-DH3
    (156.0, 1592.0), // EV4, 2-EV5
    (150.0, 1590.0), // EV5, 3-EV5
    (160.0, 2876.0), // DM5, 2-DH5
    (155.0, 2877.0), // DH5, 3-DH5
];
/// How far off a measured length can be, µs.
const LENGTH_ERROR: f32 = 15.0;

/// A header with the whitening off.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Read {
    slot: i64,
    /// Sent by a device other than the one in charge.
    reply: bool,
    /// Which of up to seven devices the packet is to or from; 0 is for all.
    device: u8,
    kind: u8,
    air_us: f32,
    cut: bool,
}

impl Read {
    fn new(p: &Packet, header: &Header, slot: i64, clock: u8) -> Self {
        let now = (clock as i64 + slot).rem_euclid(64) as u8;
        let data = header.bits ^ whitening(now);
        Self { slot, reply: now & 1 == 1, device: (data & 7) as u8, kind: (data >> 3 & 15) as u8, air_us: p.air_us, cut: p.cut }
    }

    /// Nothing against it: the length suits the type, and a reply says which device it is from.
    fn makes_sense(&self) -> bool {
        let (short, long) = ON_AIR[self.kind as usize];
        (self.cut || (short - LENGTH_ERROR..=long + LENGTH_ERROR).contains(&self.air_us)) && !(self.reply && self.device == 0)
    }
}

/// Slot numbers of packets, None for those off the grid most of them keep. A transmitter's clock is within 20 ppm,
/// ours as well.
fn slots(at: &[f64]) -> Vec<Option<i64>> {
    let from = |origin: f64, t: f64| {
        let n = ((t - origin) / SLOT).round();
        ((t - origin - n * SLOT).abs() < 15e-6 + 50e-6 * (t - origin).abs()).then_some(n as i64)
    };
    let Some(&origin) = at.iter().max_by_key(|&&o| at.iter().filter(|&&t| from(o, t).is_some()).count()) else { return Vec::new() };
    at.iter().map(|&t| from(origin, t)).collect()
}

/// The UAP and the headers of a piconet's packets, read; None when they do not settle it.
fn settle(packets: &[&Packet]) -> Option<(u8, Vec<Read>)> {
    let with: Vec<(&Packet, &Header)> = packets.iter().filter_map(|p| p.header.as_ref().filter(|h| h.odd <= MAX_ODD).map(|h| (*p, h))).collect();
    let places = slots(&with.iter().map(|(p, _)| p.at).collect::<Vec<_>>());
    let with: Vec<(i64, &Packet, &Header)> = with.into_iter().zip(places).filter_map(|((p, h), s)| s.map(|s| (s, p, h))).collect();
    // for each clock at slot 0, how many headers name each UAP
    let uap = |clock: u8, slot: i64, h: &Header| uap_of(h.bits ^ whitening((clock as i64 + slot).rem_euclid(64) as u8));
    let mut votes = vec![[0u32; 256]; 64];
    for (clock, v) in votes.iter_mut().enumerate() {
        for &(slot, _, h) in &with {
            v[uap(clock as u8, slot, h) as usize] += 1;
        }
    }
    // Three headers or more, most of those there are, and more than chance would bring together: a header read wrong
    // names one UAP of 256 at each of 64 clocks. A clock that is wrong agrees with some of the headers at most, unless
    // it is wrong by the same bits in all of their slots, and then with all
    let n = votes.iter().flatten().copied().max().unwrap_or(0);
    let all = with.len() as u32;
    let chance: f64 = (0..n).map(|i| ((all - i) as f64 / (i + 1) as f64 / 256.0).ln()).sum::<f64>() + 16384f64.ln();
    if n < 3 || n * 5 < all * 3 || chance > 2e-3f64.ln() {
        return None;
    }
    // Clocks half a turn apart always tie, and more do when the packets keep to a rhythm, as a call's do. Each gives
    // other types, and the lengths decide. When they suit more than one, it stays open
    let mut tied: Vec<(usize, u8, Vec<Read>)> = Vec::new();
    for clock in 0..64u8 {
        for name in (0..=255u8).filter(|&u| votes[clock as usize][u as usize] == n) {
            let read: Vec<Read> = with.iter().filter(|(s, _, h)| uap(clock, *s, h) == name).map(|(s, p, h)| Read::new(p, h, *s, clock)).collect();
            tied.push((read.iter().filter(|r| !r.makes_sense()).count(), name, read));
        }
    }
    tied.sort_by_key(|t| t.0);
    let (few, name, read) = tied.swap_remove(0);
    let many = tied.iter().map(|t| t.0).min()?;
    (many >= few + 2 && few * 5 <= n as usize).then_some((name, read))
}

/// What a connection carries, from the types of its packets.
fn kind(read: &[Read]) -> Option<&'static str> {
    // packets of the synchronous links, which carry voice in both directions
    let voice: Vec<i64> = read.iter().filter(|r| matches!(r.kind, 5 | 6 | 7 | 12 | 13)).map(|r| r.slot).collect();
    if voice.len() >= 3 {
        // two slots side by side, one for each direction, every 6 slots (or 12) or every 8 (or 4)
        let keep = |every: i64, first: i64| voice.iter().filter(|s| (*s - first).rem_euclid(every) < 2).count();
        let steady = [6, 8].into_iter().any(|every| (0..every).any(|first| keep(every, first) * 5 >= voice.len() * 3));
        return steady.then_some("call");
    }
    let long = read.iter().filter(|r| matches!(r.kind, 10 | 11 | 14 | 15)).count();
    let empty = read.iter().filter(|r| r.kind <= 1).count();
    if long > 0 {
        // one alone could be anything
        (long >= 2).then_some("stream")
    } else if empty < read.len() {
        Some("data")
    } else {
        (empty >= 6).then_some("idle")
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Piconet {
    /// Lower address part of the device in charge of the connection.
    pub lap: u32,
    /// The next eight bits of its address, when enough headers settle them.
    pub uap: Option<u8>,
    pub packets: u32,
    /// Bluetooth channels (0–78, 2402 + n MHz) it was heard on.
    pub channels: Vec<u8>,
    /// "call", "stream", "data" or "idle"
    pub kind: Option<&'static str>,
    pub first_s: f64,
    pub last_s: f64,
    /// Its strongest packet's, over the quietest fifth of the time on that channel.
    pub snr_db: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub piconets: Vec<Piconet>,
    /// Packets of these piconets together.
    pub packets: u32,
    /// A device nearby was looking for others.
    pub inquiry: bool,
    /// How many different channels carried any of this.
    pub channels_heard: u8,
    pub seconds: f64,
}

/// Bluetooth Classic on every channel inside a capture, most packets first; None when nothing was heard.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let all = packets(iq, fs, center_hz);
    let mut laps: Vec<u32> = all.iter().map(|p| p.lap).collect();
    laps.sort_unstable();
    laps.dedup();
    let inquiry = laps.iter().any(|l| INQUIRY.contains(l));
    let mut heard: Vec<u8> = all.iter().filter(|p| INQUIRY.contains(&p.lap)).map(|p| p.channel).collect();
    let mut piconets: Vec<Piconet> = Vec::new();
    for lap in laps.into_iter().filter(|l| !INQUIRY.contains(l)) {
        let own: Vec<&Packet> = all.iter().filter(|p| p.lap == lap).collect();
        // Access codes alone are a device being called, perhaps one that is not here. One packet by itself has to
        // have a cleaner header: chance finds a sync word now and then
        let limit = if own.len() == 1 { MAX_ODD - 2 } else { MAX_ODD };
        if !own.iter().any(|p| p.header.as_ref().is_some_and(|h| h.odd <= limit)) {
            continue;
        }
        let settled = settle(&own);
        let mut channels: Vec<u8> = own.iter().map(|p| p.channel).collect();
        channels.sort_unstable();
        channels.dedup();
        heard.extend(&channels);
        piconets.push(Piconet {
            lap,
            uap: settled.as_ref().map(|s| s.0),
            packets: own.len() as u32,
            channels,
            kind: settled.as_ref().and_then(|s| kind(&s.1)),
            first_s: own[0].at,
            last_s: own[own.len() - 1].at,
            snr_db: own.iter().map(|p| p.snr_db).fold(f32::MIN, f32::max),
        });
    }
    if piconets.is_empty() && !inquiry {
        return None;
    }
    piconets.sort_by(|a, b| b.packets.cmp(&a.packets).then(a.first_s.total_cmp(&b.first_s)));
    heard.sort_unstable();
    heard.dedup();
    let packets = piconets.iter().map(|p| p.packets).sum();
    Some(Report { piconets, packets, inquiry, channels_heard: heard.len() as u8, seconds: iq.len() as f64 / fs })
}

// ---------- a synthetic transmitter ----------

/// What follows a header: nothing, bits in the same modulation, or symbols of the 2 Mb/s one.
#[derive(Clone, Copy, Debug)]
pub enum Payload {
    None,
    Bits(usize),
    Symbols(usize),
}

/// One packet to send.
#[derive(Clone, Copy, Debug)]
pub struct Outgoing {
    pub channel: u8,
    pub lap: u32,
    pub uap: u8,
    /// Bits 1–6 of the clock.
    pub clock: u8,
    /// Device, type and flags, as in the header; None for an access code alone.
    pub header: Option<(u8, u8)>,
    pub payload: Payload,
    /// Modulation index and the transmitter's clock error.
    pub index: f32,
    pub ppm: f64,
    pub amp: f32,
}

fn noise_bits(seed: u64) -> impl FnMut() -> u64 {
    let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s >> 24
    }
}

/// Bits as GFSK with a Gaussian of BT 0.5: the phase at any time.
pub(crate) struct Gfsk {
    bits: Vec<u8>,
    index: f32,
    table: [[f32; FINE + 1]; 8],
    /// Phase at the start of each bit.
    starts: Vec<f32>,
}

impl Gfsk {
    pub(crate) fn new(bits: Vec<u8>, index: f32) -> Self {
        let mut wave = Self { starts: vec![0.0], bits, index, table: phase_table() };
        for k in 0..wave.bits.len() {
            wave.starts.push(wave.starts[k] + wave.table[wave.around(k)][FINE]);
        }
        wave
    }

    fn around(&self, k: usize) -> usize {
        let before = if k == 0 { 1 - self.bits[0] } else { self.bits[k - 1] };
        (before << 2 | self.bits[k] << 1 | self.bits[(k + 1).min(self.bits.len() - 1)]) as usize
    }

    /// `at` in bits from the start; None after the end.
    pub(crate) fn at(&self, at: f64) -> Option<Complex32> {
        let k = at as usize;
        if k >= self.bits.len() {
            return None;
        }
        let fine = (at - k as f64) as f32 * FINE as f32;
        let row = &self.table[self.around(k)];
        let j = (fine as usize).min(FINE - 1);
        Some(Complex32::from_polar(1.0, std::f32::consts::PI * self.index * (self.starts[k] + row[j] + (row[j + 1] - row[j]) * (fine - j as f32))))
    }
}

/// Adds a packet to `x`, its access code starting `start_s` into it.
pub fn add_packet(x: &mut [Complex32], fs: f64, center_hz: f64, start_s: f64, p: &Outgoing) {
    let offset = channel_hz(p.channel) * (1.0 + p.ppm * 1e-6) - center_hz;
    if offset.abs() + 0.8e6 > fs / 2.0 {
        return;
    }
    let mut random = noise_bits((start_s * 1e7) as u64 ^ (p.lap as u64) << 20 ^ (p.clock as u64) << 50);
    let code = access_code(p.lap);
    // without a header the trailer is not sent either
    let mut bits: Vec<u8> = (0..if p.header.is_some() { 72 } else { 68 }).map(|i| (code >> i & 1) as u8).collect();
    if let Some((device, kind)) = p.header {
        let flags = 0b001 | (random() & 0b110) as u16;
        let h = header_bits(device as u16 | (kind as u16) << 3 | flags << 7, p.uap) ^ whitening(p.clock);
        bits.extend((0..18).flat_map(|i| [(h >> i & 1) as u8; 3]));
        if let Payload::Bits(n) = p.payload {
            bits.extend((0..n).map(|_| (random() & 1) as u8));
        }
    }
    // steps of π/4-DQPSK, after a guard of 5 µs
    let symbols: Vec<Complex32> = match p.payload {
        Payload::Symbols(n) if p.header.is_some() => {
            let mut phase = 0f32;
            (0..n)
                .map(|_| {
                    phase += std::f32::consts::FRAC_PI_4 * (2 * (random() & 3) + 1) as f32;
                    Complex32::from_polar(1.0, phase)
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let n = bits.len();
    let front = Gfsk::new(bits, p.index);
    // root raised cosine, roll-off 0.4
    let pulse = |t: f32| -> f32 {
        const R: f32 = 0.4;
        let pi = std::f32::consts::PI;
        let d = 1.0 - (4.0 * R * t).powi(2);
        if t.abs() < 1e-3 {
            1.0 - R + 4.0 * R / pi
        } else if d.abs() < 1e-3 {
            R / 2f32.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * R)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * R)).cos())
        } else {
            ((pi * t * (1.0 - R)).sin() + 4.0 * R * t * (pi * t * (1.0 + R)).cos()) / (pi * t * d)
        }
    };
    let rate = 1e6 * (1.0 + p.ppm * 1e-6);
    let length = if symbols.is_empty() { n as f64 } else { (n + 5 + symbols.len() + 3) as f64 };
    let first = (start_s * fs).ceil().max(0.0) as usize;
    let last = (((start_s + length / rate) * fs).max(0.0) as usize).min(x.len());
    for (i, v) in x.iter_mut().enumerate().take(last).skip(first) {
        let t = i as f64 / fs - start_s;
        let w = front.at(t * rate).unwrap_or_else(|| {
            let s = (t * rate) as f32 - (n + 5) as f32;
            let k = s.floor() as i64;
            (k - 3..=k + 4).filter_map(|m| symbols.get(usize::try_from(m).ok()?).map(|v| v * pulse(s - m as f32))).sum()
        });
        *v += w * Complex32::from_polar(p.amp, (std::f64::consts::TAU * (offset * t).fract()) as f32);
    }
}

/// Where a made-up connection is in a given slot. The real order depends on the address and the clock.
fn hop(lap: u32, slot: i64) -> u8 {
    let mut r = noise_bits((lap as u64) << 32 | slot as u64);
    r();
    (r() % CHANNELS as u64) as u8
}

/// The addresses of the demo's two connections, made up.
const DEMO_CALL: (u32, u8) = (0x5A_17E3, 0xC4);
const DEMO_STREAM: (u32, u8) = (0x2C_90B4, 0x1B);

/// Adds a made-up headset call and a music stream to a capture, `t0` seconds into the demo.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    // slot in the period, device's turn, type, payload, slots taken
    type Plan = [(i64, u8, Payload)];
    const EMPTY: Payload = Payload::None;
    const CALL: &Plan = &[(0, 6, Payload::Symbols(261)), (1, 6, Payload::Symbols(261)), (4, 1, EMPTY), (5, 0, EMPTY)];
    const STREAM: &Plan = &[
        (0, 14, Payload::Symbols(2745)),
        (5, 0, EMPTY),
        (6, 14, Payload::Symbols(2400)),
        (11, 0, EMPTY),
        (16, 1, EMPTY),
        (17, 0, EMPTY),
    ];
    let end = t0 + x.len() as f64 / fs;
    let connections = [(DEMO_CALL, CALL, 12, 217e-6, [0.1, 0.05]), (DEMO_STREAM, STREAM, 24, 480e-6, [0.07, 0.04])];
    for ((lap, uap), plan, period, phase, amps) in connections {
        let from = ((t0 - phase) / SLOT).floor() as i64 - 6;
        for slot in from.max(0)..=((end - phase) / SLOT) as i64 {
            let Some(&(_, kind, payload)) = plan.iter().find(|p| p.0 == slot % period) else { continue };
            let reply = (slot % 2) as usize;
            let (channel, clock, header) = (hop(lap, slot), (slot % 64) as u8, Some((1, kind)));
            let p = Outgoing { channel, lap, uap, clock, header, payload, index: 0.32, ppm: [6.0, -9.0][reply], amp: amps[reply] };
            add_packet(x, fs, center_hz, slot as f64 * SLOT + phase - t0, &p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(n: usize, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut r = noise_bits(seed);
        let mut uniform = move || (r() as f64 + 0.5) / (1u64 << 40) as f64;
        (0..n).map(|_| Complex32::from_polar((-2.0 * uniform().ln()).sqrt() as f32 * sigma, (std::f64::consts::TAU * uniform()) as f32)).collect()
    }

    /// Amplitude for an SNR in the 1 MHz of a channel, over noise of `sigma` in each of I and Q.
    fn amp(snr_db: f32, sigma: f32, fs: f64) -> f32 {
        (2.0 * sigma * sigma * (1e6 / fs) as f32).sqrt() * 10f32.powf(snr_db / 20.0)
    }

    const LAP: u32 = 0x12_3456;
    const UAP: u8 = 0x47;

    fn sent(channel: u8, slot: i64, kind: u8, payload: Payload) -> Outgoing {
        Outgoing { channel, lap: LAP, uap: UAP, clock: (slot % 64) as u8, header: Some((1, kind)), payload, index: 0.32, ppm: 0.0, amp: 0.1 }
    }

    #[test]
    fn sync_words() {
        // the general inquiry code, first bit on air on the left
        assert_eq!(sync_word(0x9E_8B33).reverse_bits(), 0x475C_58CC_7334_5E72);
        // the overlay is a register's output, 1 + D + D^3 + D^4 + D^6 from 100000, with a zero at the end
        let p: Vec<u64> = (0..64).rev().map(|i| OVERLAY >> i & 1).collect();
        assert_eq!(p[..6], [1, 0, 0, 0, 0, 0]);
        assert!((6..63).all(|n| p[n] == p[n - 1] ^ p[n - 3] ^ p[n - 4] ^ p[n - 6]) && p[63] == 0);
        // the generator is D + 1 times 157464165547 (octal)
        assert_eq!(0o157_464_165_547 ^ 0o157_464_165_547 << 1, GENERATOR);
        // the code's distance of 14, for all changes of one or two bits of the LAP
        let codes = Codes::new();
        assert!(codes.bits.iter().chain(codes.pairs[0].0.iter().map(|p| &p.0)).all(|c| c.count_ones() >= 14));
        // six wrong bits, two of them in the LAP
        let mut r = noise_bits(4);
        for _ in 0..20_000 {
            let lap = r() as u32 & 0xFF_FFFF;
            let mut wrong = 0u64;
            while wrong.count_ones() < 6 {
                let bit = 1u64 << (r() % 64);
                if (bit >> 34 & 0xFF_FFFF != 0) == (wrong.count_ones() < 2) {
                    wrong |= bit;
                }
            }
            assert_eq!(codes.nearest(sync_word(lap) ^ wrong), Some((lap, 6)));
        }
    }

    #[test]
    fn headers_and_whitening() {
        // libbtbb's table: the sequence of 127 bits, and where in it each clock starts
        const TABLE: &str = concat!(
            "111000111011000101001011111010101000010110111100111001010110",
            "011000001101101011101000110010001000000100100110100111101110",
            "0001111"
        );
        let sequence: Vec<u8> = TABLE.bytes().map(|b| b - b'0').collect();
        assert_eq!(sequence.len(), 127);
        for (clock, start) in [99, 85, 17, 50, 102, 58, 108, 45, 92, 62, 32, 118, 88, 11, 80, 2, 37, 69, 55, 8].into_iter().enumerate() {
            let want = (0..18).fold(0, |v, i| v | (sequence[(start + i) % 127] as u32) << i);
            assert_eq!(whitening(clock as u8), want, "clock {clock}");
        }
        for (data, uap) in [(0x123, 0x47), (0x3FF, 0x00), (0, 0xA5)] {
            let h = header_bits(data, uap);
            assert_eq!(uap_of(h), uap);
            // the register, fed with the header and its check, ends at zero (figure 5.8 of version 1.1)
            assert_eq!((0..18).fold(uap, |s, i| hec_step(s, (h >> i & 1) as u8)), 0);
        }
        // clocks that differ in the same bits whiten with the same difference, which is why some always tie
        assert!((0..64).all(|c| (0..64).all(|d| whitening(c) ^ whitening(c ^ d) == whitening(0) ^ whitening(d))));
    }

    /// 80 packets at an SNR, with the ends of the modulation index's range and crystals up to 40 ppm apart: how many
    /// were found, how many headers were right, and what else was found.
    fn heard(fs: f64, snr_db: f32, seed: u64) -> (usize, usize, usize) {
        let mut x = noise((0.26 * fs) as usize, 0.1, seed);
        let centre = 2441.1e6;
        for i in 0..80i64 {
            let (index, ppm) = ([0.28, 0.315, 0.35][i as usize % 3], [20.0, -20.0, 0.0, 40.0][i as usize % 4]);
            let plain = sent(38 + (i % 3) as u8, 5 * i, 4, Payload::Bits(200));
            let p = Outgoing { index, ppm, amp: amp(snr_db, 0.1, fs), ..plain };
            add_packet(&mut x, fs, centre, 1.0003e-3 + i as f64 * 5.0 * SLOT, &p);
        }
        let all = packets(&x, fs, centre);
        let own = all.iter().filter(|p| p.lap == LAP);
        let right = |p: &&Packet| {
            let clock = (((p.at - 1.0003e-3) / SLOT).round() as i64).rem_euclid(64) as u8;
            p.header.as_ref().is_some_and(|h| uap_of(h.bits ^ whitening(clock)) == UAP && Read::new(p, h, 0, clock).kind == 4)
        };
        (own.clone().count(), own.filter(right).count(), all.iter().filter(|p| p.lap != LAP).count())
    }

    #[test]
    fn weak_packets_at_awkward_rates() {
        for (fs, seed) in [(20e6, 5), (10e6, 6), (4.56e6, 7), (4.1e6, 8)] {
            let (strong, weak) = (heard(fs, 15.0, seed), heard(fs, 6.0, seed));
            // at 40 ppm and an index of 0.35 together the carrier's estimate is now and then too far off
            assert!(strong.0 >= 79 && strong.1 == strong.0 && strong.2 == 0, "{fs}: {strong:?}");
            assert!(weak.0 >= 50 && weak.1 + 3 >= weak.0 && weak.2 == 0, "{fs}: {weak:?}");
        }
    }

    #[test]
    #[ignore = "a table of how many packets are heard at which SNR, for reading"]
    fn sensitivity() {
        for fs in [20e6, 4.56e6] {
            for snr in 2..=12 {
                let all = (0..6).map(|seed| heard(fs, snr as f32, 5 + seed)).fold((0, 0, 0), |a, b| (a.0 + b.0, a.1 + b.1, a.2 + b.2));
                println!("{:5.2} MS/s, {snr:2} dB: found, headers right, others: {all:?} of 480", fs / 1e6);
            }
        }
    }

    #[test]
    fn the_demo_at_every_rate_the_app_uses() {
        let captures = [(20e6, 2437e6, 0.25), (20e6, 2412e6, 0.25), (10e6, 2450e6, 0.5), (4.56e6, 2423.917e6, 1.5), (2.28e6, 2460.2e6, 3.0)];
        for (fs, centre, seconds) in captures {
            for t0 in [0.0, 7.37] {
                let mut x = noise((seconds * fs) as usize, 0.02, 1);
                add_demo(&mut x, fs, centre, t0);
                let r = report(&x, fs, centre).expect("connections");
                let mut got: Vec<_> = r.piconets.iter().map(|p| (p.lap, p.uap, p.kind)).collect();
                got.sort();
                let want = [(DEMO_STREAM, "stream"), (DEMO_CALL, "call")].map(|((lap, uap), kind)| (lap, Some(uap), Some(kind)));
                assert_eq!(got, want, "{fs} {centre} {t0}: {r:?}");
                assert!(!r.inquiry && r.packets == r.piconets.iter().map(|p| p.packets).sum::<u32>());
            }
        }
    }

    #[test]
    fn a_piece_of_a_recording_that_cuts_packets() {
        let (fs, centre) = (20e6, 2437e6);
        let mut x = noise((0.25 * fs) as usize, 0.02, 3);
        // five slots each, hardly ever whole in what follows
        for i in 0..40i64 {
            add_packet(&mut x, fs, centre, i as f64 * 6.0 * SLOT, &sent(30 + (i % 10) as u8, 6 * i, 15, Payload::Bits(2700)));
        }
        for (from, to) in [(0, 1), (0, 900), (0, 40_000), (30_000, 90_000), (1_000_001, 1_300_007)] {
            for p in report(&x[from..to], fs, centre).iter().flat_map(|r| &r.piconets) {
                assert!(p.lap == LAP && matches!((p.uap, p.kind), (None, None) | (Some(UAP), None | Some("stream"))), "{p:?}");
            }
        }
        assert!(report(&[], fs, centre).is_none());
        assert!(report(&x, fs, 2300e6).is_none());
    }

    /// Packets as the receiver would hand them over, without the signal.
    fn series(plan: &[(i64, u8, f32)], clock: u8) -> Vec<Packet> {
        plan.iter()
            .map(|&(slot, kind, air_us)| {
                let bits = header_bits(1 | (kind as u16) << 3 | 1 << 7, UAP) ^ whitening(((clock as i64 + slot) % 64) as u8);
                let header = Some(Header { bits, odd: 0 });
                Packet { lap: LAP, channel: 0, at: slot as f64 * SLOT * 1.00004, power: 1.0, snr_db: 20.0, header, air_us, cut: false }
            })
            .collect()
    }

    fn told(plan: &[(i64, u8, f32)], clock: u8) -> (Option<u8>, Option<&'static str>) {
        let all = series(plan, clock);
        let read = settle(&all.iter().collect::<Vec<_>>());
        (read.as_ref().map(|r| r.0), read.as_ref().and_then(|r| kind(&r.1)))
    }

    #[test]
    fn what_a_connection_carries() {
        let poll = |slots: &[i64]| slots.iter().map(|&s| (s, 1 - (s % 2) as u8, 126.0)).collect::<Vec<_>>();
        let idle = poll(&[0, 1, 38, 39, 82, 83, 150, 151]);
        assert_eq!(told(&idle, 6), (Some(UAP), Some("idle")));
        assert_eq!(told(&[&idle[..], &[(9, 3, 200.0), (99, 4, 250.0)]].concat(), 6), (Some(UAP), Some("data")));
        assert_eq!(told(&[&idle[..], &[(10, 14, 2700.0), (90, 14, 2500.0)]].concat(), 6), (Some(UAP), Some("stream")));
        // voice every 12 slots, both ways; the same packets all over the place are not a call
        let voice: Vec<_> = [0, 12, 25, 48, 61, 84, 85, 132].iter().map(|&s| (s, 6, 387.0)).collect();
        assert_eq!(told(&[&voice[..], &idle[2..5]].concat(), 40), (Some(UAP), Some("call")));
        let odd: Vec<_> = [0, 14, 27, 40, 65, 82, 84, 117].iter().map(|&s| (s, 6, 387.0)).collect();
        assert_eq!(told(&[&odd[..], &idle[2..5]].concat(), 40), (Some(UAP), None));
        // polling every 40 slots: two clocks name other devices but the same types
        assert_eq!(told(&poll(&[0, 1, 40, 41, 80, 81, 160, 161]), 6), (None, None));
        // types and lengths that suit two clocks leave it open, and so do two packets
        assert_eq!(told(&[(0, 4, 300.0), (13, 4, 300.0), (30, 4, 300.0), (77, 4, 300.0)], 3), (None, None));
        assert_eq!(told(&idle[..2], 6), (None, None));
    }

    #[test]
    fn an_answer_is_the_right_one_or_none() {
        // short series at random, a tenth of the headers broken
        let mut r = noise_bits(12);
        let mut settled = [0; 13];
        for i in 0..13_000 {
            let n = i % 13;
            let mut slot = 0;
            let plan: Vec<(i64, u8, f32)> = (0..n)
                .map(|_| {
                    slot += 1 + (r() % 60) as i64;
                    [(slot, 0, 126.0), (slot, 1, 128.0), (slot, 10, 540.0), (slot, 14, 2870.0), (slot, 4, 300.0)][(r() % 5) as usize]
                })
                .collect();
            let mut all = series(&plan, r() as u8 & 63);
            for p in &mut all {
                if r() % 10 == 0 {
                    p.header.as_mut().unwrap().bits ^= r() as u32 & 0x3_FFFF;
                }
            }
            if let Some((uap, _)) = settle(&all.iter().collect::<Vec<_>>()) {
                assert_eq!(uap, UAP, "{plan:?}");
                settled[n] += 1;
            }
        }
        assert!(settled[..3] == [0; 3] && settled[6] > 500 && settled[12] > 900, "{settled:?}");
    }

    #[test]
    fn looking_for_devices_and_calling_one() {
        let (fs, centre) = (20e6, 2437e6);
        // access codes alone, two a slot in every other slot
        let train = |lap: u32| {
            let mut x = noise((0.1 * fs) as usize, 0.02, 2);
            for i in 0..160i64 {
                let p = Outgoing { lap, header: None, ..sent(20 + (i % 32) as u8, 0, 0, Payload::None) };
                add_packet(&mut x, fs, centre, (i / 2) as f64 * 2.0 * SLOT + (i % 2) as f64 * 312.5e-6, &p);
            }
            report(&x, fs, centre)
        };
        let r = train(0x9E_8B33).expect("inquiry");
        assert!(r.inquiry && r.piconets.is_empty() && r.channels_heard > 10, "{r:?}");
        assert!(train(0x9E_8B00).is_some_and(|r| r.inquiry));
        // calling a device is no connection yet, and the device may not even be here
        assert!(train(LAP).is_none());
    }

    #[test]
    fn noise_and_the_neighbours_give_nothing() {
        let (fs, seconds) = (20e6, 0.25);
        let n = (fs * seconds) as usize;
        for seed in 0..4 {
            assert!(packets(&noise(n, 0.1, 100 + seed), fs, 2437e6).is_empty());
        }
        // Wi-Fi beacons, the old way and as OFDM
        for (i, ofdm) in [false, true].into_iter().enumerate() {
            let aps = crate::wifi::demo_aps(6);
            let make = if ofdm { crate::wifi::synth_capture_ofdm } else { crate::wifi::synth_capture };
            let x = crate::filter::cs8_to_complex(&make(&aps, fs, 0.0, 0.3, seconds, 5 + i as u64));
            assert!(packets(&x, fs, 2437e6).is_empty(), "Wi-Fi {ofdm}");
        }
        // a Zigbee and a Thread network
        let mut x = noise(n, 0.01, 9);
        crate::wpan::add_demo(&mut x, fs, 2472e6, 3.0);
        assert!(packets(&x, fs, 2472e6).is_empty());
        assert!(crate::wpan::report(&x, fs, 2472e6).is_some());
    }

    #[test]
    fn bluetooth_le_gives_nothing() {
        // 100 advertisers, each heard three times with the same bits, on the channel and at the rate BLE is caught at
        let fs = 4.56e6;
        let centre = 2426.3e6;
        let mut x = noise((0.35 * fs) as usize, 0.01, 21);
        let mut r = noise_bits(8);
        for i in 0..100 {
            let pdu: Vec<u8> = [0x42, 37].into_iter().chain((0..37).map(|_| r() as u8)).collect();
            let mut bits: Vec<u8> = pdu.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect();
            let crc = bits.iter().fold(0x55_5555u32, |c, &b| (c << 1 & 0xFF_FFFF) ^ if c >> 23 ^ b as u32 == 1 { 0x65B } else { 0 });
            bits.extend((0..24).rev().map(|i| (crc >> i & 1) as u8));
            let start = (0..40).map(|i| (0x8E_89BE_D6AAu64 >> i & 1) as u8);
            let air = start.chain(bits.iter().zip(crate::ble::whitening(38, bits.len())).map(|(a, b)| a ^ b)).collect();
            let wave = Gfsk::new(air, 0.5);
            for k in 0..3 {
                let start = 1e-3 + (3 * i + k) as f64 * 1.1e-3;
                for n in (start * fs) as usize + 1..((start + 400e-6) * fs) as usize {
                    let t = n as f64 / fs - start;
                    if let Some(w) = wave.at(t * 1e6) {
                        x[n] += w * Complex32::from_polar(0.1, (std::f64::consts::TAU * ((2426.02e6 - centre) * t).fract()) as f32);
                    }
                }
            }
        }
        assert!(crate::ble::decode(&x, fs, 2426e6 - centre).len() >= 290);
        assert!(packets(&x, fs, centre).is_empty());
    }
}
