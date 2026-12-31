//! Horus Binary, what radio amateurs' high-altitude balloons send, mostly around 434 MHz: position, height and whatever
//! else the tracker measures, in packets of a few seconds. Four tones at 100 symbols a second, 270 Hz apart by custom, the
//! lowest for 00 and the highest for 11.
//!
//! A packet is a preamble that steps through the tones, the unique word "$$", and the payload with a Golay code (23,12)
//! over it, interleaved and scrambled as a whole. Nothing says how long the payload is, so every length is tried, and the
//! payload's own CRC-16 tells. Version 1 has 22 bytes, version 2 has 32: fixed fields, and a number for a name, which a
//! list on the internet turns into a callsign (the app doesn't ask for it). Version 3 has 32 to 128 bytes of ASN.1 in
//! unaligned packed encoding, with the callsign inside and most fields left out where a tracker has nothing to say.
//!
//! The format is the one of Project Horus' horusdemodlib (its wiki, horus_l2.c and HorusBinaryV3.asn1), whose published
//! packets are among the tests; the code is our own.

use std::sync::{Arc, LazyLock};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::dmr::crc_ccitt;
use crate::filter::{ComplexDecimator, lowpass};
use crate::sonde::{Fix, Frame, demo_flight, fm};
use crate::voice::golay24;

pub const BAUD: f64 = 100.0;
/// What trackers use unless told otherwise, Hz.
pub const SPACING_HZ: f64 = 270.0;
/// Spacings searched for, Hz. A tone is about 100 Hz wide, so each stands for those around it.
const SPACINGS: [f64; 5] = [225.0, 247.0, 270.0, 297.0, 325.0];
/// How far from the channel's centre the tones may be, Hz: trackers are a few kHz off, and so are radios.
const REACH_HZ: f64 = 5_200.0;
/// The tones before the payload: 8 bytes of preamble and the two of the unique word.
const PREAMBLE: usize = 32;
const LEAD: usize = PREAMBLE + 8;
const UNIQUE: [usize; 8] = [0, 2, 1, 0, 0, 2, 1, 0];
/// The search looks at the end of the preamble and the unique word; this much of the power has to be in their tones. Noise
/// has a quarter there, give or take a twentieth.
const SEARCH: usize = 16;
const FOUND: f32 = 0.56;
/// So many of the forty symbols of the whole lead have their own tone the strongest before the app says that a balloon is
/// there. What is no lead gets to about twenty.
const SURE: usize = 30;
/// How far ahead the best place is looked for, symbols: the preamble alone fits half of it, 8 and 4 symbols early.
const NEAR: usize = 10;
/// Rows of the search's spectrogram in a symbol.
const HOPS: usize = 4;
const FFT: usize = 512;
/// How well the bits have to agree with the code words nearest to them, 0-1. What is no packet gets to about 0.75.
const AGREE: f32 = 0.83;
/// Payloads, bytes.
const SIZES: [usize; 6] = [22, 32, 48, 64, 96, 128];

/// The tone of symbol `k` of the lead.
fn lead(k: usize) -> usize {
    if k < PREAMBLE { k % 4 } else { UNIQUE[k - PREAMBLE] }
}

// ---------- the code ----------

const fn words(payload: usize) -> usize {
    (payload * 8).div_ceil(12)
}

/// Bytes on the air after the unique word: the payload and 11 bits of parity for each 12 of it.
const fn coded(payload: usize) -> usize {
    payload + (words(payload) * 11).div_ceil(8)
}

/// How far the interleaver moves each bit on: the prime after the golden section, chosen by hand for the first two.
fn step(bits: usize) -> usize {
    let prime = |n: usize| (2..).take_while(|d| d * d <= n).all(|d| n % d != 0);
    match bits {
        344 => 337,
        504 => 389,
        _ => (bits * 100 / 162 + 1..).find(|&n| prime(n)).unwrap(),
    }
}

/// For each bit of the coded payload (highest first in its byte) where it is on the air, and whether the scrambler turns it
/// over. Both count bits from the lowest of each byte.
fn places(payload: usize) -> Vec<(usize, bool)> {
    let n = coded(payload) * 8;
    let mut state = 0x4A80u32;
    let scrambler: Vec<bool> = (0..n)
        .map(|_| {
            let out = (state >> 1 ^ state) & 1;
            state = state >> 1 | out << 14;
            out == 1
        })
        .collect();
    let b = step(n);
    (0..n)
        .map(|i| {
            let at = b * (i ^ 7) % n;
            (at ^ 7, scrambler[at])
        })
        .collect()
}

/// The parity bits of 12 data bits.
static PARITY: LazyLock<Vec<u16>> = LazyLock::new(|| (0..4096).map(|d| (golay24(d) >> 1 & 0x7FF) as u16).collect());

/// Bits past the last full word sit one place above the bottom of a word of their own.
fn field(left: usize) -> u32 {
    if left < 12 { 1 } else { 0 }
}

/// The payload nearest to soft bits off the air (positive for a one), and how well they agree with it.
fn unpack(soft: &[f32], payload: usize) -> (Vec<u8>, f32) {
    let bits: Vec<f32> = places(payload).iter().map(|&(at, turned)| if turned { -soft[at] } else { soft[at] }).collect();
    let (data, parity) = bits.split_at(payload * 8);
    let mut out = vec![0u8; payload];
    let (mut agree, mut all) = (0f32, 0f32);
    for (w, (d, p)) in data.chunks(12).zip(parity.chunks(11)).enumerate() {
        let sums = |l: &[f32]| {
            // of every pattern of these bits, the last one lowest
            let mut s = vec![-l.iter().sum::<f32>()];
            for v in l.iter().rev() {
                s.extend_from_within(..);
                let half = s.len() / 2;
                s[half..].iter_mut().for_each(|x| *x += 2.0 * v);
            }
            s
        };
        let (of_data, of_parity) = (sums(d), sums(p));
        let shift = field(d.len());
        let (best, score) = of_data
            .iter()
            .enumerate()
            .map(|(x, s)| (x, s + of_parity[PARITY[x << shift] as usize]))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        agree += score;
        all += d.iter().chain(p).map(|v| v.abs()).sum::<f32>();
        for k in 0..d.len() {
            let i = 12 * w + k;
            out[i / 8] |= ((best >> (d.len() - 1 - k) & 1) as u8) << (7 - i % 8);
        }
    }
    (out, if all > 0.0 { agree / all } else { 0.0 })
}

/// A payload as it goes on the air, after the unique word.
fn pack(payload: &[u8]) -> Vec<u8> {
    let bit = |i: usize| payload[i / 8] >> (7 - i % 8) & 1;
    let n = payload.len() * 8;
    let mut bits: Vec<u8> = (0..n).map(bit).collect();
    for from in (0..n).step_by(12) {
        let left = (n - from).min(12);
        let word = (from..from + left).fold(0usize, |a, i| a << 1 | bit(i) as usize) << field(left);
        bits.extend((0..11).rev().map(|k| (PARITY[word] >> k) as u8 & 1));
    }
    let places = places(payload.len());
    bits.resize(places.len(), 0);
    let mut out = vec![0u8; places.len() / 8];
    for (b, (at, turned)) in bits.iter().zip(places) {
        out[at / 8] |= (b ^ turned as u8) << (7 - at % 8);
    }
    out
}

// ---------- what a packet says ----------

fn crc(d: &[u8]) -> u16 {
    crc_ccitt(d, 0xFFFF)
}

/// A payload whose CRC holds: at the end in versions 1 and 2, at the beginning in version 3.
fn read(p: &[u8]) -> Option<Frame> {
    let (body, tail) = p.split_at(p.len() - 2);
    if p.len() <= 32 && crc(body).to_le_bytes() == tail {
        return fixed(p);
    }
    let (head, body) = p.split_at(2);
    if p.len() >= 32 && crc(body).to_le_bytes() == head { version3(body) } else { None }
}

/// Versions 1 and 2, which differ in the width of the number and in 9 bytes at the end. What is in those depends on the
/// tracker, and nothing in the packet says which it is.
fn fixed(p: &[u8]) -> Option<Frame> {
    let wide = p.len() == 32;
    let (number, p) = if wide { (u16::from_le_bytes([p[0], p[1]]), &p[2..]) } else { (p[0] as u16, &p[1..]) };
    if p[2] > 23 || p[3] > 59 || p[4] > 59 {
        return None;
    }
    let float = |i: usize| f32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]]) as f64;
    let mut f = Frame {
        kind: "Horus",
        serial: number.to_string(),
        frame: u16::from_le_bytes([p[0], p[1]]),
        speed_kmh: Some(p[15] as f64),
        satellites: Some(p[16]),
        temperature_c: Some(p[17] as i8 as f64),
        battery_v: Some(p[18] as f64 * 5.0 / 255.0),
        blocks_ok: 1,
        blocks: 1,
        ..Default::default()
    };
    f.set_position(float(5), float(9), u16::from_le_bytes([p[13], p[14]]) as f64);
    Some(f)
}

/// Bits of a packed encoding, highest first.
struct Bits<'a> {
    of: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<i64> {
        let end = self.at + n;
        let v = (end <= self.of.len() * 8).then(|| (self.at..end).fold(0i64, |a, i| a << 1 | (self.of[i / 8] >> (7 - i % 8) & 1) as i64));
        self.at = end;
        v
    }

    /// A number of a known range, which takes as many bits as the range needs.
    fn within(&mut self, low: i64, high: i64) -> Option<i64> {
        let v = low + self.take(width(low, high))?;
        (v <= high).then_some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.take(1)? == 1)
    }

    /// Something with its length in bytes in front of it: a whole number, a real one, bytes.
    fn skip_sized(&mut self, bits_each: usize) -> Option<()> {
        let n = self.take(8)? as usize;
        self.at += bits_each * n;
        Some(())
    }
}

fn width(low: i64, high: i64) -> usize {
    (64 - (high - low).leading_zeros()) as usize
}

const LETTERS: &[u8; 64] = b"-/0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const LAT: (i64, i64) = (-9_000_000, 9_000_000);
const LON: (i64, i64) = (-18_000_000, 18_000_000);
const ALT: (i64, i64) = (-1_000, 50_000);

/// Version 3, `Telemetry` of HorusBinaryV3.asn1.
fn version3(p: &[u8]) -> Option<Frame> {
    let mut b = Bits { of: p, at: 1 };
    // which of the eleven optional fields are there
    let there: Vec<bool> = (0..11).map(|_| b.flag()).collect::<Option<_>>()?;
    let letters = 1 + b.take(4)?;
    let serial: String = (0..letters).map(|_| Some(LETTERS[b.take(6)? as usize] as char)).collect::<Option<_>>()?;
    let frame = b.take(16)? as u16;
    // the time of day, which without a date is no use here
    b.within(-1, 86_400)?;
    let (lat, lon) = (b.within(LAT.0, LAT.1)? as f64 / 1e5, b.within(LON.0, LON.1)? as f64 / 1e5);
    let alt = b.within(ALT.0, ALT.1)?;
    let mut f = Frame { kind: "Horus", serial, frame, blocks_ok: 1, blocks: 1, ..Default::default() };
    if there[0] {
        // sensors of the tracker's own, passed over: a name, and text, numbers or flags
        for _ in 0..1 + b.take(2)? {
            let (named, valued) = (b.flag()?, b.flag()?);
            if named {
                let n = 1 + b.take(5)? as usize;
                b.at += 6 * n;
            }
            if valued {
                match b.take(2)? {
                    0 => b.skip_sized(7)?,
                    3 => b.at += 8,
                    _ => {
                        for _ in 0..1 + b.take(2)? {
                            b.skip_sized(8)?;
                        }
                    }
                }
            }
        }
    }
    if there[1] {
        f.speed_kmh = Some(b.within(0, 512)? as f64);
    }
    if there[2] {
        f.satellites = Some(b.take(5)? as u8);
    }
    if there[3] {
        f.climb_ms = Some(b.within(-32_767, 32_767)? as f64 / 100.0);
    }
    if there[4] {
        f.pressure_hpa = Some(b.within(0, 12_000)? as f64 / 10.0);
    }
    if there[5] {
        // inside, outside and two more
        let which = b.take(4)?;
        let mut t = [None; 4];
        for (k, t) in t.iter_mut().enumerate() {
            if which >> (3 - k) & 1 == 1 {
                *t = Some(b.within(-1_023, 1_023)? as f64 / 10.0);
            }
        }
        f.temperature_c = t[1].or(t[0]);
    }
    if there[6] {
        f.humidity = Some(b.within(0, 100)? as f64);
    }
    if there[7] && b.take(4)? >> 3 & 1 == 1 {
        // the battery comes first, the solar cells and the rest after it
        f.battery_v = Some(b.take(14)? as f64 / 1000.0);
    }
    if alt > ALT.0 {
        f.set_position(lat, lon, alt as f64);
    }
    Some(f)
}

// ---------- the radio ----------

/// A lead found in the stream.
struct Hit {
    /// The next symbol to read, in samples of the stream, and its lowest tone, Hz.
    t: f64,
    hz: f64,
    spacing: f64,
    /// The amplitude of a tone and the power of the noise in it.
    level: f32,
    noise: f32,
    began: f64,
    soft: Vec<f32>,
    /// Which of the sizes comes next.
    size: usize,
}

pub struct Decoder {
    rate: f64,
    narrow: ComplexDecimator,
    samples: Vec<Complex32>,
    /// Samples dropped from the front.
    gone: usize,
    fft: Arc<dyn Fft<f32>>,
    /// The power in the bins around the centre, `width` of them a row, and the row that `rows` begins with.
    rows: Vec<f32>,
    width: usize,
    first_row: usize,
    /// The next row to search from.
    pos: usize,
    hits: Vec<Hit>,
    heard: bool,
    read: bool,
}

impl Decoder {
    /// From complex samples at `rate`, with the channel in the middle.
    pub fn new(rate: f64) -> Self {
        let factor = ((rate / 11_000.0) as usize).max(1);
        let narrow = ComplexDecimator::new(lowpass(129, REACH_HZ, rate), factor);
        let rate = rate / factor as f64;
        let width = 2 * (REACH_HZ / rate * FFT as f64) as usize + 1;
        Self {
            rate,
            narrow,
            samples: Vec::new(),
            gone: 0,
            fft: FftPlanner::new().plan_fft_forward(FFT),
            rows: Vec::new(),
            width,
            first_row: 0,
            pos: 0,
            hits: Vec::new(),
            heard: false,
            read: false,
        }
    }

    /// Whether a balloon is heard that no packet has named yet.
    pub fn unnamed(&self) -> bool {
        self.heard && !self.read
    }

    fn symbol(&self) -> f64 {
        self.rate / BAUD
    }

    fn end(&self) -> f64 {
        (self.gone + self.samples.len()) as f64
    }

    /// The power of a tone in the symbol from sample `t` on.
    fn power(&self, t: f64, hz: f64) -> f32 {
        let n = self.symbol() as usize;
        let from = t.round() as usize - self.gone;
        let turn = Complex32::from_polar(1.0, (-2.0 * std::f64::consts::PI * hz / self.rate) as f32);
        let (mut w, mut sum) = (Complex32::new(1.0, 0.0), Complex32::default());
        for v in &self.samples[from..from + n] {
            sum += v * w;
            w *= turn;
        }
        sum.norm_sqr() / n as f32
    }

    pub fn push(&mut self, iq: &[Complex32]) -> Vec<(f64, Frame)> {
        self.narrow.process(iq, &mut self.samples);
        self.transform();
        let last = self.first_row + self.rows.len() / self.width;
        let ahead = (SEARCH + NEAR + 1) * HOPS;
        while self.pos + ahead < last {
            if self.look(self.pos).0 > FOUND {
                self.found();
            } else {
                self.pos += 1;
            }
        }
        let mut out = Vec::new();
        let mut hits = std::mem::take(&mut self.hits);
        let mut busy = 0.0;
        hits.retain_mut(|h| {
            // inside a packet that was read already
            if h.began < busy {
                return false;
            }
            let Some(frame) = self.follow(h) else { return h.size < SIZES.len() };
            busy = h.t - 2.0 * self.symbol();
            self.read = true;
            out.push((h.began / self.rate, frame));
            false
        });
        self.hits = hits;
        self.trim();
        out
    }

    /// Rows of the spectrogram for the samples that have come.
    fn transform(&mut self) {
        let (hop, n) = (self.symbol() / HOPS as f64, self.symbol() as usize);
        let half = self.width / 2;
        let mut x = vec![Complex32::default(); FFT];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        for row in self.first_row + self.rows.len() / self.width.. {
            let from = (row as f64 * hop).round() as usize - self.gone;
            let Some(piece) = self.samples.get(from..from + n) else { break };
            x.fill(Complex32::default());
            x[..n].copy_from_slice(piece);
            self.fft.process_with_scratch(&mut x, &mut scratch);
            self.rows.extend((0..self.width).map(|k| x[(k + FFT - half) % FFT].norm_sqr()));
        }
    }

    /// The best fit of the end of a lead to the rows from `row` on: the share of the power in its tones, the bin of the
    /// lowest one and the spacing.
    fn look(&self, row: usize) -> (f32, usize, f64) {
        let mut best = (0.0, 0, 0.0);
        for spacing in SPACINGS {
            let at: [usize; 4] = std::array::from_fn(|k| (k as f64 * spacing / self.rate * FFT as f64).round() as usize);
            let free = self.width - at[3];
            let (mut right, mut all) = (vec![0f32; free], vec![1e-20f32; free]);
            for k in 0..SEARCH {
                let r = (row - self.first_row + k * HOPS) * self.width;
                for (tone, &shift) in at.iter().enumerate() {
                    let e = &self.rows[r + shift..][..free];
                    all.iter_mut().zip(e).for_each(|(a, e)| *a += e);
                    if tone == lead(LEAD - SEARCH + k) {
                        right.iter_mut().zip(e).for_each(|(a, e)| *a += e);
                    }
                }
            }
            for (bin, (r, a)) in right.iter().zip(&all).enumerate() {
                if r / a > best.0 {
                    best = (r / a, bin, spacing);
                }
            }
        }
        best
    }

    /// Takes the best place near one that looks like a lead.
    fn found(&mut self) {
        let near = (self.pos..self.pos + NEAR * HOPS).map(|row| (row, self.look(row))).max_by(|a, b| a.1.0.total_cmp(&b.1.0));
        let (row, (_, bin, spacing)) = near.unwrap();
        self.pos = row + HOPS;
        let (sym, bin_hz) = (self.symbol(), self.rate / FFT as f64);
        // the first symbol of the lead, or the first of it that the stream has
        let start = row as f64 * sym / HOPS as f64 - (LEAD - SEARCH) as f64 * sym;
        let skip = ((self.gone as f64 + 1.0 + sym / 4.0 - start) / sym).ceil().max(0.0) as usize;
        let low = (bin as f64 - (self.width / 2) as f64) * bin_hz;
        // finer: the time to a sixteenth of a symbol, the lowest tone and the spacing to a few Hz
        let mut best = (0f32, start, low, spacing);
        for fine in [1.0, 0.5] {
            let (_, t0, hz0, d0) = best;
            for (i, j, k) in (0..125).map(|n| (n / 25 - 2, n / 5 % 5 - 2, n % 5 - 2)) {
                let (t, hz, d) = (t0 + i as f64 * sym / 16.0 * fine, hz0 + j as f64 * 12.0 * fine, d0 + k as f64 * 8.0 * fine);
                let sum: f32 = (skip..LEAD).map(|k| self.power(t + k as f64 * sym, hz + lead(k) as f64 * d)).sum();
                if sum > best.0 {
                    best = (sum, t, hz, d);
                }
            }
        }
        let (right, t, hz, spacing) = best;
        let (mut all, mut fit) = (0f32, 0);
        for k in skip..LEAD {
            let e: [f32; 4] = std::array::from_fn(|tone| self.power(t + k as f64 * sym, hz + tone as f64 * spacing));
            all += e.iter().sum::<f32>();
            fit += e.iter().all(|v| *v <= e[lead(k)]) as usize;
        }
        // one strong burst in a few symbols has the power of a lead, but not its tones
        if fit * 5 < (LEAD - skip) * 3 {
            return;
        }
        let n = (LEAD - skip) as f32;
        let noise = ((all - right) / (3.0 * n)).max(right / n * 1e-4);
        self.heard |= skip == 0 && fit >= SURE;
        self.hits.push(Hit {
            t: t + LEAD as f64 * sym,
            hz,
            spacing,
            level: (right / n - noise).max(noise * 0.1).sqrt(),
            noise,
            began: t.max(0.0),
            soft: Vec::new(),
            size: 0,
        });
    }

    /// Reads on behind a lead for as far as the stream goes, and tries each size as soon as there is enough for it.
    fn follow(&self, h: &mut Hit) -> Option<Frame> {
        const BLOCK: usize = 16;
        let sym = self.symbol();
        while let Some(&size) = SIZES.get(h.size) {
            let need = coded(size) * 4;
            let have = h.soft.len() / 2;
            if have < need {
                let n = BLOCK.min(need - have);
                if h.t + (n + 1) as f64 * sym > self.end() {
                    return None;
                }
                self.block(h, n);
                continue;
            }
            h.size += 1;
            let (payload, agree) = unpack(&h.soft, size);
            if agree > AGREE
                && let Some(f) = read(&payload)
            {
                return Some(f);
            }
        }
        None
    }

    /// `n` symbols, soft. The time and the frequency follow the transmitter's: a step to either side is taken when the
    /// strongest tones of the whole block stand higher there.
    fn block(&self, h: &mut Hit, n: usize) {
        let sym = self.symbol();
        let tones = |dt: f64, df: f64| -> Vec<[f32; 4]> {
            (0..n).map(|k| std::array::from_fn(|tone| self.power(h.t + dt + k as f64 * sym, h.hz + df + tone as f64 * h.spacing))).collect()
        };
        let height = |x: &[[f32; 4]]| x.iter().map(|e| e.iter().fold(0f32, |a, &b| a.max(b))).sum::<f32>();
        let mut best = (0.0, 0.0, tones(0.0, 0.0));
        let mut top = height(&best.2) * 1.02;
        for (i, j) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            let (dt, df) = (i * sym / 16.0, j * 8.0);
            let x = tones(dt, df);
            let high = height(&x);
            if high > top {
                (best, top) = ((dt, df, x), high);
            }
        }
        // how likely each tone is, by the noise around it: the log of the Bessel function that a tone of unknown phase has
        let likely = |e: f32| {
            let x = 2.0 * h.level * e.sqrt() / h.noise;
            if x < 3.0 { (1.0 + x * x / 4.0 + x.powi(4) / 64.0 + x.powi(6) / 2304.0).ln() } else { x - 0.5 * (6.28 * x).ln() }
        };
        for e in &best.2 {
            let [a, b, c, d] = e.map(likely);
            h.soft.extend([c.max(d) - a.max(b), b.max(d) - a.max(c)]);
        }
        h.t += best.0 + n as f64 * sym;
        h.hz += best.1;
    }

    /// Drops what nothing needs any more. A lead is measured from its beginning.
    fn trim(&mut self) {
        let old = self.pos - self.first_row;
        self.rows.drain(..old * self.width);
        self.first_row = self.pos;
        let sym = self.symbol();
        let lead = self.pos as f64 * sym / HOPS as f64 - (LEAD - SEARCH + 2) as f64 * sym;
        let from = self.hits.iter().map(|h| h.t - sym).fold(lead, f64::min).max(0.0) as usize;
        let n = from.saturating_sub(self.gone).min(self.samples.len());
        self.samples.drain(..n);
        self.gone += n;
    }
}

// ---------- synthesis (tests and the demo) ----------

/// Writes a packed encoding.
#[derive(Default)]
struct Packed(Vec<u8>, usize);

impl Packed {
    fn put(&mut self, v: i64, n: usize) {
        for k in (0..n).rev() {
            if self.1 % 8 == 0 {
                self.0.push(0);
            }
            *self.0.last_mut().unwrap() |= ((v >> k & 1) as u8) << (7 - self.1 % 8);
            self.1 += 1;
        }
    }

    fn within(&mut self, v: f64, (low, high): (i64, i64)) {
        self.put((v.round() as i64).clamp(low, high) - low, width(low, high));
    }
}

/// A payload of version 1 (`name` up to 255) or 2 when `name` is a number, of version 3 when it isn't.
fn payload(name: &str, at: &Fix) -> Vec<u8> {
    let speed = at.v_enu.0.hypot(at.v_enu.1) * 3.6;
    let mut p = Vec::new();
    if let Ok(number) = name.parse::<u16>() {
        if number < 256 { p.push(number as u8) } else { p.extend(number.to_le_bytes()) }
        p.extend((at.counter as u16).to_le_bytes());
        let s = (at.unix_ms / 1000.0) as u64 % 86_400;
        p.extend([(s / 3600) as u8, (s / 60 % 60) as u8, (s % 60) as u8]);
        p.extend((at.lat as f32).to_le_bytes());
        p.extend((at.lon as f32).to_le_bytes());
        p.extend((at.alt as u16).to_le_bytes());
        p.extend([speed.round() as u8, 9, at.air.0.round() as i8 as u8, 82]);
        if number >= 256 {
            p.extend([0; 9]);
        }
        p.extend(crc(&p).to_le_bytes());
        return p;
    }
    let mut b = Packed::default();
    // no extension; velocity, satellites, ascent rate, temperatures, humidity and voltages
    b.put(0b0_0111_0111_000, 12);
    b.put(name.len() as i64 - 1, 4);
    name.bytes().for_each(|c| b.put(LETTERS.iter().position(|l| *l == c).unwrap() as i64, 6));
    b.put(at.counter as i64, 16);
    b.within(at.unix_ms / 1000.0 % 86_400.0, (-1, 86_400));
    b.within(at.lat * 1e5, LAT);
    b.within(at.lon * 1e5, LON);
    b.within(at.alt, ALT);
    b.within(speed, (0, 512));
    b.put(9, 5);
    b.within(at.v_enu.2 * 100.0, (-32_767, 32_767));
    // only the one outside
    b.put(0b0100, 4);
    b.within(at.air.0 * 10.0, (-1_023, 1_023));
    b.within(at.air.1, (0, 100));
    b.put(0b1000, 4);
    b.put(1_610, 14);
    let size = SIZES[1..].iter().find(|&&n| n >= b.0.len() + 2).unwrap();
    b.0.resize(size - 2, 0);
    p.extend(crc(&b.0).to_le_bytes());
    p.extend(b.0);
    p
}

/// A tracker and its radio.
#[derive(Clone, Copy, Debug)]
pub struct Sender {
    /// The number of a version 1 or 2, or the callsign of a version 3.
    pub name: &'static str,
    pub spacing_hz: f64,
    /// How much faster than ours its clock is, and how far its frequency moves in a second.
    pub ppm: f64,
    pub drift_hz: f64,
    /// From the beginning of one packet to the next, s.
    pub every_s: f64,
}

/// `secs` of a balloon's flight from `t0` seconds after its launch near (lat, lon). A packet begins whenever the time of
/// the flight is a multiple of `every_s`.
#[allow(clippy::too_many_arguments)]
pub fn synth(who: &Sender, lat: f64, lon: f64, t0: f64, secs: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let n = (secs * fs) as usize;
    let baud = BAUD * (1.0 + who.ppm * 1e-6);
    // the carrier stays on the lowest tone between packets, as many trackers' do
    let mut track = vec![0f32; n];
    let first = (t0 / who.every_s).floor() as i64;
    for k in first..=((t0 + secs) / who.every_s) as i64 {
        let at = k as f64 * who.every_s;
        let tones: Vec<usize> = (0..LEAD).map(lead).chain(pack(&payload(who.name, &Fix { counter: k as u8, ..demo_flight(lat, lon, at) })).iter().flat_map(|b| (0..4).map(move |k| (b >> (6 - 2 * k) & 3) as usize))).collect();
        let from = (at - t0) * fs;
        for i in from.max(0.0) as usize..n {
            let Some(tone) = tones.get(((i as f64 - from) / fs * baud) as usize) else { break };
            track[i] = *tone as f32;
        }
    }
    let drift = (who.drift_hz / who.spacing_hz / fs) as f32;
    track.iter_mut().enumerate().for_each(|(i, v)| *v += i as f32 * drift - 1.5);
    fm(&track, who.spacing_hz, fs, offset_hz, noise, seed)
}

/// The demo's balloon.
pub fn synth_capture(lat: f64, lon: f64, t0: f64, secs: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let who = Sender { name: "DEMO-1", spacing_hz: SPACING_HZ, ppm: 0.0, drift_hz: 0.0, every_s: 5.0 };
    synth(&who, lat, lon, t0, secs, fs, offset_hz, noise, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 100_000.0;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn soft(b: &[u8]) -> Vec<f32> {
        b.iter().flat_map(|b| (0..8).rev().map(move |k| if b >> k & 1 == 1 { 1.0 } else { -1.0 })).collect()
    }

    #[test]
    fn what_the_format_says() {
        assert_eq!(SIZES.map(coded), [43, 63, 92, 124, 184, 247]);
        assert_eq!(places(22).iter().map(|p| p.0).collect::<std::collections::HashSet<_>>().len(), 344);
        assert_eq!((lead(0), lead(31), lead(32), lead(33)), (0, 3, 0, 2));
        assert_eq!((width(-1, 86_400), width(LAT.0, LAT.1), width(LON.0, LON.1), width(ALT.0, ALT.1), width(0, 512)), (17, 25, 26, 16, 10));
    }

    /// The packet that horusdemodlib's own tests decode.
    #[test]
    fn a_published_packet_of_version_1() {
        let air = hex("2424C06B300D0415C5DBD332EFD7C190D7AF7F3C2891DE9F4BA1EB2B437BE1E2D8419D3DC9E44FDF78DAA07A98");
        let p = hex("000900071e2a000000000000000000000000259a6b14");
        assert_eq!(pack(&p), air[2..]);
        let (out, agree) = unpack(&soft(&air[2..]), 22);
        assert_eq!((out.as_slice(), agree), (p.as_slice(), 1.0));
        let f = read(&out).unwrap();
        assert_eq!((f.serial.as_str(), f.frame, f.temperature_c, f.lat), ("0", 9, Some(37.0), None));
        assert!((f.battery_v.unwrap() - 3.02).abs() < 0.01);
        // three wrong bits in a code word can be anywhere
        let mut bad = soft(&air[2..]);
        [3, 77, 100, 140, 201, 299].iter().for_each(|&i: &usize| bad[i] *= -0.6);
        assert_eq!(unpack(&bad, 22).0, p);
    }

    #[test]
    fn published_packets_of_version_2() {
        let f = read(&hex("000102000c22380000000000000000000000000000010203040506070809b4c6")).unwrap();
        assert_eq!((f.serial.as_str(), f.frame), ("256", 2));
        let mut p = hex("ffff02000c22380000000000000000000000000000010203040506070809171c");
        assert_eq!(read(&p).unwrap().serial, "65535");
        p[9] ^= 4;
        assert!(read(&p).is_none());
    }

    /// The packet that the tests of its ASN.1 have, with every field there and at the end of its range.
    #[test]
    fn a_published_packet_of_version_3() {
        let p = hex(concat!(
            "7ffe9a7a0f4110020c41669e803fffea30312a88000000031ce3e6918a9220c52462a488314918a9220ca0202020594d717082",
            "17ff41b20449142654b142a58b860e2040712adeae58d5a2c7ab98b61301903f2e48e8a71de61300020460cf0fbab73a1301",
            "903f2e48e8a71de61300020460cf0fbab73a7ffffff84f6f7011f9c047ec9e0007ffe0007fff804040590080fa0089c400c0",
            "61a800c3d09000c3d09018436b2b7bbb6b2b7bb8"
        ));
        let f = version3(&p).unwrap();
        assert_eq!((f.serial.as_str(), f.frame), ("abcDEF-0123abc-", 65_535));
        assert_eq!((f.lat, f.lon, f.alt_m), (Some(90.0), Some(-180.0), Some(50_000.0)));
        assert_eq!((f.speed_kmh, f.satellites, f.climb_ms, f.pressure_hpa), (Some(255.0), Some(31), Some(327.67), Some(127.0)));
        assert_eq!((f.temperature_c, f.humidity, f.battery_v), (Some(12.7), Some(100.0), Some(0.0)));
        assert!((1..p.len()).all(|n| version3(&p[..n]).is_none_or(|f| f.battery_v.is_none() || n > 130)));
    }

    fn listen(x: &[Complex32], offset_hz: f64) -> (Vec<(f64, Frame)>, bool) {
        let mut mixer = crate::fm::Mixer::new(offset_hz, FS);
        let mut to_if = ComplexDecimator::new(lowpass(41, 20e3, FS), 2);
        let mut d = Decoder::new(FS / 2.0);
        let mut out = Vec::new();
        for piece in x.chunks(9_973) {
            let (mut y, mut z) = (piece.to_vec(), Vec::new());
            mixer.process(&mut y);
            to_if.process(&y, &mut z);
            out.extend(d.push(&z));
        }
        (out, d.unnamed())
    }

    fn sender(name: &'static str) -> Sender {
        Sender { name, spacing_hz: SPACING_HZ, ppm: 0.0, drift_hz: 0.0, every_s: 5.0 }
    }

    #[test]
    fn every_version_off_its_frequency_and_with_a_bad_clock() {
        let cases = [
            (sender("7"), 0.0),
            (Sender { ppm: 900.0, drift_hz: 12.0, ..sender("4242") }, 3_100.0),
            (Sender { ppm: -900.0, spacing_hz: 244.0, drift_hz: -12.0, ..sender("TEST-1") }, -4_000.0),
            (Sender { spacing_hz: 312.0, ..sender("LONGER/CALLSIGN") }, 1_234.5),
        ];
        for (who, off) in cases {
            let (got, unnamed) = listen(&synth(&who, 50.1, 18.5, 599.7, 15.5, FS, 20_000.0 + off, 0.6, 1), 20_000.0);
            assert_eq!(got.len(), 3, "{who:?}");
            assert!(!unnamed);
            for (k, (t, f)) in got.iter().enumerate() {
                let fix = demo_flight(50.1, 18.5, 600.0 + 5.0 * k as f64);
                assert!((t - 0.3 - 5.0 * k as f64).abs() < 0.02, "{t}");
                assert_eq!((f.kind, f.serial.as_str(), f.frame), ("Horus", who.name, 120 + k as u16));
                assert!((f.lat.unwrap() - fix.lat).abs() < 2e-5 && (f.lon.unwrap() - fix.lon).abs() < 2e-5 && (f.alt_m.unwrap() - fix.alt).abs() <= 1.0);
                assert_eq!((f.speed_kmh, f.satellites), (Some(40.0), Some(9)));
            }
        }
    }

    /// How many packets are read, by the energy of a symbol over the noise density.
    fn read_at(db: f64, packets: usize) -> usize {
        // the carrier's power is 0.09, and the noise's `noise`² / 6 over the whole band
        let noise = (0.09 * 6.0 * FS / BAUD / 10f64.powf(db / 10.0)).sqrt() as f32;
        let x = synth(&Sender { every_s: 4.0, ..sender("4242") }, 50.1, 18.5, 599.0, 4.0 * packets as f64 + 1.0, FS, 21_000.0, noise, 5);
        let (got, _) = listen(&x, 20_000.0);
        assert!(got.iter().all(|(_, f)| f.serial == "4242"));
        got.len()
    }

    #[test]
    fn weak_packets() {
        // 8 dB are a carrier 20 dB below the noise of the 100 kHz: 17 of 20 at 7 dB, 4 at 6 dB
        let (low, high) = (read_at(7.0, 20), read_at(8.0, 20));
        assert!(low >= 14 && high >= 19, "{low} and {high} of 20");
    }

    #[test]
    fn noise_holds_no_packets() {
        let silent = vec![0f32; (120.0 * FS) as usize];
        let x: Vec<Complex32> = fm(&silent, 0.0, FS, 0.0, 1.0, 3).iter().map(|v| v - 0.3).collect();
        let (got, unnamed) = listen(&x, 0.0);
        assert!(got.is_empty() && !unnamed);
    }

    /// Recognition's captures are too short for a packet, but not for its beginning.
    #[test]
    fn a_short_capture_says_that_a_balloon_is_there() {
        for t0 in [599.8, 599.4] {
            let (got, unnamed) = listen(&synth(&sender("4242"), 50.1, 18.5, t0, 1.5, FS, 20_000.0, 2.0, 9), 20_000.0);
            assert!(got.is_empty() && unnamed, "{t0}");
        }
    }
}
