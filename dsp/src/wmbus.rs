//! Wireless M-Bus meters (EN 13757-4): water, heat, gas and electricity meters that call out every few seconds to
//! minutes. Modes T and C on 868.95 MHz, 100 kchip/s 2-FSK, ±50 kHz; mode N in six 12.5 kHz channels at 169.4 MHz,
//! 2.4 or 4.8 kbit/s GFSK, ±2.4 kHz, where gas meters go farther. Read here: who made the meter, its number and what
//! it measures, which the link layer always sends in the clear, whether the rest is encrypted, and the readings of a
//! telegram that is not: the standard's records (mbus.rs), and those of Diehl/IZAR water meters in the PRIOS format,
//! whose payload is only scrambled with one of two long-published keys (`prios`). Most meters encrypt theirs (AES,
//! with a key of each meter's own). The DSP decodes a reading; whether to show it is the app's decision, because it is
//! somebody's consumption.
//!
//! The way in: the channel's discriminator, the end of the preamble and the sync word by correlation at a few chip
//! rates (mode T allows a tenth either way), chips averaged over their middle with the timing tracked on the edges,
//! mode T's three-out-of-six code by the nearest word, and the CRC of each block. Mode N's 19.2 kbit/s channel
//! (4-GFSK, 50 kHz) is not read.
//!
//! rtl_433 knows these modes too, but wants 12 samples a chip (the app feeds it 1 MS/s) and 14 dB; this needs 9.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, cs8_to_complex, lowpass};
use crate::fm::Mixer;
use crate::mbus;
use crate::reading::Reading;

/// Modes T and C from the meter, the only place they exist.
pub const CHANNEL_HZ: f64 = 868.95e6;
const CHIP_RATE: f64 = 100e3;

/// The last chips of the preamble and what modes T and C both send next: 01 01 01 01 01 0000111101.
const SYNC: u32 = 0x5543D;
const SYNC_LEN: usize = 20;

/// Mode N's channels, 1a to 3b (EN 13757-4; the same in every country that has the band), with their bit rates.
pub const N_CHANNELS: [(f64, f64); 6] =
    [(169.406_25e6, 4800.0), (169.418_75e6, 4800.0), (169.431_25e6, 2400.0), (169.443_75e6, 2400.0), (169.456_25e6, 4800.0), (169.468_75e6, 4800.0)];
/// Where mode N's band is: 169.400–169.475 MHz.
pub const N_BAND_HZ: (f64, f64) = (169.4e6, 169.475e6);
/// The end of mode N's preamble (01 repeated) and its two sync words, which name the frame format: A, then B.
const N_SYNC: [u32; 2] = [0x55F68D, 0x55F672];
const N_SYNC_LEN: usize = 24;

/// What a mode looks like on the air, for the chip reader.
struct Phy {
    chip_rate: f64,
    /// About ten samples a chip after decimation.
    rate: f64,
    /// The channel kept around the carrier.
    half_width_hz: f64,
    /// What the preamble ends with and the sync words, as many chips as `sync_len`.
    syncs: &'static [u32],
    sync_len: usize,
    /// The farthest a carrier may be from where it should be, and the deviation's range.
    max_carrier: f32,
    deviation: (f32, f32),
    /// Chip rates tried first, as fractions of the nominal one.
    coarse: &'static [f64],
}

const PHY_TC: Phy = Phy {
    chip_rate: CHIP_RATE,
    rate: 1e6,
    half_width_hz: 125e3,
    syncs: &[SYNC],
    sync_len: SYNC_LEN,
    max_carrier: 60e3,
    deviation: (25e3, 85e3),
    coarse: &[0.94, 1.0, 1.06],
};

/// Mode N at `bit_rate`: crystals at 169 MHz are good to a few kilohertz.
fn phy_n(bit_rate: f64) -> Phy {
    Phy {
        chip_rate: bit_rate,
        rate: 10.0 * bit_rate,
        half_width_hz: 7e3,
        syncs: &N_SYNC,
        sync_len: N_SYNC_LEN,
        max_carrier: 3e3,
        deviation: (1.0e3, 4.0e3),
        coarse: &[1.0],
    }
}

/// Three chips of six for each nibble (EN 13757-4, table 10).
const SIX: [u8; 16] = [0x16, 0x0D, 0x0E, 0x0B, 0x1C, 0x19, 0x1A, 0x13, 0x2C, 0x25, 0x26, 0x23, 0x34, 0x31, 0x32, 0x29];

/// One telegram: whose it is, and what it says where it is in the clear.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Telegram {
    /// Its sync word, seconds from the start of the capture.
    pub at_s: f64,
    /// The carrier, from the capture's centre.
    pub offset_hz: f64,
    pub mode: &'static str,
    /// Three letters from the DLMS User Association's list.
    pub maker: String,
    /// Eight digits, as printed on the meter.
    pub number: String,
    pub version: u8,
    /// EN 13757-3, table 17: 2 electricity, 3 gas, 4 heat, 6 warm water, 7 water, 8 heat cost allocator…
    pub kind: u8,
    /// None when the telegram does not say (a maker's own format) or the rest of it was lost.
    pub encrypted: Option<bool>,
    /// What the meter measured, when the telegram is a Diehl/IZAR PRIOS one that a published key unscrambles. None
    /// otherwise: a telegram with real (AES) encryption, a format we do not read, or a key we do not have. The DSP
    /// always fills this in where it can; whether to show it is the app's call (its owner's business).
    pub readings: Option<Readings>,
    /// The readings of a telegram that is not encrypted at all, in the standard's records.
    pub values: Vec<Reading>,
    pub snr_db: f32,
}

/// What a water meter measured, from a Diehl/IZAR PRIOS telegram. This is the maker's own format, not real
/// encryption: its payload is scrambled with an LFSR from one of two long-published keys, so anyone can read it.
/// Volumes in litres (the printed dial is m³, i.e. litres/1000).
///
/// Only the two cumulative registers are read. The telegram also carries a billing date, a battery estimate, a
/// transmit period and alarm bits, but on real meters here the date came out wrong and the rest went unverified, so
/// they are left out rather than shown as something the decoder cannot stand behind.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Readings {
    /// The cumulative volume on the dial now, litres.
    pub total_l: u32,
    /// The cumulative volume at the meter's stored earlier reading (its last billing date), litres; None when the
    /// telegram is too short to carry it.
    pub prev_l: Option<u32>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub telegrams: Vec<Telegram>,
    pub seconds: f64,
}

fn crc(b: &[u8]) -> u16 {
    !b.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i & 1) as u16)).fold(0u16, |r, bit| {
        let top = r >> 15 ^ bit;
        r << 1 ^ if top == 1 { 0x3D65 } else { 0 }
    })
}

/// The octets before the last two, when those are their CRC.
fn checked(b: &[u8]) -> Option<&[u8]> {
    let (data, c) = b.split_at_checked(b.len().checked_sub(2)?)?;
    (crc(data).to_be_bytes() == c).then_some(data)
}

/// The channel's instantaneous frequency (Hz) and power, about ten samples a chip.
struct Channel {
    fs: f64,
    /// Running sum of the frequency: the mean over any window from two reads.
    sum: Vec<f64>,
    power: Vec<f32>,
}

impl Channel {
    fn new(pieces: impl Iterator<Item = Vec<Complex32>>, fs: f64, offset_hz: f64, phy: &Phy) -> Self {
        let d = ((fs / phy.rate) as usize).max(1);
        // in two steps when the step is large, the first one about the square root of it
        let root = (d as f64).sqrt();
        let d1 = if d <= 8 { d } else { (1..=d).filter(|k| d % k == 0).min_by(|a, b| (*a as f64 - root).abs().total_cmp(&(*b as f64 - root).abs())).unwrap_or(d) };
        let d2 = d / d1;
        let (f0, f1) = (fs / d1 as f64, fs / d as f64);
        let mut mixer = Mixer::new(offset_hz, fs);
        let mut first = ComplexDecimator::new(lowpass(8 * d1 + 1, 0.45 * f0, fs), d1);
        let mut second = ComplexDecimator::new(lowpass(8 * d2 + 1, 0.45 * f1, f0), d2);
        // the signal's own width and room for a crystal's error
        let mut narrow = ComplexDecimator::new(lowpass(33, phy.half_width_hz, f1), 1);
        let (mut sum, mut power, mut last, mut total) = (vec![0.0], Vec::new(), Complex32::default(), 0f64);
        let hz = f1 / (2.0 * std::f64::consts::PI);
        for mut x in pieces {
            mixer.process(&mut x);
            let (mut y, mut y2, mut z) = (Vec::new(), Vec::new(), Vec::new());
            if d1 > 1 { first.process(&x, &mut y) } else { y = x }
            if d2 > 1 { second.process(&y, &mut y2) } else { y2 = y }
            narrow.process(&y2, &mut z);
            for v in z {
                total += (v * last.conj()).arg() as f64 * hz;
                sum.push(total);
                power.push(v.norm_sqr());
                last = v;
            }
        }
        Self { fs: f1, sum, power }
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

    /// Stretches with a signal in the channel (samples), and the noise power.
    fn busy(&self) -> (Vec<(usize, usize)>, f32) {
        const BLOCK: usize = 64;
        let p: Vec<f32> = self.power.chunks_exact(BLOCK).map(|c| c.iter().sum::<f32>() / BLOCK as f32).collect();
        if p.is_empty() {
            return (Vec::new(), 0.0);
        }
        let mut sorted = p.clone();
        sorted.sort_by(f32::total_cmp);
        let floor = sorted[sorted.len() * 3 / 10].max(1e-12);
        // over half a millisecond, shorter than the shortest telegram (1.5 ms)
        let mut out: Vec<(usize, usize)> = Vec::new();
        for (i, w) in p.windows(8.min(p.len())).enumerate() {
            if w.iter().sum::<f32>() < 1.8 * floor * w.len() as f32 {
                continue;
            }
            let (a, b) = (i.saturating_sub(8) * BLOCK, (i + w.len() + 8) * BLOCK);
            match out.last_mut() {
                Some(r) if a <= r.1 => r.1 = b,
                _ => out.push((a, b)),
            }
        }
        (out, floor)
    }
}

/// How well a sync word fits with its first chip centred on `t`: the correlation, the carrier, the deviation, and
/// which of the mode's sync words it is.
fn fit(c: &Channel, t: f64, spc: f64, phy: &Phy) -> Option<(f32, f32, f32, usize)> {
    let n = phy.sync_len;
    let mut s = [0f32; 32];
    for (k, v) in s.iter_mut().take(n).enumerate() {
        *v = c.mean(t + k as f64 * spc, 0.8 * spc)?;
    }
    let s = &s[..n];
    let mean = s.iter().sum::<f32>() / n as f32;
    let var = s.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
    phy.syncs
        .iter()
        .enumerate()
        .map(|(which, &word)| {
            let sign = |k: usize| if word >> (n - 1 - k) & 1 == 1 { 1f32 } else { -1.0 };
            // the pattern's own mean, which is zero when it has as many ones as zeros
            let m = (0..n).map(sign).sum::<f32>() / n as f32;
            let cov = s.iter().enumerate().map(|(k, v)| (v - mean) * (sign(k) - m)).sum::<f32>();
            let norm = (0..n).map(|k| (sign(k) - m).powi(2)).sum::<f32>();
            // the carrier is the mean of the chips less the pattern's own share of it
            let dev = cov / norm;
            (cov / (var * norm).sqrt().max(1e-9), mean - m * dev, dev, which)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Reads chips one after another, keeping time on the edges.
struct Chips<'a> {
    c: &'a Channel,
    t: f64,
    spc: f64,
    carrier: f32,
    deviation: f32,
    last: f32,
}

impl Chips<'_> {
    /// The next chip: about 1 or −1.
    fn next(&mut self) -> Option<f32> {
        let w = 0.8 * self.spc;
        let soft = |v: f32| ((v - self.carrier) / self.deviation).clamp(-1.5, 1.5);
        let v = soft(self.c.mean(self.t, w)?);
        if v * self.last < 0.0 {
            // the middle of an edge reads zero when it is where it should be
            let mid = soft(self.c.mean(self.t - self.spc / 2.0, w)?);
            let late = (mid * self.last.signum()) as f64 * w / 2.0;
            self.t += 0.1 * late;
            self.spc += 0.003 * late;
        }
        self.last = v;
        self.t += self.spc;
        Some(v)
    }

    fn octet(&mut self) -> Option<u8> {
        (0..8).try_fold(0, |b, _| Some(b << 1 | (self.next()? > 0.0) as u8))
    }

    /// An octet in the three-out-of-six code, and how many of its two halves were words of it as they came.
    fn coded(&mut self) -> Option<(u8, usize)> {
        let (mut b, mut good) = (0, 0);
        for _ in 0..2 {
            let mut s = [0f32; 6];
            for v in &mut s {
                *v = self.next()?;
            }
            let score = |w: u8| s.iter().enumerate().map(|(i, v)| if w >> (5 - i) & 1 == 1 { *v } else { -v }).sum::<f32>();
            let n = (0..16).max_by(|&x, &y| score(SIX[x]).total_cmp(&score(SIX[y]))).unwrap();
            good += (s.iter().fold(0, |w, v| w << 1 | (*v > 0.0) as u8) == SIX[n]) as usize;
            b = b << 4 | n as u8;
        }
        Some((b, good))
    }
}

/// Whether what follows the link layer is encrypted, from the headers that say so in the clear (EN 13757-7;
/// 13757-4, 12 for the extended link layer).
fn encrypted(b: &[u8]) -> Option<bool> {
    let mode = |at: usize| Some(b.get(at)? & 0x1F != 0);
    match b.first()? {
        0x78 => Some(false),
        0x7A => mode(4),
        0x72 => mode(12),
        0x8C => encrypted(b.get(3..)?),
        0x8D => Some(b.get(6)? >> 5 != 0),
        // the authentication layer says its own length
        0x90 => encrypted(b.get(2 + *b.get(1)? as usize..)?),
        _ => None,
    }
}

/// The records of a telegram that sends them in the clear, behind the headers `encrypted` reads.
fn records(b: &[u8]) -> Option<&[u8]> {
    if encrypted(b)? {
        return None;
    }
    match b[0] {
        0x78 => b.get(1..),
        0x7A => b.get(5..),
        0x72 => b.get(13..),
        0x8C => records(b.get(3..)?),
        // the session's number and a CRC of what follows
        0x8D => records(b.get(9..)?),
        0x90 => records(b.get(2 + b[1] as usize..)?),
        _ => None,
    }
}

fn be32(b: &[u8], i: usize) -> u32 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Diehl/IZAR PRIOS keys, long published (wmbusmeters ships them): a meter with no key of its own uses one of these.
/// Each is the first four bytes of the 8-byte key XOR the last four, as the scrambler folds it.
const PRIOS_KEYS: [u32; 2] = [0xDFD1_09E8, 0xB71F_0AE8];

/// The PRIOS LFSR from its seed: eight steps a byte, feedback over bits 1, 2, 11 and 31, the low byte the output.
fn prios_stream(mut state: u32, n: usize) -> Vec<u8> {
    (0..n)
        .map(|_| {
            for _ in 0..8 {
                let fb = (state >> 1 ^ state >> 2 ^ state >> 11 ^ state >> 31) & 1;
                state = state << 1 | fb;
            }
            (state & 0xFF) as u8
        })
        .collect()
}

/// The seed: a key folded in with the frame's address and the head of its payload (EN frame bytes 2..14).
fn prios_seed(frame: &[u8], key: u32) -> u32 {
    key ^ be32(frame, 2) ^ be32(frame, 6) ^ be32(frame, 10)
}

/// The scrambled payload (from frame byte 15) unscrambled with `key`, if the first byte comes out 0x4B as it must.
fn prios_descramble(frame: &[u8], key: u32) -> Option<Vec<u8>> {
    let n = frame.len().checked_sub(15).filter(|&n| n > 0)?;
    let ks = prios_stream(prios_seed(frame, key), n);
    let out: Vec<u8> = frame[15..].iter().zip(&ks).map(|(a, b)| a ^ b).collect();
    (out.first() == Some(&0x4B)).then_some(out)
}

/// Readings from a Diehl/IZAR PRIOS water-meter telegram (CI 0xA0..=0xA7), or None when it is not one or no
/// published key fits. `frame` is the de-CRC'd link-layer frame, starting at the length byte.
fn prios(frame: &[u8]) -> Option<Readings> {
    if !(0xA0..=0xA7).contains(frame.get(10)?) {
        return None;
    }
    let d = PRIOS_KEYS.iter().find_map(|&k| prios_descramble(frame, k))?;
    let le = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
    Some(Readings { total_l: le(1), prev_l: (d.len() > 8).then(|| le(5)) })
}

/// Who calls: from the link layer's address, or the long header's when a separate radio speaks for the meter.
fn telegram(first: &[u8], rest: &[u8]) -> Telegram {
    let (m, a) = match rest {
        [0x72, a0, a1, a2, a3, m0, m1, v, k, ..] => ([*m0, *m1], [*a0, *a1, *a2, *a3, *v, *k]),
        _ => ([first[2], first[3]], [first[4], first[5], first[6], first[7], first[8], first[9]]),
    };
    let m = u16::from_le_bytes(m);
    // the whole de-CRC'd frame (length byte first), for the PRIOS reader, which needs the address and payload head
    let frame: Vec<u8> = first.iter().chain(rest).copied().collect();
    Telegram {
        at_s: 0.0,
        offset_hz: 0.0,
        mode: "T",
        maker: [10, 5, 0].iter().map(|s| ((m >> s & 31) as u8 + 0x40) as char).collect(),
        number: format!("{:02X}{:02X}{:02X}{:02X}", a[3], a[2], a[1], a[0]),
        version: a[4],
        kind: a[5],
        encrypted: encrypted(rest),
        readings: prios(&frame),
        values: records(rest).map(mbus::readings).unwrap_or_default(),
        snr_db: 0.0,
    }
}

/// A telegram in frame format A, from a reader of octets.
fn format_a(mut octet: impl FnMut() -> Option<u8>) -> Option<Telegram> {
    let mut block = |n: usize| (0..n).map(|_| octet()).collect::<Option<Vec<u8>>>();
    let first = block(12)?;
    let first = checked(&first).filter(|f| f[0] >= 9)?;
    let (mut left, mut rest) = (first[0] as usize - 9, Vec::new());
    while left > 0 {
        // what comes after a block that is lost can't be told apart, but what came before it stands
        let n = left.min(16);
        let Some(b) = block(n + 2) else { break };
        let Some(b) = checked(&b) else { break };
        rest.extend(b);
        left -= n;
    }
    Some(telegram(first, &rest))
}

/// Format B: one CRC for the first 126 octets, at their end, and one more for the rest of a longer telegram.
fn format_b(chips: &mut Chips) -> Option<Telegram> {
    let l = chips.octet()?;
    if l < 12 {
        return None;
    }
    let mut all = vec![l];
    for _ in 1..(l as usize + 1).min(128) {
        all.push(chips.octet()?);
    }
    let mut b = checked(&all)?.to_vec();
    if let Some(left) = (l as usize + 1).checked_sub(128).filter(|&n| n > 2) {
        let rest: Option<Vec<u8>> = (0..left).map(|_| chips.octet()).collect();
        b.extend(rest.as_deref().and_then(checked).unwrap_or(&[]));
    }
    Some(telegram(&b[..10], &b[10..]))
}

/// Mode N: the sync word said which frame format follows, and the frame comes as it is.
fn decode_n(c: &Channel, t: f64, spc: f64, (carrier, deviation): (f32, f32), format: usize) -> Option<(Telegram, usize)> {
    let mut chips = Chips { c, t: t + N_SYNC_LEN as f64 * spc, spc, carrier, deviation, last: 1.0 };
    let got = if format == 0 { format_a(|| chips.octet())? } else { format_b(&mut chips)? };
    Some((Telegram { mode: "N", offset_hz: carrier as f64, ..got }, chips.t as usize))
}

fn decode(c: &Channel, t: f64, spc: f64, (carrier, deviation): (f32, f32)) -> Option<(Telegram, usize)> {
    let mut chips = Chips { c, t: t + SYNC_LEN as f64 * spc, spc, carrier, deviation, last: 1.0 };
    // mode C goes on with a word of its own, in chips that three out of six never makes
    let start = (chips.t, chips.spc);
    let word = (chips.octet()? as u16) << 8 | chips.octet()? as u16;
    let mut found = if (word ^ 0x54CD).count_ones() <= 1 {
        Telegram { mode: "C", ..format_a(|| chips.octet())? }
    } else if (word ^ 0x543D).count_ones() <= 1 {
        Telegram { mode: "C", ..format_b(&mut chips)? }
    } else {
        (chips.t, chips.spc, chips.last) = (start.0, start.1, 1.0);
        let (mut good, mut read) = (0, 0);
        let got = format_a(|| {
            let (b, g) = chips.coded()?;
            // noise makes a word of the code one time in four; a telegram with that many errors is no telegram
            (good, read) = (good + g, read + 2);
            (read < 12 || good * 3 >= read * 2).then_some(b)
        })?;
        Telegram { mode: "T", ..got }
    };
    found.offset_hz = carrier as f64;
    Some((found, chips.t as usize))
}

/// Telegrams in the channel `offset_hz` from the centre of a stretch that comes in pieces.
fn scan_pieces(pieces: impl Iterator<Item = Vec<Complex32>>, fs: f64, offset_hz: f64, phy: &Phy) -> Vec<Telegram> {
    if fs < 8.0 * phy.rate.min(1e5) || offset_hz.abs() + 1.04 * phy.half_width_hz > fs / 2.0 {
        return Vec::new();
    }
    let c = Channel::new(pieces, fs, offset_hz, phy);
    let nominal = c.fs / phy.chip_rate;
    let (busy, floor) = c.busy();
    let good = |(r, carrier, dev, _): (f32, f32, f32, usize)| {
        r > 0.8 && carrier.abs() < phy.max_carrier && (phy.deviation.0..phy.deviation.1).contains(&dev)
    };
    let best = |ts: &[f64], rates: &[f64]| -> Option<(f64, f64, (f32, f32, f32, usize))> {
        ts.iter()
            .flat_map(|&t| rates.iter().map(move |&r| (t, r * nominal)))
            .filter_map(|(t, spc)| Some((t, spc, fit(&c, t, spc, phy)?)))
            .max_by(|a, b| a.2.0.total_cmp(&b.2.0))
    };
    let mut out = Vec::new();
    for (a, b) in busy {
        let mut i = a;
        while i < b {
            let Some(hit) = best(&[i as f64], phy.coarse).filter(|h| good(h.2)) else {
                i += 2;
                continue;
            };
            // the best place and rate nearby
            let near: Vec<f64> = (-3..=12).map(|k| hit.0 + k as f64 * nominal / 10.0).collect();
            let rates: Vec<f64> = (-10..=10).map(|k| 1.0 + k as f64 * 0.01).collect();
            let (t, spc, (_, carrier, dev, which)) = best(&near, &rates).unwrap_or(hit);
            let read = if phy.chip_rate == CHIP_RATE { decode(&c, t, spc, (carrier, dev)) } else { decode_n(&c, t, spc, (carrier, dev), which) };
            match read {
                Some((mut m, end)) => {
                    let e = end.min(c.power.len());
                    let p = c.power[(t as usize).min(e - 1)..e].iter().sum::<f32>() / (e - (t as usize).min(e - 1)) as f32;
                    m.snr_db = 10.0 * (p / floor - 1.0).max(0.01).log10();
                    m.at_s = t / c.fs;
                    m.offset_hz += offset_hz;
                    out.push(m);
                    i = e.max(i + 1);
                }
                None => i = (t + 2.0 * nominal) as usize,
            }
        }
    }
    out
}

/// Telegrams in modes T and C in the channel `offset_hz` from the centre of a capture.
pub fn scan(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Telegram> {
    scan_pieces(iq.chunks(1 << 20).map(|c| c.to_vec()), fs, offset_hz, &PHY_TC)
}

/// The same straight from a monitor's cs8 (seconds of it as floats would be too much memory).
pub fn scan_cs8(cs8: &[u8], fs: f64, offset_hz: f64) -> Vec<Telegram> {
    scan_pieces(cs8.chunks(1 << 21).map(cs8_to_complex), fs, offset_hz, &PHY_TC)
}

/// Mode N's channels that a capture centred on `center_hz` holds, as (offset, bit rate).
fn n_channels(fs: f64, center_hz: f64) -> impl Iterator<Item = (f64, f64)> {
    N_CHANNELS.into_iter().map(move |(hz, rate)| (hz - center_hz, rate)).filter(move |(off, _)| off.abs() + 8e3 < fs / 2.0)
}

/// Telegrams in mode N, in every one of its channels a capture centred on `center_hz` holds.
pub fn scan_n(iq: &[Complex32], fs: f64, center_hz: f64) -> Vec<Telegram> {
    let mut out: Vec<Telegram> = n_channels(fs, center_hz)
        .flat_map(|(off, rate)| scan_pieces(iq.chunks(1 << 20).map(|c| c.to_vec()), fs, off, &phy_n(rate)))
        .collect();
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// The same from a monitor's cs8.
pub fn scan_n_cs8(cs8: &[u8], fs: f64, center_hz: f64) -> Vec<Telegram> {
    let mut out: Vec<Telegram> = n_channels(fs, center_hz)
        .flat_map(|(off, rate)| scan_pieces(cs8.chunks(1 << 21).map(cs8_to_complex), fs, off, &phy_n(rate)))
        .collect();
    out.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    out
}

/// For recognition: telegrams in a capture centred on `center_hz`, if there were any: modes T and C when it holds
/// 868.95 MHz, mode N when it holds 169.4 MHz.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let mut telegrams = scan(iq, fs, CHANNEL_HZ - center_hz);
    telegrams.extend(scan_n(iq, fs, center_hz));
    (!telegrams.is_empty()).then(|| Report { telegrams, seconds: iq.len() as f64 / fs })
}

// ---------- synthetic meters, for tests and the demo ----------

pub struct Meter {
    pub maker: [u8; 3],
    pub number: u32,
    pub version: u8,
    pub kind: u8,
}

/// The demo's water meter: a maker nobody registered and a made-up number.
pub const DEMO: Meter = Meter { maker: *b"XQZ", number: 20_261_221, version: 0x1B, kind: 0x07 };

impl Meter {
    /// Maker, number, version and kind as the link layer sends them.
    fn address(&self) -> Vec<u8> {
        let maker = self.maker.iter().fold(0u16, |v, &c| v << 5 | (c - 0x40) as u16);
        let bcd = |v: u32| ((v / 10 % 10) << 4 | v % 10) as u8;
        let mut a = maker.to_le_bytes().to_vec();
        a.extend([0, 2, 4, 6].map(|k| bcd(self.number / 10u32.pow(k))));
        a.extend([self.version, self.kind]);
        a
    }

    /// Frame format A: length, control, address, then blocks of 16 octets, each block with its CRC.
    pub fn frame_a(&self, payload: &[u8]) -> Vec<u8> {
        let first = [vec![9 + payload.len() as u8, 0x44], self.address()].concat();
        std::iter::once(&first[..]).chain(payload.chunks(16)).flat_map(|b| [b, &crc(b).to_be_bytes()].concat()).collect()
    }

    /// Frame format B: one CRC at the end, for a payload of up to 115 octets.
    pub fn frame_b(&self, payload: &[u8]) -> Vec<u8> {
        let all = [vec![11 + payload.len() as u8, 0x44], self.address(), payload.to_vec()].concat();
        [&all[..], &crc(&all).to_be_bytes()].concat()
    }
}

fn msb_first(v: u32, n: usize) -> impl Iterator<Item = u8> {
    (0..n).rev().map(move |i| (v >> i & 1) as u8)
}

/// Mode T's chips: the preamble, the sync word and the frame in the three-out-of-six code.
pub fn chips_t(frame: &[u8]) -> Vec<u8> {
    let mut c: Vec<u8> = [0, 1].repeat(16);
    c.extend(msb_first(SYNC, SYNC_LEN));
    c.extend(frame.iter().flat_map(|b| [b >> 4, b & 15]).flat_map(|n| msb_first(SIX[n as usize] as u32, 6)));
    c.extend([0, 1, 0, 1]);
    c
}

/// Mode C's: the same start, a word that names the frame format, and the frame as it is.
pub fn chips_c(frame: &[u8], format: char) -> Vec<u8> {
    let mut c: Vec<u8> = [0, 1].repeat(10);
    c.extend(msb_first(SYNC, SYNC_LEN));
    c.extend(msb_first(if format == 'A' { 0x54CD } else { 0x543D }, 16));
    c.extend(frame.iter().flat_map(|&b| msb_first(b as u32, 8)));
    c
}

/// Chips on the air at `fs`: ±50 kHz around `offset_hz`, the edges half a chip long, `rate` times the nominal rate.
pub fn modulate(chips: &[u8], fs: f64, offset_hz: f64, rate: f64, amp: f32) -> Vec<Complex32> {
    fsk(chips, fs, offset_hz, CHIP_RATE * rate, 50e3, 0.25, amp)
}

/// Mode N's bits at `bit_rate` (times `rate`): ±2.4 kHz, each edge as long as a bit, as GFSK's filter leaves it.
pub fn modulate_n(chips: &[u8], fs: f64, offset_hz: f64, bit_rate: f64, rate: f64, amp: f32) -> Vec<Complex32> {
    fsk(chips, fs, offset_hz, bit_rate * rate, 2.4e3, 0.5, amp)
}

/// 2-FSK with straight edges from `edge` of a chip before each boundary to as much after it.
fn fsk(chips: &[u8], fs: f64, offset_hz: f64, chip_rate: f64, deviation: f64, edge: f64, amp: f32) -> Vec<Complex32> {
    let spc = fs / chip_rate;
    let level = |k: isize| if chips[k.clamp(0, chips.len() as isize - 1) as usize] == 1 { 1.0 } else { -1.0 };
    let mut ph = 0f64;
    (0..(chips.len() as f64 * spc) as usize)
        .map(|i| {
            let t = i as f64 / spc;
            let k = t.floor() as isize;
            let x = t - t.floor();
            let v = if x < edge {
                level(k - 1) + (level(k) - level(k - 1)) * (0.5 + x / (2.0 * edge))
            } else if x > 1.0 - edge {
                level(k) + (level(k + 1) - level(k)) * ((x - 1.0) / (2.0 * edge) + 0.5)
            } else {
                level(k)
            };
            ph += 2.0 * std::f64::consts::PI * (offset_hz + deviation * v) / fs;
            Complex32::from_polar(amp, ph as f32)
        })
        .collect()
}

/// Mode N's bits: the preamble, the sync word that names the frame format, and the frame as it is.
pub fn chips_n(frame: &[u8], format: char) -> Vec<u8> {
    let mut c: Vec<u8> = [0, 1].repeat(8);
    c.extend(msb_first(if format == 'A' { 0xF68D } else { 0xF672 }, 16));
    c.extend(frame.iter().flat_map(|&b| msb_first(b as u32, 8)));
    c.extend([0, 1, 0, 1]);
    c
}

/// Adds the demo's water meter to a capture, `offset_hz` from the centre and `t0` seconds into its schedule: a
/// telegram every 8 s, at 3, 11, 19…, its content encrypted, as meters send it now.
pub fn add_demo(x: &mut [Complex32], fs: f64, offset_hz: f64, t0: f64) {
    if offset_hz.abs() + 100e3 > fs / 2.0 {
        return;
    }
    let mut payload = vec![0x7A, 0x2C, 0x00, 0x20, 0x05];
    payload.extend((0..32u8).map(|i| i.wrapping_mul(167) ^ 0x5A));
    let packet = modulate(&chips_t(&DEMO.frame_a(&payload)), fs, offset_hz, 1.0, 0.35);
    let mut at = 3.0 + ((t0 - 3.0) / 8.0).ceil() * 8.0;
    while at < t0 + x.len() as f64 / fs {
        for (o, v) in x.iter_mut().skip(((at - t0) * fs) as usize).zip(&packet) {
            *o += *v;
        }
        at += 8.0;
    }
}

/// A Diehl/IZAR PRIOS water-meter body: CI, a header we do not read, and the two registers scrambled with the first
/// published key, so our reader gets them back. For the demo and the test.
pub fn prios_body(address: &[u8], total_l: u32, prev_l: u32) -> Vec<u8> {
    let plain: Vec<u8> = std::iter::once(0x4B).chain(total_l.to_le_bytes()).chain(prev_l.to_le_bytes()).chain([0, 0]).collect();
    let header = [0xA2u8, 0x01, 0x1A, 0x00, 0x00]; // CI then frame bytes 11..15
    // the seed reads frame bytes 2..14: the address (8), the CI and the first three header bytes
    let mut head = vec![0u8, 0x44];
    head.extend_from_slice(address);
    head.extend_from_slice(&header[..4]);
    let ks = prios_stream(prios_seed(&head, PRIOS_KEYS[0]), plain.len());
    [&header[..], &plain.iter().zip(&ks).map(|(a, b)| a ^ b).collect::<Vec<u8>>()].concat()
}

/// The demo's second water meter: a Diehl/IZAR one in the PRIOS format, whose readings the app can show (123.456 m³
/// now, 123.000 m³ before). A made-up number; the maker code is Diehl's, so it reads as one.
pub const DEMO_PRIOS: Meter = Meter { maker: *b"SAP", number: 20_262_223, version: 0xCC, kind: 0x01 };

/// The demo's heat meter, which sends in the clear: 12,345 kWh, 456.7 m³, 1250 W, 61.5 °C there and 42.3 °C back.
pub const DEMO_HEAT: Meter = Meter { maker: *b"XQZ", number: 20_261_223, version: 0x02, kind: 0x04 };
pub const DEMO_HEAT_PAYLOAD: [u8; 29] = [
    0x7A, 0x15, 0x00, 0x00, 0x00, 0x0C, 0x06, 0x45, 0x23, 0x01, 0x00, 0x0C, 0x15, 0x67, 0x45, 0x00, 0x00, 0x02, 0x2B, 0xE2, 0x04, 0x0A, 0x5A, 0x15, 0x06, 0x0A,
    0x5E, 0x23, 0x04,
];

/// Adds the two demo meters whose readings the app can show, `offset_hz` from the centre, each with a telegram every
/// 8 s: the PRIOS one at 5, 13, 21…, the heat meter at 7, 15, 23…
pub fn add_demo_prios(x: &mut [Complex32], fs: f64, offset_hz: f64, t0: f64) {
    if offset_hz.abs() + 100e3 > fs / 2.0 {
        return;
    }
    for (frame, first) in [(DEMO_PRIOS.frame_a(&prios_body(&DEMO_PRIOS.address(), 123_456, 123_000)), 5.0), (DEMO_HEAT.frame_a(&DEMO_HEAT_PAYLOAD), 7.0)] {
        let packet = modulate(&chips_t(&frame), fs, offset_hz, 1.0, 0.3);
        let mut at = first + ((t0 - first) / 8.0f64).ceil() * 8.0;
        while at < t0 + x.len() as f64 / fs {
            for (o, v) in x.iter_mut().skip(((at - t0) * fs) as usize).zip(&packet) {
                *o += *v;
            }
            at += 8.0;
        }
    }
}

/// The demo's gas meter, in mode N.
pub const DEMO_GAS: Meter = Meter { maker: *b"XQZ", number: 20_261_222, version: 0x30, kind: 0x03 };

/// Adds the demo's gas meter to a capture centred on `center_hz`: channel 2a at 2.4 kbit/s, a telegram every 15 s
/// at 6, 21, 36…, encrypted.
pub fn add_demo_n(x: &mut [Complex32], fs: f64, center_hz: f64, t0: f64) {
    let (hz, rate) = N_CHANNELS[2];
    let offset_hz = hz - center_hz;
    if offset_hz.abs() + 8e3 > fs / 2.0 {
        return;
    }
    let mut payload = vec![0x7A, 0x41, 0x00, 0x20, 0x05];
    payload.extend((0..16u8).map(|i| i.wrapping_mul(91) ^ 0xA5));
    let packet = modulate_n(&chips_n(&DEMO_GAS.frame_a(&payload), 'A'), fs, offset_hz, rate, 1.0, 0.35);
    let mut at = 6.0 + ((t0 - 6.0) / 15.0).ceil() * 15.0;
    while at < t0 + x.len() as f64 / fs {
        for (o, v) in x.iter_mut().skip(((at - t0) * fs) as usize).zip(&packet) {
            *o += *v;
        }
        at += 15.0;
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

    /// `n` copies of a packet 20 ms apart over noise, `snr_db` in 200 kHz.
    fn capture(packet: &[Complex32], n: usize, fs: f64, snr_db: f64, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (fs * 0.02 * (n + 1) as f64) as usize];
        for k in 0..n {
            for (o, v) in x.iter_mut().skip((fs * 0.02 * (k as f64 + 0.4)) as usize + k).zip(packet) {
                *o += *v;
            }
        }
        let power = packet[0].norm_sqr() as f64;
        Noise(seed).add(&mut x, (power * fs / 200e3 / 10f64.powf(snr_db / 10.0) / 2.0).sqrt());
        x
    }

    #[test]
    fn check_values() {
        // EN 13757-4's CRC over "123456789" (CRC-16/EN-13757 in the RevEng catalogue)
        assert_eq!(crc(b"123456789"), 0xC2B7);
        assert!(SIX.iter().all(|w| w.count_ones() == 3));
    }

    #[test]
    fn a_meter_in_mode_t_with_a_poor_clock() {
        let short = [vec![0x7A, 0x01, 0x00, 0x00, 0x05], vec![0x5A; 27]].concat();
        for (fs, rate) in [(4e6, 1.0), (2.4e6, 0.95), (1e6, 1.0), (4.56e6, 1.05)] {
            // 20 kHz off, 868.95 MHz a quarter of the way up the capture
            let x = capture(&modulate(&chips_t(&DEMO.frame_a(&short)), fs, 0.2 * fs + 20e3, rate, 0.3), 5, fs, 12.0, 3);
            let got = scan(&x, fs, 0.2 * fs);
            assert_eq!(got.len(), 5, "{fs} {rate} {got:?}");
            let m = &got[0];
            assert_eq!((m.mode, &m.maker[..], &m.number[..], m.version, m.kind, m.encrypted), ("T", "XQZ", "20261221", 0x1B, 7, Some(true)));
            assert!((m.offset_hz - 0.2 * fs - 20e3).abs() < 6e3, "{}", m.offset_hz);
            // 32 preamble chips before the sync word, whose last ten preamble chips count as its own
            assert!((m.at_s - 0.008 - 32e-5 / rate).abs() < 1e-4, "{}", m.at_s);
        }
    }

    #[test]
    fn a_meter_in_mode_c_in_both_formats() {
        let open = [vec![0x7A, 0x07, 0x00, 0x00, 0x00], vec![0x11; 40]].concat();
        let fs = 2.4e6;
        for (chips, name) in [(chips_c(&DEMO.frame_a(&open), 'A'), "A"), (chips_c(&DEMO.frame_b(&open), 'B'), "B")] {
            let x = capture(&modulate(&chips, fs, -310e3, 1.0, 0.3), 3, fs, 13.0, 5);
            let got = scan(&x, fs, -300e3);
            assert_eq!(got.len(), 3, "{name} {got:?}");
            assert_eq!((got[0].mode, &got[0].number[..], got[0].encrypted), ("C", "20261221", Some(false)), "{name}");
        }
    }

    #[test]
    fn a_radio_that_speaks_for_a_meter() {
        // a long header names the meter; the link layer names the radio
        let heat = Meter { maker: *b"HEA", number: 1_234_567, version: 2, kind: 4 };
        let mut p = vec![0x72];
        let a = heat.address();
        p.extend([&a[2..6], &a[..2], &a[6..], &[0x01, 0x00, 0x00, 0x07, 0x2F, 0x2F]].concat());
        let fs = 1.2e6;
        let x = capture(&modulate(&chips_t(&DEMO.frame_a(&p)), fs, 0.0, 1.0, 0.3), 1, fs, 15.0, 9);
        let got = scan(&x, fs, 0.0);
        assert_eq!(got.len(), 1);
        assert_eq!((&got[0].maker[..], &got[0].number[..], got[0].kind, got[0].encrypted), ("HEA", "01234567", 4, Some(true)));
    }

    #[test]
    fn a_prios_water_meter_reads_its_registers() {
        let body = prios_body(&DEMO_PRIOS.address(), 123_456, 123_000);
        // noise, a frequency offset and clock drift, as the project asks of a decoder
        for (fs, rate, off) in [(2.4e6, 1.0, -300e3), (1e6, 1.05, 60e3), (4e6, 0.95, 0.2 * 4e6)] {
            let x = capture(&modulate(&chips_t(&DEMO_PRIOS.frame_a(&body)), fs, off + 15e3, rate, 0.3), 4, fs, 13.0, 7);
            let got = scan(&x, fs, off);
            assert!(!got.is_empty(), "{fs} {rate}");
            let r = got[0].readings.as_ref().expect("readings");
            assert_eq!((r.total_l, r.prev_l), (123_456, Some(123_000)), "{fs} {rate}");
        }
    }

    #[test]
    fn an_open_telegram_of_several_blocks() {
        let heat = DEMO_HEAT_PAYLOAD;
        // the same behind the longer headers, and long enough for a second CRC in format B
        let long = [&heat[..], &[0x2F; 90], &[0x0A, 0x66, 0x01, 0x02]].concat();
        let radio = [&[0x72u8], &DEMO_HEAT.address()[2..6], &DEMO_HEAT.address()[..2], &DEMO_HEAT.address()[6..], &[1, 0, 0, 0], &heat[5..]].concat();
        let layer = [&[0x8Cu8, 0x20, 0x07][..], &[0x78], &heat[5..]].concat();
        let main = [("energy_kWh", 12_345.0), ("volume_m3", 456.7), ("power_W", 1250.0), ("supply_temperature_C", 61.5), ("return_temperature_C", 42.3)];
        let fs = 2.4e6;
        for (i, (chips, room)) in [
            (chips_t(&DEMO_HEAT.frame_a(&heat)), false),
            (chips_c(&DEMO_HEAT.frame_a(&radio), 'A'), false),
            (chips_c(&DEMO_HEAT.frame_b(&layer), 'B'), false),
            (chips_t(&DEMO_HEAT.frame_a(&long)), true),
        ]
        .into_iter()
        .enumerate()
        {
            // noise, 15 kHz off and a clock 2% out
            // (the long one lasts 19 ms: three of them would leave no silence to measure the noise in)
            let n = if room { 1 } else { 3 };
            let x = capture(&modulate(&chips, fs, -285e3, [1.02, 0.98, 1.0, 1.0][i], 0.3), n, fs, 14.0, 21 + i as u64);
            let got = scan(&x, fs, -300e3);
            assert_eq!(got.len(), n, "{i} {got:?}");
            let read: Vec<_> = got[0].values.iter().map(|r| (r.what, r.value)).collect();
            assert_eq!((&read[..5], read.get(5)), (&main[..], room.then_some(&("temperature_C", 20.1))), "{i}");
            assert_eq!((got[0].encrypted, &got[0].number[..]), (Some(false), "20261223"), "{i}");
        }
        // a wrong bit in the last block loses what is in it, not the meter
        let mut f = DEMO_HEAT.frame_a(&heat);
        let n = f.len();
        f[n - 4] ^= 0x10;
        let mut octets = f.into_iter();
        let t = format_a(|| octets.next()).unwrap();
        assert_eq!((t.number.as_str(), t.encrypted, t.values.len()), ("20261223", Some(false), 1));
    }

    #[test]
    fn an_encrypted_meter_yields_no_readings() {
        // the plain demo meter sends a real-encryption header, not PRIOS: no readings come out
        let short = [vec![0x7A, 0x01, 0x00, 0x00, 0x05], vec![0x5A; 27]].concat();
        let fs = 2e6;
        let x = capture(&modulate(&chips_t(&DEMO.frame_a(&short)), fs, 20e3, 1.0, 0.3), 3, fs, 14.0, 4);
        let got = scan(&x, fs, 0.0);
        assert!(!got.is_empty());
        assert!(got.iter().all(|m| m.readings.is_none() && m.values.is_empty()), "{got:?}");
    }

    #[test]
    fn noise_is_no_meter() {
        let mut x = vec![Complex32::default(); 4_000_000];
        Noise(11).add(&mut x, 0.1);
        // bursts of noise too, which open the gate
        for k in 0..20 {
            let from = 200_000 * k;
            for v in &mut x[from..from + 20_000] {
                *v *= 4.0;
            }
        }
        assert!(scan(&x, 2e6, 100e3).is_empty());
    }

    #[test]
    fn the_demo_meter_calls_every_8_s() {
        let fs = 1e6;
        let mut x = vec![Complex32::default(); 10_000_000];
        Noise(2).add(&mut x, 0.02);
        add_demo(&mut x, fs, 100e3, 2.0);
        let at: Vec<f64> = scan(&x, fs, 100e3).iter().map(|m| (m.at_s * 10.0).round() / 10.0).collect();
        assert_eq!(at, [1.0, 9.0]);
    }

    /// Mode N packets at their moments (seconds) over noise, `snr_db` in 12.5 kHz.
    fn capture_n(packets: &[(Vec<Complex32>, f64)], seconds: f64, fs: f64, snr_db: f64, seed: u64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); (fs * seconds) as usize];
        for (p, at) in packets {
            for (o, v) in x.iter_mut().skip((at * fs) as usize).zip(p) {
                *o += *v;
            }
        }
        let power = packets[0].0[0].norm_sqr() as f64;
        Noise(seed).add(&mut x, (power * fs / 12.5e3 / 10f64.powf(snr_db / 10.0) / 2.0).sqrt());
        x
    }

    #[test]
    fn meters_in_mode_n_on_two_channels() {
        let fs = 1.2e6;
        let center = 169.44e6;
        let gas = Meter { maker: *b"GAS", number: 7_654_321, version: 0x30, kind: 3 };
        let secret = [vec![0x7A, 0x03, 0x00, 0x20, 0x05], vec![0x77; 24]].concat();
        let open = [vec![0x7A, 0x04, 0x00, 0x00, 0x00], vec![0x11; 30]].concat();
        // channel 2a at 2.4 kbit/s in format A and 3b at 4.8 kbit/s in format B; crystals 9 ppm out, clocks fast
        let (a, b) = (N_CHANNELS[2], N_CHANNELS[5]);
        let packets = [
            (modulate_n(&chips_n(&gas.frame_a(&secret), 'A'), fs, a.0 - center + 1.5e3, a.1, 1.003, 0.3), 0.05),
            (modulate_n(&chips_n(&DEMO.frame_b(&open), 'B'), fs, b.0 - center - 1.5e3, b.1, 0.998, 0.3), 0.12),
            (modulate_n(&chips_n(&gas.frame_a(&secret), 'A'), fs, a.0 - center + 1.5e3, a.1, 1.003, 0.3), 0.35),
        ];
        let x = capture_n(&packets, 0.6, fs, 12.0, 4);
        let got = report(&x, fs, center).expect("telegrams").telegrams;
        let seen: Vec<(&str, &str, u8, Option<bool>)> = got.iter().map(|m| (m.mode, &m.number[..], m.kind, m.encrypted)).collect();
        assert_eq!(seen, [("N", "07654321", 3, Some(true)), ("N", "20261221", 7, Some(false)), ("N", "07654321", 3, Some(true))], "{got:?}");
        assert_eq!(got[0].maker, "GAS");
        assert!((got[0].offset_hz - (a.0 - center + 1.5e3)).abs() < 300.0, "{}", got[0].offset_hz);
        assert!((got[1].offset_hz - (b.0 - center - 1.5e3)).abs() < 300.0, "{}", got[1].offset_hz);
        // the end of the preamble, where the sync word's correlation starts, 8 bits in
        assert!((got[0].at_s - 0.05 - 8.0 / a.1).abs() < 2e-3, "{}", got[0].at_s);
        // modes T and C are not there, nor is mode N in a capture without the band
        assert!(scan(&x, fs, CHANNEL_HZ - center).is_empty());
        assert!(scan_n(&x, fs, 433.92e6).is_empty());
    }

    #[test]
    fn noise_is_no_meter_in_mode_n() {
        let fs = 0.5e6;
        let mut x = vec![Complex32::default(); 1_000_000];
        Noise(13).add(&mut x, 0.1);
        for k in 0..10 {
            let from = 100_000 * k;
            for v in &mut x[from..from + 30_000] {
                *v *= 4.0;
            }
        }
        assert!(scan_n(&x, fs, 169.44e6).is_empty());
    }

    #[test]
    fn the_demo_gas_meter_calls_every_15_s() {
        let fs = 0.25e6;
        let mut x = vec![Complex32::default(); 5_000_000];
        Noise(5).add(&mut x, 0.01);
        add_demo_n(&mut x, fs, 169.44e6, 2.0);
        let got = scan_n(&x, fs, 169.44e6);
        let at: Vec<f64> = got.iter().map(|m| (m.at_s * 10.0).round() / 10.0).collect();
        assert_eq!(at, [4.0, 19.0], "{got:?}");
        assert_eq!((&got[0].number[..], got[0].kind, got[0].encrypted), ("20261222", 3, Some(true)));
    }

    /// Telegrams read against SNR in 200 kHz (`cargo test --release wmbus -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn sensitivity() {
        let p = [vec![0x7A, 0x01, 0x00, 0x00, 0x05], vec![0x5A; 27]].concat();
        for snr in [14.0, 12.0, 10.0, 9.0, 8.0, 7.0, 6.0] {
            let count = |chips: &[u8], fs: f64| scan(&capture(&modulate(chips, fs, 10e3, 1.0002, 0.3), 40, fs, snr, 7), fs, 0.0).len();
            eprintln!(
                "{snr:>4} dB: T {}/40, C {}/40, format B {}/40",
                count(&chips_t(&DEMO.frame_a(&p)), 2.4e6), count(&chips_c(&DEMO.frame_a(&p), 'A'), 2.4e6), count(&chips_c(&DEMO.frame_b(&p), 'B'), 2.4e6)
            );
        }
    }
}
