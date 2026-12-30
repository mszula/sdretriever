//! Sigfox: sensors, trackers and alarms that send a few bytes over tens of kilometres, in a signal only 100 Hz wide.
//! Read here: what a device sends to the network (the uplink). A frame has the device's number, a counter, up to 12
//! bytes or a single bit, and says whether the device waits for an answer. The bytes are the application's own: nobody
//! but its owner knows what they mean, and some owners encrypt them. The network's answers (600 Bd GFSK, scrambled
//! with the number of the device they are for) are not read.
//!
//! On the air: DBPSK at 100 or 600 Bd, no change of phase for a 1 and half a turn for a 0. A preamble of 20 bits
//! 1010…, a frame type of 12 bits, the packet of 8 to 20 bytes, a CRC-16. Everything a device has to say goes out
//! three times at most, each time on another frequency picked at random in the channel of 192 kHz; the second and the
//! third one go through a convolutional coder of rate 1 (polynomials 7 and 5), which here is simply undone. The frame
//! type, any two of which differ in five bits or more, tells the length and which of the three it is.
//!
//! The way in: a spectrogram as fine as the signal is narrow. A frame is a line in it a second or more long, which is
//! mixed to zero and filtered to its own width. The preamble gives the symbols' timing and the carrier; the bits come
//! from the phase between neighbouring symbols, so that a crystal drifting as it warms up does no harm.
//!
//! The format is from "renard", an open specification of the protocol from reverse engineering (F. Euchner), whose
//! published frames are in the tests; the channels and rates are from Sigfox's public table of its regions.

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::constellation::{Constellation, measure, onto_phases, phases};
use crate::filter::{cs8_to_complex, lowpass};
use crate::fm::Mixer;

/// Where devices send, anywhere in the world: the middle of the channel and its symbol rates.
static CHANNELS: [(f64, &[f64]); 7] = [
    // Europe, the Middle East, Africa
    (868.130e6, &[100.0, 600.0]),
    // North America, Brazil
    (902.200e6, &[600.0]),
    // Japan
    (923.200e6, &[100.0, 600.0]),
    // the rest of Latin America, Australia, Asia and the Pacific
    (920.800e6, &[600.0]),
    // Korea
    (923.300e6, &[100.0, 600.0]),
    // India
    (865.200e6, &[100.0, 600.0]),
    // Russia
    (868.800e6, &[100.0, 600.0]),
];
/// Half of a channel, and how far out of it the receiver's own clock may put a signal.
const HALF: f64 = 96e3;
const SLACK: f64 = 20e3;

/// Bits before the packet, and the check after it.
const PREAMBLE: usize = 20;
const TYPE: usize = 12;
const CHECK: usize = 16;
/// Frame types: a row for each transmission, a column for each length of the packet.
const TYPES: [[u16; 5]; 3] =
    [[0x06B, 0x08D, 0x35F, 0x611, 0x94C], [0x6E0, 0x0D2, 0x598, 0x6BF, 0x971], [0x034, 0x302, 0x5A3, 0x72C, 0x997]];
const LENGTHS: [usize; 5] = [8, 9, 12, 16, 20];
/// Symbols of the longest frame, with the one before the first bit.
const LONGEST: usize = 1 + PREAMBLE + TYPE + 8 * 20 + CHECK;

/// What a device sent, from all of its transmissions that were heard.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    pub id: u32,
    /// Counts the device's messages, 0–4095.
    pub seq: u16,
    /// Empty when the message is a single bit.
    pub payload: Vec<u8>,
    pub bit: Option<bool>,
    /// The device listens for an answer afterwards.
    pub wants_reply: bool,
    /// Which of the three transmissions were read, 1–3.
    pub copies: Vec<u8>,
    pub baud: f32,
    /// The first one read: when it started, how long it took and its carrier.
    pub first_s: f64,
    pub seconds: f64,
    pub freq_hz: f64,
    /// The start of each one read.
    pub times: Vec<f64>,
    /// Of the strongest, in a band as wide as the symbol rate.
    pub snr_db: f32,
    #[serde(skip)]
    symbols: Vec<Complex32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub messages: Vec<Message>,
    /// The strongest frame's symbols, on its carrier.
    pub constellation: Option<Constellation>,
}

/// Whether some region has its channel between these two frequencies, in part at least.
pub fn in_range(lo_hz: f64, hi_hz: f64) -> bool {
    CHANNELS.iter().any(|(hz, _)| lo_hz < hz + HALF + SLACK && hi_hz > hz - HALF - SLACK)
}

pub fn constellation(messages: &[Message]) -> Option<Constellation> {
    let best = messages.iter().max_by(|a, b| a.snr_db.total_cmp(&b.snr_db))?;
    measure("bpsk", 2, &onto_phases(&best.symbols, 2, 0.0), &phases(2, 0.0))
}

// ---------- bits ----------

fn crc16(bytes: &[u8]) -> u16 {
    let bits = bytes.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i & 1) as u16));
    bits.fold(0, |r, bit| r << 1 ^ if r >> 15 ^ bit == 1 { 0x1021 } else { 0 })
}

/// The coder of the second and the third transmission: each bit plus the one two before it, the second one's also plus
/// the one just before.
fn coded(bits: &[u8], copy: usize) -> Vec<u8> {
    let at = |i: usize, back: usize| if i < back { 0 } else { bits[i - back] };
    (0..bits.len())
        .map(|i| match copy {
            0 => bits[i],
            1 => bits[i] ^ at(i, 1) ^ at(i, 2),
            _ => bits[i] ^ at(i, 2),
        })
        .collect()
}

fn uncoded(bits: &[u8], copy: usize) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(bits.len());
    for (i, b) in bits.iter().enumerate() {
        let at = |back: usize| if i < back { 0 } else { out[i - back] };
        let v = match copy {
            0 => *b,
            1 => b ^ at(1) ^ at(2),
            _ => b ^ at(2),
        };
        out.push(v);
    }
    out
}

/// The frame type nearest to 12 bits, when at most one of them is wrong: the transmission and the packet's length.
fn frame_type(bits: &[u8]) -> Option<(usize, usize)> {
    let v = bits.iter().fold(0u16, |v, b| v << 1 | *b as u16);
    (0..3).flat_map(|c| (0..5).map(move |l| (c, l))).find(|&(c, l)| (TYPES[c][l] ^ v).count_ones() <= 1)
}

#[derive(Clone, Debug, PartialEq)]
struct Packet {
    id: u32,
    seq: u16,
    payload: Vec<u8>,
    bit: Option<bool>,
    wants_reply: bool,
}

/// A packet from the bits after the frame type, its check with them.
fn packet(bits: &[u8], copy: usize, class: usize) -> Option<Packet> {
    let bits = uncoded(bits, copy);
    let bytes: Vec<u8> = bits.chunks_exact(8).map(|b| b.iter().fold(0, |v, b| v << 1 | b)).collect();
    let (p, check) = bytes.split_at(LENGTHS[class]);
    if !crc16(p) != u16::from_be_bytes([*check.first()?, *check.get(1)?]) {
        return None;
    }
    let (flags, single) = (p[0] >> 4, class == 0);
    // how many bytes the authentication code takes over the two it always has; a single bit is a flag of its own
    let more = (flags >> 2) as usize;
    if single && more < 2 || class == 1 && more != 0 {
        return None;
    }
    let end = p.len() - 2 - if single { 0 } else { more };
    Some(Packet {
        id: u32::from_le_bytes([p[2], p[3], p[4], p[5]]),
        seq: (p[0] as u16 & 15) << 8 | p[1] as u16,
        payload: p[6..end].to_vec(),
        bit: single.then_some(more & 1 == 1),
        wants_reply: flags & 2 != 0,
    })
}

// ---------- finding lines in the spectrogram ----------

/// The rate a channel is brought to, at least.
const FS: f64 = 320e3;
/// A cell counts for this much over the noise at most: a short burst must not look like a long line.
const CLIP: f32 = 8.0;
/// Symbols a line is averaged over, a little less than the shortest frame has, and how far over the noise it has to be.
const WINDOW: usize = 96;
const OVER: f32 = 3.0;
/// Lines looked into, at one rate in one channel.
const MOST: usize = 40;

/// A line: its frequency, Hz, and the samples it is in.
struct Line {
    hz: f64,
    from: usize,
    to: usize,
    power: f32,
}

/// The channel at `offset_hz` from the centre, brought to zero and a lower rate.
fn channel(len: usize, fs: f64, offset_hz: f64, read: &impl Fn(usize, &mut [Complex32])) -> (Vec<Complex32>, f64) {
    let dec = ((fs / FS) as usize).max(1);
    let f1 = fs / dec as f64;
    let taps = 12 * dec + 1;
    let h = lowpass(taps, f1 / 2.0, fs);
    let mut mixer = Mixer::new(offset_hz, fs);
    let mut out = Vec::with_capacity(len / dec + 1);
    // from half a filter before the first sample, so that output k is sample k·dec
    let mut buf = vec![Complex32::default(); taps / 2];
    let mut piece = vec![Complex32::default(); 65536];
    let mut at = 0;
    while at < len {
        let n = piece.len().min(len - at);
        read(at, &mut piece[..n]);
        mixer.process(&mut piece[..n]);
        buf.extend_from_slice(&piece[..n]);
        at += n;
        let mut i = 0;
        while i + taps <= buf.len() {
            out.push(sum(&buf[i..i + taps], &h));
            i += dec;
        }
        buf.drain(..i);
    }
    (out, f1)
}

/// A filter's output, four sums side by side, which the compiler can do at once.
fn sum(x: &[Complex32], h: &[f32]) -> Complex32 {
    let mut part = [Complex32::default(); 4];
    let (a, b) = (x.chunks_exact(4), h.chunks_exact(4));
    let rest: Complex32 = a.remainder().iter().zip(b.remainder()).map(|(v, c)| v * c).sum();
    for (v, c) in a.zip(b) {
        for m in 0..4 {
            part[m] += v[m] * c[m];
        }
    }
    part[0] + part[1] + part[2] + part[3] + rest
}

/// Lines as long as a frame, the strongest first, and the noise in 1 Hz.
fn lines(x: &[Complex32], f1: f64, baud: f64) -> (Vec<Line>, f64) {
    let n = (f1 / baud).round() as usize;
    let hop = n / 2;
    let slices = (x.len() + hop).saturating_sub(n) / hop;
    let w = 2 * WINDOW;
    if slices < w {
        return (Vec::new(), 0.0);
    }
    let bin = f1 / n as f64;
    let reach = ((HALF + SLACK) / bin) as usize;
    let width = 2 * reach + 1;
    let fft = FftPlanner::new().plan_fft_forward(n);
    let hann: Vec<f32> = (0..n).map(|i| (std::f64::consts::PI * i as f64 / n as f64).sin().powi(2) as f32).collect();
    let mut scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
    let mut buf = vec![Complex32::default(); n];
    let mut order = vec![0f32; width];
    let mut floors = Vec::with_capacity(slices);
    // each slice's cells, over the noise of that moment
    let mut cells = vec![0f32; slices * width];
    for (t, row) in cells.chunks_exact_mut(width).enumerate() {
        for ((o, v), h) in buf.iter_mut().zip(&x[t * hop..]).zip(&hann) {
            *o = v * h;
        }
        fft.process_with_scratch(&mut buf, &mut scratch);
        for (k, p) in row.iter_mut().enumerate() {
            *p = buf[(k + n - reach) % n].norm_sqr();
        }
        // the quietest third is noise even with something wide on half of the channel, as LoRa on 868.1 MHz; of noise,
        // 30% of the cells lie under 0.357 of its mean
        order.copy_from_slice(row);
        let floor = (*order.select_nth_unstable_by(width * 3 / 10, f32::total_cmp).1 / 0.357).max(1e-20);
        floors.push(floor);
        row.iter_mut().for_each(|p| *p /= floor);
    }
    let mut found: Vec<Line> = Vec::new();
    let step = w / 4;
    for t in (0..=slices - w).step_by(step) {
        let (mut score, mut power) = (vec![0f32; width], vec![0f32; width]);
        for row in cells[t * width..(t + w) * width].chunks_exact(width) {
            for ((s, p), v) in score.iter_mut().zip(&mut power).zip(row) {
                *s += v.min(CLIP);
                *p += v;
            }
        }
        // each run of cells over the threshold is one signal, at its strongest
        let mut k = 0;
        while k < width {
            if score[k] < OVER * w as f32 {
                k += 1;
                continue;
            }
            let mut end = k + 1;
            while end < width && (end..(end + 3).min(width)).any(|j| score[j] >= OVER * w as f32) {
                end += 1;
            }
            let top = (k..end).max_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap();
            k = end;
            // what the bits happen to be puts the strongest cell half the symbol rate off the carrier at times, but the
            // spectrum is the same on both sides of it
            let (mut middle, mut all) = (0f32, 0f32);
            for j in top.saturating_sub(2)..(top + 3).min(width) {
                let v = (power[j] - w as f32).max(0.0);
                middle += v * (j as f32 - top as f32);
                all += v;
            }
            let hz = (top as f64 + (middle / all.max(1e-9)) as f64 - reach as f64) * bin;
            let p = power[top] / w as f32;
            let (from, to) = (t * hop, (t + w) * hop + n);
            match found.iter_mut().find(|l| (l.hz - hz).abs() < 2.5 * bin && from <= l.to) {
                Some(l) => {
                    l.to = to;
                    if p > l.power {
                        (l.hz, l.power) = (hz, p);
                    }
                }
                None => found.push(Line { hz, from, to, power: p }),
            }
        }
    }
    found.sort_by(|a, b| b.power.total_cmp(&a.power));
    found.truncate(MOST);
    floors.sort_by(f32::total_cmp);
    let energy: f64 = hann.iter().map(|v| (*v as f64).powi(2)).sum();
    (found, floors[floors.len() / 2] as f64 / (f1 * energy))
}

// ---------- from a line to frames ----------

/// Samples a symbol, at least.
const PER: f64 = 8.0;
/// The share of a symbol its mean is taken over.
const MIDDLE: f64 = 0.9;
/// How much of the preamble's energy has to be on one carrier.
const FITS: f32 = 0.55;
/// Beginnings of a frame tried in one line.
const TRIES: usize = 24;

/// A line at zero, each sample the mean over most of a symbol around it.
struct Narrow {
    x: Vec<Complex32>,
    /// Samples a symbol.
    sps: f64,
    /// Seconds from the start of the channel to the first sample, and a sample's.
    from_s: f64,
    each_s: f64,
}

impl Narrow {
    fn new(x: &[Complex32], f1: f64, l: &Line, baud: f64) -> Self {
        let dec = ((f1 / (PER * baud)) as usize).max(1);
        // a frame's length around what the line's window caught
        let room = (LONGEST as f64 * f1 / baud) as usize;
        let (from, to) = (l.from.saturating_sub(room), (l.to + room).min(x.len()));
        let mut y = x[from..to].to_vec();
        Mixer::new(l.hz, f1).process(&mut y);
        let h = lowpass(4 * dec + 1, 2.0 * baud, f1);
        let f2 = f1 / dec as f64;
        // the running sum gives the mean over any window from two reads
        let mut total = Complex64::default();
        let mut sums = vec![total];
        for w in y.windows(h.len()).step_by(dec) {
            let v = sum(w, &h);
            total += Complex64::new(v.re as f64, v.im as f64);
            sums.push(total);
        }
        let sps = f2 / baud;
        let half = MIDDLE * sps / 2.0;
        let at = |t: f64| {
            let t = t.clamp(0.0, (sums.len() - 1) as f64);
            let i = (t as usize).min(sums.len().saturating_sub(2));
            sums[i] + (sums[(i + 1).min(sums.len() - 1)] - sums[i]) * (t - i as f64)
        };
        let x = (0..sums.len() - 1)
            .map(|i| {
                let v = (at(i as f64 + 0.5 + half) - at(i as f64 + 0.5 - half)) / (2.0 * half);
                Complex32::new(v.re as f32, v.im as f32)
            })
            .collect();
        Self { x, sps, from_s: (from + 2 * dec) as f64 / f1, each_s: 1.0 / f2 }
    }

    fn at(&self, t: f64) -> Option<Complex32> {
        let i = t as usize;
        let (a, b) = (self.x.get(i)?, self.x.get(i + 1)?);
        Some(a + (b - a) * (t - i as f64) as f32)
    }

    /// Where a preamble may start (the symbol before its first bit), the best first, with the turn a symbol its carrier
    /// is off by. The pattern repeats every four symbols, and half a turn a symbol moves it by one, so a frame shows
    /// up at some wrong places as well: the check tells them apart.
    fn starts(&self) -> Vec<(f64, f32)> {
        const N: usize = 64;
        const SYMBOLS: usize = PREAMBLE + 1;
        let fft = FftPlanner::new().plan_fft_forward(N);
        // 1, 1, −1, −1…: a 1 keeps the phase and a 0 turns it
        let sign = |k: usize| if k % 4 < 2 { 1.0f32 } else { -1.0 };
        let fit = |t: f64| -> Option<(f32, f32)> {
            let mut buf = [Complex32::default(); N];
            let mut energy = 0f32;
            for (k, b) in buf.iter_mut().enumerate().take(SYMBOLS) {
                let v = self.at(t + k as f64 * self.sps)?;
                energy += v.norm_sqr();
                *b = v * sign(k);
            }
            fft.process(&mut buf);
            let (k, p) = buf.iter().map(|v| v.norm_sqr()).enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
            let turn = if k < N / 2 { k as f32 } else { k as f32 - N as f32 } / N as f32;
            Some((p / (energy * SYMBOLS as f32).max(1e-20), turn * std::f32::consts::TAU))
        };
        let fits: Vec<(f32, f32)> = (0..self.x.len()).map_while(|i| fit(i as f64)).collect();
        let mut tops: Vec<usize> = (0..fits.len())
            .filter(|&i| {
                let v = fits[i].0;
                v >= FITS && (i == 0 || fits[i - 1].0 < v) && fits.get(i + 1).is_none_or(|n| n.0 <= v)
            })
            .collect();
        tops.sort_by(|&a, &b| fits[b].0.total_cmp(&fits[a].0));
        tops.truncate(TRIES);
        tops.into_iter()
            .map(|i| {
                // between the samples: the top of a parabola
                let near = |j: usize| fits.get(j).map_or(fits[i].0, |v| v.0);
                let (a, b, c) = (near(i.wrapping_sub(1)), fits[i].0, near(i + 1));
                let bend = a - 2.0 * b + c;
                let part = if bend < -1e-6 { (0.5 * (a - c) / bend).clamp(-0.5, 0.5) } else { 0.0 };
                ((i as f64 + part as f64).max(0.0), fits[i].1)
            })
            .collect()
    }

    /// Reads a frame that starts at `t`, its carrier off by `turn` a symbol: the transmission, the packet, the symbols.
    fn frame(&self, t: f64, turn: f32) -> Option<(usize, Packet, Vec<Complex32>)> {
        let (mut turn, mut phase) = (turn, 0f32);
        let mut last = self.at(t)?;
        // on the carrier, as far as it is followed
        let mut symbols = vec![last];
        let mut next = |bits: &mut Vec<u8>| {
            let v = self.at(t + symbols.len() as f64 * self.sps)?;
            let d = v * last.conj() * Complex32::from_polar(1.0, -turn);
            let bit = d.re > 0.0;
            phase = (phase + turn) % std::f32::consts::TAU;
            symbols.push(v * Complex32::from_polar(1.0, -phase));
            // the carrier may drift: what is left of the angle once the bit is off goes to the next ones
            turn += 0.1 * (if bit { d } else { -d }).arg();
            last = v;
            bits.push(bit as u8);
            Some(())
        };
        let mut bits = Vec::with_capacity(LONGEST);
        for _ in 0..PREAMBLE + TYPE {
            next(&mut bits)?;
        }
        let (copy, class) = frame_type(&bits[PREAMBLE..])?;
        bits.clear();
        for _ in 0..8 * LENGTHS[class] + CHECK {
            next(&mut bits)?;
        }
        Some((copy, packet(&bits, copy, class)?, symbols))
    }
}

/// Messages on every channel inside a stretch of `len` samples centred on `center_hz`, as they came.
fn all(len: usize, fs: f64, center_hz: f64, read: impl Fn(usize, &mut [Complex32])) -> Vec<Message> {
    let mut out: Vec<Message> = Vec::new();
    for &(hz, rates) in &CHANNELS {
        if (hz - center_hz).abs() + HALF > fs / 2.0 || (len as f64 / fs) < LONGEST as f64 / 600.0 / 2.0 {
            continue;
        }
        let (x, f1) = channel(len, fs, hz - center_hz, &read);
        for &baud in rates {
            let (lines, noise) = lines(&x, f1, baud);
            for l in &lines {
                let n = Narrow::new(&x, f1, l, baud);
                for (t, turn) in n.starts() {
                    let Some((copy, p, symbols)) = n.frame(t, turn) else { continue };
                    let first_s = n.from_s + t * n.each_s;
                    let power = symbols.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / symbols.len() as f64;
                    let snr_db = 10.0 * (power / (noise * baud).max(1e-30) - 1.0 / MIDDLE).max(0.1).log10();
                    let message = Message {
                        id: p.id,
                        seq: p.seq,
                        payload: p.payload,
                        bit: p.bit,
                        wants_reply: p.wants_reply,
                        copies: vec![copy as u8 + 1],
                        baud: baud as f32,
                        first_s,
                        seconds: symbols.len() as f64 / baud,
                        freq_hz: hz + l.hz + turn as f64 / std::f64::consts::TAU * baud,
                        times: vec![first_s],
                        snr_db: snr_db as f32,
                        symbols,
                    };
                    add(&mut out, message);
                }
            }
        }
    }
    out.sort_by(|a, b| a.first_s.total_cmp(&b.first_s));
    out
}

/// The three transmissions of a message are done within this long, s.
const TOGETHER_S: f64 = 15.0;

/// Puts a frame with the others of its message. The same one may come from two channels that overlap.
fn add(all: &mut Vec<Message>, m: Message) {
    let same = |o: &Message| (o.id, o.seq, o.bit) == (m.id, m.seq, m.bit) && o.payload == m.payload && (o.first_s - m.first_s).abs() < TOGETHER_S;
    let Some(old) = all.iter_mut().find(|o| same(o)) else {
        return all.push(m);
    };
    if old.copies.contains(&m.copies[0]) {
        return;
    }
    old.copies.extend(&m.copies);
    old.copies.sort_unstable();
    old.times.extend(&m.times);
    old.times.sort_by(f64::total_cmp);
    if m.first_s < old.first_s {
        (old.first_s, old.seconds, old.freq_hz) = (m.first_s, m.seconds, m.freq_hz);
    }
    if m.snr_db > old.snr_db {
        (old.snr_db, old.symbols) = (m.snr_db, m.symbols);
    }
}

fn report(messages: Vec<Message>) -> Option<Report> {
    let constellation = constellation(&messages);
    (!messages.is_empty()).then_some(Report { messages, constellation })
}

/// Messages in a capture centred on `center_hz`; None when there were none.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    report(all(iq.len(), fs, center_hz, |at, out| out.copy_from_slice(&iq[at..at + out.len()])))
}

/// The same straight from a monitor's cs8 (seconds of it as floats would be too much memory).
pub fn scan_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Option<Report> {
    report(all(cs8.len() / 2, fs, center_hz, |at, out| {
        out.copy_from_slice(&cs8_to_complex(&cs8[2 * at..2 * (at + out.len())]))
    }))
}

// ---------- a synthetic transmitter, for tests and the demo ----------

/// The bits of a message's transmission `copy` (0–2), from the packet with its authentication code.
pub fn bits_of(p: &[u8], copy: usize) -> Vec<u8> {
    let class = LENGTHS.iter().position(|&l| l == p.len()).expect("no such length");
    let msb = |v: u32, n: usize| (0..n).rev().map(move |i| (v >> i & 1) as u8);
    let body: Vec<u8> = p.iter().flat_map(|b| msb(*b as u32, 8)).chain(msb(!crc16(p) as u32, 16)).collect();
    msb(0xAAAAA, PREAMBLE).chain(msb(TYPES[copy][class] as u32, TYPE)).chain(coded(&body, copy)).collect()
}

/// A packet with up to 12 bytes. The authentication code needs the device's key, which only its owner has, and is not
/// checked here: these are made-up bytes.
pub fn made_up(id: u32, seq: u16, payload: &[u8], wants_reply: bool) -> Vec<u8> {
    let room = match payload.len() {
        1 => 1,
        n => n.next_multiple_of(4),
    };
    let more = room - payload.len();
    let flags = (more as u8) << 2 | (wants_reply as u8) << 1;
    let mut p = vec![flags << 4 | (seq >> 8) as u8 & 15, seq as u8];
    p.extend(id.to_le_bytes());
    p.extend(payload);
    p.extend((0..2 + more).map(|i| (id as u8).wrapping_mul(29).wrapping_add(seq as u8).wrapping_add(83 * i as u8)));
    p
}

/// One transmission on the air.
pub struct Tx {
    pub bits: Vec<u8>,
    pub baud: f64,
    /// The carrier at the start, from the centre of the capture, and how fast it drifts, Hz a second.
    pub offset_hz: f64,
    pub drift: f64,
    pub amp: f32,
}

impl Tx {
    pub fn seconds(&self) -> f64 {
        (self.bits.len() + 1) as f64 / self.baud
    }

    /// Adds what falls into `x`, which starts `t0` seconds into the transmission (or before it, when negative).
    pub fn add_to(&self, x: &mut [Complex32], fs: f64, t0: f64) {
        let mut signs = vec![1f32];
        for b in &self.bits {
            signs.push(signs[signs.len() - 1] * if *b == 1 { 1.0 } else { -1.0 });
        }
        let sign = |k: isize| if k < 0 { 0.0 } else { signs.get(k as usize).copied().unwrap_or(0.0) };
        // a third of a symbol to get from one phase to the other
        const EDGE: f64 = 0.35;
        let from = ((-t0 * fs).ceil().max(0.0) as usize).min(x.len());
        let to = (((self.seconds() - t0) * fs).ceil().max(0.0) as usize).min(x.len());
        let phase = |t: f64| std::f64::consts::TAU * ((self.offset_hz * t).fract() + 0.5 * self.drift * t * t);
        for (c, chunk) in x[from..to].chunks_mut(512).enumerate() {
            let t = t0 + (from + 512 * c) as f64 / fs;
            let mut z = Complex32::from_polar(self.amp, (phase(t) % std::f64::consts::TAU) as f32);
            let hz = self.offset_hz + self.drift * t;
            let step = Complex32::from_polar(1.0, (std::f64::consts::TAU * hz / fs) as f32);
            for (i, v) in chunk.iter_mut().enumerate() {
                let s = (t + i as f64 / fs) * self.baud;
                let k = s.floor();
                let (now, part) = (sign(k as isize), s - k);
                let a = if part > 1.0 - EDGE / 2.0 {
                    mix(now, sign(k as isize + 1), (part - 1.0 + EDGE / 2.0) / EDGE)
                } else if part < EDGE / 2.0 {
                    mix(sign(k as isize - 1), now, (part + EDGE / 2.0) / EDGE)
                } else {
                    now
                };
                *v += z * a;
                z *= step;
            }
        }
    }
}

fn mix(a: f32, b: f32, share: f64) -> f32 {
    a + (b - a) * (0.5 - 0.5 * (std::f64::consts::PI * share).cos()) as f32
}

pub const DEMO_ID: u32 = 0x00C0_5E17;
/// Above the demo's LoRaWAN sensor on 868.1 MHz and under its weather station on 868.3.
const DEMO_HZ: [f64; 3] = [868.1782e6, 868.2116e6, 868.1941e6];
/// A message every so often, the first at 2 s.
const DEMO_EVERY: f64 = 24.0;

/// Adds the demo's sensor to a capture `t0` seconds into its schedule: a message of four bytes, sent three times.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    if DEMO_HZ.iter().any(|hz| (hz - center_hz).abs() > 0.45 * fs) {
        return;
    }
    let end = t0 + x.len() as f64 / fs;
    let mut k = ((t0 - 10.0) / DEMO_EVERY).floor().max(0.0);
    while 2.0 + DEMO_EVERY * k < end {
        let seq = 412 + k as u16;
        let p = made_up(DEMO_ID, seq & 0xFFF, &[0x01, 0xD7, 0x2E, 0x5C ^ (k as u8 & 7)], false);
        for (copy, hz) in DEMO_HZ.iter().enumerate() {
            let tx = Tx { bits: bits_of(&p, copy), baud: 100.0, offset_hz: hz - center_hz, drift: 0.0, amp: 0.06 };
            let start = 2.0 + DEMO_EVERY * k + copy as f64 * (tx.seconds() + 0.5);
            if start < end && start + tx.seconds() > t0 {
                tx.add_to(x, fs, t0 - start);
            }
        }
        k += 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames that renard's README publishes: hex digits with the preamble, one number and key of the author's.
    fn published(hex: &str) -> Vec<u8> {
        let digits = hex.chars().map(|c| c.to_digit(16).unwrap());
        digits.flat_map(|v| (0..4).rev().map(move |i| (v >> i & 1) as u8)).collect()
    }

    fn read_bits(bits: &[u8]) -> Option<(usize, Packet)> {
        let (copy, class) = frame_type(&bits[PREAMBLE..PREAMBLE + TYPE])?;
        Some((copy, packet(&bits[PREAMBLE + TYPE..], copy, class)?))
    }

    fn noise(n: usize, sigma: f32, seed: u64) -> Vec<Complex32> {
        let mut s = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        (0..n)
            .map(|_| {
                let (r, a) = ((-2.0 * next().max(1e-12).ln()).sqrt() as f32 * sigma, std::f64::consts::TAU * next());
                Complex32::from_polar(r, a as f32)
            })
            .collect()
    }

    /// Noise of one unit a sample (both parts together), and a signal's amplitude for an SNR in its symbol rate.
    fn amp(snr_db: f64, baud: f64, fs: f64) -> f32 {
        (10f64.powf(snr_db / 10.0) * baud / fs).sqrt() as f32
    }
    const UNIT: f32 = std::f32::consts::FRAC_1_SQRT_2;

    #[test]
    fn published_frames_are_read() {
        let all = [
            "aaaaa35f01a0db334d00abad1deadc32758a",
            "aaaaa5980118806638c0d490d4650527d22d",
            "aaaaa5a301c8edff9e4081465a906b3ee8e8",
        ];
        for (i, hex) in all.iter().enumerate() {
            let (copy, p) = read_bits(&published(hex)).unwrap();
            assert_eq!(copy, i);
            assert_eq!((p.id, p.seq, p.payload.as_slice(), p.bit, p.wants_reply), (0x004D_33DB, 0x1A0, &[0xAB, 0xAD, 0x1D, 0xEA][..], None, false));
        }
        let (copy, p) = read_bits(&published("aaaaa06be1a1db334d0000b0c090")).unwrap();
        assert_eq!((copy, p.id, p.seq, p.payload.len(), p.bit, p.wants_reply), (0, 0x004D_33DB, 0x1A1, 0, Some(true), true));
    }

    #[test]
    fn the_transmitter_sends_the_published_frames() {
        let packet = [0x01, 0xA0, 0xDB, 0x33, 0x4D, 0x00, 0xAB, 0xAD, 0x1D, 0xEA, 0xDC, 0x32];
        assert_eq!(bits_of(&packet, 0), published("aaaaa35f01a0db334d00abad1deadc32758a"));
        assert_eq!(bits_of(&packet, 1), published("aaaaa5980118806638c0d490d4650527d22d"));
        assert_eq!(bits_of(&packet, 2), published("aaaaa5a301c8edff9e4081465a906b3ee8e8"));
    }

    #[test]
    fn every_length_comes_back() {
        for n in 1..=12usize {
            let payload: Vec<u8> = (0..n as u8).map(|i| i * 17 + 3).collect();
            for copy in 0..3 {
                let (c, p) = read_bits(&bits_of(&made_up(0x1234_5678, 4095, &payload, n % 2 == 0), copy)).unwrap();
                assert_eq!((c, p.id, p.seq, &p.payload, p.wants_reply), (copy, 0x1234_5678, 4095, &payload, n % 2 == 0));
            }
        }
    }

    #[test]
    fn three_transmissions_make_one_message() {
        let fs = 1e6;
        let center = 868.0e6;
        let mut x = noise((7.0 * fs) as usize, UNIT, 5);
        let p = made_up(0x00AB_CDEF, 77, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12], true);
        // the receiver's clock 5 ppm out, a carrier that drifts
        for (copy, hz) in [868.0512e6, 868.2207e6, 868.1333e6].into_iter().enumerate() {
            let tx = Tx { bits: bits_of(&p, copy), baud: 100.0, offset_hz: hz * (1.0 + 5e-6) - center, drift: 8.0, amp: amp(14.0, 100.0, fs) };
            tx.add_to(&mut x, fs, -(0.13 + 2.3 * copy as f64));
        }
        let r = scan(&x, fs, center).unwrap();
        assert_eq!(r.messages.len(), 1);
        let m = &r.messages[0];
        assert_eq!((m.id, m.seq, m.payload.len(), m.wants_reply, m.copies.as_slice()), (0x00AB_CDEF, 77, 12, true, &[1, 2, 3][..]));
        assert!((m.first_s - 0.135).abs() < 0.01, "{}", m.first_s);
        assert!((m.freq_hz - 868.0512e6 * (1.0 + 5e-6)).abs() < 10.0, "{}", m.freq_hz);
        assert!((m.snr_db - 14.0).abs() < 1.5, "{}", m.snr_db);
        let c = r.constellation.unwrap();
        assert!(c.mer_db > 10.0, "{}", c.mer_db);
    }

    #[test]
    fn the_fast_rate_is_read_in_a_short_capture() {
        let fs = 2e6;
        let center = 902.0e6;
        for seed in 0..4 {
            let mut x = noise((0.5 * fs) as usize, UNIT, 40 + seed);
            let p = made_up(0x0012_3400 + seed as u32, 9, &[0x42], false);
            let tx = Tx { bits: bits_of(&p, 0), baud: 600.0, offset_hz: 171e3 + 9e3 * seed as f64, drift: -20.0, amp: amp(13.0, 600.0, fs) };
            tx.add_to(&mut x, fs, -0.1);
            let r = scan(&x, fs, center).unwrap();
            assert_eq!((r.messages[0].id, r.messages[0].payload.as_slice(), r.messages[0].baud), (0x0012_3400 + seed as u32, &[0x42][..], 600.0));
        }
    }

    /// How weak a frame may be: nine of ten at 11 dB in the symbol rate, −29 dB in a megahertz.
    #[test]
    fn a_weak_frame_is_read() {
        let fs = 500e3;
        let center = 868.13e6;
        let read = (0..10)
            .filter(|&seed| {
                let mut x = noise((2.6 * fs) as usize, UNIT, 100 + seed);
                let p = made_up(0x0055_0000 + seed as u32, 1, &[7, 7, 7, 7], false);
                let tx = Tx { bits: bits_of(&p, seed as usize % 3), baud: 100.0, offset_hz: -80e3 + 15.77e3 * seed as f64, drift: 3.0, amp: amp(11.0, 100.0, fs) };
                tx.add_to(&mut x, fs, -0.61);
                scan(&x, fs, center).is_some_and(|r| r.messages[0].id == 0x0055_0000 + seed as u32)
            })
            .count();
        assert!(read >= 9, "{read}");
    }

    #[test]
    fn two_devices_at_once_beside_a_chirp() {
        let fs = 1e6;
        let center = 868.0e6;
        let mut x = noise((3.0 * fs) as usize, UNIT, 9);
        for (id, hz, db) in [(1u32, 868.190e6, 18.0), (2, 868.1945e6, 38.0)] {
            let tx = Tx { bits: bits_of(&made_up(id, 5, &[id as u8; 4], false), 0), baud: 100.0, offset_hz: hz - center, drift: 0.0, amp: amp(db, 100.0, fs) };
            tx.add_to(&mut x, fs, -0.4 - 0.2 * id as f64);
        }
        // a sweep over 125 kHz on 868.1 MHz every 8 ms, 20 dB over the noise in it
        let a = amp(20.0, 125e3, fs);
        let mut phase = 0f64;
        for (i, v) in x.iter_mut().enumerate() {
            phase += std::f64::consts::TAU * (37.5e3 + 125e3 * (i as f64 / fs / 8e-3).fract()) / fs;
            *v += Complex32::from_polar(a, (phase % std::f64::consts::TAU) as f32);
        }
        let ids: Vec<u32> = scan(&x, fs, center).unwrap().messages.iter().map(|m| m.id).collect();
        assert_eq!(ids, [1, 2]);
    }

    #[test]
    fn nothing_in_noise_carriers_and_bursts() {
        let fs = 1e6;
        let mut x = noise((4.0 * fs) as usize, UNIT, 3);
        assert!(scan(&x, fs, 868.1e6).is_none());
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f64 / fs;
            let mut add = |hz: f64, a: f32| *v += Complex32::from_polar(a, (std::f64::consts::TAU * (hz * t).fract()) as f32);
            add(41_234.5, 0.3);
            add(-12_345.6, 0.02);
            // a remote: 50 ms on, 50 ms off, two tones
            if (t * 20.0) as u32 % 2 == 0 {
                add(if (t * 4000.0) as u32 % 3 == 0 { 60e3 } else { 90e3 }, 0.5);
            }
        }
        assert!(scan(&x, fs, 868.1e6).is_none());
        assert!(scan(&x, fs, 433.92e6).is_none());
    }

    #[test]
    fn the_demo_is_read() {
        let fs = 1e6;
        let center = 868.2e6;
        let mut x = noise((6.0 * fs) as usize, 0.01, 1);
        add_demo(&mut x, fs, center, 25.7);
        let r = scan(&x, fs, center).unwrap();
        assert_eq!((r.messages.len(), r.messages[0].id, r.messages[0].copies.as_slice()), (1, DEMO_ID, &[1, 2, 3][..]));
        // the same in pieces, as the demo's monitor makes it
        let mut y = noise((6.0 * fs) as usize, 0.01, 1);
        for (i, part) in y.chunks_mut(250_000).enumerate() {
            add_demo(part, fs, center, 25.7 + 0.25 * i as f64);
        }
        assert_eq!(scan(&y, fs, center).unwrap().messages[0].copies, [1, 2, 3]);
    }
}
