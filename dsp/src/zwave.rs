//! Z-Wave smart home networks (ITU-T G.9959, 01/2015), below 1 GHz on channels that differ from country to country.
//! Read here: which networks (home ID) are near and which of their devices talk. Only the MAC header is looked at,
//! which always goes out in the clear. What follows it says what somebody's lamps and locks are doing; those octets
//! go into the checksum one by one and nowhere else, encrypted or not.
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
//! over their middle with the timing tracked on the edges.
//!
//! The format is the Recommendation's. It leaves the frequencies to the regions: those are from Silicon Labs' and the
//! Z-Wave Alliance's lists. The polarity was checked against rtl-zwave and waving-z, which read real devices.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, cs8_to_complex, lowpass};
use crate::fm::Mixer;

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
}

pub static R1: Rate = Rate { kbps: 9.6, baud: 19.2e3, manchester: true, deviation: 20e3, longest: 64, edge: 0.05 };
pub static R2: Rate = Rate { kbps: 40.0, baud: 40e3, manchester: false, deviation: 20e3, longest: 64, edge: 0.08 };
pub static R3: Rate = Rate { kbps: 100.0, baud: 100e3, manchester: false, deviation: 29e3, longest: 170, edge: 0.22 };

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
    // Malaysia, before it moved to 919.80 and 921.40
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
    // Korea, Singapore, Taiwan, Thailand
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
    pub frames: u32,
    /// Its first and last frame, seconds from the start of the capture.
    pub first_s: f64,
    pub last_s: f64,
    /// Its strongest frame over the noise in 100 kHz.
    pub snr_db: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub networks: Vec<Network>,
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
    let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos() as f32).collect();
    let last = n as isize / 2 - 1;
    let bins: Vec<(isize, isize)> = offsets
        .iter()
        .map(|o| (((o - HALF) / bin).round().max(-last as f64) as isize, ((o + HALF) / bin).round().min(last as f64) as isize))
        .collect();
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
            let mut quiet: Vec<f64> = sum.iter().step_by(w).zip(sum.iter().skip(w).step_by(w)).map(|(p, q)| (q - p) / w as f64).collect();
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
    /// Around `carrier` in `x`, `half` Hz either way, every `dec`-th sample.
    fn new(x: &[Complex32], fs: f64, carrier: f64, half: f64, dec: usize) -> Self {
        let mut x = x.to_vec();
        Mixer::new(carrier, fs).process(&mut x);
        // the filter's delay out of the way: its middle on the first sample
        x.extend([Complex32::default(); TAPS / 2]);
        let mut y = Vec::with_capacity(x.len() / dec + 1);
        ComplexDecimator::new(lowpass(TAPS, half, fs), dec).process(&x, &mut y);
        let fs = fs / dec as f64;
        let hz = fs / (2.0 * std::f64::consts::PI);
        let (mut last, mut total) = (Complex32::default(), 0f64);
        let mut sum = vec![0.0];
        for v in &y[TAPS / 2 / dec..] {
            total += (v * last.conj()).arg() as f64 * hz;
            sum.push(total);
            last = *v;
        }
        Self { fs, sum }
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

const TAPS: usize = 41;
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

    /// How well it fits with its first symbol centred on `t`: the correlation, the carrier and the deviation.
    fn fit(&self, d: &Discriminator, t: f64, sps: f64) -> Option<(f32, f32, f32)> {
        let n = self.symbols.len() as f32;
        // as many ones as zeros: the pattern's own mean is zero
        let (mut sum, mut squares, mut cov) = (0f32, 0f32, 0f32);
        for (k, &s) in self.symbols.iter().enumerate() {
            let v = d.mean(t + k as f64 * sps, MIDDLE * sps)?;
            sum += v;
            squares += v * v;
            cov += if s == 1 { -v } else { v };
        }
        let mean = sum / n;
        Some((cov / ((squares - n * mean * mean) * n).sqrt().max(1e-9), mean, cov / n))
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
}

impl Symbols<'_> {
    /// The next symbol: about 1 or −1.
    fn next(&mut self) -> Option<f32> {
        let w = MIDDLE * self.sps;
        let soft = |v: f32| ((self.carrier - v) / self.deviation).clamp(-1.5, 1.5);
        let v = soft(self.d.mean(self.t, w)?);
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
#[derive(Clone, Copy, Debug, PartialEq)]
struct Header {
    home: u32,
    source: u8,
    /// None: to everybody, or to a list of devices.
    dest: Option<u8>,
}

#[derive(Clone, Debug)]
struct Frame {
    header: Header,
    rate: &'static Rate,
    at_s: f64,
    freq_hz: f64,
    snr_db: f32,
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
    // what the devices tell each other: for the checksum only
    for _ in 9 + sequence..len {
        octet()?;
    }
    let dest = (kind != 2 && to <= 232).then_some(to);
    (check == 0).then_some(Header { home: u32::from_be_bytes([h0, h1, h2, h3]), source, dest })
}

/// Frames at one rate in a stretch that has been through the discriminator: with the time of the delimiter's end and
/// of their own (its samples), and the carrier.
fn frames(d: &Discriminator, rate: &Rate, three: bool) -> Vec<(Header, f64, f64, f32)> {
    let start = Start::new(rate);
    let sps = d.fs / rate.baud;
    let w = MIDDLE * sps;
    let n = start.symbols.len() as f64;
    let least = 0.5 * rate.deviation as f32;
    let mut out = Vec::new();
    let mut t = 0.5 * sps;
    let end = d.sum.len() as f64 - (n + 80.0) * sps;
    while t < end {
        let at = |k: usize| d.mean(t + k as f64 * sps, w).unwrap_or(0.0);
        if !start.pairs.iter().all(|&(one, zero)| at(zero) - at(one) > least) {
            t += sps / 6.0;
            continue;
        }
        let best = (0..=12)
            .filter_map(|k| {
                let u = t + k as f64 * sps / 12.0;
                Some((u, start.fit(d, u, sps)?))
            })
            .max_by(|a, b| a.1.0.total_cmp(&b.1.0));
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
            t += sps / 6.0;
            continue;
        }
        let from = u + n * sps;
        let mut s = Symbols { d, rate, t: from, sps, carrier, deviation, last: -1.0 };
        t = match header(&mut s, three) {
            Some(h) => {
                out.push((h, from, s.t, carrier));
                s.t
            }
            None => from,
        };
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
                // each has room for its share of carriers beyond the signal's own width
                for (wide, half, dec) in [(false, 58e3, 2), (true, 85e3, 1)] {
                    let rates: Vec<&'static Rate> = c.rates.iter().copied().filter(|r| (r.baud > 50e3) == wide).collect();
                    if rates.is_empty() {
                        continue;
                    }
                    let d = Discriminator::new(&x, f1, carrier, half, dec);
                    for rate in rates {
                        for (header, from, to, off) in frames(&d, rate, c.three) {
                            // the first filter is four of its output's samples late
                            let sample = |t: f64| a as f64 + (t / d.fs - 4.0 / f1) * fs;
                            let f = Frame {
                                header,
                                rate,
                                at_s: sample(from) / fs,
                                freq_hz: center_hz + offset + carrier + off as f64,
                                snr_db: activity.snr_db(sample(from), sample(to)),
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
/// acknowledgement usually provides that at once. Noise alone does not even get to the header: 20 bits have to
/// correlate and 28 of the 32 before them fit, once in some 10¹⁰ bits.
///
/// Two wrong bits in one column cancel out in the XOR too, which happens to a frame in 80 near the limit of what can
/// be read, and nothing in the signal shows it. A device counts when it was heard well or when two frames name it:
/// a frame and its acknowledgement name each other's senders.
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
            let mut nodes: Vec<u8> = own.iter().filter(|f| sure(f) || f.snr_db >= WELL || named(f.header.source) > 1).map(|f| f.header.source).collect();
            nodes.sort();
            nodes.dedup();
            Some(Network {
                home,
                freq_hz: best.freq_hz,
                rates_kbps,
                nodes,
                frames: own.len() as u32,
                first_s: own[0].at_s,
                last_s: own[own.len() - 1].at_s,
                snr_db: best.snr_db,
            })
        })
        .collect()
}

fn report(frames: Vec<Frame>) -> Option<Report> {
    let networks = networks(&frames);
    (!networks.is_empty()).then_some(Report { networks })
}

/// Z-Wave networks on every channel inside a capture centred on `center_hz`; None when there were none.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    report(all_frames(iq.len(), fs, center_hz, |at, out| out.copy_from_slice(&iq[at..at + out.len()])))
}

/// The same straight from a monitor's cs8 (seconds of it as floats would be too much memory).
pub fn scan_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Option<Report> {
    report(all_frames(cs8.len() / 2, fs, center_hz, |at, out| out.copy_from_slice(&cs8_to_complex(&cs8[2 * at..2 * (at + out.len())]))))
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
pub fn modulate(rate: &Rate, preamble: usize, frame: &[u8], fs: f64, offset_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
    let octets = [&vec![0x55; preamble][..], &[0xF0], frame].concat();
    let mut s = rate.symbols(msb_first(&octets));
    if rate.manchester {
        // the end of the frame: eight bits without an edge (figure 7-7)
        s.extend([1; 16]);
    }
    let sps = fs / (rate.baud * (1.0 + ppm * 1e-6));
    let level = |k: isize| if s[k.clamp(0, s.len() as isize - 1) as usize] == 1 { -1.0 } else { 1.0 };
    // the tail of a Gaussian edge, to a hundredth
    let tail = |x: f64| 1.0 / (1.0 + (1.702 * x / rate.edge).exp());
    let mut ph = 0f64;
    (0..(s.len() as f64 * sps) as usize)
        .map(|i| {
            let t = i as f64 / sps;
            let k = t.floor() as isize;
            let x = t - t.floor();
            let v = level(k) + (level(k - 1) - level(k)) * tail(x) + (level(k + 1) - level(k)) * tail(1.0 - x);
            ph = (ph + (offset_hz + rate.deviation * v) / fs).fract();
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
        let payload: Vec<u8> = (0..18u8).map(|i| i.wrapping_mul(167) ^ k as u8).collect();
        let seq = 1 + (k % 15) as u8;
        let mut at = ((2.0 + 5.0 * k as f64 - t0) * fs).round() as isize;
        for ((id, hz, amp), dest, kind, payload) in [(from, to.0, Kind::Single, &payload[..]), (to, from.0, Kind::Ack, &[])] {
            let packet = modulate(&R3, 40, &frame(&R3, DEMO_HOME, id, dest, kind, seq, payload), fs, off + hz, hz / DEMO_HZ * 1e6, amp);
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
            let f = if k % 2 == 0 { frame(rate, HOME, 1, 9, Kind::Single, k as u8, &[0x5A; 12]) } else { frame(rate, HOME, 9, 1, Kind::Ack, k as u8 - 1, &[]) };
            put(&mut x, (fs * gap * (k as f64 + 0.3)) as usize + k, &modulate(rate, least(rate), &f, fs, hz, ppm, 0.3));
        }
        Noise(seed).add(&mut x, sigma(0.3, fs, snr_db));
        x
    }

    #[test]
    fn check_values() {
        // the Recommendation's own vector (figure 10-4)
        let crc = [0xC2, 0xA2, 0x15, 0x0D, 0x03, 0x03, 0x02, 0x0B, 0x01].iter().fold(R3.check_start(), |r, &b| R3.check(r, b));
        assert_eq!(crc, 0x2C66);
        // 8.1.3.8: from 0xFF, every octet in turn
        assert_eq!(frame(&R2, 0x0102_0408, 0x10, 0x20, Kind::Ack, 0, &[]), [1, 2, 4, 8, 0x10, 3, 0, 10, 0x20, 0xFF ^ 1 ^ 2 ^ 4 ^ 8 ^ 0x10 ^ 3 ^ 10 ^ 0x20]);
        // figures 7-5 and 7-6: a 1 starts high in Manchester code, and high is the symbol 0
        assert_eq!((R1.symbols([0, 1]), R2.symbols([0, 1])), (vec![1, 0, 0, 1], vec![0, 1]));
        assert!(in_range(868e6, 869e6) && in_range(865.2e6, 865.2e6) && !in_range(870e6, 900e6) && !in_range(912e6, 915e6));
    }

    #[test]
    fn each_rate_with_poor_crystals() {
        for (rate, channel) in [(&R1, 868.42e6), (&R2, 868.40e6), (&R3, 869.85e6), (&R1, 908.42e6), (&R2, 921.40e6), (&R3, 916.0e6)] {
            for (fs, ppm) in [(2e6, 27.0), (2.4e6, -27.0), (4.56e6, 27.0), (10e6, -27.0)] {
                let center = channel - 0.21 * fs;
                let hz = channel * (1.0 + ppm * 1e-6);
                let x = capture(rate, 4, fs, hz - center, ppm, 14.0, 3);
                let r = scan(&x, fs, center).unwrap_or_else(|| panic!("{} {fs} {ppm}", rate.kbps));
                let [n] = &r.networks[..] else { panic!("{r:?}") };
                assert_eq!((n.home, n.frames, &n.rates_kbps[..], &n.nodes[..]), (HOME, 4, &[rate.kbps][..], &[1, 9][..]), "{} {fs} {ppm}", rate.kbps);
                assert!((n.freq_hz - hz).abs() < 3e3, "{} {fs}: {} for {hz}", rate.kbps, n.freq_hz);
                assert!((n.snr_db - 14.0).abs() < 1.5, "{}", n.snr_db);
            }
        }
    }

    /// Frames read against SNR in 100 kHz, and those read wrongly (`cargo test --release zwave -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn sensitivity() {
        let (fs, n) = (2e6, 200);
        for snr in [14.0, 12.0, 11.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0] {
            let count = |rate: &Rate, hz: f64| {
                let x = capture(rate, n, fs, hz, 20.0, snr, 7);
                let all = all_frames(x.len(), fs, 868.0e6, |at, out| out.copy_from_slice(&x[at..at + out.len()]));
                let good = all.iter().filter(|f| f.header.home == HOME && [1, 9].contains(&f.header.source)).count();
                (good, all.len() - good)
            };
            eprintln!("{snr:>4} dB of {n}: R1 {:?}, R2 {:?}, R3 {:?}", count(&R1, 437e3), count(&R2, 417e3), count(&R3, 417e3));
        }
    }
}
