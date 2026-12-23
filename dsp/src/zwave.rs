//! Z-Wave smart home networks (ITU-T G.9959, 01/2015), below 1 GHz on channels that differ from country to country.
//! Read here: which networks (home ID) are near, which of their devices talk, and what a device reports of itself in a
//! frame that is not encrypted (zwave_data.rs). That says what somebody's lamps and locks are doing, so whether to
//! show it is the app's decision, as with meters. A frame passed on by other devices is read up to its header.
//!
//! Three data rates (7.1.2.2, 7.1.2.4), all two-tone FSK with the lower tone for a 1 and the first bit sent first:
//! - R1, 9.6 kbit/s in Manchester code (1 is high, then low), ±20 kHz, carrier 20 kHz above the channel's nominal;
//! - R2, 40 kbit/s as it is, ±20 kHz;
//! - R3, 100 kbit/s as it is, ±29 kHz, Gaussian with BT 0.6.
//!
//! A frame is a preamble of 01010101 octets (10 at least), the delimiter 11110000 and the MAC's octets with an
//! 8-bit XOR (R1, R2) or a CRC-16 (R3) at the end. Long Range, a spread-spectrum relative on 912 and 920 MHz, is
//! something else and is not read.
//!
//! The way in: a short-time spectrum says when each channel is busy, so that a quiet band costs next to nothing.
//! Busy stretches go through a discriminator at a few carriers side by side (two devices that answer each other can
//! be 50 kHz apart), the end of the preamble and the delimiter are found by correlation, and the symbols are averaged
//! over their middle with the timing tracked on the edges. Those means, each frame's on its own carrier and deviation,
//! are the card's constellation at R1 and R2: two levels of FSK. R3's Gaussian filter runs each symbol into the next,
//! so its frames give the eye instead (constellation.rs), from the frequency sample by sample.
//!
//! The format is the Recommendation's, which leaves the frequencies to the regions: those are from published lists of
//! the regions. Which tone is a 1 and the XOR were compared with rtl-zwave and waving-z, receivers of others.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{Constellation, Eye};
use crate::filter::{ComplexDecimator, cs8_to_complex, lowpass};
use crate::fm::Mixer;
use crate::reading::{Reading, put};
use crate::zwave_data::said;

/// One of the three data rates.
#[derive(Debug)]
pub struct Rate {
    pub kbps: f32,
    /// Symbols a second; Manchester code makes two of each bit.
    baud: f64,
    manchester: bool,
    /// Half the way between the tones, Hz (table 7-4, ±20%).
    deviation: f64,
    /// Table 7-27, octets.
    longest: usize,
    /// How long an edge takes: the standard deviation of the pulse, in symbols.
    edge: f64,
    /// The bandwidth-time product of the Gaussian filter, where there is one.
    bt: Option<f64>,
}

pub static R1: Rate = Rate { kbps: 9.6, baud: 19.2e3, manchester: true, deviation: 20e3, longest: 64, edge: 0.05, bt: None };
pub static R2: Rate = Rate { kbps: 40.0, baud: 40e3, manchester: false, deviation: 20e3, longest: 64, edge: 0.08, bt: None };
pub static R3: Rate = Rate { kbps: 100.0, baud: 100e3, manchester: false, deviation: 29e3, longest: 170, edge: 0.22, bt: Some(0.6) };

struct Channel {
    hz: f64,
    rates: &'static [&'static Rate],
    /// Channel configuration 3 (table 7-3), three channels at R3 alone, has a header of its own.
    three: bool,
}

const fn channel(hz: f64, rates: &'static [&'static Rate]) -> Channel {
    Channel { hz, rates, three: false }
}

const fn of_three(hz: f64) -> Channel {
    const FAST: &[&Rate] = &[&R3];
    Channel { hz, rates: FAST, three: true }
}

/// Every channel in use anywhere, nominal: R1 is 20 kHz higher, which is where "868.42 MHz" comes from.
static CHANNELS: [Channel; 15] = [
    // India
    channel(865.20e6, &[&R1, &R2, &R3]),
    // Malaysia in older lists; newer ones have it on 919.80 and 921.40
    channel(868.10e6, &[&R1, &R2, &R3]),
    // Europe and most of Africa and the Middle East; at R3 China
    channel(868.40e6, &[&R1, &R2, &R3]),
    // the plan called Russia
    channel(869.00e6, &[&R1, &R2, &R3]),
    // Europe
    channel(869.85e6, &[&R3]),
    // North America
    channel(908.40e6, &[&R1, &R2]),
    // Israel; at R3 North America
    channel(916.00e6, &[&R1, &R2, &R3]),
    // Hong Kong; at R3 Australia, New Zealand and much of Latin America
    channel(919.80e6, &[&R1, &R2, &R3]),
    channel(921.40e6, &[&R1, &R2]),
    // Korea, Singapore, Thailand
    of_three(920.90e6),
    of_three(921.70e6),
    of_three(923.10e6),
    // Japan
    of_three(922.50e6),
    of_three(923.90e6),
    of_three(926.30e6),
];

/// How far a carrier may be from its channel: 27 ppm of the device, R1's 20 kHz and the receiver's own error.
const REACH: f64 = 50e3;
/// Filters for carriers this far apart, and what each of them reads: its share and a little of the next one's.
const APART: f64 = REACH * 2.0 / 3.0;
const OWN: f64 = 0.6 * APART;
/// Half of what a channel takes with its signal in it, and the most a capture can cut off.
const HALF: f64 = 100e3;
/// The noise a signal is compared with to give its SNR: what comes in this much of the band.
const NOISE_HZ: f64 = 100e3;
/// From here on an 8-bit check is enough: 3 dB over where half of the frames at R2 are lost.
const WELL: f32 = 10.0;
/// Decoding rate, at least.
const FS: f64 = 400e3;
/// Preamble bits that the correlation takes together with the delimiter, and more of them checked afterwards. All
/// of them make 44 of the 64 or more that a frame starts with.
const LEAD: usize = 12;
const EARLIER: usize = 32;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Network {
    pub home: u32,
    /// The carrier of its strongest frame, as measured.
    pub freq_hz: f64,
    /// 9.6, 40, 100.
    pub rates_kbps: Vec<f32>,
    /// Devices heard sending, a destination's acknowledgement included, in order of their number.
    pub nodes: Vec<u8>,
    /// What they reported of themselves, the latest of each kind.
    pub devices: Vec<Device>,
    pub frames: u32,
    /// Its first and last frame, seconds from the start of the capture.
    pub first_s: f64,
    pub last_s: f64,
    /// Its strongest frame over the noise in 100 kHz.
    pub snr_db: f32,
    /// Its frames' symbols as decided at R1 and R2, a frame's carrier at 0 and its deviation at 1, a 1 below.
    #[serde(skip)]
    pub levels: Vec<f32>,
    /// The frequency through its first frames at R3, Hz sample by sample, and the samples in a symbol.
    #[serde(skip)]
    pub gaussian: Vec<Vec<f32>>,
    #[serde(skip)]
    pub sps: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Device {
    pub node: u8,
    pub readings: Vec<Reading>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub networks: Vec<Network>,
    /// The symbols of the networks' frames at R1 and R2.
    pub constellation: Option<Constellation>,
    /// The eye of their frames at R3.
    pub eye: Option<Eye>,
}

/// Symbols kept a network.
const LEVELS: usize = 20_000;
/// Frames at R3 kept a network for the eye.
const GAUSSIAN: usize = 16;

/// The constellation of the networks' symbols at R1 and R2.
pub fn constellation(networks: &[Network]) -> Option<Constellation> {
    let mut all = Vec::new();
    networks.iter().for_each(|n| crate::constellation::keep(&mut all, &n.levels, LEVELS));
    crate::constellation::fsk("fsk2", &all, 2)
}

/// The eye of the networks' frames at R3, all of them through one discriminator.
pub fn eye(networks: &[Network]) -> Option<Eye> {
    let sps = networks.iter().find(|n| !n.gaussian.is_empty())?.sps;
    let stretches: Vec<&[f32]> = networks.iter().filter(|n| n.sps == sps).flat_map(|n| n.gaussian.iter().map(|v| &v[..])).collect();
    crate::constellation::eye("gfsk", &stretches, sps, R3.bt?, Some(1.0))
}

/// Whether any Z-Wave channel lies between the two frequencies.
pub fn in_range(lo_hz: f64, hi_hz: f64) -> bool {
    CHANNELS.iter().any(|c| (lo_hz..=hi_hz).contains(&c.hz))
}

impl Rate {
    /// Bits as symbols on the air; 1 is the lower tone (tables 7-5 and 7-6).
    fn symbols(&self, bits: impl IntoIterator<Item = u8>) -> Vec<u8> {
        bits.into_iter().flat_map(|b| if self.manchester { vec![1 - b, b] } else { vec![b] }).collect()
    }

    /// The check over an octet more: over a whole frame with its own check at the end it comes to zero.
    fn check(&self, r: u16, b: u8) -> u16 {
        if self.longest == 64 {
            return r ^ b as u16;
        }
        // CRC-CCITT, the highest bit first
        (0..8).rev().fold(r, |r, i| r << 1 ^ if r >> 15 ^ (b >> i & 1) as u16 == 1 { 0x1021 } else { 0 })
    }

    fn check_start(&self) -> u16 {
        if self.longest == 64 { 0xFF } else { 0x1D0F }
    }

    fn check_octets(&self) -> usize {
        if self.longest == 64 { 1 } else { 2 }
    }
}

fn msb_first(octets: &[u8]) -> impl Iterator<Item = u8> {
    octets.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1))
}

// ---------- when a channel is busy ----------

/// A channel's power over time.
struct Activity {
    /// Samples of the capture in a slice.
    hop: usize,
    /// Running sum of the slices' power.
    sum: Vec<f64>,
    /// A slice of noise, and the width it was taken over, Hz.
    floor: f64,
    width: f64,
}

/// The power of each channel (`offsets` from the centre), a slice about every 60 µs.
fn activity(len: usize, fs: f64, offsets: &[f64], read: &impl Fn(usize, &mut [Complex32])) -> Vec<Activity> {
    let n = ((fs / 20e3) as usize).next_power_of_two();
    let bin = fs / n as f64;
    let fft = FftPlanner::new().plan_fft_forward(n);
    let window: Vec<f32> = (0..n).map(|i| (std::f64::consts::PI * i as f64 / n as f64).sin().powi(2) as f32).collect();
    let last = n as isize / 2 - 1;
    let to_bin = |hz: f64| ((hz / bin).round() as isize).clamp(-last, last);
    let bins: Vec<(isize, isize)> = offsets.iter().map(|o| (to_bin(o - HALF), to_bin(o + HALF))).collect();
    let mut sums = vec![vec![0f64]; offsets.len()];
    let mut x = vec![Complex32::default(); 64 * n];
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    for at in (0..len / n).step_by(64) {
        let x = &mut x[..(len / n - at).min(64) * n];
        read(at * n, x);
        for s in x.chunks_exact_mut(n) {
            for (v, w) in s.iter_mut().zip(&window) {
                *v *= *w;
            }
        }
        fft.process_with_scratch(x, &mut scratch);
        for s in x.chunks_exact(n) {
            for (sum, &(a, b)) in sums.iter_mut().zip(&bins) {
                let p: f32 = (a..=b).map(|k| s[k.rem_euclid(n as isize) as usize].norm_sqr()).sum();
                sum.push(sum[sum.len() - 1] + p as f64);
            }
        }
    }
    sums.into_iter()
        .zip(&bins)
        .map(|(sum, &(a, b))| {
            // the quieter part of the time, a millisecond at a time: a long frame may fill most of a short capture
            let w = ((1e-3 * fs / n as f64).ceil() as usize).min(sum.len() - 1).max(1);
            let mut quiet: Vec<f64> = (w..sum.len()).step_by(w).map(|i| (sum[i] - sum[i - w]) / w as f64).collect();
            quiet.sort_by(f64::total_cmp);
            let floor = quiet.get(quiet.len() / 5).copied().unwrap_or(0.0).max(1e-12);
            Activity { hop: n, sum, floor, width: (b - a + 1) as f64 * bin }
        })
        .collect()
}

impl Activity {
    /// Stretches of the capture with a signal in the channel, in samples, a little wider than the signal.
    fn busy(&self, fs: f64) -> Vec<(usize, usize)> {
        let w = (1e-3 * fs / self.hop as f64).ceil() as usize;
        let mut out: Vec<(usize, usize)> = Vec::new();
        for i in 0..(self.sum.len() - 1).saturating_sub(w) {
            // −2 dB over the 200 kHz of the channel, where nothing can be read yet; noise by itself varies by a tenth
            if self.sum[i + w] - self.sum[i] < 1.6 * self.floor * w as f64 {
                continue;
            }
            let (a, b) = (i.saturating_sub(2 * w) * self.hop, (i + 3 * w) * self.hop);
            match out.last_mut() {
                Some(r) if a <= r.1 => r.1 = b,
                _ => out.push((a, b)),
            }
        }
        out
    }

    /// What came between two samples of the capture over the noise in `NOISE_HZ`, dB.
    fn snr_db(&self, from: f64, to: f64) -> f32 {
        let last = self.sum.len() - 1;
        let a = ((from / self.hop as f64).ceil().max(0.0) as usize).min(last - 1);
        let b = ((to / self.hop as f64) as usize).clamp(a + 1, last);
        let p = (self.sum[b] - self.sum[a]) / (b - a) as f64;
        (10.0 * ((p / self.floor - 1.0).max(0.01) * self.width / NOISE_HZ).log10()) as f32
    }
}

// ---------- from a channel to octets ----------

/// The instantaneous frequency of a stretch, Hz.
struct Discriminator {
    fs: f64,
    /// Running sum: the mean over any window from two reads.
    sum: Vec<f64>,
}

impl Discriminator {
    /// Around zero in `x`, `half` Hz either way, every `dec`-th sample.
    fn new(x: &[Complex32], fs: f64, half: f64, dec: usize) -> Self {
        let h = lowpass(TAPS, half, fs);
        let f1 = fs / dec as f64;
        let hz = f1 / (2.0 * std::f64::consts::PI);
        let (mut last, mut total) = (Complex32::default(), 0f64);
        let mut sum = Vec::with_capacity(x.len() / dec + 2);
        // the first windows, half of them before the first sample, are no loss
        sum.resize(TAPS / 2 / dec + 1, 0.0);
        for w in x.windows(TAPS).step_by(dec) {
            // four sums side by side, which the compiler can do at once
            let mut part = [Complex32::default(); 4];
            for (v, c) in w.chunks_exact(4).zip(h.chunks_exact(4)) {
                for m in 0..4 {
                    part[m] += v[m] * c[m];
                }
            }
            let v = part[0] + part[1] + part[2] + part[3] + w[TAPS - 1] * h[TAPS - 1];
            total += (v * last.conj()).arg() as f64 * hz;
            sum.push(total);
            last = v;
        }
        Self { fs: f1, sum }
    }

    /// The frequency sample by sample from `from` to `to`, Hz.
    fn hz(&self, from: f64, to: f64) -> Vec<f32> {
        let (a, b) = ((from as usize).max(1), (to as usize).min(self.sum.len()));
        (a..b).map(|i| (self.sum[i] - self.sum[i - 1]) as f32).collect()
    }

    /// Mean frequency over `w` samples around `t`.
    fn mean(&self, t: f64, w: f64) -> Option<f32> {
        let at = |t: f64| {
            let i = t.floor();
            let (a, b) = (self.sum.get(i as usize)?, self.sum.get(i as usize + 1)?);
            Some(a + (b - a) * (t - i))
        };
        if t < w / 2.0 {
            return None;
        }
        Some(((at(t + w / 2.0)? - at(t - w / 2.0)?) / w) as f32)
    }
}

/// Four times something and one.
const TAPS: usize = 41;
/// Places a symbol that the search tries.
const STEPS: usize = 6;
/// The share of a symbol its mean is taken over.
const MIDDLE: f64 = 0.8;

/// The end of a preamble and the delimiter, as symbols.
struct Start {
    symbols: Vec<u8>,
    /// Pairs of symbols of the delimiter, a 1 and a 0: a quick look before the whole correlation.
    pairs: Vec<(usize, usize)>,
    /// Bits of the preamble before it.
    earlier: Vec<u8>,
}

impl Start {
    fn new(rate: &Rate) -> Self {
        let preamble = |n: usize| (0..n).map(|i| i as u8 & 1);
        let symbols = rate.symbols(preamble(LEAD).chain(msb_first(&[0xF0])));
        let from = rate.symbols(preamble(LEAD)).len();
        let of = |v: u8| (from..symbols.len()).filter(|&i| symbols[i] == v).collect::<Vec<_>>();
        Self { pairs: of(1).into_iter().zip(of(0)).collect(), earlier: rate.symbols(preamble(EARLIER)), symbols }
    }

    /// How well it fits the symbols' frequencies: the correlation, the carrier and the deviation.
    fn fit(&self, at: impl Fn(usize) -> f32) -> (f32, f32, f32) {
        let n = self.symbols.len() as f32;
        // as many ones as zeros: the pattern's own mean is zero
        let (mut sum, mut squares, mut cov) = (0f32, 0f32, 0f32);
        for (k, &s) in self.symbols.iter().enumerate() {
            let v = at(k);
            sum += v;
            squares += v * v;
            cov += if s == 1 { -v } else { v };
        }
        let mean = sum / n;
        (cov / ((squares - n * mean * mean) * n).sqrt().max(1e-9), mean, cov / n)
    }
}

/// Reads symbols one after another, keeping time on the edges.
struct Symbols<'a> {
    d: &'a Discriminator,
    rate: &'a Rate,
    t: f64,
    sps: f64,
    carrier: f32,
    deviation: f32,
    last: f32,
    /// Each symbol as it was decided, before the clamp.
    seen: Vec<f32>,
}

impl Symbols<'_> {
    /// The next symbol: about 1 or −1.
    fn next(&mut self) -> Option<f32> {
        let w = MIDDLE * self.sps;
        let soft = |v: f32| ((self.carrier - v) / self.deviation).clamp(-1.5, 1.5);
        let mean = self.d.mean(self.t, w)?;
        self.seen.push((self.carrier - mean) / self.deviation);
        let v = soft(mean);
        if v * self.last < 0.0 {
            // the middle of an edge reads zero when it is where it should be
            let mid = soft(self.d.mean(self.t - self.sps / 2.0, w)?);
            let late = (mid * self.last.signum()) as f64 * w / 2.0;
            self.t += 0.1 * late;
            self.sps += 0.002 * late;
        }
        self.last = v;
        self.t += self.sps;
        Some(v)
    }

    fn octet(&mut self) -> Option<u8> {
        (0..8).try_fold(0, |b, _| {
            let v = if self.rate.manchester { (-self.next()? + self.next()?) / 2.0 } else { self.next()? };
            Some(b << 1 | (v > 0.0) as u8)
        })
    }
}

/// What a header says, once it made sense and the frame's check held.
#[derive(Clone, Debug, PartialEq)]
struct Header {
    home: u32,
    source: u8,
    /// None: to everybody, or to a list of devices.
    dest: Option<u8>,
    /// What the source reports of itself.
    said: Vec<Reading>,
}

#[derive(Clone, Debug)]
struct Frame {
    header: Header,
    rate: &'static Rate,
    at_s: f64,
    freq_hz: f64,
    snr_db: f32,
    /// The symbols as decided, or at R3 the frequency through the frame.
    levels: Vec<f32>,
    /// Samples a symbol in `levels` at R3.
    sps: f64,
}

/// The header of the frame whose octets come next (figures 8-5 to 8-8).
fn header(s: &mut Symbols, three: bool) -> Option<Header> {
    let rate = s.rate;
    let mut check = rate.check_start();
    let mut octet = || {
        let b = s.octet()?;
        check = rate.check(check, b);
        Some(b)
    };
    let mut h = [0u8; 9];
    for b in &mut h[..8] {
        *b = octet()?;
    }
    let [h0, h1, h2, h3, source, control, _, len, _] = h;
    // 0x54 and 0x55 start a beam, which wakes a sleeping device and names no network (table 8-17)
    if matches!(h0, 0x54 | 0x55) || [h0, h1, h2, h3] == [0; 4] || !(1..=232).contains(&source) {
        return None;
    }
    // to one device, to several, an acknowledgement, an explorer, and in configuration 3 a routed frame
    let kind = control & 15;
    if !(matches!(kind, 1 | 2 | 3 | 5) || three && kind == 8) {
        return None;
    }
    let len = len as usize;
    let sequence = three as usize;
    if !(9 + sequence + rate.check_octets()..=rate.longest).contains(&len) {
        return None;
    }
    if three {
        octet()?;
    }
    let to = octet()?;
    let plausible = match kind {
        // the size of the mask that follows
        2 => (1..=29).contains(&(to & 31)),
        3 => (1..=232).contains(&to),
        _ => (1..=232).contains(&to) || to == 255,
    };
    if !plausible {
        return None;
    }
    let mut rest = Vec::with_capacity(len);
    for _ in 9 + sequence..len {
        rest.push(octet()?);
    }
    if check != 0 {
        return None;
    }
    let dest = (kind != 2 && to <= 232).then_some(to);
    // a frame to one device, not passed on by others: those have a list of them first (8.1.3.4)
    let direct = kind == 1 && (three || control & 0x80 == 0);
    let said = if direct { said(&rest[..rest.len() - rate.check_octets()]) } else { Vec::new() };
    Some(Header { home: u32::from_be_bytes([h0, h1, h2, h3]), source, dest, said })
}

/// Frames at one rate in a stretch that has been through the discriminator: with the time of the delimiter's end and
/// of their own (its samples), the carrier, and the symbols as decided, or for R3 the frequency from the delimiter to
/// the end.
fn frames(d: &Discriminator, rate: &Rate, three: bool) -> Vec<(Header, f64, f64, f32, Vec<f32>)> {
    let start = Start::new(rate);
    let sps = d.fs / rate.baud;
    let w = MIDDLE * sps;
    let n = start.symbols.len() as f64;
    let least = 0.5 * rate.deviation as f32;
    let mut out = Vec::new();
    // a symbol's mean at each place the search tries
    let place = |i: usize| 0.5 * sps + i as f64 * sps / STEPS as f64;
    let means: Vec<f32> = (0..).map_while(|i| d.mean(place(i), w)).collect();
    let mut i = 0;
    while i + start.symbols.len() * STEPS < means.len() {
        let at = |k: usize| means[i + k * STEPS];
        if !start.pairs.iter().all(|&(one, zero)| at(zero) - at(one) > least) {
            i += 1;
            continue;
        }
        // the best place of the next symbol's worth, and once it looks like something, the best around it
        let rough = |j: usize| start.fit(|k| means[j + k * STEPS]).0;
        let (j, r) = (i..=i + STEPS).map(|j| (j, rough(j))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((i, 0.0));
        if r < 0.7 {
            i += 1;
            continue;
        }
        let fine = |half: f64| {
            let u = place(j) + half * sps / (2 * STEPS) as f64;
            (u, start.fit(|k| d.mean(u + k as f64 * sps, w).unwrap_or(0.0)))
        };
        let best = [-1.0, 0.0, 1.0].map(fine).into_iter().max_by(|a, b| a.1.0.total_cmp(&b.1.0));
        let Some((u, (r, carrier, deviation))) = best else { break };
        let usual = (0.6..1.4).contains(&(deviation as f64 / rate.deviation));
        // a clean preamble. A wireless M-Bus meter (868.95 MHz, 100 kchip/s) sends the same tones as the delimiter
        // too, but the preamble before them is the other way round
        let wrong = || {
            let from = u - start.earlier.len() as f64 * sps;
            let bit = |(k, &s): (usize, &u8)| d.mean(from + k as f64 * sps, w).is_none_or(|v| (v < carrier) != (s == 1));
            start.earlier.iter().enumerate().filter(|&s| bit(s)).count()
        };
        // a carrier nearer to the next filter is that one's: the edge of this one would only make errors of it
        if r < 0.8 || !usual || carrier.abs() as f64 > OWN || wrong() * 8 > start.earlier.len() {
            i += 1;
            continue;
        }
        let from = u + n * sps;
        let mut s = Symbols { d, rate, t: from, sps, carrier, deviation, last: -1.0, seen: Vec::new() };
        let next = match header(&mut s, three) {
            Some(h) => {
                let seen = if rate.bt.is_some() { d.hz(u, s.t) } else { s.seen };
                out.push((h, from, s.t, carrier, seen));
                s.t
            }
            None => from,
        };
        i = i.max(((next / sps - 0.5) * STEPS as f64) as usize) + 1;
    }
    out
}

/// A stretch of the capture around `offset`, at `FS` or a little more.
fn baseband(from: usize, to: usize, fs: f64, offset: f64, read: &impl Fn(usize, &mut [Complex32])) -> (Vec<Complex32>, f64) {
    let dec = ((fs / FS) as usize).max(1);
    let f1 = fs / dec as f64;
    let mut mixer = Mixer::new(offset, fs);
    let mut first = ComplexDecimator::new(lowpass(8 * dec + 1, 0.5 * f1, fs), dec);
    let mut out = Vec::with_capacity((to - from) / dec + 1);
    let mut piece = vec![Complex32::default(); 1 << 16];
    for at in (from..to).step_by(piece.len()) {
        let x = &mut piece[..(to - at).min(1 << 16)];
        read(at, x);
        mixer.process(x);
        if dec > 1 { first.process(x, &mut out) } else { out.extend_from_slice(x) }
    }
    (out, f1)
}

/// Every frame of `len` samples that `read` hands out on request.
fn all_frames(len: usize, fs: f64, center_hz: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Frame> {
    let inside: Vec<&Channel> = CHANNELS.iter().filter(|c| (c.hz - center_hz).abs() + HALF <= fs / 2.0).collect();
    if inside.is_empty() || (len as f64) < 5e-3 * fs || fs < FS {
        return Vec::new();
    }
    let offsets: Vec<f64> = inside.iter().map(|c| c.hz - center_hz).collect();
    let mut out: Vec<Frame> = Vec::new();
    for ((c, &offset), activity) in inside.iter().zip(&offsets).zip(activity(len, fs, &offsets, &read)) {
        for (a, b) in activity.busy(fs) {
            let (x, f1) = baseband(a, b.min(len), fs, offset, &read);
            for carrier in [-APART, 0.0, APART] {
                let mut x = x.clone();
                Mixer::new(carrier, f1).process(&mut x);
                // as narrow as reads best with a carrier at the edge of its share
                for (wide, half, dec) in [(false, 50e3, 2), (true, 75e3, 1)] {
                    let rates: Vec<&'static Rate> = c.rates.iter().copied().filter(|r| (r.baud > 50e3) == wide).collect();
                    if rates.is_empty() {
                        continue;
                    }
                    let d = Discriminator::new(&x, f1, half, dec);
                    for rate in rates {
                        for (header, from, to, off, levels) in frames(&d, rate, c.three) {
                            // the first filter is four of its output's samples late
                            let sample = |t: f64| a as f64 + (t / d.fs - 4.0 / f1) * fs;
                            let f = Frame {
                                header,
                                rate,
                                at_s: sample(from) / fs,
                                freq_hz: center_hz + offset + carrier + off as f64,
                                snr_db: activity.snr_db(sample(from), sample(to)),
                                levels,
                                sps: d.fs / rate.baud,
                            };
                            // the same one through the next filter, whatever that made of it
                            if !out.iter().any(|o| (o.at_s - f.at_s).abs() < 1e-3 && (o.freq_hz - f.freq_hz).abs() < 10e3) {
                                out.push(f);
                            }
                        }
                    }
                }
            }
        }
    }
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// Frames by network. An octet of XOR is a weak check: of random octets after a genuine start, one frame in 6,000
/// gets through it and the header's rules (one in 500,000 with R3's CRC). So a network counts when a frame at R3 or
/// a second frame of the same home ID says so, which for anything random is one more chance in 2³²; an
/// acknowledgement usually provides that at once. Noise alone hardly gets to the header, as 20 bits have to
/// correlate and 28 of the 32 before them fit: in 150 s of it at each rate it never did.
///
/// Two wrong bits in one column cancel out in the XOR too, which happens to a few frames in a hundred at the limit of
/// what can be read, and nothing in the signal shows it. A device counts when it was heard well or when two frames
/// name it: a frame and its acknowledgement name each other's senders.
fn networks(frames: &[Frame]) -> Vec<Network> {
    let sure = |f: &Frame| f.rate.check_octets() == 2;
    let mut homes: Vec<u32> = Vec::new();
    for f in frames {
        if !homes.contains(&f.header.home) {
            homes.push(f.header.home);
        }
    }
    homes
        .into_iter()
        .filter_map(|home| {
            let own: Vec<&Frame> = frames.iter().filter(|f| f.header.home == home).collect();
            if own.len() < 2 && !sure(own[0]) {
                return None;
            }
            let best = own.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db))?;
            let mut rates_kbps: Vec<f32> = own.iter().map(|f| f.rate.kbps).collect();
            rates_kbps.sort_by(f32::total_cmp);
            rates_kbps.dedup();
            let named = |id: u8| own.iter().filter(|f| f.header.source == id || f.header.dest == Some(id)).count();
            let counts = |f: &&&Frame| sure(f) || f.snr_db >= WELL || named(f.header.source) > 1;
            let mut nodes: Vec<u8> = own.iter().filter(counts).map(|f| f.header.source).collect();
            nodes.sort();
            nodes.dedup();
            // a reading is believed only from a frame that can't well be wrong
            let mut devices: Vec<Device> = Vec::new();
            for f in own.iter().filter(|f| !f.header.said.is_empty() && (sure(f) || f.snr_db >= WELL)) {
                let node = f.header.source;
                if !devices.iter().any(|d| d.node == node) {
                    devices.push(Device { node, readings: Vec::new() });
                }
                let d = devices.iter_mut().find(|d| d.node == node)?;
                f.header.said.iter().for_each(|r| put(&mut d.readings, r.what, r.value));
            }
            let mut levels = Vec::new();
            own.iter().filter(|f| f.rate.bt.is_none()).for_each(|f| crate::constellation::keep(&mut levels, &f.levels, LEVELS));
            let r3: Vec<&&Frame> = own.iter().filter(|f| f.rate.bt.is_some()).take(GAUSSIAN).collect();
            let sps = r3.first().map_or(0.0, |f| f.sps);
            let gaussian = r3.iter().filter(|f| f.sps == sps).map(|f| f.levels.clone()).collect();
            Some(Network {
                home,
                freq_hz: best.freq_hz,
                rates_kbps,
                nodes,
                devices,
                frames: own.len() as u32,
                first_s: own[0].at_s,
                last_s: own[own.len() - 1].at_s,
                snr_db: best.snr_db,
                levels,
                gaussian,
                sps,
            })
        })
        .collect()
}

fn report(frames: Vec<Frame>) -> Option<Report> {
    let networks = networks(&frames);
    let (constellation, eye) = (constellation(&networks), eye(&networks));
    (!networks.is_empty()).then_some(Report { networks, constellation, eye })
}

/// Z-Wave networks on every channel inside a capture centred on `center_hz`; None when there were none.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    report(all_frames(iq.len(), fs, center_hz, |at, out| out.copy_from_slice(&iq[at..at + out.len()])))
}

/// The same straight from a monitor's cs8 (seconds of it as floats would be too much memory).
pub fn scan_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Option<Report> {
    report(all_frames(cs8.len() / 2, fs, center_hz, |at, out| {
        out.copy_from_slice(&cs8_to_complex(&cs8[2 * at..2 * (at + out.len())]))
    }))
}

// ---------- a synthetic transmitter, for tests and the demo ----------

/// What a frame is for (table 8-14).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// To one device, which is to acknowledge it.
    Single = 1,
    Ack = 3,
}

/// The MAC's octets of channel configurations 1 and 2, with the check at the end.
pub fn frame(rate: &Rate, home: u32, source: u8, dest: u8, kind: Kind, seq: u8, payload: &[u8]) -> Vec<u8> {
    let control = kind as u8 | if kind == Kind::Single { 0x40 } else { 0 };
    let len = 9 + payload.len() + rate.check_octets();
    let b = [&home.to_be_bytes()[..], &[source, control, seq & 15, len as u8, dest], payload].concat();
    with_check(rate, b)
}

fn with_check(rate: &Rate, mut b: Vec<u8>) -> Vec<u8> {
    let r = b.iter().fold(rate.check_start(), |r, &v| rate.check(r, v));
    b.extend(&r.to_be_bytes()[2 - rate.check_octets()..]);
    b
}

/// A frame on the air at `fs`, `preamble` octets of preamble first: its carrier `offset_hz` from the centre, its clock
/// `ppm` fast.
pub fn modulate(r: &Rate, preamble: usize, frame: &[u8], fs: f64, offset_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
    let octets = [&vec![0x55; preamble][..], &[0xF0], frame].concat();
    let mut s = r.symbols(msb_first(&octets));
    if r.manchester {
        // the end of the frame: eight bits without an edge (figure 7-7)
        s.extend([1; 16]);
    }
    let sps = fs / (r.baud * (1.0 + ppm * 1e-6));
    let level = |k: isize| if s[k.clamp(0, s.len() as isize - 1) as usize] == 1 { -1.0 } else { 1.0 };
    // the tail of a Gaussian edge, to a hundredth
    let tail = |x: f64| 1.0 / (1.0 + (1.702 * x / r.edge).exp());
    let mut ph = 0f64;
    (0..(s.len() as f64 * sps) as usize)
        .map(|i| {
            let t = i as f64 / sps;
            let k = t.floor() as isize;
            let x = t - t.floor();
            let v = level(k) + (level(k - 1) - level(k)) * tail(x) + (level(k + 1) - level(k)) * tail(1.0 - x);
            ph = (ph + (offset_hz + r.deviation * v) / fs).fract();
            Complex32::from_polar(amp, (2.0 * std::f64::consts::PI * ph) as f32)
        })
        .collect()
}

/// The demo's network: a made-up home ID, its controller and two devices, each with its crystal's error in Hz and its
/// strength.
pub const DEMO_HOME: u32 = 0xD3A0_5E17;
/// Europe's R3 channel: 868.40 MHz is under the demo's weather station, and the two would look like one signal.
pub const DEMO_HZ: f64 = 869.85e6;
const DEMO_NODES: [(u8, f64, f32); 3] = [(1, 3e3, 0.3), (7, -6e3, 0.12), (12, 9e3, 0.2)];

/// Adds the demo's network to a capture `t0` seconds into its schedule: a frame every 5 s, at 2, 7, 12…, the devices
/// in turns, each acknowledged a millisecond after its end. One that the start of the capture cuts goes on in it.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    let off = DEMO_HZ - center_hz;
    if off.abs() + HALF > fs / 2.0 {
        return;
    }
    let mut k = ((t0 - 3.0) / 5.0).ceil().max(0.0) as u64;
    while 2.0 + 5.0 * (k as f64) < t0 + x.len() as f64 / fs {
        let [controller, a, b] = DEMO_NODES;
        let (from, to) = if k % 2 == 0 { (controller, a) } else { (b, controller) };
        // the lamp is asked for its state; the sensor says 21.5 °C, and every other time that its battery is at 92%
        let payload: &[u8] = match k % 4 {
            1 => &[0x31, 0x05, 0x01, 0x22, 0x00, 0xD7],
            3 => &[0x80, 0x03, 0x5C],
            _ => &[0x25, 0x02],
        };
        let seq = 1 + (k % 15) as u8;
        let mut at = ((2.0 + 5.0 * k as f64 - t0) * fs).round() as isize;
        for ((id, hz, amp), dest, kind, payload) in [(from, to.0, Kind::Single, payload), (to, from.0, Kind::Ack, &[])] {
            let bytes = frame(&R3, DEMO_HOME, id, dest, kind, seq, payload);
            let packet = modulate(&R3, 40, &bytes, fs, off + hz, hz / DEMO_HZ * 1e6, amp);
            let skip = (-at).max(0) as usize;
            for (o, v) in x.iter_mut().skip(at.max(0) as usize).zip(packet.iter().skip(skip)) {
                *o += *v;
            }
            at += packet.len() as isize + (1e-3 * fs) as isize;
        }
        k += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{lora, wmbus};

    struct Noise(u64);

    impl Noise {
        fn uniform(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 11) as f64 / (1u64 << 53) as f64).max(1e-12)
        }

        fn add(&mut self, x: &mut [Complex32], sigma: f64) {
            for v in x {
                let (r, p) = ((-2.0 * self.uniform().ln()).sqrt() * sigma, 2.0 * std::f64::consts::PI * self.uniform());
                *v += Complex32::new((r * p.cos()) as f32, (r * p.sin()) as f32);
            }
        }
    }

    /// Noise per component for `snr_db` in 100 kHz under a signal of amplitude `amp`.
    fn sigma(amp: f64, fs: f64, snr_db: f64) -> f64 {
        (amp * amp * fs / NOISE_HZ / 10f64.powf(snr_db / 10.0) / 2.0).sqrt()
    }

    fn put(x: &mut [Complex32], at: usize, packet: &[Complex32]) {
        for (o, v) in x[at..].iter_mut().zip(packet) {
            *o += *v;
        }
    }

    const HOME: u32 = 0xC0DE_5A71;

    /// The least preamble the standard allows.
    fn least(rate: &Rate) -> usize {
        if rate.kbps == 100.0 { 40 } else { 10 }
    }

    /// `n` frames of `HOME` 60 ms apart (90 at R1) in turns with their acknowledgements, over noise; the carrier `hz`
    /// from the centre.
    fn capture(rate: &Rate, n: usize, fs: f64, hz: f64, ppm: f64, snr_db: f64, seed: u64) -> Vec<Complex32> {
        let gap = if rate.manchester { 0.09 } else { 0.06 };
        let mut x = vec![Complex32::default(); (fs * gap * (n as f64 + 0.5)) as usize];
        for k in 0..n {
            let seq = (k / 2) as u8;
            let f = match k % 2 {
                0 => frame(rate, HOME, 1, 9, Kind::Single, seq, &[0x5A; 12]),
                _ => frame(rate, HOME, 9, 1, Kind::Ack, seq, &[]),
            };
            put(&mut x, (fs * gap * (k as f64 + 0.3)) as usize + k, &modulate(rate, least(rate), &f, fs, hz, ppm, 0.3));
        }
        Noise(seed).add(&mut x, sigma(0.3, fs, snr_db));
        x
    }

    #[test]
    fn check_values() {
        // the Recommendation's own vector (figure 10-4)
        let octets = [0xC2, 0xA2, 0x15, 0x0D, 0x03, 0x03, 0x02, 0x0B, 0x01];
        assert_eq!(octets.iter().fold(R3.check_start(), |r, &b| R3.check(r, b)), 0x2C66);
        // 8.1.3.8: from 0xFF, every octet in turn
        let xor = 0xFF ^ 1 ^ 2 ^ 4 ^ 8 ^ 0x10 ^ 3 ^ 10 ^ 0x20;
        assert_eq!(frame(&R2, 0x0102_0408, 0x10, 0x20, Kind::Ack, 0, &[]), [1, 2, 4, 8, 0x10, 3, 0, 10, 0x20, xor]);
        // figures 7-5 and 7-6: a 1 starts high in Manchester code, and high is the symbol 0
        assert_eq!((R1.symbols([0, 1]), R2.symbols([0, 1])), (vec![1, 0, 0, 1], vec![0, 1]));
        assert!(in_range(868e6, 869e6) && in_range(865.2e6, 865.2e6) && !in_range(870e6, 900e6));
    }

    #[test]
    fn each_rate_with_poor_crystals() {
        let at = [(&R1, 868.42e6), (&R2, 868.40e6), (&R3, 869.85e6), (&R1, 908.42e6), (&R2, 921.40e6), (&R3, 916.0e6)];
        for (rate, channel) in at {
            for (fs, ppm) in [(2e6, 27.0), (2.4e6, -27.0), (4.56e6, 27.0), (10e6, -27.0)] {
                let center = channel - 0.21 * fs;
                let hz = channel * (1.0 + ppm * 1e-6);
                // the clock twenty times worse than the carrier's error allows
                let x = capture(rate, 4, fs, hz - center, 20.0 * ppm, 14.0, 3);
                let r = scan(&x, fs, center).unwrap_or_else(|| panic!("{} {fs} {ppm}", rate.kbps));
                let [n] = &r.networks[..] else { panic!("{r:?}") };
                assert_eq!((n.home, n.frames), (HOME, 4), "{} {fs} {ppm}", rate.kbps);
                assert_eq!((&n.rates_kbps[..], &n.nodes[..]), (&[rate.kbps][..], &[1, 9][..]));
                assert!((n.freq_hz - hz).abs() < 3e3, "{} {fs}: {} for {hz}", rate.kbps, n.freq_hz);
                assert!((n.snr_db - 14.0).abs() < 1.5, "{}", n.snr_db);
            }
        }
    }

    #[test]
    fn two_levels_or_an_eye() {
        // R1 sums a symbol of 19.2 kBd and R2 one of 40, so both stand well above the noise in 100 kHz, and R2 stops
        // near 29 dB; R3's frames make an eye instead
        let (fs, channel, ppm) = (2.4e6, 868.42e6, 20.0);
        let center = channel - 0.21 * fs;
        for (rate, snr, least, most) in [(&R1, 10.0, 21f32, 29f32), (&R1, 40.0, 40.0, 45.0), (&R2, 10.0, 15.0, 22.0), (&R2, 40.0, 26.0, 32.0)] {
            let x = capture(rate, 4, fs, channel * (1.0 + ppm * 1e-6) - center, ppm, snr, 4);
            let r = scan(&x, fs, center).expect("frames");
            let c = r.constellation.expect("their symbols");
            assert_eq!((c.modulation, c.dims, r.eye.is_none()), ("fsk2", 1, true));
            assert!((least..=most).contains(&c.mer_db) && c.symbols >= 4 * 128, "{} at {snr} dB: {c:?}", rate.kbps);
        }
        for (snr, least, most) in [(10.0, 0.3f32, 0.45f32), (40.0, 0.0, 0.07)] {
            let x = capture(&R3, 4, fs, channel * (1.0 + ppm * 1e-6) - center, ppm, snr, 4);
            let r = scan(&x, fs, center).expect("frames");
            let e = r.eye.expect("an eye");
            assert!(r.constellation.is_none() && (least..most).contains(&e.error), "{snr} dB: {}", e.error);
            assert!((27e3..30e3).contains(&e.deviation_hz.unwrap()) && e.symbols >= 4 * 120, "{e:?}");
        }
    }

    fn scan_all(x: &[Complex32], fs: f64, center: f64) -> Vec<Frame> {
        all_frames(x.len(), fs, center, |at, out| out.copy_from_slice(&x[at..at + out.len()]))
    }

    #[test]
    fn two_networks_at_once() {
        let (fs, center) = (4e6, 869.1e6);
        let other = 0x9ABC_DE01;
        let mut x = capture(&R2, 6, fs, 868.40e6 - center + 9e3, 10.0, 16.0, 21);
        // at the same moments on another channel, and in between on the same one, from a crystal 40 kHz away
        for k in 0..4u8 {
            let at = (fs * 0.06 * (k as f64 + 0.3)) as usize;
            let (from, to, kind) = if k % 2 == 0 { (3, 4, Kind::Single) } else { (4, 3, Kind::Ack) };
            let f = frame(&R3, other, from, to, kind, k, &[k; 30]);
            put(&mut x, at, &modulate(&R3, 40, &f, fs, 869.85e6 - center, -20.0, 0.3));
            let f = frame(&R1, other, 20 + k, 0xFF, Kind::Single, k, &[]);
            put(&mut x, at + (fs * 0.03) as usize, &modulate(&R1, 10, &f, fs, 868.40e6 - center - 21e3, -24.0, 0.3));
        }
        let mut r = scan(&x, fs, center).unwrap().networks;
        r.sort_by_key(|n| n.home);
        let got: Vec<_> = r.iter().map(|n| (n.home, n.frames, &n.rates_kbps[..], &n.nodes[..])).collect();
        let second = (other, 8, &[9.6, 100.0][..], &[3, 4, 20, 21, 22, 23][..]);
        assert_eq!(got, [second, (HOME, 6, &[40.0][..], &[1, 9][..])]);
        assert!((r[1].first_s - 0.0201).abs() < 1e-3 && (r[1].last_s - 0.320).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn a_three_channel_region() {
        // Japan: a sequence number of an octet before the destination, a preamble of 24 octets
        let (fs, center) = (5e6, 924.5e6);
        let mut x = vec![Complex32::default(); (0.2 * fs) as usize];
        for (k, hz) in [922.5e6, 923.9e6, 926.3e6].into_iter().enumerate() {
            let head = [&HOME.to_be_bytes()[..], &[5 + k as u8, 0x81, 0, 16, 200, 1, 0x20, 0x01, 0xFF, 0x00]].concat();
            let packet = modulate(&R3, 24, &with_check(&R3, head), fs, hz - center + 20e3, 21.0, 0.3);
            put(&mut x, (fs * (0.02 + 0.05 * k as f64)) as usize, &packet);
        }
        Noise(8).add(&mut x, sigma(0.3, fs, 15.0));
        let r = scan(&x, fs, center).unwrap().networks;
        assert_eq!(r.iter().map(|n| (n.home, n.frames, &n.nodes[..])).collect::<Vec<_>>(), [(HOME, 3, &[5, 6, 7][..])]);
    }

    #[test]
    fn a_network_takes_more_than_a_weak_check() {
        let (fs, center) = (2e6, 869.2e6);
        let run = |rate: &Rate, hz: f64, list: &[Vec<u8>], snr: f64| {
            let mut x = vec![Complex32::default(); (fs * 0.1 * (list.len() as f64 + 0.5)) as usize];
            for (k, f) in list.iter().enumerate() {
                let packet = modulate(rate, least(rate), f, fs, hz - center, 5.0, 0.3);
                put(&mut x, (fs * (0.02 + 0.1 * k as f64)) as usize, &packet);
            }
            Noise(4).add(&mut x, sigma(0.3, fs, snr));
            scan(&x, fs, center).map(|r| r.networks.into_iter().map(|n| (n.home, n.nodes)).collect::<Vec<_>>())
        };
        let one = |rate: &Rate, from: u8, to: u8| frame(rate, HOME, from, to, Kind::Single, 3, &[7; 9]);
        // one frame with an octet of XOR is no network; with a CRC it is
        assert_eq!(run(&R2, 868.4e6, &[one(&R2, 1, 9)], 20.0), None);
        assert_eq!(run(&R1, 868.42e6, &[one(&R1, 1, 9)], 20.0), None);
        assert_eq!(run(&R3, 869.86e6, &[one(&R3, 1, 9)], 20.0), Some(vec![(HOME, vec![1])]));
        // a device heard once and badly might be an error; the two that name each other are not
        let ack = frame(&R1, HOME, 9, 1, Kind::Ack, 3, &[]);
        let list = [one(&R1, 1, 9), ack, one(&R1, 77, 9)];
        assert_eq!(run(&R1, 868.42e6, &list, 8.0), Some(vec![(HOME, vec![1, 9])]));
        assert_eq!(run(&R1, 868.42e6, &list, 14.0), Some(vec![(HOME, vec![1, 9, 77])]));
        // beams, which wake a device up, and headers that make no sense, all with a good check
        let beam = with_check(&R2, vec![0x55, 9, 0x31, 0x55, 1, 0x41, 1, 10, 9]);
        assert_eq!(run(&R2, 868.4e6, &[beam.clone(), beam], 20.0), None);
        for (at, v) in [(4, 0), (4, 240), (5, 0x44), (7, 90), (8, 0)] {
            let mut b = one(&R2, 1, 9);
            b.pop();
            b[at] = v;
            let b = with_check(&R2, b);
            assert_eq!(run(&R2, 868.4e6, &[b.clone(), b], 20.0), None, "{at} {v}");
        }
        // a wrong check
        let mut b = one(&R3, 1, 9);
        b[12] ^= 4;
        assert_eq!(run(&R3, 869.86e6, &[b.clone(), b], 20.0), None);
    }

    #[test]
    fn a_cut_off_frame_is_nothing() {
        let (fs, center) = (2e6, 869.2e6);
        for (rate, hz) in [(&R1, 868.42e6), (&R2, 868.4e6), (&R3, 869.85e6)] {
            let f = frame(rate, HOME, 1, 9, Kind::Single, 3, &[7; 30]);
            let packet = modulate(rate, least(rate), &f, fs, hz - center, 5.0, 0.3);
            // the last one keeps three octets of its preamble
            let late = (least(rate) - 3) as f64 * 8e-3 / rate.kbps as f64 * fs / packet.len() as f64;
            for (from, to) in [(0.0, 0.95), (0.0, 0.5), (late, 1.0)] {
                let part = &packet[(from * packet.len() as f64) as usize..(to * packet.len() as f64) as usize];
                let mut x = vec![Complex32::default(); (fs * 0.4) as usize];
                put(&mut x, 80_000, part);
                put(&mut x, 400_000, part);
                // and one that runs into the end of the capture
                let last = x.len() - part.len() / 2;
                put(&mut x, last, part);
                Noise(6).add(&mut x, sigma(0.3, fs, 20.0));
                assert!(scan_all(&x, fs, center).is_empty(), "{} {from} {to}", rate.kbps);
            }
        }
    }

    #[test]
    fn noise_meters_and_lora_are_nothing() {
        let (fs, center) = (2.4e6, 868.9e6);
        let mut x = vec![Complex32::default(); (2.0 * fs) as usize];
        // bursts of noise too, which open the gate
        Noise(11).add(&mut x, 0.1);
        for k in 0..20 {
            for v in &mut x[k * 240_000..][..60_000] {
                *v *= 4.0;
            }
        }
        assert!(scan_all(&x, fs, center).is_empty());

        // wireless M-Bus in both modes at 868.95 MHz, inside the reach of the 869.00 channel, loud and faint
        let mut x = vec![Complex32::default(); (2.0 * fs) as usize];
        let payload = [vec![0x7A, 0x01, 0x00, 0x00, 0x05], (0..90u8).map(|i| i.wrapping_mul(91)).collect()].concat();
        let meter = &wmbus::DEMO;
        let chips = [wmbus::chips_t(&meter.frame_a(&payload)), wmbus::chips_c(&meter.frame_b(&payload), 'B')];
        for k in 0..60 {
            let hz = 868.95e6 - center + 1.5e3 * (k as f64 - 30.0);
            let packet = wmbus::modulate(&chips[k % 2], fs, hz, 1.0 + 1e-3 * (k % 7) as f64, 0.05 + 0.01 * k as f32);
            put(&mut x, 50_000 + 78_000 * k, &packet);
        }
        Noise(12).add(&mut x, 0.05);
        assert!(wmbus::scan(&x, fs, 50e3).len() > 40);
        assert!(scan_all(&x, fs, center).is_empty());

        // LoRa on three channels, over the top of Z-Wave's
        let mut x = vec![Complex32::default(); (2.0 * fs) as usize];
        let links = [(868.1e6, 7, 125e3), (868.4e6, 8, 125e3), (869.0e6, 7, 250e3), (869.85e6, 9, 125e3), (868.42e6, 7, 62.5e3)];
        for (k, (hz, sf, bw)) in links.into_iter().enumerate() {
            let tx = lora::Tx { sf, bw, cr: 1, sync_word: 0x12, preamble: 16, crc: true, inverted: false };
            for i in 0..6 {
                tx.add_to(&mut x, fs, 0.02 + 0.3 * i as f64 + 0.05 * k as f64, &payload[..40], hz - center, hz, 10.0, 0.2);
            }
        }
        Noise(13).add(&mut x, 0.05);
        assert!(scan_all(&x, fs, center).is_empty());
    }

    #[test]
    fn the_demo_network_talks_every_5_s() {
        let (fs, center, t0) = (2e6, 869.3e6, 5.0);
        let mut x = vec![Complex32::default(); (fs * 8.0) as usize];
        // in two pieces that meet in the middle of a frame
        let (a, b) = x.split_at_mut((fs * 2.004) as usize);
        add_demo(a, fs, center, t0);
        add_demo(b, fs, center, t0 + 2.004);
        Noise(2).add(&mut x, 0.02);
        let cs8: Vec<u8> = x.iter().flat_map(|v| [v.re, v.im]).map(|v| (v * 128.0).round() as i8 as u8).collect();
        let r = scan_cs8(&cs8, fs, center).expect("the demo network").networks;
        let got: Vec<_> = r.iter().map(|n| (n.home, n.frames, &n.rates_kbps[..], &n.nodes[..])).collect();
        assert_eq!(got, [(DEMO_HOME, 4, &[100.0][..], &[1, 7, 12][..])]);
        assert!((r[0].freq_hz - DEMO_HZ).abs() < 12e3, "{r:?}");
        assert!((r[0].first_s - 2.0).abs() < 0.02 && (r[0].last_s - 7.0).abs() < 0.02, "{r:?}");
        // a tenth of a second with one exchange in it is enough
        let short = &cs8[2 * (1.95 * fs) as usize..2 * (2.05 * fs) as usize];
        assert_eq!(scan_cs8(short, fs, center).map(|r| r.networks[0].frames), Some(2));
    }

    #[test]
    fn devices_report_themselves() {
        let (fs, center) = (2e6, 869.2e6);
        let run = |rate: &Rate, hz: f64, list: &[(u8, u8, &[u8])], snr: f64| {
            let mut x = vec![Complex32::default(); (fs * 0.1 * (list.len() as f64 + 0.5)) as usize];
            for (k, (from, to, p)) in list.iter().enumerate() {
                let packet = modulate(rate, least(rate), &frame(rate, HOME, *from, *to, Kind::Single, k as u8, p), fs, hz - center + 4e3, 9.0, 0.3);
                put(&mut x, (fs * (0.02 + 0.1 * k as f64)) as usize, &packet);
            }
            Noise(6).add(&mut x, sigma(0.3, fs, snr));
            let r = scan(&x, fs, center).unwrap();
            r.networks[0].devices.iter().map(|d| (d.node, d.readings.iter().map(|r| (r.what, r.value)).collect::<Vec<_>>())).collect::<Vec<_>>()
        };
        let list: [(u8, u8, &[u8]); 5] = [
            (9, 1, &[0x31, 0x05, 0x01, 0x22, 0x00, 0xD7]),
            (5, 1, &[0x25, 0x03, 0xFF]),
            (9, 1, &[0x31, 0x05, 0x01, 0x22, 0x00, 0xD9]),
            (1, 5, &[0x25, 0x01, 0x00]),
            (9, 1, &[0x80, 0x03, 0x5C]),
        ];
        let want = vec![(9, vec![("temperature_C", 21.7), ("battery", 92.0)]), (5, vec![("on", 1.0)])];
        for (rate, hz, snr) in [(&R1, 868.42e6, 15.0), (&R2, 868.4e6, 15.0), (&R3, 869.85e6, 15.0)] {
            assert_eq!(run(rate, hz, &list, snr), want, "{rate:?}");
        }
        // an octet of XOR in much noise is not enough for a reading
        assert_eq!(run(&R1, 868.42e6, &list, 7.0), []);
    }

    /// Frames read against SNR in 100 kHz, and those read wrongly (`cargo test --release zwave -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn sensitivity() {
        let (fs, n) = (2e6, 200);
        for snr in [14.0, 12.0, 11.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0] {
            let count = |rate: &Rate, hz: f64| {
                let x = capture(rate, n, fs, hz, 20.0, snr, 7);
                let all = scan_all(&x, fs, 868.0e6);
                let good = all.iter().filter(|f| f.header.home == HOME && [1, 9].contains(&f.header.source)).count();
                (good, all.len() - good)
            };
            eprintln!("{snr:>4} dB of {n}: R1 {:?}, R2 {:?}, R3 {:?}", count(&R1, 437e3), count(&R2, 417e3), count(&R3, 417e3));
        }
    }
}
