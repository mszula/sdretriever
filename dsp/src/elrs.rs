//! ExpressLRS below 1 GHz: the link between a remote control and a model aircraft or a drone. The two take turns on one
//! channel after another, in LoRa packets 500 kHz wide without a header, at a steady 25 to 200 packets a second.
//!
//! A packet has 8 bytes with a CRC of 14 bits, or 13 with one of 16. The CRC starts from a number that comes from the
//! phrase its owner paired the two with, and in version 4 also from a counter that grows by one with every packet. So one
//! packet proves nothing by itself. But a CRC can be run backwards from a packet to the number it started from, and the
//! packets of one link have to agree on that number and on the counter: with four of them chance is out.
//!
//! Whoever has that number is a step closer to taking the aircraft over, so it never leaves this file: a report says that
//! there is a link, how fast it is and how often the aircraft answers. The positions of the sticks are not read.
//!
//! The format, the rates and the channels are from ExpressLRS's own source (GPL-3.0). LoRa without a header is as in
//! `lora.rs`; how long the packets come out agrees with the times ExpressLRS gives for them. Not read: the rates at SF5
//! and in FSK, which only the newest modules have, and everything on 2.4 GHz, where LoRa's bits are interleaved in a way
//! that its maker has not published.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::lora;

const BW: f64 = 500e3;
/// LoRa's sync word for private networks.
const SYNC_WORD: u8 = 0x12;

/// The channels of each region: the first and the last, MHz, and how many. Version 3 had others in Europe.
const REGIONS: [(f64, f64, usize); 11] = [
    (863.275, 869.575, 13),
    (865.275, 869.575, 13),
    (865.375, 866.95, 4),
    (903.5, 926.9, 40),
    (902.7, 927.3, 42),
    (915.5, 926.9, 20),
    (920.5, 924.7, 8),
    (433.1, 434.45, 3),
    (433.42, 434.42, 3),
    (433.25, 438.0, 8),
    (423.5, 438.0, 20),
];

/// What a rate looks like on the air.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    sf: u8,
    /// 3 and 4 for 4/7 and 4/8.
    cr: u8,
    len: usize,
    /// From one packet to the next, s.
    every: f64,
    preamble: usize,
    /// Packets on one channel before the next.
    hop: i64,
}

const fn shape(sf: u8, cr: u8, len: usize, every: f64, preamble: usize, hop: i64) -> Shape {
    Shape { sf, cr, len, every, preamble, hop }
}

/// The last is one half of a link that uses 2.4 GHz at the same time.
const SHAPES: [Shape; 6] = [
    shape(6, 3, 8, 5e-3, 8, 4),
    shape(6, 4, 13, 10e-3, 8, 4),
    shape(7, 3, 8, 10e-3, 8, 4),
    shape(8, 3, 8, 20e-3, 10, 4),
    shape(9, 3, 8, 40e-3, 10, 2),
    shape(6, 4, 8, 1.0 / 150.0, 12, 4),
];

const RC: u8 = 0;
const SYNC: u8 = 2;

#[derive(Clone, Debug, Serialize)]
pub struct Link {
    /// 3 or 4: the two don't understand each other.
    pub version: u8,
    pub packets_per_s: f64,
    /// Bytes in a packet: 8, or 13 with more channels at full resolution.
    pub bytes: usize,
    /// The aircraft answers in one slot of this many; 0 when it never does. None until the remote said so.
    pub telemetry: Option<u16>,
    /// Packets read that agreed with each other.
    pub packets: usize,
    /// The channels they were on, Hz.
    pub channels: Vec<f64>,
    /// Each packet: when it began, s from the start of the capture, and on which channel, Hz.
    pub heard: Vec<(f64, f64)>,
    pub first_s: f64,
    /// How long one packet lasts, s.
    pub packet_s: f64,
    /// Signal to noise in the channel, dB, of the packet in the middle.
    pub snr_db: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub links: Vec<Link>,
}

impl Link {
    /// Where its packets were, for a search that should leave them out: a little more than a channel, for what a strong
    /// one spills over.
    pub fn known(&self, center_hz: f64) -> impl Iterator<Item = lora::Known> {
        let (len, half) = (self.packet_s, 0.6 * BW);
        self.heard.iter().map(move |&(at, hz)| lora::Known { from_s: at, to_s: at + len, lo_hz: hz - center_hz - half, hi_hz: hz - center_hz + half })
    }
}

/// Whether a band has one of the channels in it.
pub fn in_range(lo_hz: f64, hi_hz: f64) -> bool {
    REGIONS.iter().any(|&(a, b, _)| lo_hz < b * 1e6 + BW / 2.0 && hi_hz > a * 1e6 - BW / 2.0)
}

/// The channels whose whole width a capture holds, Hz.
fn channels(fs: f64, center_hz: f64) -> Vec<f64> {
    let mut out: Vec<f64> = REGIONS
        .iter()
        .flat_map(|&(a, b, n)| (0..n).map(move |i| (a + (b - a) * i as f64 / (n - 1) as f64) * 1e6))
        .filter(|f| (f - center_hz).abs() + 0.55 * BW < fs / 2.0)
        .collect();
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() < 1e3);
    out
}

// ---------- the check ----------

/// Width and polynomial of the CRC of a packet of `len` bytes.
fn code(len: usize) -> (u32, u16) {
    if len == 8 { (14, 0x2E57) } else { (16, 0x3D65) }
}

fn mask(w: u32) -> u16 {
    ((1u32 << w) - 1) as u16
}

fn crc(data: &[u8], (w, poly): (u32, u16), init: u16) -> u16 {
    let mut r = init & mask(w);
    for bit in data.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i & 1) as u16)) {
        let out = r >> (w - 1) & 1 ^ bit;
        r = r << 1 & mask(w) ^ if out == 1 { poly } else { 0 };
    }
    r
}

/// The number a packet's CRC started from. Both polynomials end in a one, so the last bit of the register tells whether
/// the polynomial went in, and every step can be undone.
fn start(data: &[u8], (w, poly): (u32, u16), end: u16) -> u16 {
    let mut r = end;
    for bit in data.iter().rev().flat_map(|b| (0..8).map(move |i| (b >> i & 1) as u16)) {
        let out = r & 1;
        r = (r ^ if out == 1 { poly } else { 0 }) >> 1 | (out ^ bit) << (w - 1);
    }
    r
}

/// The bytes a CRC covers and the CRC as sent. In the short packets its top six bits share the first byte with the type.
fn split(p: &[u8]) -> (Vec<u8>, u16) {
    let mut data = p.to_vec();
    if p.len() == 8 {
        let low = data.pop().unwrap_or(0) as u16;
        let high = (data[0] >> 2) as u16;
        data[0] &= 3;
        (data, high << 8 | low)
    } else {
        let high = data.pop().unwrap_or(0) as u16;
        let low = data.pop().unwrap_or(0) as u16;
        (data, high << 8 | low)
    }
}

/// A packet as one of the shapes, and what its CRC may have started from.
#[derive(Clone, Debug)]
struct Got {
    at_s: f64,
    freq_hz: f64,
    snr_db: f64,
    bytes: Vec<u8>,
    /// With the place in the hop counted in as well (1–4), as version 3 does with the sticks in one of its modes; first
    /// without it.
    starts: [u16; 5],
}

impl Got {
    fn new(at_s: f64, freq_hz: f64, snr_db: f64, bytes: Vec<u8>) -> Self {
        let c = code(bytes.len());
        let (mut data, sent) = split(&bytes);
        let first = data[0];
        let starts = std::array::from_fn(|h| {
            data[0] = first | if bytes.len() == 8 { (h as u8) << 2 } else { 0 };
            start(&data, c, sent)
        });
        Self { at_s, freq_hz, snr_db, bytes, starts }
    }

    fn kind(&self) -> u8 {
        self.bytes[0] & 3
    }
}

/// How the packets of a link count.
#[derive(Clone, Copy, Debug)]
enum Count {
    /// Version 4: the counter as it was at the reference packet.
    Four(u8),
    /// Version 3, plain.
    Three,
    /// Version 3 with the place in the hop, as it was at the reference packet.
    ThreeWide(i64),
}

/// What packet `g`, `slot` packets after the reference, says the link's own number is.
fn number(g: &Got, slot: i64, count: Count, hop: i64) -> Option<u16> {
    match count {
        Count::Four(at) => {
            let n = (at as i64 + slot).rem_euclid(256) as u8;
            match g.kind() {
                // this one carries the counter itself
                SYNC => (g.bytes[2] == n).then_some(g.starts[0]),
                _ => Some(g.starts[0] ^ n as u16),
            }
        }
        Count::ThreeWide(at) if g.kind() == RC => Some(g.starts[1 + (at + slot).rem_euclid(hop) as usize]),
        _ => Some(g.starts[0]),
    }
}

/// Packets that agree with each other, as links; `got` keeps the rest.
fn links(got: &mut Vec<Got>, s: Shape) -> Vec<Link> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < got.len() {
        let Some((version, of)) = agree(got, k, s) else {
            k += 1;
            continue;
        };
        let mut mine: Vec<Got> = Vec::with_capacity(of.len());
        for &i in of.iter().rev() {
            mine.push(got.remove(i));
        }
        mine.reverse();
        out.push(link(&mine, version, s));
    }
    out
}

/// The packets that share a link with packet `k`: the version and which ones.
fn agree(got: &[Got], k: usize, s: Shape) -> Option<(u8, Vec<usize>)> {
    // the two sides keep one beat, though the aircraft's own packets may come a little off it
    let slots: Vec<(usize, i64)> = got
        .iter()
        .enumerate()
        .filter_map(|(i, g)| {
            let n = (g.at_s - got[k].at_s) / s.every;
            ((n - n.round()).abs() < 0.08).then_some((i, n.round() as i64))
        })
        .collect();
    let need = 4.max(slots.len() / 8);
    if slots.len() < need {
        return None;
    }
    let with = |count: Count| -> Vec<usize> {
        let Some(me) = number(&got[k], 0, count, s.hop) else { return Vec::new() };
        slots.iter().filter(|&&(i, n)| number(&got[i], n, count, s.hop) == Some(me)).map(|&(i, _)| i).collect()
    };
    let threes = (0..if s.len == 8 { s.hop } else { 0 }).map(Count::ThreeWide).chain([Count::Three]).map(|c| (3, with(c)));
    let fours = (0..=255).map(Count::Four).map(|c| (4, with(c)));
    let (version, of) = threes.chain(fours).max_by_key(|(_, of)| of.len())?;
    // one packet sent over and over agrees with itself
    let mut different: Vec<&[u8]> = of.iter().map(|&i| got[i].bytes.as_slice()).collect();
    different.sort();
    different.dedup();
    (of.len() >= need && different.len() >= 3).then_some((version, of))
}

fn link(of: &[Got], version: u8, s: Shape) -> Link {
    let mut channels: Vec<f64> = of.iter().map(|g| g.freq_hz).collect();
    channels.sort_by(f64::total_cmp);
    channels.dedup();
    let mut snr: Vec<f64> = of.iter().map(|g| g.snr_db).collect();
    snr.sort_by(f64::total_cmp);
    // the remote says it now and then: none, 1:128, 1:64 … 1:2
    let telemetry = of.iter().rev().find(|g| g.kind() == SYNC).map(|g| {
        let v = g.bytes[if version == 4 { 4 } else { 3 }] >> 1 & 7;
        if v == 0 { 0 } else { 256 >> v }
    });
    let packet_s = airtime(s);
    Link {
        version,
        packets_per_s: (1.0 / s.every).round(),
        bytes: s.len,
        telemetry,
        packets: of.len(),
        channels,
        heard: of.iter().map(|g| (g.at_s, g.freq_hz)).collect(),
        first_s: of.iter().map(|g| g.at_s).fold(f64::MAX, f64::min),
        packet_s,
        snr_db: snr[snr.len() / 2],
    }
}

fn symbol(s: Shape) -> f64 {
    (1u64 << s.sf) as f64 / BW
}

fn airtime(s: Shape) -> f64 {
    (s.preamble as f64 + 4.25 + lora::bare_symbols(s.len, s.sf as usize, s.cr) as f64) * symbol(s)
}

// ---------- the receiver ----------

/// A row of the spectrum, s: a packet takes 4 ms or more.
const ROW_S: f64 = 1e-3;
/// A channel is worth a look this far over the noise (−4 dB); below it hardly a packet could be read.
const LEVEL: f32 = 0.4;
/// Stretches read in one go: some four seconds of a link.
const MOST: usize = 160;

/// Stretches where a channel is filled from side to side: the channel and the samples.
fn stretches(len: usize, fs: f64, center_hz: f64, read: &impl Fn(usize, &mut [Complex32])) -> Vec<(f64, usize, usize)> {
    let channels = channels(fs, center_hz);
    let m = ((fs / 12e3) as usize).next_power_of_two().max(64);
    let bin = fs / m as f64;
    let row = (ROW_S * fs) as usize;
    let rows = len / row;
    if channels.is_empty() || rows < 6 {
        return Vec::new();
    }
    let fft = FftPlanner::new().plan_fft_forward(m);
    let win = crate::sweep::hann(m);
    // every other window is enough to tell
    let looks = (row / (2 * m)).max(1);
    let mut p = vec![0f32; rows * m];
    let mut buf = vec![Complex32::default(); m];
    for (r, p) in p.chunks_exact_mut(m).enumerate() {
        for l in 0..looks {
            read(r * row + 2 * l * m, &mut buf);
            for (b, &w) in buf.iter_mut().zip(&win) {
                *b *= w;
            }
            fft.process(&mut buf);
            for (i, p) in p.iter_mut().enumerate() {
                *p += buf[(i + m - m / 2) % m].norm_sqr();
            }
        }
    }
    // the noise of each bin: low among its rows, brought up to where the mean of noise lies above that
    let k = looks as f64;
    let below = (1.0 - 1.0 / (9.0 * k) - 0.8416 * (1.0 / (9.0 * k)).sqrt()).powi(3).max(0.05) as f32;
    let floor: Vec<f32> = (0..m)
        .map(|c| {
            let mut v: Vec<f32> = (0..rows).map(|r| p[r * m + c]).collect();
            let i = v.len() / 5;
            *v.select_nth_unstable_by(i, f32::total_cmp).1 / below + 1e-20
        })
        .collect();
    let column = |hz: f64| ((hz - center_hz) / bin + m as f64 / 2.0).round().clamp(0.0, m as f64 - 1.0) as usize;
    let mean = |r: usize, a: usize, b: usize| (a..=b).map(|c| p[r * m + c] / floor[c] - 1.0).sum::<f32>() / (b + 1 - a) as f32;
    let mut out: Vec<(f64, usize, usize)> = Vec::new();
    for &f in &channels {
        let (a, b) = (column(f - 200e3), column(f + 200e3));
        let on: Vec<bool> = (0..rows).map(|r| mean(r, a, b) > LEVEL).collect();
        let mut r0 = 0;
        while r0 < rows {
            if !on[r0] {
                r0 += 1;
                continue;
            }
            let mut r1 = r0;
            // a weak one drops under the level for a moment
            while let Some(d) = (1..=3).find(|d| on.get(r1 + d) == Some(&true)) {
                r1 += d;
            }
            let run = (r0, r1);
            r0 = r1 + 1;
            if run.1 - run.0 < 2 {
                continue;
            }
            // a chirp fills the channel evenly, and this is the channel in its middle
            let (lo, hi) = (column(f - 450e3), column(f + 450e3));
            let spec: Vec<f32> = (lo..=hi).map(|c| (run.0..=run.1).map(|r| p[r * m + c] / floor[c] - 1.0).sum::<f32>() / (run.1 - run.0 + 1) as f32).collect();
            let level = spec[a - lo..=b - lo].iter().sum::<f32>() / (b + 1 - a) as f32;
            let filled = spec[a - lo..=b - lo].windows(3).filter(|w| w.iter().sum::<f32>() > level).count();
            if (filled as f64) < 0.8 * (b - a - 1) as f64 {
                continue;
            }
            // half of the level at the edges of the channel, whichever neighbours it has
            let edge = |from: usize, step: isize| {
                let mut c = from as isize;
                while c > 0 && c + 1 < spec.len() as isize && (spec[(c - 1) as usize] + spec[c as usize] + spec[(c + 1) as usize]) / 3.0 > level / 2.0 {
                    c += step;
                }
                c as f64 + lo as f64
            };
            let middle = ((edge(a - lo, -1) + edge(b - lo, 1)) / 2.0 - m as f64 / 2.0) * bin + center_hz;
            let nearest = channels.iter().copied().min_by(|x, y| (x - middle).abs().total_cmp(&(y - middle).abs())).unwrap_or(f);
            if nearest != f {
                continue;
            }
            out.push((f, run.0.saturating_sub(3) * row, ((run.1 + 4) * row).min(len)));
        }
    }
    out.sort_by_key(|s| s.1);
    out.truncate(MOST);
    out
}

fn scan_by(len: usize, fs: f64, center_hz: f64, read: impl Fn(usize, &mut [Complex32])) -> Option<Report> {
    let channels = channels(fs, center_hz);
    let mut got: Vec<Vec<Got>> = vec![Vec::new(); SHAPES.len()];
    let more = |sf: u8| SHAPES.iter().filter(|s| s.sf == sf).map(|s| lora::bare_symbols(s.len, sf as usize, s.cr) - 8).max().unwrap_or(0);
    let sfs = [6, 7, 8, 9].map(|sf| (sf, more(sf)));
    for (f, a, b) in stretches(len, fs, center_hz, &read) {
        let mut x = vec![Complex32::default(); b - a];
        read(a, &mut x);
        for p in lora::bare(&x, fs, f - center_hz, BW, &sfs) {
            let hz = center_hz + p.offset_hz;
            // two crystals at their worst
            let Some(&at) = channels.iter().min_by(|x, y| (*x - hz).abs().total_cmp(&(*y - hz).abs())).filter(|c| (*c - hz).abs() < 45e3) else { continue };
            if p.sync_word != Some(SYNC_WORD) {
                continue;
            }
            for (s, got) in SHAPES.iter().zip(&mut got).filter(|(s, _)| s.sf == p.sf) {
                let Some(bytes) = lora::bare_payload(&p.symbols, p.sf as usize, s.cr, s.len) else { continue };
                let begins = a as f64 / fs + p.at_s - (s.preamble as f64 + 4.25) * symbol(*s);
                if got.iter().all(|g| (g.at_s - begins).abs() > symbol(*s) * 4.0) {
                    got.push(Got::new(begins, at, p.snr_db as f64, bytes));
                }
            }
        }
    }
    let mut links: Vec<Link> = SHAPES.iter().zip(&mut got).flat_map(|(&s, got)| links(got, s)).collect();
    links.sort_by(|a, b| a.first_s.total_cmp(&b.first_s));
    (!links.is_empty()).then_some(Report { links })
}

/// The links heard in a capture centred on `center_hz`.
pub fn scan(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    scan_by(iq.len(), fs, center_hz, |at, out| out.copy_from_slice(&iq[at..at + out.len()]))
}

/// The same over the bytes of a radio (a stretch of the device monitor).
pub fn scan_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Option<Report> {
    scan_by(cs8.len() / 2, fs, center_hz, |at, out| {
        for (o, b) in out.iter_mut().zip(cs8[2 * at..].chunks_exact(2)) {
            *o = Complex32::new(b[0] as i8 as f32 / 128.0, b[1] as i8 as f32 / 128.0);
        }
    })
}

// ---------- a synthetic link, for tests and the demo ----------

/// Both ends of a link. The order of its channels is not ExpressLRS's, which follows from the owner's phrase.
#[derive(Clone, Debug)]
pub struct Tx {
    pub version: u8,
    /// One of `SHAPES`.
    pub rate: usize,
    /// Made up.
    pub number: u16,
    /// One of `REGIONS`.
    pub region: usize,
    /// The aircraft answers in one slot of `1 << (8 − this)`; 0 for never.
    pub telemetry: u8,
    /// Version 3 only: the place in the hop is in the CRC.
    pub wide: bool,
    pub ppm: f64,
    pub amp: f32,
    /// The aircraft's own.
    pub answer_ppm: f64,
    pub answer_amp: f32,
}

impl Tx {
    /// Packet number `k` of the link.
    fn packet(&self, k: i64) -> (Vec<u8>, bool) {
        let s = SHAPES[self.rate];
        let n = k.rem_euclid(256) as u8;
        let answer = self.telemetry > 0 && k.rem_euclid(256 >> self.telemetry) == 0;
        let mut p = vec![0u8; s.len - if s.len == 8 { 1 } else { 2 }];
        // the sticks move slowly, and the switches take turns
        let stick = (512.0 + 300.0 * (k as f64 * s.every).sin()) as u16;
        p[0] = if answer { 1 } else { RC };
        p[1..3].copy_from_slice(&stick.to_le_bytes());
        p[3] = 0x5A;
        p[6] = (k.rem_euclid(8) as u8) << 4 | 0x80;
        if !answer && k.rem_euclid(200) == 1 {
            p[0] = SYNC;
            let flags = self.telemetry << 1;
            let id = self.number.to_be_bytes();
            p[1..7].copy_from_slice(&if self.version == 4 { [3, n, 5, flags, id[0], id[1]] } else { [3, n, flags, 0x77, id[0], id[1]] });
        }
        let c = code(s.len);
        let from = if self.version == 4 && p[0] != SYNC { self.number ^ n as u16 } else { self.number };
        let mut data = p.clone();
        if self.wide && s.len == 8 && p[0] == RC {
            data[0] |= (k.rem_euclid(s.hop) as u8 + 1) << 2;
        }
        let r = crc(&data, c, from);
        if s.len == 8 {
            p[0] |= ((r >> 8) as u8) << 2;
            p.push(r as u8);
        } else {
            p.extend(r.to_le_bytes());
        }
        (p, answer)
    }

    /// Adds what the link sends while `x` lasts, `t0` seconds into its life.
    pub fn add_to(&self, x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
        let s = SHAPES[self.rate];
        let (a, b, n) = REGIONS[self.region];
        let tx = lora::Tx { sf: s.sf, bw: BW, cr: s.cr, sync_word: SYNC_WORD, preamble: s.preamble, crc: false, inverted: false };
        let end = t0 + x.len() as f64 / fs;
        for k in (t0 / s.every).floor() as i64 - 1..=(end / s.every).ceil() as i64 {
            let at = (k.div_euclid(s.hop) * 7 + 3 * k.div_euclid(s.hop * n as i64)).rem_euclid(n as i64);
            let hz = (a + (b - a) * at as f64 / (n - 1) as f64) * 1e6;
            if (hz - center_hz).abs() > fs / 2.0 - 0.5 * BW {
                continue;
            }
            let (p, answer) = self.packet(k);
            let (ppm, amp) = if answer { (self.answer_ppm, self.answer_amp) } else { (self.ppm, self.amp) };
            let syms = lora::bare_chirps(&p, s.sf as usize, s.cr);
            tx.add_symbols(x, fs, k as f64 * s.every - t0, &syms, hz - center_hz, hz, ppm, amp);
        }
    }
}

/// The demo's drone, in Europe's band at 50 packets a second.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    let tx = Tx { version: 4, rate: 3, number: 0x2A51, region: 0, telemetry: 4, wide: false, ppm: 2.0, amp: 0.02, answer_ppm: -5.0, answer_amp: 0.012 };
    tx.add_to(x, fs, center_hz, t0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(x: &mut [Complex32], sigma: f32, seed: u64) {
        let mut s = seed | 1;
        let mut uniform = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 11) as f64 / (1u64 << 53) as f64
        };
        for v in x {
            let (r, a) = ((-2.0 * (1.0 - uniform()).ln()).sqrt() as f32 * sigma, 2.0 * std::f64::consts::PI * uniform());
            *v += Complex32::from_polar(r, a as f32);
        }
    }

    fn tx(version: u8, rate: usize) -> Tx {
        Tx { version, rate, number: 0x1B3C, region: 0, telemetry: 3, wide: false, ppm: 4.0, amp: 0.1, answer_ppm: -7.0, answer_amp: 0.08 }
    }

    fn capture(links: &[Tx], fs: f64, center_hz: f64, seconds: f64, sigma: f32) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (seconds * fs) as usize];
        for l in links {
            l.add_to(&mut x, fs, center_hz, 77.3);
        }
        noise(&mut x, sigma, 5);
        x
    }

    #[test]
    fn a_crc_runs_backwards() {
        for len in [8, 13] {
            let c = code(len);
            let data: Vec<u8> = (0..len as u8 - 2).map(|i| i.wrapping_mul(73) ^ 0x35).collect();
            for init in [0u16, 1, 0x1B3C, 0x3FFF] {
                assert_eq!(start(&data, c, crc(&data, c, init)), init);
            }
        }
    }

    /// ExpressLRS computes it a byte at a time from a table.
    #[test]
    fn the_crc_is_the_one_of_the_firmware() {
        for len in [8, 13] {
            let (w, poly) = code(len);
            let table: Vec<u16> = (0..256u16)
                .map(|i| {
                    let mut r = i << (w - 8);
                    for _ in 0..8 {
                        r = r << 1 ^ if r & 1 << (w - 1) != 0 { poly } else { 0 };
                    }
                    r
                })
                .collect();
            let data = [0x01u8, 0x9C, 0x44, 0xE0, 0x17, 0x5B, 0x80];
            let theirs = data.iter().fold(0x1B3Cu16, |r, &b| r << 8 ^ table[((r >> (w - 8) ^ b as u16) & 0xFF) as usize]) & mask(w);
            assert_eq!(crc(&data, (w, poly), 0x1B3C), theirs);
        }
    }

    /// How long a packet of each rate takes, from ExpressLRS's own table, µs.
    #[test]
    fn packets_last_as_long_as_the_firmware_says() {
        for (s, us) in SHAPES.iter().zip([4380.0, 6690.0, 8770.0, 18560.0, 29950.0]) {
            assert!((airtime(*s) * 1e6 - us).abs() < 6.0, "{s:?}: {}", airtime(*s) * 1e6);
        }
    }

    #[test]
    fn every_rate_of_both_versions() {
        let (fs, centre) = (4e6, 867.2e6);
        for version in [3, 4] {
            for (rate, s) in SHAPES.iter().enumerate() {
                let seconds = if s.sf == 9 { 2.2 } else { 1.3 };
                let r = scan(&capture(&[tx(version, rate)], fs, centre, seconds, 0.1), fs, centre).unwrap_or_else(|| panic!("nothing at rate {rate} of version {version}"));
                assert_eq!(r.links.len(), 1, "rate {rate}: {:?}", r.links);
                let l = &r.links[0];
                assert_eq!((l.version, l.packets_per_s, l.bytes), (version, (1.0 / s.every).round(), s.len));
                assert!(l.channels.len() >= 4 && l.packets >= 8, "{l:?}");
                assert!(l.telemetry.is_none_or(|t| t == 32), "{l:?}");
            }
        }
    }

    #[test]
    fn how_often_the_aircraft_answers() {
        let (fs, centre) = (8e6, 866.4e6);
        let r = scan(&capture(&[tx(4, 0)], fs, centre, 1.5, 0.1), fs, centre).unwrap();
        assert_eq!(r.links[0].telemetry, Some(32));
        let silent = Tx { telemetry: 0, ..tx(3, 0) };
        let r = scan(&capture(&[silent], fs, centre, 1.5, 0.1), fs, centre).unwrap();
        assert_eq!(r.links[0].telemetry, Some(0));
    }

    #[test]
    fn version_3_with_the_place_in_the_hop() {
        let (fs, centre) = (4e6, 867.2e6);
        let r = scan(&capture(&[Tx { wide: true, ..tx(3, 2) }], fs, centre, 1.3, 0.1), fs, centre).unwrap();
        assert_eq!((r.links.len(), r.links[0].version), (1, 3));
        assert!(r.links[0].packets > 30, "{:?}", r.links[0]);
    }

    #[test]
    fn two_links_at_once_in_america() {
        let (fs, centre) = (8e6, 915.1e6);
        let a = Tx { region: 3, ..tx(4, 0) };
        let b = Tx { region: 3, number: 0x0777, ppm: -9.0, amp: 0.06, ..tx(4, 3) };
        let r = scan(&capture(&[a, b], fs, centre, 1.6, 0.1), fs, centre).unwrap();
        let mut rates: Vec<f64> = r.links.iter().map(|l| l.packets_per_s).collect();
        rates.sort_by(f64::total_cmp);
        assert_eq!(rates, [50.0, 200.0], "{:?}", r.links);
    }

    /// The same packets as in the sensitivity tables of the chips: at SF7 they read down to some −7 dB in the channel.
    #[test]
    fn weak_links() {
        let (fs, centre) = (4e6, 867.2e6);
        for (rate, snr_db) in [(0, 0.0), (2, -2.0), (3, -2.0)] {
            let amp = 0.1 * (2.0 * 10f64.powf(snr_db / 10.0) * BW / fs).sqrt() as f32;
            let r = scan(&capture(&[Tx { amp, answer_amp: amp, ..tx(4, rate) }], fs, centre, 1.6, 0.1), fs, centre);
            let r = r.unwrap_or_else(|| panic!("nothing at rate {rate} and {snr_db} dB"));
            assert!((r.links[0].snr_db - snr_db).abs() < 2.5, "{:?}", r.links);
        }
    }

    /// `cargo test --release --lib elrs::tests::sensitivity -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn sensitivity() {
        let (fs, centre) = (4e6, 867.2e6);
        for (rate, s) in SHAPES.iter().enumerate() {
            for snr_db in [6.0, 3.0, 0.0, -2.0, -4.0, -6.0] {
                let amp = 0.1 * (2.0 * 10f64.powf(snr_db / 10.0) * BW / fs).sqrt() as f32;
                let r = scan(&capture(&[Tx { amp, answer_amp: amp, ..tx(4, rate) }], fs, centre, 2.0, 0.1), fs, centre);
                let l = r.map(|r| r.links[0].clone());
                println!("SF{} {:3} /s {snr_db:4} dB: {:?}", s.sf, (1.0 / s.every).round(), l.map(|l| (l.packets, l.channels.len(), l.snr_db)));
            }
        }
    }

    /// Without a link: noise, other LoRa on the same channels, and a header-less packet repeated.
    #[test]
    fn nothing_else_is_a_link() {
        let (fs, centre) = (4e6, 867.2e6);
        assert!(scan(&capture(&[], fs, centre, 1.5, 0.2), fs, centre).is_none());
        for sf in 7..=9 {
            let mut x = capture(&[], fs, centre, 1.5, 0.05);
            let t = lora::Tx { sf, bw: BW, cr: 3, sync_word: SYNC_WORD, preamble: 8, crc: true, inverted: false };
            for k in 0..14 {
                t.add_to(&mut x, fs, 0.02 + 0.1 * k as f64, &[k, 0x11, 0x52, 3, 9, k ^ 0x3C, 7, 1, 0, 4], 275e3, centre, 3.0, 0.2);
            }
            assert!(scan(&x, fs, centre).is_none(), "SF{sf}");
            let mut x = capture(&[], fs, centre, 1.5, 0.05);
            let same = lora::bare_chirps(&[4, 8, 15, 16, 23, 42, 108, 7], sf as usize, 3);
            for k in 0..30 {
                t.add_symbols(&mut x, fs, 0.02 + 0.04 * k as f64, &same, 275e3, centre, 3.0, 0.2);
            }
            assert!(scan(&x, fs, centre).is_none(), "SF{sf}, one packet repeated");
        }
    }

    /// Sensors and nodes on the same band are still read when the search for them leaves the link's packets out.
    #[test]
    fn lora_beside_a_link() {
        let (fs, centre) = (4e6, 868e6);
        let mut x = capture(&[Tx { amp: 0.03, answer_amp: 0.02, ..tx(4, 3) }], fs, centre, 4.0, 0.005);
        lora::add_demo(&mut x, fs, centre, 10.0, (10.0, 20.0));
        let r = scan(&x, fs, centre).unwrap();
        let known: Vec<lora::Known> = r.links.iter().flat_map(|l| l.known(centre)).collect();
        assert!(known.len() > 60, "{}", known.len());
        let found = lora::scan_by(x.len(), fs, -1.8e6, 1.8e6, &known, |at, out: &mut [Complex32]| out.copy_from_slice(&x[at..at + out.len()]));
        let good = |p: &&lora::Packet| p.crc_ok == Some(true);
        let mut alone = capture(&[], fs, centre, 4.0, 0.005);
        lora::add_demo(&mut alone, fs, centre, 10.0, (10.0, 20.0));
        let without = lora::scan(&alone, fs, -1.8e6, 1.8e6);
        assert!(without.iter().filter(good).count() >= 2);
        assert_eq!(found.iter().filter(good).count(), without.iter().filter(good).count(), "{} in all", found.len());
    }

    /// Nothing that would help to join the link may be in what the app gets.
    #[test]
    fn the_number_stays_here() {
        let (fs, centre) = (4e6, 867.2e6);
        let r = scan(&capture(&[tx(4, 0)], fs, centre, 1.0, 0.1), fs, centre).unwrap();
        let said = format!("{r:?}").to_lowercase();
        assert!(!said.contains(&0x1B3C.to_string()) && !said.contains("1b3c"));
    }
}
