//! FLEX, Motorola's paging code: frames of 1.875 s, 128 to a cycle of four minutes and 15 cycles to an hour, so that a
//! pager wakes only for its own frame. Each frame opens at 1600 bit/s with two levels (±4.8 kHz): alternating bits, then
//! Sync 1, whose 16-bit code says how the rest is sent (1600 or 3200 symbols a second, two or four levels), and then the
//! frame information word with the cycle and frame number. After a short Sync 2 comes the data: 11 blocks of eight
//! words in each of one to four phases, each block's bits interleaved over its words. A phase starts with the block
//! information word, which says where the addresses end and their vector words begin; a vector word says what its page
//! carries (a tone, digits, text, binary data).
//!
//! Words have the BCH(31,21) code of POCSAG (pager.rs), sent with the lowest bit first. Which way the code's terms run
//! is not settled in the sources we read, so both are tried on the frame information word, and the one that holds is
//! used for the rest of the frame. The information words also carry a checksum of their own: their nibbles add up to 15.
//! Sync 1 is sent with the opposite polarity to the words (as multimon-ng reads it); either way round is tried.
//!
//! From multimon-ng's demod_flex.c (the modes, the sync, the fields and the interleaving), checked against each other on
//! synthetic frames only. The code is our own.

use rustfft::num_complex::Complex32;

use crate::pager::{Bch, Kind, Page, bch_encode, fsk};
use crate::voice::{Air, Fit, Lcg, Track};

pub const MODE: &str = "FLEX";
const MARKER: u32 = 0xA6C6_AAAA;
/// Sync 1's code: symbol rate and levels.
const MODES: [(u16, u32, u8); 5] = [(0x870C, 1600, 2), (0xB068, 1600, 4), (0x7B18, 3200, 2), (0xDEA0, 3200, 4), (0x4C7C, 3200, 4)];
/// Words in a phase: 11 blocks of eight.
const WORDS: usize = 88;
const SYNC2_S: f64 = 0.025;
const DATA_S: f64 = 1.76;
const SYNC_MATCH: f32 = 0.8;
/// Idle words: all zeros or all ones.
const IDLE: [u32; 2] = [0, 0x1F_FFFF];
/// How fast the symbol clock follows the data (Gardner's detector).
const TIMING_GAIN: f64 = 0.02;

/// One frame: where it started, how it was sent, the network's time and the pages in it.
#[derive(Clone, Debug)]
pub struct Frame {
    pub t: f64,
    pub speed: u32,
    pub levels: u8,
    pub cycle: u8,
    pub frame: u8,
    /// Words that passed their check.
    pub words: u32,
    pub pages: Vec<Page>,
    /// The data symbols as read, in levels: ±1, and ±⅓ for the inner ones of four.
    pub symbols: Vec<f32>,
}

/// The two ways a word's code may run: as POCSAG's in the order sent, or with the data bits as the high terms in their
/// own order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Order {
    Sent,
    Kept,
}

impl Order {
    fn to_pocsag(self, w: u32) -> u32 {
        match self {
            Order::Sent => w.reverse_bits(),
            Order::Kept => (w & 0x1F_FFFF) << 11 | ((w >> 21) & 0x3FF) << 1 | w >> 31,
        }
    }

    fn from_pocsag(self, c: u32) -> u32 {
        match self {
            Order::Sent => c.reverse_bits(),
            Order::Kept => (c >> 11) | ((c >> 1) & 0x3FF) << 21 | (c & 1) << 31,
        }
    }

    /// A word's 21 bits of data once its code held.
    fn data(self, code: &Bch, w: u32) -> Option<u32> {
        code.correct(self.to_pocsag(w)).map(|c| self.from_pocsag(c) & 0x1F_FFFF)
    }

    fn encode(self, data: u32) -> u32 {
        match self {
            Order::Sent => bch_encode(data.reverse_bits() >> 11).reverse_bits(),
            Order::Kept => self.from_pocsag(bch_encode(data)),
        }
    }
}

/// The nibbles of an information word add up to 15.
fn checksum_holds(w: u32) -> bool {
    let sum = (0..5).map(|i| w >> (4 * i) & 0xF).sum::<u32>() + (w >> 20 & 1);
    sum & 0xF == 0xF
}

/// Sets the checksum nibble of an information word.
fn with_checksum(w: u32) -> u32 {
    let w = w & !0xF;
    let sum = (1..5).map(|i| w >> (4 * i) & 0xF).sum::<u32>() + (w >> 20 & 1);
    w | (0xF - (sum & 0xF)) & 0xF
}

fn boxcar(sps: f64) -> (Vec<f32>, f64) {
    let n = sps.round().max(1.0) as usize;
    // a filter of n samples puts a symbol's middle this far before the output that covers it
    (vec![1.0 / n as f32; n], (n - 1) as f64 / 2.0)
}

/// Data symbols from `start` on, the symbol clock following them.
fn read(track: &Track, start: f64, n: usize, sps: f64, fit: &Fit) -> Vec<f32> {
    let mut out: Vec<f32> = Vec::with_capacity(n);
    let mut t = start;
    for k in 0..n {
        let y = track.symbol(t, fit);
        if k > 0 {
            let e = (y - out[k - 1]) * track.symbol(t - sps / 2.0, fit);
            t -= TIMING_GAIN * sps * e.clamp(-1.0, 1.0) as f64;
        }
        out.push(y);
        t += sps;
    }
    out
}

/// The phases' words from data symbols: one phase (A) at 1600/2, two at 1600/4 (A, B) and 3200/2 (A, C), four at
/// 3200/4. A block's 256 bits go to its eight words in turn, the lowest bit first.
fn phases(symbols: &[f32], levels: u8, fast: bool, flip: bool) -> Vec<Vec<u32>> {
    let count = (if levels == 4 { 2 } else { 1 }) * (if fast { 2 } else { 1 });
    let mut out = vec![vec![0u32; WORDS]; count];
    let mut bit = vec![0usize; count];
    let mut put = |p: usize, b: bool| {
        let c = bit[p];
        if c < WORDS * 32 {
            out[p][(c >> 8) * 8 + (c & 7)] |= (b as u32) << ((c & 255) >> 3);
            bit[p] += 1;
        }
    };
    for (k, &v) in symbols.iter().enumerate() {
        let v = if flip { -v } else { v };
        let first = if fast && k % 2 == 1 { count / 2 } else { 0 };
        put(first, v > 0.0);
        if levels == 4 {
            put(first + 1, v.abs() < 2.0 / 3.0);
        }
    }
    out
}

/// The pages of one phase: its block information word says which words are addresses and where their vectors are.
fn pages(words: &[Option<u32>]) -> Vec<Page> {
    let Some(biw) = words[0].filter(|w| !IDLE.contains(w)) else { return Vec::new() };
    let first = ((biw >> 8) & 3) as usize + 1;
    let vectors = ((biw >> 10) & 0x3F) as usize;
    if vectors < first || vectors + (vectors - first) > WORDS {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = first;
    while i < vectors {
        let Some(a) = words[i].filter(|w| !IDLE.contains(w)) else {
            i += 1;
            continue;
        };
        // a long address takes two words
        let long = !(0x8001..=0x1E_0000).contains(&a);
        let to = if long { a as u64 | (words.get(i + 1).copied().flatten().unwrap_or(0) as u64) << 21 } else { a as u64 };
        // a page counts once its vector came through, which says what it carries
        let kind = match words[vectors + i - first].map(|v| (v >> 4) & 7) {
            Some(2) => Some(Kind::Tone),
            Some(3 | 4 | 7) => Some(Kind::Numeric),
            Some(5) => Some(Kind::Alpha),
            Some(_) => Some(Kind::Other),
            None => None,
        };
        if let Some(kind) = kind {
            out.push(Page { to, kind });
        }
        i += if long { 2 } else { 1 };
    }
    out
}

/// The frames in FM audio at `rate`.
pub fn frames(audio: &[f32], rate: f64) -> Vec<Frame> {
    let (slow, fast) = (rate / 1600.0, rate / 3200.0);
    let (h1, d1) = boxcar(slow);
    let (h2, d2) = boxcar(fast);
    let mut t1 = Track::with_symbols(rate, 1600.0, h1);
    let mut t2 = Track::with_symbols(rate, 3200.0, h2);
    t1.push(audio);
    t2.push(audio);
    let marker: Vec<f32> = (0..32).rev().map(|i| if MARKER >> i & 1 == 1 { 1.0 } else { -1.0 }).collect();
    let code = Bch::new();
    let end = t1.end() - 100.0 * slow;
    let mut out = Vec::new();
    let mut from = 16.0 * slow;
    while let Some((m, fit)) = t1.hunt(from, end, &marker, SYNC_MATCH) {
        from = m + 32.0 * slow;
        let bits = |at: f64, n: usize| (0..n).fold(0u32, |v, j| (v << 1) | (t1.symbol(at + j as f64 * slow, &fit) > 0.0) as u32);
        let (mode, inverse) = (bits(m - 16.0 * slow, 16) as u16, bits(m + 32.0 * slow, 16) as u16);
        if (mode ^ !inverse).count_ones() >= 4 {
            continue;
        }
        let Some(&(_, speed, levels)) = MODES.iter().find(|(c, _, _)| (c ^ mode).count_ones() < 4) else { continue };
        // the frame information word, the lowest bit first
        let fiw_at = m + 64.0 * slow;
        let raw = (0..32).fold(0u32, |w, j| w | ((t1.symbol(fiw_at + j as f64 * slow, &fit) > 0.0) as u32) << j);
        let read_fiw = |flip: bool, order: Order| {
            let w = if flip { !raw } else { raw };
            order.data(&code, w).filter(|&d| checksum_holds(d)).map(|d| (flip, order, d))
        };
        let tries = [(true, Order::Sent), (true, Order::Kept), (false, Order::Sent), (false, Order::Kept)];
        let Some((flip, order, fiw)) = tries.into_iter().find_map(|(f, o)| read_fiw(f, o)) else { continue };
        // the data, after Sync 2, at the frame's own rate
        let fiw_end = fiw_at - d1 + 31.5 * slow;
        let sps = if speed == 3200 { fast } else { slow };
        let start = fiw_end + SYNC2_S * rate + sps / 2.0;
        let (track, delay) = if speed == 3200 { (&t2, d2) } else { (&t1, d1) };
        // a frame is longer than most captures: the blocks that came whole
        let per_block = if speed == 3200 { 512 } else { 256 };
        let room = ((track.end() - start - delay) / sps - 4.0).max(0.0) as usize;
        let blocks = (room / per_block).min(WORDS / 8);
        let mut words = 1;
        let mut heard = Vec::new();
        let symbols = if blocks > 0 { read(track, start + delay, blocks * per_block, sps, &fit) } else { Vec::new() };
        if blocks > 0 {
            for phase in phases(&symbols, levels, speed == 3200, flip) {
                let data: Vec<Option<u32>> = phase.iter().enumerate().map(|(k, &w)| (k < blocks * 8).then(|| order.data(&code, w)).flatten()).collect();
                words += data.iter().flatten().count() as u32;
                heard.extend(pages(&data));
            }
        }
        let (cycle, frame) = ((fiw >> 4 & 0xF) as u8, (fiw >> 8 & 0x7F) as u8);
        out.push(Frame { t: t1.seconds(m), speed, levels, cycle, frame, words, pages: heard, symbols });
        from = m + 1.8 * rate;
    }
    out
}

// ---------- synthesis (tests and the demo) ----------

/// A page to send: the capcode, the vector type (2 tone, 3 numeric, 5 text, 6 binary) and how many message words.
#[derive(Clone, Copy, Debug)]
pub struct Sent {
    pub capcode: u32,
    pub kind: u32,
    pub words: usize,
}

/// One phase's 88 words of data for `pages`, which have to fit.
fn phase_words(pages: &[Sent], g: &mut Lcg) -> Vec<u32> {
    let n = pages.len();
    let vectors = 1 + n;
    let mut words = vec![IDLE[1]; WORDS];
    words[0] = with_checksum((vectors as u32) << 10);
    let mut message = vectors + n;
    for (i, p) in pages.iter().enumerate() {
        words[1 + i] = p.capcode + 0x8000;
        let v = p.kind << 4 | (message as u32) << 7 | (p.words as u32) << 14;
        words[vectors + i] = with_checksum(v);
        for _ in 0..p.words {
            words[message] = (0..21).fold(0, |v, _| v << 1 | g.bit() as u32);
            message += 1;
        }
    }
    words
}

/// Bits of a phase as sent: block by block, a bit of each of its eight words in turn, the lowest first.
fn phase_bits(words: &[u32]) -> Vec<bool> {
    (0..WORDS * 32).map(|c| words[(c >> 8) * 8 + (c & 7)] >> ((c & 255) >> 3) & 1 == 1).collect()
}

/// A frame: the pages are dealt out over its phases. Symbols at the frame's rate (Sync 1 and the frame information
/// word at 1600 have each symbol twice when it is 3200), as levels of ±1 for 4.8 kHz.
pub(crate) fn synth_frame(mode: usize, cycle: u8, frame: u8, pages: &[Sent], g: &mut Lcg) -> Vec<f32> {
    let (code, speed, levels) = MODES[mode];
    let order = Order::Sent;
    let repeat = (speed / 1600) as usize;
    let slow = |bits: &[bool], up: bool| bits.iter().flat_map(|&b| std::iter::repeat_n(if b == up { 1.0 } else { -1.0 }, repeat)).collect::<Vec<f32>>();
    let msb = |v: u64, n: usize| (0..n).rev().map(|i| v >> i & 1 == 1).collect::<Vec<_>>();
    // Sync 1 in its own polarity (a one is the lower frequency), the frame information word in the words' one
    let sync1 = [
        msb(0xAAAA_AAAA, 32),
        msb(code as u64, 16),
        msb(MARKER as u64, 32),
        msb(!code as u64 & 0xFFFF, 16),
        msb(!(MARKER >> 16) as u64 & 0xFFFF, 16),
    ]
    .concat();
    let mut out = slow(&sync1, false);
    let fiw = with_checksum((cycle as u32 & 0xF) << 4 | (frame as u32 & 0x7F) << 8);
    let fiw = order.encode(fiw);
    out.extend(slow(&(0..32).map(|j| fiw >> j & 1 == 1).collect::<Vec<_>>(), true));
    let sync2 = (SYNC2_S * speed as f64).round() as usize;
    out.extend((0..sync2).map(|k| if k % 2 == 0 { 1.0 } else { -1.0 }));
    let fast = speed == 3200;
    let count = (if levels == 4 { 2 } else { 1 }) * (if fast { 2 } else { 1 });
    let bits: Vec<Vec<bool>> = (0..count)
        .map(|p| {
            let mine: Vec<Sent> = pages.iter().skip(p).step_by(count).copied().collect();
            let words: Vec<u32> = phase_words(&mine, g).into_iter().map(|w| order.encode(w)).collect();
            phase_bits(&words)
        })
        .collect();
    let n = (DATA_S * speed as f64).round() as usize;
    for k in 0..n {
        let first = if fast && k % 2 == 1 { count / 2 } else { 0 };
        let i = if fast { k / 2 } else { k };
        let a = bits[first][i];
        out.push(if levels == 4 {
            let inner = bits[first + 1][i];
            (if a { 1.0 } else { -1.0 }) * if inner { 1.0 / 3.0 } else { 1.0 }
        } else if a {
            1.0
        } else {
            -1.0
        });
    }
    out
}

/// Frames one after another from `air.start_s`.
pub(crate) fn synth(mode: usize, frames: &[(u8, u8, Vec<Sent>)], air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let speed = MODES[mode].1 as f64;
    let levels: Vec<f32> = frames.iter().flat_map(|(c, f, p)| synth_frame(mode, *c, *f, p, g)).collect();
    fsk(speed, &levels, 4800.0, air, g)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pager::report;

    fn pages_of(n: u32) -> Vec<Sent> {
        (0..n).map(|k| Sent { capcode: 0x1_2000 + 17 * k, kind: [2, 3, 5, 6][k as usize % 4], words: [0, 2, 4, 3][k as usize % 4] }).collect()
    }

    #[test]
    fn words_and_checksums_round_trip() {
        let code = Bch::new();
        let mut g = Lcg(5);
        for order in [Order::Sent, Order::Kept] {
            for _ in 0..100 {
                let d = (0..21).fold(0u32, |v, _| v << 1 | g.bit() as u32);
                let w = order.encode(d) ^ 1 << 3 ^ 1 << 27;
                assert_eq!(order.data(&code, w), Some(d));
            }
        }
        for v in [0u32, 0x1234, 0x1F_FFF0] {
            assert!(checksum_holds(with_checksum(v)));
        }
        // the words' polarity can be told from the checksum: turned over, a word still passes the code but not the sum
        let w = with_checksum(5 << 4 | 77 << 8);
        let sent = Order::Sent.encode(w);
        assert!(Order::Sent.data(&code, !sent).is_some_and(|d| !checksum_holds(d)));
    }

    #[test]
    fn every_mode_with_noise_offset_and_drift() {
        let fs = 2_280_000.0;
        for mode in 0..4 {
            for drift in [-60.0, 60.0] {
                let sent = pages_of(9);
                let frames = vec![(3u8, 41u8, sent.clone()), (3, 42, sent.clone())];
                // four levels need more: 3 dB more for the same distance between them, and the outer ones are cut by the channel
                let snr = if MODES[mode].2 == 4 { 20.0 } else { 14.0 };
                let air = Air { seconds: 4.1, fs, offset_hz: -400e3 + 900.0, noise: crate::voice::noise_for(snr, 0.09, 12.5e3, fs), drift_ppm: drift, start_s: 0.2 };
                let x = synth(mode, &frames, &air, &mut Lcg(7));
                let s = report(&x, fs, -400e3).expect("frames");
                let (_, speed, levels) = MODES[mode];
                assert_eq!((s.protocols.as_slice(), s.rates.as_slice(), s.levels), ([MODE].as_slice(), [speed].as_slice(), Some(levels)), "{mode} {s:?}");
                assert_eq!((s.batches, s.cycle, s.frame), (2, Some(3), Some(42)), "{mode} {s:?}");
                assert_eq!((s.pages, s.receivers), (18, 9), "{mode} {drift} {s:?}");
                assert_eq!((s.tone, s.numeric, s.alpha, s.other), (6, 4, 4, 4), "{mode} {s:?}");
            }
        }
    }

    #[test]
    fn a_frame_longer_than_the_capture() {
        let fs = 2_280_000.0;
        for mode in [0, 3] {
            // after the receiver's first 0.1 s, which it keeps quiet while it settles
            let air = Air { seconds: 1.5, fs, offset_hz: 0.0, noise: crate::voice::noise_for(20.0, 0.09, 12.5e3, fs), drift_ppm: 30.0, start_s: 0.15 };
            let x = synth(mode, &[(7, 100, pages_of(9))], &air, &mut Lcg(4));
            let s = report(&x, fs, 0.0).expect("a frame");
            assert_eq!((s.batches, s.cycle, s.frame, s.pages), (1, Some(7), Some(100), 9), "{mode} {s:?}");
        }
    }

    #[test]
    fn upside_down_too() {
        let fs = 240_000.0;
        let air = Air { seconds: 2.2, fs, offset_hz: 0.0, noise: 0.05, drift_ppm: 0.0, start_s: 0.1 };
        let x: Vec<Complex32> = synth(0, &[(0, 0, pages_of(4))], &air, &mut Lcg(1)).iter().map(|v| v.conj()).collect();
        let s = report(&x, fs, 0.0).expect("a frame");
        assert_eq!((s.protocols.as_slice(), s.pages), ([MODE].as_slice(), 4));
    }
}
