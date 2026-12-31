//! HD Radio on FM (NRSC-5, ITU-R BS.1114 system C), North America's digital radio: OFDM in the two sidebands of an FM
//! station, 129 to 198 kHz off its carrier, some 20 dB under it.
//!
//! Every sideband has ten partitions of 18 QPSK carriers with a reference carrier between them. The reference carriers
//! give the time, the frequency, the number of the block and the service mode. Read are the station information (PIDS,
//! 80 bits under a CRC-12 in each block of 93 ms) with the station's name, slogan, message and list of programmes, and,
//! in a stream of a second and a half at least, the main channel (P1), where every programme carries its sound and the
//! title and the artist of what it plays. The sound is HDC, which hdc.rs turns into the AAC that browsers decode. Not
//! read are the extended partitions (P3, P4: the programmes after the second or third on some stations), the all-digital
//! modes' main channel and HD Radio on AM.
//!
//! The station also sends the place of its transmitter. It would tell where the listener is, so it is not read. Nor is
//! the number of its licence.
//!
//! The interleavers, the polynomials and the layout of the messages come from two free programs that were written
//! apart: the receiver nrsc5 (Theori) and the transmitter gr-nrsc5 (Clayton Smith).

use crate::dab_audio::Codec;
use crate::filter::{convolve_same, lowpass};
use crate::fm::Mixer;
use crate::hdc;
use crate::resample::Resampler;
use crate::rs::ReedSolomon;
use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;
use std::f32::consts::{FRAC_1_SQRT_2, PI, TAU};
use std::sync::Arc;

/// The rate everything is done at: 2048 samples a symbol, 363.4 Hz a carrier.
pub const FS: f64 = 744_187.5;
const N: usize = 2048;
/// The cyclic prefix: a symbol's first and last samples are the same ones, faded in and out.
const CP: usize = 112;
const SYMBOL: usize = N + CP;
/// Symbols in a block, blocks in a frame.
const BLOCK: usize = 32;
const BLOCKS: usize = 16;
/// The outermost carrier, a reference as every nineteenth from there inwards.
const EDGE: i32 = 546;
const PARTITION: i32 = 19;
/// Partitions in a sideband that every mode has, and the reference carriers around them.
const PARTITIONS: usize = 10;
const REFS: usize = 2 * (PARTITIONS + 1);
/// Coded bits in one symbol: 20 partitions of 18 carriers of two bits.
const ROW: usize = 720;
const P1_BITS: usize = 146_176;
const P1_CODED: usize = 365_440;
const PIDS_BITS: usize = 80;
const PIDS_CODED: usize = 200;

/// The most a carrier can be off, in carriers: 5.4 kHz.
const REACH: i32 = 15;
/// How well the known bits of the reference carriers have to fit, of 1. Noise gives 0.15 at the best of all places.
const FOUND: f32 = 0.35;
const KEPT: f32 = 0.25;
/// Blocks in a row that did not fit before the station counts as lost.
const PATIENCE: u32 = 8;
/// Without a station, how long a listener lets go by between two looks, s.
const PAUSE_S: f64 = 1.5;

/// A programme of the station: HD1 is what the FM signal carries too.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Program {
    /// From 1.
    pub number: u8,
    /// The programme type, by the numbers of North America's RDS and a few of its own.
    pub kind: Option<u8>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// Whether the main channel carries its sound. None before a frame of it was read.
    pub sound: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Station {
    /// MP1 to MP3 and MP11 beside an FM signal, MP5 and MP6 also without one.
    pub mode: u8,
    pub name: Option<String>,
    pub slogan: Option<String>,
    pub message: Option<String>,
    /// An emergency alert, while the station sends it.
    pub alert: Option<String>,
    pub programs: Vec<Program>,
    /// Blocks whose station information passed its checksum.
    pub blocks: u32,
    pub mer_db: f32,
    pub freq_offset_hz: f64,
}

/// The carrier of reference `i`, and the two bits that tell it from its neighbours.
fn reference(i: usize) -> (i32, u8) {
    let from_edge = if i <= PARTITIONS { i } else { REFS - 1 - i };
    let k = EDGE - PARTITION * from_edge as i32;
    (if i <= PARTITIONS { -k } else { k }, (30 - from_edge as u8) & 3)
}

/// What a reference carrier says in a block: its 32 bits before the differential coding (table 11-1 of the layer 1
/// document). None: it depends on the station and the block.
fn known(id: u8) -> [Option<u8>; BLOCK] {
    let mut b = [None; BLOCK];
    for (at, v) in [(0, 0), (1, 1), (2, 1), (3, 0), (4, 0), (5, 1), (6, 0), (9, 1), (14, 0), (21, 1), (22, 1), (10, id >> 1), (11, id & 1)] {
        b[at] = Some(v);
    }
    b
}

/// The block's number and the service mode, when the parities bear them out. `soft` is positive for a 1, summed over
/// the carriers.
fn block_and_mode(soft: &[f32; BLOCK]) -> Option<(usize, u8)> {
    let bit = |i: usize| (soft[i] > 0.0) as u8;
    let even = |r: std::ops::Range<usize>| r.fold(0, |p, i| p ^ bit(i)) == 0;
    let number = |r: std::ops::Range<usize>| r.fold(0usize, |v, i| v << 1 | bit(i) as usize);
    (even(7..9) && even(15..21) && even(23..32)).then(|| (number(16..20), number(25..31) as u8))
}

/// Modes not given out yet name one that a receiver of today can take them for.
fn mode_of(psmi: u8) -> u8 {
    match psmi {
        0..=8 => [0, 1, 2, 3, 1, 5, 6, 5, 6][psmi as usize],
        _ => [1, 2, if psmi == 19 || psmi == 35 || psmi == 51 { 3 } else { 11 }, 1, 5, 6, 5, 6][(psmi as usize - 9) % 8],
    }
}

/// Where coded bit `i` of P1 is in a frame of 512 rows (interleaver I).
fn p1_place(i: usize) -> usize {
    let partition = ORDER[i % 20];
    place((i / 20 + partition * 7) % BLOCKS, partition, i / 320)
}

/// Where coded bit `i` of the station information is in a block of 32 rows (interleaver II): behind P1's.
fn pids_place(i: usize) -> usize {
    place(0, ORDER[i % 20], i / 20 + P1_CODED / 320)
}

fn place(block: usize, partition: usize, k: usize) -> usize {
    (block * BLOCK + k * 11 % 32) * ROW + partition * 36 + (k * 11 + k / 288) % 36
}

const ORDER: [usize; 20] = [10, 2, 18, 6, 14, 8, 16, 0, 12, 4, 11, 3, 19, 7, 15, 9, 17, 1, 13, 5];

/// The convolutional code: K = 7, 133, 171 and 165 (octal), the third of them only for every other bit.
const POLYS: [u32; 3] = [0o133, 0o171, 0o165];

fn coded(reg: u32) -> [u8; 3] {
    POLYS.map(|g| ((reg & g).count_ones() & 1) as u8)
}

/// Undoes the code, which bites its own tail: the ends are decoded twice, for the decoder to settle. `soft` is positive
/// for a 0. Also says how much of the soft bits agrees with what came out, of 1.
fn viterbi(soft: &[f32], bits: usize) -> (Vec<u8>, f32) {
    let settle = bits.min(128);
    let steps = bits + 2 * settle;
    // of the two ways into a state the registers differ in the oldest bit, which every polynomial has: the outputs are
    // each other's opposite
    let signs: [[f32; 3]; 64] = std::array::from_fn(|s| coded(((s as u32 >> 5) << 6) | (s as u32) << 1 & 63).map(|b| if b == 0 { 1.0 } else { -1.0 }));
    let mut metric = [0f32; 64];
    let mut from = vec![0u64; steps];
    let at = |t: usize| (t + bits - settle) % bits;
    for (t, from) in from.iter_mut().enumerate() {
        let i = at(t);
        let y = &soft[i / 2 * 5 + (i % 2) * 3..][..3 - i % 2];
        let third = y.get(2).copied().unwrap_or(0.0);
        let mut next = [0f32; 64];
        let mut chosen = [false; 64];
        for s in 0..64 {
            let g = &signs[s];
            let gain = g[0] * y[0] + g[1] * y[1] + g[2] * third;
            let (a, b) = (metric[s << 1 & 63] + gain, metric[s << 1 & 63 | 1] - gain);
            chosen[s] = b > a;
            next[s] = a.max(b);
        }
        *from = chosen.iter().enumerate().fold(0, |w, (s, &c)| w | (c as u64) << s);
        if t % 64 == 0 {
            let top = next.iter().copied().fold(f32::MIN, f32::max);
            next.iter_mut().for_each(|m| *m -= top);
        }
        metric = next;
    }
    let mut s = (0..64).max_by(|&a, &b| metric[a].total_cmp(&metric[b])).unwrap();
    let mut out = vec![0u8; bits];
    for t in (0..steps).rev() {
        if (settle..settle + bits).contains(&t) {
            out[at(t)] = (s >> 5) as u8;
        }
        s = s << 1 & 63 | (from[t] >> s & 1) as usize;
    }
    let (mut agree, mut all) = (0f32, 1e-20f32);
    for (y, c) in soft.iter().zip(encode(&out)) {
        agree += if c == 0 { *y } else { -*y };
        all += y.abs();
    }
    (out, agree / all)
}

fn encode(bits: &[u8]) -> Vec<u8> {
    let n = bits.len();
    let mut reg = (0..6).fold(0u32, |r, i| r | (bits[n - 1 - i] as u32) << (6 - i));
    let mut out = Vec::with_capacity(n * 5 / 2);
    for (i, &b) in bits.iter().enumerate() {
        reg = reg >> 1 | (b as u32) << 6;
        out.extend_from_slice(&coded(reg)[..3 - i % 2]);
    }
    out
}

/// The scrambler, and the octets' bits turned round: both ways alike but for the order.
fn descramble(bits: &mut [u8]) {
    let mut reg = 0x3ffu32;
    for b in bits.iter_mut() {
        let x = (reg >> 9 ^ reg) & 1;
        *b ^= x as u8;
        reg = reg >> 1 | x << 10;
    }
    bits.chunks_mut(8).for_each(<[u8]>::reverse);
}

/// The checksum of the station information: 12 bits of a CRC-16, over the first 68 bits from the last one back.
fn crc12(bits: &[u8]) -> u16 {
    let fed = bits[..68].iter().rev().map(|&b| b as u16).chain([0; 16]);
    let reg = fed.fold(0u16, |r, b| (r >> 1 ^ b << 15) ^ if r & 1 == 1 { 0xd010 } else { 0 });
    (reg ^ 0x955) & 0xfff
}

/// The checksum of the packets that carry the titles (as HDLC's, sent last octet first).
fn fcs(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xffff, |c, &b| (0..8).fold(c ^ b as u16, |c, _| c >> 1 ^ if c & 1 == 1 { 0x8408 } else { 0 }))
}

/// The checksum of a packet of sound (x^8 + x^5 + x^4 + 1, from ones): over the packet with it at the end, 0.
fn crc8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0xff, |c, &b| (0..8).fold(c ^ b, |c, _| c << 1 ^ if c & 0x80 != 0 { 0x31 } else { 0 }))
}

/// What is left of `fcs` over a packet with its checksum behind it.
const FCS_GOOD: u16 = 0xf0b8;

/// The seven bits over an alert's octets, from the last one back.
fn crc7(bytes: &[u8]) -> u8 {
    let mut reg = 0x42u8;
    let mut feed = |bit: u8| {
        reg = reg << 1 ^ bit;
        if reg & 0x80 != 0 {
            reg ^= 0x89;
        }
    };
    for i in (0..bytes.len()).rev() {
        for b in (0..7).rev() {
            feed(bytes[i] >> b & 1 ^ if b == 0 && i > 0 { bytes[i - 1] >> 7 } else { 0 });
        }
    }
    (0..7).for_each(|_| feed(0));
    reg
}

fn text(encoding: u8, bytes: &[u8]) -> Option<String> {
    let s: String = match encoding {
        0 => bytes.iter().map(|&b| b as char).collect(),
        4 => String::from_utf16_lossy(&bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => return None,
    };
    clean(&s)
}

fn clean(s: &str) -> Option<String> {
    let s: String = s.split('\0').next()?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// A value sent again and again: the one that came the most often lately.
#[derive(Clone, Default)]
struct Often<T> {
    now: Option<T>,
    count: u32,
}

impl<T: PartialEq + Clone> Often<T> {
    fn add(&mut self, v: T) {
        if self.now.as_ref() == Some(&v) {
            self.count = (self.count + 1).min(5);
        } else if self.count <= 1 {
            *self = Self { now: Some(v), count: 1 };
        } else {
            self.count -= 1;
        }
    }
}

/// A text that comes in pieces.
#[derive(Default)]
struct Pieces {
    /// What the sender counts up with a new text.
    version: usize,
    bytes: Vec<u8>,
    have: u64,
}

impl Pieces {
    /// Puts a piece at octet `at`. A piece that differs from what was there belongs to another text.
    fn put(&mut self, version: usize, piece: usize, at: usize, bytes: &[u8]) {
        let same = self.have >> piece & 1 == 0 || self.bytes.get(at..at + bytes.len()) == Some(bytes);
        if version != self.version || !same {
            *self = Self { version, ..Self::default() };
        }
        if self.bytes.len() < at + bytes.len() {
            self.bytes.resize(at + bytes.len(), 0);
        }
        self.bytes[at..at + bytes.len()].copy_from_slice(bytes);
        self.have |= 1 << piece;
    }

    /// What the first piece has in front of the text.
    fn head(&self) -> Option<&[u8; 3]> {
        if self.have & 1 == 1 { self.bytes.first_chunk() } else { None }
    }

    /// All octets of the first `pieces`.
    fn whole(&self, pieces: usize) -> Option<&[u8]> {
        let all = if pieces >= 64 { u64::MAX } else { (1 << pieces) - 1 };
        (self.have & all == all).then_some(&self.bytes[..])
    }
}

/// Everything the station said about itself.
#[derive(Default)]
struct Info {
    name: Often<String>,
    /// The short name in letters beyond the 32 of the plain one, when the station sends that.
    wide_name: Pieces,
    long_name: Pieces,
    slogan: Pieces,
    message: Pieces,
    alert: Pieces,
    /// Blocks since the last piece of an alert.
    alert_age: u32,
    slogan_text: Option<String>,
    long_name_text: Option<String>,
    message_text: Option<String>,
    alert_text: Option<String>,
    programs: Vec<Program>,
    /// Bit `number - 1` of each programme whose sound the main channel had, and whether a frame of it was read.
    sounding: u8,
    main: bool,
    blocks: u32,
}

/// An alert that the station stopped repeating is over, blocks (some 6 s).
const ALERT_OVER: u32 = 64;

impl Info {
    fn program(&mut self, number: u8) -> &mut Program {
        let at = self.programs.partition_point(|p| p.number < number);
        if self.programs.get(at).is_none_or(|p| p.number != number) {
            self.programs.insert(at, Program { number, ..Program::default() });
        }
        &mut self.programs[at]
    }

    /// A block of station information that passed its checksum.
    fn read(&mut self, bits: &[u8]) {
        self.blocks += 1;
        self.alert_age += 1;
        if self.alert_age > ALERT_OVER {
            self.alert_text = None;
        }
        // the other kind of block is for the network's own use
        if bits[0] != 0 {
            return;
        }
        let num = |at: usize, len: usize| bits[at..at + len].iter().fold(0usize, |v, &b| v << 1 | b as usize);
        let mut at = 2;
        for _ in 0..=bits[1] {
            let id = num(at, 4);
            at += 4;
            let Some(&len) = [32, 22, 58, 32, 27, 58, 27, 22, 58, 58, 27].get(id) else { return };
            if at + len > 64 {
                return;
            }
            self.message_of(id, &bits[at..at + len]);
            at += len;
        }
    }

    fn message_of(&mut self, id: usize, bits: &[u8]) {
        let num = |at: usize, len: usize| bits[at..at + len].iter().fold(0usize, |v, &b| v << 1 | b as usize);
        let letters = |at: usize, n: usize| -> String { (0..n).map(|i| LETTERS[num(at + 5 * i, 5)] as char).collect() };
        let octets = |at: usize, n: usize| -> Vec<u8> { (0..n).map(|i| num(at + 8 * i, 8) as u8).collect() };
        match id {
            1 => {
                let name = letters(0, 4).trim().to_string();
                if !name.is_empty() {
                    self.name.add(name + if num(20, 2) == 1 { "-FM" } else { "" });
                }
            }
            2 => {
                let (last, piece) = (num(0, 3), num(3, 3));
                let bytes: Vec<u8> = (0..7).map(|i| num(6 + 7 * i, 7) as u8).collect();
                self.long_name.put(num(55, 3), piece, 7 * piece, &bytes);
                if let Some(t) = self.long_name.whole(last + 1) {
                    self.long_name_text = text(0, t);
                }
            }
            5 => {
                let (piece, version) = (num(0, 5), num(5, 2));
                match piece {
                    // its encoding, its length and its checksum, then the text
                    0 => {
                        let head = [num(8, 3), num(11, 8), num(19, 7)].map(|v| v as u8);
                        self.message.put(version, 0, 0, &[&head[..], &octets(26, 4)].concat());
                    }
                    _ => self.message.put(version, piece, 6 * piece + 1, &octets(10, 6)),
                }
                if let Some(&[encoding, len, sum]) = self.message.head() {
                    let len = len as usize;
                    if let Some(t) = self.message.whole((len + 7) / 6).and_then(|b| b.get(3..len + 3)) {
                        let s: u32 = t.iter().map(|&b| b as u32).sum();
                        if ((s >> 8 & 127) + (s & 255)) & 127 == sum as u32 {
                            self.message_text = text(encoding, t);
                        }
                    }
                }
            }
            6 | 10 if num(0, 2) == 0 => {
                let (number, kind) = (num(3, 6), num(9, 8) as u8);
                if number < 8 {
                    self.program(number as u8 + 1).kind = Some(kind);
                }
            }
            8 if bits[4] == 0 => {
                let piece = num(0, 4);
                match piece {
                    // its encoding, whether "-FM" follows it, and whether there is a second piece
                    0 => {
                        let head = [num(5, 3), num(8, 1), num(9, 1)].map(|v| v as u8);
                        self.wide_name.put(0, 0, 0, &[&head[..], &octets(10, 6)].concat());
                    }
                    _ => self.wide_name.put(0, piece, 6 * piece + 3, &octets(10, 6)),
                }
                if let Some(&[encoding, fm, more]) = self.wide_name.head()
                    && let Some(name) = self.wide_name.whole(more as usize + 1).and_then(|b| text(encoding, &b[3..]))
                {
                    self.name.add(name + if fm == 1 { "-FM" } else { "" });
                }
            }
            8 => {
                let piece = num(0, 4);
                match piece {
                    0 => {
                        let head = [num(5, 3), num(11, 7), 0].map(|v| v as u8);
                        self.slogan.put(0, 0, 0, &[&head[..], &octets(18, 5)].concat());
                    }
                    _ => self.slogan.put(0, piece, 6 * piece + 2, &octets(10, 6)),
                }
                if let Some(&[encoding, len, _]) = self.slogan.head() {
                    let len = len as usize;
                    if let Some(t) = self.slogan.whole((len + 6) / 6).and_then(|b| b.get(3..len + 3)) {
                        self.slogan_text = text(encoding, t);
                    }
                }
            }
            9 => self.alert_piece(bits),
            _ => {}
        }
    }

    fn alert_piece(&mut self, bits: &[u8]) {
        let num = |at: usize, len: usize| bits[at..at + len].iter().fold(0usize, |v, &b| v << 1 | b as usize);
        let (piece, version) = (num(0, 6), num(6, 2));
        self.alert_age = 0;
        match piece {
            // its encoding, its checksum and the length of the codes in front of the text, by which receivers pick the
            // alerts for their place; then its length in two octets
            0 => {
                let head = [num(10, 3), num(22, 7), num(29, 5), num(13, 1), num(14, 8), num(34, 8), num(42, 8), num(50, 8)];
                self.alert.put(version, 0, 0, &head.map(|v| v as u8));
            }
            _ => self.alert.put(version, piece, 6 * piece + 2, &(0..6).map(|i| num(10 + 8 * i, 8) as u8).collect::<Vec<_>>()),
        }
        let Some(&[encoding, sum, codes]) = self.alert.head() else { return };
        let (codes, len) = (1 + 2 * codes as usize, (self.alert.bytes[3] as usize) << 8 | self.alert.bytes[4] as usize);
        if let Some(b) = self.alert.whole((len + 8) / 6).and_then(|b| b.get(5..len + 5)).filter(|b| codes < b.len() && crc7(b) == sum) {
            self.alert_text = text(encoding, &b[codes..]);
        }
    }

    fn station(&self) -> Station {
        let sounds = |p: &Program| self.main.then(|| self.sounding >> (p.number - 1) & 1 == 1);
        Station {
            mode: 0,
            name: self.name.now.clone(),
            slogan: self.long_name_text.clone().or(self.slogan_text.clone()),
            message: self.message_text.clone(),
            alert: self.alert_text.clone(),
            programs: self.programs.iter().map(|p| Program { sound: sounds(p), ..p.clone() }).collect(),
            blocks: self.blocks,
            mer_db: 0.0,
            freq_offset_hz: 0.0,
        }
    }
}

const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ ?-*$ ";

/// What the main channel carries in a frame of 146 176 bits, told by 24 of them spread over its end: programmes, with
/// or without data for other uses behind them. The other kinds have no programmes.
const WITH_PROGRAMS: [u32; 4] = [0x38d8d3, 0xce3634, 0xe3634c, 0x8d8d33];

/// The sound of the programme that is listened to.
struct Sound {
    /// From 1.
    number: u8,
    /// The beginning of a packet that ends in the next frame.
    open: Option<Vec<u8>>,
    stereo: Option<bool>,
    /// Frames of AAC not taken yet.
    frames: Vec<Vec<u8>>,
    ok: u32,
    lost: u32,
}

impl Sound {
    fn new(number: u8) -> Self {
        Self { number, open: None, stereo: None, frames: Vec::new(), ok: 0, lost: 0 }
    }

    /// The packets of a frame, each with its checksum. The first may be the end of one that began in the frame before
    /// (`goes_on`), and the last the beginning of one that the next frame ends (`stays_open`).
    fn packets(&mut self, packets: &[&[u8]], goes_on: bool, stays_open: bool) {
        let n = packets.len();
        for (i, p) in packets.iter().enumerate() {
            let whole = (crc8(p) == 0).then(|| p[..p.len() - 1].to_vec());
            let begun = self.open.take();
            if stays_open && i + 1 == n {
                self.open = whole;
                continue;
            }
            let whole = if goes_on && i == 0 { begun.zip(whole).map(|(a, b)| [a, b].concat()) } else { whole };
            self.frame(whole.and_then(|p| hdc::to_aac(&p)));
        }
    }

    fn frame(&mut self, frame: Option<(Vec<u8>, bool)>) {
        match frame {
            Some((aac, stereo)) => {
                // a decoder is made for one channel or for two
                if self.stereo.is_some_and(|s| s != stereo) {
                    self.frames.fill(hdc::silence(stereo));
                }
                self.stereo = Some(stereo);
                self.ok += 1;
                self.frames.push(aac);
            }
            None => {
                self.lost += 1;
                self.frames.extend(self.stereo.map(hdc::silence));
            }
        }
    }
}

/// The packets with the titles, a stream of octets for each programme, and the sound of one of them.
#[derive(Default)]
struct Titles {
    packets: [Option<Vec<u8>>; 8],
    sound: Option<Sound>,
}

impl Titles {
    /// A packet was lost with its frame.
    fn break_off(&mut self) {
        self.packets = Default::default();
        if let Some(s) = &mut self.sound {
            s.open = None;
        }
    }

    /// A frame of the main channel: for every programme a header under a Reed-Solomon code, a piece of its titles and
    /// its sound.
    fn read(&mut self, bits: &[u8], code: &ReedSolomon, info: &mut Info) -> bool {
        let from = bits.len() - 30_000;
        let spread = |i: usize| i >= from && (i - from).is_multiple_of(1248) && (i - from) / 1248 < 24;
        let kind = (0..24).fold(0u32, |v, i| v << 1 | bits[from + 1248 * i] as u32);
        if !WITH_PROGRAMS.iter().any(|w| (w ^ kind).count_ones() <= 4) {
            return false;
        }
        let rest: Vec<u8> = bits.iter().enumerate().filter(|&(i, _)| !spread(i)).map(|(_, &b)| b).collect();
        let bytes: Vec<u8> = rest.chunks_exact(8).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect();
        let mut at = 0;
        let mut any = false;
        while let Some(end) = bytes.get(at..).and_then(|b| self.program(b, code, info)) {
            at += end;
            any = true;
        }
        info.main |= any;
        any
    }

    /// One programme's part from the start of `bytes`: where it ends.
    fn program(&mut self, bytes: &[u8], code: &ReedSolomon, info: &mut Info) -> Option<usize> {
        // the code's first octet is the last one sent
        let mut word: Vec<u8> = bytes.get(..96)?.iter().rev().copied().collect();
        code.correct(&mut word)?;
        word.reverse();
        let b = [&word, &bytes[96..]].concat();
        let (coding, stream) = (b[8] & 15, b[8] >> 4 & 3);
        let (sounds, more, titles_end) = ((b[12] >> 1 & 63) as usize, b[12] >> 7 == 1, b[13] as usize + 1);
        // where every packet of sound ends, in 12 or 16 bits
        let short = matches!((coding, stream), (1..=3, 0) | (10 | 13, _));
        let table = 14 + (sounds * if short { 12 } else { 16 } + 4) / 8;
        let end = |i: usize| match (short, i % 2) {
            (false, _) => (b[14 + 2 * i] as usize) | (b[15 + 2 * i] as usize) << 8,
            (true, 0) => b[14 + i / 2 * 3] as usize | (b[15 + i / 2 * 3] as usize & 15) << 8,
            (true, _) => (b[15 + i / 2 * 3] as usize) >> 4 | (b[16 + i / 2 * 3] as usize) << 4,
        };
        if table > titles_end || b.len() < titles_end {
            return None;
        }
        let ends: Vec<usize> = (0..sounds).map(end).collect();
        if ends.first().is_some_and(|&e| e < titles_end) || ends.windows(2).any(|w| w[1] <= w[0]) || ends.last().is_some_and(|&e| e >= b.len()) {
            return None;
        }
        let (mut at, mut number, mut kind) = (table, 0, None);
        while more && at < titles_end {
            let h = b[at];
            let len = match h >> 4 & 7 {
                1 => 1 + 2 * (h & 1) as usize,
                2 => 2,
                3 => 4 + (h >> 3 & 1) as usize,
                4 => 2 + 2 * (h >> 3 & 1) as usize,
                _ => 1,
            };
            let last = *b.get(at + len - 1)?;
            match h >> 4 & 7 {
                1 => number = h >> 1 & 7,
                2 => kind = Some((h & 1) << 7 | last & 127),
                _ => {}
            }
            at += len;
            if last & 0x80 == 0 {
                break;
            }
        }
        if stream == 0 {
            let p = info.program(number + 1);
            p.kind = kind.or(p.kind);
            for &x in b.get(at..titles_end)? {
                self.octet(number as usize, x, info);
            }
            if sounds > 0 {
                info.sounding |= 1 << number;
            }
            if let Some(s) = self.sound.as_mut().filter(|s| s.number == number + 1) {
                let starts = std::iter::once(titles_end).chain(ends.iter().map(|e| e + 1));
                let packets: Vec<&[u8]> = ends.iter().zip(starts).map(|(&e, at)| &b[at..=e]).collect();
                s.packets(&packets, b[11] >> 1 & 1 == 1, b[11] >> 2 & 1 == 1);
            }
        }
        Some(ends.last().map_or(titles_end, |e| e + 1))
    }

    /// The packets stand between octets 0x7E; an octet after 0x7D has one bit turned over.
    fn octet(&mut self, number: usize, x: u8, info: &mut Info) {
        const LONGEST: usize = 8192;
        if x != 0x7e {
            if let Some(p) = &mut self.packets[number] {
                p.push(x);
                if p.len() > LONGEST {
                    self.packets[number] = None;
                }
            }
            return;
        }
        let Some(p) = self.packets[number].replace(Vec::new()).filter(|p| p.len() > 7) else { return };
        let mut turned = false;
        let mut whole = Vec::with_capacity(p.len());
        for x in p {
            match (turned, x) {
                (false, 0x7d) => turned = true,
                _ => {
                    whole.push(if turned { x | 0x20 } else { x });
                    turned = false;
                }
            }
        }
        // behind the kind of packet, the port and a number: a tag as MP3 files have it
        if whole.len() > 7 && fcs(&whole) == FCS_GOOD && whole[0] == 0x21 {
            tag(&whole[5..whole.len() - 2], info.program(number as u8 + 1));
        }
    }
}

/// Title, artist and album from an ID3v2.3 tag. What the tag leaves out is over.
fn tag(b: &[u8], p: &mut Program) {
    if b.len() < 10 || !b.starts_with(b"ID3\x03\0\0") {
        return;
    }
    let len = b[6..10].iter().fold(0usize, |v, &x| v << 7 | (x & 127) as usize);
    let Some(b) = b.get(10..10 + len) else { return };
    let (mut title, mut artist, mut album) = (None, None, None);
    let mut at = 0;
    while at + 10 <= b.len() {
        let len = b[at + 4..at + 8].iter().fold(0usize, |v, &x| v << 8 | x as usize);
        let Some(v) = at.checked_add(10 + len).and_then(|end| b.get(at + 10..end)) else { break };
        let said = || match v.split_first() {
            Some((0, t)) => text(0, t),
            Some((1, [0xff, 0xfe, t @ ..])) => text(4, t),
            _ => None,
        };
        match &b[at..at + 4] {
            b"TIT2" => title = said(),
            b"TPE1" => artist = said(),
            b"TALB" => album = said(),
            _ => {}
        }
        at += 10 + len;
    }
    (p.title, p.artist, p.album) = (title, artist, album);
}

/// Where the station's blocks are.
struct Lock {
    /// The first sample of the next block, and how much longer than ours the station's sample is.
    start: f64,
    stretch: f64,
    /// Frequency error in carriers.
    cfo: f64,
    /// The next block's number.
    block: usize,
    misses: u32,
}

/// A block's symbols, and how the known bits of their reference carriers fitted.
struct Symbols {
    /// `BLOCK` rows of carriers −EDGE to EDGE.
    at: Vec<Complex32>,
    soft: [f32; BLOCK],
    fit: f32,
}

const CARRIERS: usize = 2 * EDGE as usize + 1;

/// The receiver behind the filter: samples at `FS` around the station's carrier.
struct Receiver {
    fft: Arc<dyn Fft<f32>>,
    /// The fade of a symbol's first and last samples.
    fade: Vec<(f32, f32)>,
    sidebands: Vec<f32>,
    refs: [(i32, u8); REFS],
    known: [[Option<u8>; BLOCK]; 4],
    code: ReedSolomon,
    x: Vec<Complex32>,
    lock: Option<Lock>,
    /// The soft bits of a frame, and how many of its blocks are there in a row.
    frame: Vec<f32>,
    blocks: usize,
    titles: Titles,
    info: Info,
    mode: Often<u8>,
    mer_db: f32,
    cfo_hz: f64,
    /// Looks for the station that found none.
    failed: u32,
}

/// Samples needed to look for a station: 64 symbols and the edges.
const LOOK: usize = 66 * SYMBOL;

impl Receiver {
    fn new() -> Self {
        // what is left of the FM signal between the sidebands would hide their prefix
        let (wide, narrow) = (lowpass(95, 205e3, FS), lowpass(95, 128e3, FS));
        Self {
            fft: FftPlanner::new().plan_fft_forward(N),
            fade: (0..CP).map(|i| (PI / 2.0 * i as f32 / CP as f32).sin_cos()).collect(),
            sidebands: wide.iter().zip(&narrow).map(|(w, n)| w - n).collect(),
            refs: std::array::from_fn(reference),
            known: std::array::from_fn(|id| known(id as u8)),
            code: ReedSolomon::new(0x11d, 1, 1, 8),
            x: Vec::new(),
            lock: None,
            frame: vec![0.0; BLOCKS * BLOCK * ROW],
            blocks: 0,
            titles: Titles::default(),
            info: Info::default(),
            mode: Often::default(),
            mer_db: 0.0,
            cfo_hz: 0.0,
            failed: 0,
        }
    }

    /// Takes everything out of `x` that it can.
    fn run(&mut self) {
        loop {
            match &self.lock {
                None => {
                    if self.x.len() < LOOK {
                        return;
                    }
                    self.lock = self.look();
                    if self.lock.is_none() {
                        self.failed += 1;
                        self.x.drain(..BLOCK * SYMBOL);
                    }
                }
                Some(l) => {
                    if self.x.len() < l.start as usize + (BLOCK + 1) * SYMBOL {
                        return;
                    }
                    self.block();
                    if let Some(l) = &mut self.lock {
                        let done = (l.start as usize).saturating_sub(SYMBOL);
                        self.x.drain(..done);
                        l.start -= done as f64;
                    }
                }
            }
        }
    }

    /// The carriers of the symbol at `pos`, with the edges folded on each other as the sender faded them.
    fn symbol(&self, pos: f64, cfo: f64, out: &mut [Complex32], span: i32) {
        let start = pos.round();
        let x = &self.x[start as usize..][..SYMBOL];
        let step = -std::f64::consts::TAU * cfo / N as f64;
        let rot = Complex32::from_polar(1.0, step as f32);
        let mut z = Complex32::from_polar(1.0, (step * start % std::f64::consts::TAU) as f32);
        let mut y = vec![Complex32::default(); N];
        for (i, &v) in x.iter().enumerate() {
            let v = v * z;
            z *= rot;
            if i < CP {
                y[i] = v * self.fade[i].0;
            } else if i < N {
                y[i] = v;
            } else {
                y[i - N] += v * self.fade[i - N].1;
            }
        }
        self.fft.process(&mut y);
        let late = TAU * (pos - start) as f32 / N as f32;
        for (o, k) in out.iter_mut().zip(-span..=span) {
            *o = y[k.rem_euclid(N as i32) as usize] * Complex32::from_polar(1.0 / (N as f32).sqrt(), late * k as f32);
        }
    }

    /// Looks for a station in the first `LOOK` samples: where symbols start by their prefix, then the reference
    /// carriers and in them the start of a block.
    fn look(&self) -> Option<Lock> {
        const SYMBOLS: usize = 65;
        let y = convolve_same(&self.x[..LOOK], &self.sidebands);
        let mut alike = vec![Complex32::default(); SYMBOL];
        let mut power = vec![0f32; SYMBOL];
        for n in 0..LOOK - N {
            let (a, b) = (y[n], y[n + N]);
            alike[n % SYMBOL] += a.conj() * b;
            power[n % SYMBOL] += 0.5 * (a.norm_sqr() + b.norm_sqr());
        }
        let (mut best, mut start) = (Complex32::default(), 0);
        for p in 0..SYMBOL {
            let (mut sum, mut all) = (Complex32::default(), 1e-20f32);
            for (j, (s, c)) in self.fade.iter().enumerate() {
                sum += alike[(p + j) % SYMBOL] * (s * c);
                all += power[(p + j) % SYMBOL] * (s * c);
            }
            sum /= all;
            if sum.norm() > best.norm() {
                (best, start) = (sum, p);
            }
        }
        if best.norm() < 0.12 {
            return None;
        }
        let part = (best.arg() / TAU) as f64;
        let span = EDGE + REACH;
        let width = 2 * span as usize + 1;
        let mut at = vec![Complex32::default(); SYMBOLS * width];
        for (n, row) in at.chunks_exact_mut(width).enumerate() {
            self.symbol((start + n * SYMBOL) as f64, part, row, span);
        }
        // how far every carrier turned from one symbol to the next, without its strength
        let turns: Vec<Complex32> = (0..(SYMBOLS - 1) * width)
            .map(|i| {
                let t = at[i + width] * at[i].conj();
                t / t.norm().max(1e-20)
            })
            .collect();
        let mut found: Option<(f32, i32, usize)> = None;
        for d in -REACH..=REACH {
            // a carrier's own frequency error turns it by its share of the prefix
            let back = Complex32::from_polar(1.0, -TAU * d as f32 * CP as f32 / N as f32);
            let mut soft = vec![[0f32; 4]; SYMBOLS - 1];
            for &(k, id) in &self.refs {
                let col = (k + d + span) as usize;
                for (n, s) in soft.iter_mut().enumerate() {
                    s[id as usize] -= (turns[n * width + col] * back).re;
                }
            }
            for first in 0..BLOCK {
                let (mut fit, mut of) = (0f32, 0f32);
                for (id, known) in self.known.iter().enumerate() {
                    let carriers = self.refs.iter().filter(|r| r.1 as usize == id).count() as f32;
                    for (b, bit) in known.iter().enumerate() {
                        if let Some(bit) = bit {
                            fit += soft[first + b][id] * if *bit == 1 { 1.0 } else { -1.0 };
                            of += carriers;
                        }
                    }
                }
                if found.is_none_or(|f| fit / of > f.0) {
                    found = Some((fit / of, d, first));
                }
            }
        }
        let (_, d, first) = found.filter(|f| f.0 > FOUND)?;
        // turn `first` leads into the block's first symbol
        let start = (start + (first + 1) * SYMBOL) as f64;
        let mut lock = Lock { start, stretch: 0.0, cfo: part + d as f64, block: 0, misses: 0 };
        let (block, _) = block_and_mode(&self.symbols(&lock).soft)?;
        lock.block = block;
        Some(lock)
    }

    fn symbols(&self, l: &Lock) -> Symbols {
        let mut at = vec![Complex32::default(); BLOCK * CARRIERS];
        for (n, row) in at.chunks_exact_mut(CARRIERS).enumerate() {
            self.symbol(l.start + n as f64 * SYMBOL as f64 * (1.0 + l.stretch), l.cfo, row, EDGE);
        }
        // the coding starts over with every block: its first symbol always says 0
        let mut soft = [0f32; BLOCK];
        soft[0] = -1.0;
        let (mut fit, mut of) = (0f32, 0f32);
        for &(k, id) in &self.refs {
            let col = (k + EDGE) as usize;
            for n in 1..BLOCK {
                let t = at[n * CARRIERS + col] * at[(n - 1) * CARRIERS + col].conj();
                let s = -t.re / t.norm().max(1e-20);
                soft[n] += s;
                if let Some(bit) = self.known[id as usize][n] {
                    fit += if bit == 1 { s } else { -s };
                    of += 1.0;
                }
            }
        }
        Symbols { at, soft, fit: fit / of }
    }

    /// Reads the block that the lock points at, and moves the lock on.
    fn block(&mut self) {
        let Some(mut l) = self.lock.take() else { return };
        let Symbols { mut at, soft, fit } = self.symbols(&l);
        let said = block_and_mode(&soft);
        if fit < KEPT || said.is_none_or(|s| s.0 != l.block) {
            l.misses += 1;
        } else {
            l.misses = 0;
        }
        if l.misses > PATIENCE {
            self.blocks = 0;
            self.titles.break_off();
            return;
        }
        let psmi = if l.misses == 0 { said.unwrap().1 } else { self.mode.now.unwrap_or(1) };
        if l.misses == 0 {
            self.mode.add(psmi);
        }
        // the reference carriers against what they said
        let mut channel = vec![[Complex32::default(); BLOCK]; REFS];
        for (i, &(k, id)) in self.refs.iter().enumerate() {
            let mut sign = -1.0;
            for n in 0..BLOCK {
                if bit_of(id, l.block, psmi, n) == 1 {
                    sign = -sign;
                }
                let sent = Complex32::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2) * sign;
                channel[i][n] = at[n * CARRIERS + (k + EDGE) as usize] * sent.conj();
            }
        }
        // how they turn from symbol to symbol: a part common to all from the frequency, one that grows with the carrier
        // from the clock
        let (mut w, mut wk, mut wkk, mut wt, mut wkt) = (1e-20f64, 0f64, 0f64, 0f64, 0f64);
        for (c, &(k, _)) in channel.iter().zip(&self.refs) {
            let t: Complex32 = c.windows(2).map(|p| p[1] * p[0].conj()).sum();
            let (g, turn, k) = (t.norm() as f64, t.arg() as f64, k as f64);
            w += g;
            wk += g * k;
            wkk += g * k * k;
            wt += g * turn;
            wkt += g * k * turn;
        }
        let slope = (w * wkt - wk * wt) / (w * wkk - wk * wk).max(1e-20);
        let common = (wt - slope * wk) / w;
        let back = |k: i32, n: usize| Complex32::from_polar(1.0, -((common + slope * k as f64) * (n as f64 - 15.5)) as f32);
        for (n, row) in at.chunks_exact_mut(CARRIERS).enumerate() {
            for (v, k) in row.iter_mut().zip(-EDGE..=EDGE) {
                if k.abs() >= EDGE - PARTITION * PARTITIONS as i32 {
                    *v *= back(k, n);
                }
            }
        }
        // smoothed over eleven symbols
        for (c, &(k, _)) in channel.iter_mut().zip(&self.refs) {
            for (n, v) in c.iter_mut().enumerate() {
                *v *= back(k, n);
            }
            let raw = *c;
            for (n, v) in c.iter_mut().enumerate() {
                let near = &raw[n.saturating_sub(5)..(n + 6).min(BLOCK)];
                *v = near.iter().sum::<Complex32>() / near.len() as f32;
            }
        }
        // the turn from one reference to the next: how late the symbols were cut
        let across: Complex32 = (0..REFS - 1)
            .filter(|&i| i != PARTITIONS)
            .flat_map(|i| channel[i].iter().zip(&channel[i + 1]))
            .map(|(a, b)| b * a.conj())
            .sum();
        let turn = across.arg() / PARTITION as f32;
        let rows = &mut self.frame[l.block * BLOCK * ROW..][..BLOCK * ROW];
        let (mut signal, mut noise) = (0f32, 0f32);
        for p in 0..2 * PARTITIONS {
            let i = p + (p >= PARTITIONS) as usize;
            let k0 = self.refs[i].0;
            let mut cells = [(Complex32::default(), 0f32); BLOCK * 18];
            let mut err = 0f32;
            for n in 0..BLOCK {
                let (a, b) = (channel[i][n], channel[i + 1][n]);
                for j in 1..PARTITION {
                    let f = j as f32 / PARTITION as f32;
                    let h = a * Complex32::from_polar(1.0 - f, turn * j as f32) + b * Complex32::from_polar(f, turn * (j - PARTITION) as f32);
                    let y = at[n * CARRIERS + (k0 + j + EDGE) as usize] * h.conj();
                    let g = h.norm_sqr();
                    let near = Complex32::new(y.re.signum(), y.im.signum()) * (FRAC_1_SQRT_2 * g);
                    err += (y - near).norm_sqr() / g.max(1e-20);
                    signal += g;
                    cells[n * 18 + j as usize - 1] = (y, g);
                }
            }
            noise += err;
            // a partition with a neighbour's signal on it counts for less
            let err = err / cells.len() as f32 + 0.01 * cells.iter().map(|c| c.1).sum::<f32>() / cells.len() as f32;
            for (c, (y, _)) in cells.iter().enumerate() {
                let to = c / 18 * ROW + p * 36 + c % 18 * 2;
                rows[to] = -y.re / err.max(1e-20);
                rows[to + 1] = -y.im / err.max(1e-20);
            }
        }
        self.mer_db = 10.0 * (signal / noise.max(1e-20)).log10();
        self.cfo_hz = -(l.cfo + common / std::f64::consts::TAU * N as f64 / SYMBOL as f64) * FS / N as f64;
        // the station's information
        let soft: Vec<f32> = (0..PIDS_CODED).map(|i| rows[pids_place(i)]).collect();
        let (mut bits, agree) = viterbi(&soft, PIDS_BITS);
        descramble(&mut bits);
        let sum = bits[68..].iter().fold(0u16, |v, &b| v << 1 | b as u16);
        if l.misses == 0 && agree > CERTAIN && crc12(&bits) == sum {
            self.info.read(&bits);
        }
        // the main channel, when the frame's blocks are all there
        self.blocks = if l.block == 0 { 1 } else if self.blocks > 0 { self.blocks + 1 } else { 0 };
        if self.blocks == BLOCKS {
            self.blocks = 0;
            if matches!(mode_of(psmi), 1 | 2 | 3 | 11) {
                self.main_channel();
            }
        }
        l.block = (l.block + 1) % BLOCKS;
        if l.misses > 0 {
            // following the noise of a fade would lose the next frame as well: the station comes back where it was
            l.start += (BLOCK * SYMBOL) as f64 * (1.0 + l.stretch);
            self.lock = Some(l);
            return;
        }
        l.start += (BLOCK * SYMBOL) as f64 * (1.0 + l.stretch) - turn as f64 * N as f64 / std::f64::consts::TAU;
        l.stretch = (l.stretch - slope * N as f64 / std::f64::consts::TAU / SYMBOL as f64 * 0.7).clamp(-2e-4, 2e-4);
        l.cfo += common / std::f64::consts::TAU * N as f64 / SYMBOL as f64;
        self.lock = Some(l);
    }

    fn main_channel(&mut self) {
        let soft: Vec<f32> = (0..P1_CODED).map(|i| self.frame[p1_place(i)]).collect();
        let (mut bits, agree) = viterbi(&soft, P1_BITS);
        descramble(&mut bits);
        if agree < CERTAIN || !self.titles.read(&bits, &self.code, &mut self.info) {
            self.titles.break_off();
        }
    }

    fn station(&self) -> Option<Station> {
        (self.info.blocks > 0).then(|| Station {
            mode: self.mode.now.map_or(1, mode_of),
            mer_db: self.mer_db,
            freq_offset_hz: self.cfo_hz,
            ..self.info.station()
        })
    }
}

/// How much of the soft bits has to agree with the word that came out. Noise reaches some 0.8 in a word as short as the
/// station information's, where one in 4096 passes the checksum too.
const CERTAIN: f32 = 0.88;

/// Bit `n` of a reference carrier in a block.
fn bit_of(id: u8, block: usize, psmi: u8, n: usize) -> u8 {
    let number = |v: usize, bits: usize, i: usize| (v >> (bits - 1 - i) & 1) as u8;
    match n {
        13 => (id >> 1) ^ (id & 1),
        16..=19 => number(block, 4, n - 16),
        20 => (block.count_ones() & 1) as u8,
        23 => 1,
        25..=30 => number(psmi as usize, 6, n - 25),
        31 => 1 ^ (psmi.count_ones() & 1) as u8,
        _ => known(id)[n].unwrap_or(0),
    }
}

/// Reads one station out of a stream.
pub struct Listener {
    fs: f64,
    mixer: Mixer,
    resampler: Resampler,
    inner: Receiver,
    /// Samples to let go by, while there is no station.
    idle: usize,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self {
            fs,
            mixer: Mixer::new(offset_hz, fs),
            resampler: Resampler::falling(fs, FS, 205e3, FS - 205e3),
            inner: Receiver::new(),
            idle: 0,
        }
    }

    pub fn push(&mut self, iq: &[Complex32]) {
        let skip = self.idle.min(iq.len());
        self.idle -= skip;
        if skip == iq.len() {
            return;
        }
        let mut x = iq[skip..].to_vec();
        self.mixer.process(&mut x);
        let flat: Vec<f32> = x.iter().flat_map(|v| [v.re, v.im]).collect();
        let mut out = Vec::new();
        self.resampler.push(&flat, &mut out);
        // the carriers are numbered from the top of the channel down
        self.inner.x.extend(out.chunks_exact(2).map(|c| Complex32::new(c[0], -c[1])));
        let failed = self.inner.failed;
        self.inner.run();
        if self.inner.lock.is_none() && self.inner.failed > failed + 1 {
            self.inner.x.clear();
            self.idle = (PAUSE_S * self.fs) as usize;
        }
    }

    pub fn station(&self) -> Option<Station> {
        self.inner.station()
    }

    /// The programme to give the sound of, from 1, or none.
    pub fn select(&mut self, program: Option<u8>) {
        self.inner.titles.sound = program.map(Sound::new);
    }

    /// The frames of the programme's sound since the last call, with silence for packets that were lost. They come a second
    /// and a half at a time, or not at all while the main channel can't be read.
    pub fn take_frames(&mut self) -> Vec<Vec<u8>> {
        self.inner.titles.sound.as_mut().map(|s| std::mem::take(&mut s.frames)).unwrap_or_default()
    }

    /// What a decoder of those frames has to know, once there was one.
    pub fn codec(&self) -> Option<Codec> {
        Some(hdc::codec(self.inner.titles.sound.as_ref()?.stereo?))
    }

    /// Packets of the programme's sound that were good, and that were not.
    pub fn sound_stats(&self) -> (u32, u32) {
        self.inner.titles.sound.as_ref().map_or((0, 0), |s| (s.ok, s.lost))
    }

    /// Whether it follows a station now.
    pub fn locked(&self) -> bool {
        self.inner.lock.is_some()
    }
}

/// Whether a stream at `fs` holds both sidebands of a station `offset_hz` from its middle.
pub fn fits(fs: f64, offset_hz: f64) -> bool {
    fs >= FS && offset_hz.abs() + 200e3 < 0.45 * fs
}

/// Looks for HD Radio beside any station of a capture. Most stations have none, so this is quick: one spectrum of the
/// capture's first fifth of a second, and of it only what is around the station.
pub struct Finder {
    fs: f64,
    f: Vec<Complex32>,
}

/// Samples of that stretch at `FS`: 13 times the 16 ms that are a whole number of them at the usual rates.
const STRETCH: usize = 13 * 11_907;

impl Finder {
    /// None when the capture is too short, or its rate too low.
    pub fn new(iq: &[Complex32], fs: f64) -> Option<Self> {
        let n = (STRETCH as f64 * fs / FS).round() as usize;
        if fs < FS || iq.len() < n {
            return None;
        }
        let mut f = iq[..n].to_vec();
        FftPlanner::new().plan_fft_forward(n).process(&mut f);
        Some(Self { fs, f })
    }

    /// The HD Radio of the station `offset_hz` from the middle of the capture, read from the whole of it.
    pub fn report(&self, iq: &[Complex32], offset_hz: f64) -> Option<Station> {
        if !fits(self.fs, offset_hz) {
            return None;
        }
        let bin = self.fs / self.f.len() as f64;
        let (middle, reach) = ((offset_hz / bin).round() as i64, (205e3 / bin) as i64);
        let mut x = vec![Complex32::default(); STRETCH];
        for k in -reach..=reach {
            // turned round, as the listener has it
            x[(-k).rem_euclid(STRETCH as i64) as usize] = self.f[(middle + k).rem_euclid(self.f.len() as i64) as usize].conj();
        }
        FftPlanner::new().plan_fft_inverse(STRETCH).process(&mut x);
        let mut l = Listener::new(self.fs, offset_hz);
        l.inner.x = x;
        l.inner.look()?;
        l.inner.x.clear();
        iq.chunks((0.2 * self.fs) as usize).for_each(|x| {
            l.idle = 0;
            l.push(x);
        });
        l.station()
    }
}

/// The HD Radio of the FM station `offset_hz` from the middle of a capture.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Station> {
    Finder::new(iq, fs)?.report(iq, offset_hz)
}

/// A station to test with, and for the app's demo.
pub mod synth {
    use super::*;
    use crate::hdc::synth::{Encoder, RATE, SAMPLES};

    /// Packets of sound that a programme has in a frame of the main channel.
    pub(super) const PACKETS: usize = 32;

    #[derive(Clone, Debug)]
    pub struct SynthStation {
        pub psmi: u8,
        /// Up to four letters go the plain way, longer or other names in octets.
        pub name: String,
        pub fm: bool,
        pub slogan: String,
        pub message: String,
        pub alert: Option<String>,
        /// Kind, title, artist, album.
        pub programs: Vec<(u8, String, String, String)>,
        /// What each programme plays: notes of equal length, Hz, on the left and on the right.
        pub tunes: Vec<Vec<[f32; 2]>>,
    }

    impl SynthStation {
        pub fn example() -> Self {
            let program = |kind, title: &str, artist: &str, album: &str| (kind, title.into(), artist.into(), album.into());
            Self {
                psmi: 1,
                name: "DEMO".into(),
                fm: true,
                slogan: "The station that is not there".into(),
                message: "Made-up news every hour".into(),
                alert: None,
                programs: vec![program(5, "Sideband Blues", "The Subcarriers", "Twenty Decibels Down"), program(14, "Cyclic Prefix", "OFDM Trio", "")],
                tunes: vec![vec![[1000.0, 3000.0]], vec![[700.0, 700.0]]],
            }
        }
    }

    /// The app's demo: the second of its FM stations, with a programme of its own besides.
    fn demo() -> SynthStation {
        let program = |kind, title: &str, artist: &str| (kind, title.into(), artist.into(), String::new());
        SynthStation {
            name: "POP".into(),
            fm: true,
            slogan: "Pop FM, now in digital".into(),
            message: "The station that is not there".into(),
            programs: vec![program(9, "Demo", "The Test Signals"), program(14, "Cyclic Prefix", "The Subcarriers")],
            tunes: vec![
                [262.0, 330.0, 392.0, 523.0, 392.0, 330.0, 220.0, 262.0, 330.0, 440.0, 330.0, 262.0].map(|f| [f, 1.5 * f]).to_vec(),
                [294.0, 349.0, 440.0, 587.0, 523.0, 440.0, 349.0, 440.0].map(|f| [f; 2]).to_vec(),
            ],
            ..SynthStation::example()
        }
    }

    /// Frames of the demo's signal before it starts over, and how long that takes.
    const LOOP: usize = 3;
    pub const LOOP_S: f64 = (LOOP * BLOCKS * BLOCK * SYMBOL) as f64 / FS;

    /// Every programme's packets of sound, each with its checksum. The tune is played once in all of them, and what comes
    /// before its first note is the end of the last one, so that it can start over.
    pub(super) fn sounds(st: &SynthStation, frames: usize) -> Vec<Vec<Vec<u8>>> {
        const MOST: usize = 230;
        let packets = frames * PACKETS;
        let tune = |notes: &[[f32; 2]]| {
            let note = packets * SAMPLES / notes.len();
            let mut e = Encoder::new(2);
            let mut block = |i: usize| {
                let side = |s: usize| {
                    (i * SAMPLES..(i + 1) * SAMPLES)
                        .map(|n| {
                            let (at, hz) = (n % note, notes[(n / note).min(notes.len() - 1)][s]);
                            // a pluck, or a note that never ends when it is the only one
                            let plucked = (at as f32 / 200.0).min(1.0) * (1.0 - at as f32 / note as f32);
                            let fade = if notes.len() == 1 { 1.0 } else { plucked };
                            0.4 * fade * (TAU * (hz as f64 * n as f64 / RATE).fract() as f32).sin()
                        })
                        .collect::<Vec<f32>>()
                };
                e.packet(&[side(0), side(1)], MOST)
            };
            block(packets - 1);
            (0..packets)
                .map(|i| {
                    let mut p = block(i);
                    p.push(crc8(&p));
                    p
                })
                .collect()
        };
        st.tunes.iter().map(|t| tune(t)).collect()
    }

    /// Adds the demo's station onto a capture, 18 dB under its FM signal.
    pub fn add_demo(x: &mut [Complex32], fs: f64, offset_hz: f64) {
        let flat: Vec<f32> = {
            let whole = signal(&demo(), LOOP);
            let need = (x.len() as f64 * FS / fs) as usize + 1000;
            whole.iter().cycle().take(need).flat_map(|v| [v.re, v.im]).collect()
        };
        let mut out = Vec::new();
        Resampler::falling(FS, fs, 205e3, 0.5 * FS.min(fs)).push(&flat, &mut out);
        let mut y: Vec<Complex32> = out.chunks_exact(2).map(|v| Complex32::new(v[0], v[1])).collect();
        Mixer::new(-offset_hz, fs).process(&mut y);
        x.iter_mut().zip(&y).for_each(|(a, b)| *a += b * 0.032);
    }

    fn put(bits: &mut Vec<u8>, v: usize, len: usize) {
        bits.extend((0..len).rev().map(|i| (v >> i & 1) as u8));
    }

    fn octets(bits: &mut Vec<u8>, t: &[u8], from: usize, n: usize) {
        (from..from + n).for_each(|i| put(bits, t.get(i).copied().unwrap_or(0) as usize, 8));
    }

    /// The station information of block `n`: names and programmes in every other block, the longer texts between them.
    fn information(st: &SynthStation, n: usize) -> Vec<u8> {
        let mut b = Vec::new();
        let plain = st.name.len() <= 4 && st.name.bytes().all(|c| LETTERS.contains(&c));
        let service = |b: &mut Vec<u8>, i: usize| {
            put(b, 6, 4);
            put(b, 0, 3);
            put(b, i % st.programs.len(), 6);
            put(b, st.programs[i % st.programs.len()].0 as usize, 8);
            put(b, 0, 10);
        };
        let message: Vec<u8> = st.message.chars().map(|c| c as u8).collect();
        let slogan: Vec<u8> = st.slogan.chars().map(|c| c as u8).collect();
        let name: Vec<u8> = st.name.chars().map(|c| c as u8).collect();
        let k = n / 4;
        match n % 4 {
            0 | 2 => {
                b.extend([0, plain as u8]);
                if plain {
                    put(&mut b, 1, 4);
                    (0..4).for_each(|i| put(&mut b, st.name.bytes().nth(i).map_or(26, |c| LETTERS.iter().position(|&l| l == c).unwrap()), 5));
                    put(&mut b, st.fm as usize, 2);
                    service(&mut b, n / 2);
                } else if n % 4 == 2 {
                    service(&mut b, k);
                } else {
                    let pieces = name.len().div_ceil(6);
                    let i = k % pieces;
                    put(&mut b, 8, 4);
                    put(&mut b, i, 4);
                    put(&mut b, 0, 1);
                    put(&mut b, if i == 0 { (st.fm as usize) << 1 | (pieces - 1) } else { 0 }, 5);
                    octets(&mut b, &name, 6 * i, 6);
                }
            }
            1 => match &st.alert {
                Some(a) if k % 2 == 1 => {
                    let codes = [0u8; 7];
                    let t: Vec<u8> = codes.into_iter().chain(a.chars().map(|c| c as u8)).collect();
                    let i = k / 2 % ((t.len() + 8) / 6);
                    b.extend([0, 0]);
                    put(&mut b, 9, 4);
                    put(&mut b, i, 6);
                    put(&mut b, 0, 4);
                    if i == 0 {
                        [(0, 3), (t.len(), 9), (crc7(&t) as usize, 7), (3, 5)].into_iter().for_each(|(v, len)| put(&mut b, v, len));
                        octets(&mut b, &t, 0, 3);
                    } else {
                        octets(&mut b, &t, 6 * i - 3, 6);
                    }
                }
                _ => {
                    let i = k % ((message.len() + 7) / 6);
                    b.extend([0, 0]);
                    put(&mut b, 5, 4);
                    put(&mut b, i, 5);
                    put(&mut b, 1, 2);
                    if i == 0 {
                        let sum: usize = message.iter().map(|&c| c as usize).sum();
                        [(0, 4), (message.len(), 8), ((sum >> 8 & 127) + (sum & 255) & 127, 7)].into_iter().for_each(|(v, len)| put(&mut b, v, len));
                        octets(&mut b, &message, 0, 4);
                    } else {
                        put(&mut b, 0, 3);
                        octets(&mut b, &message, 6 * i - 2, 6);
                    }
                }
            },
            _ => {
                let i = k % ((slogan.len() + 6) / 6);
                b.extend([0, 0]);
                put(&mut b, 8, 4);
                put(&mut b, i, 4);
                put(&mut b, 1, 1);
                if i == 0 {
                    put(&mut b, 0, 6);
                    put(&mut b, slogan.len(), 7);
                    octets(&mut b, &slogan, 0, 5);
                } else {
                    put(&mut b, 0, 5);
                    octets(&mut b, &slogan, 6 * i - 1, 6);
                }
            }
        }
        b.resize(68, 0);
        let sum = crc12(&b);
        put(&mut b, sum as usize, 12);
        b
    }

    /// The packet that carries a programme's titles, over and over.
    fn titles((_, title, artist, album): &(u8, String, String, String)) -> Vec<u8> {
        let mut t = Vec::new();
        for (id, v) in [(b"TIT2", title), (b"TPE1", artist), (b"TALB", album)].into_iter().filter(|(_, v)| !v.is_empty()) {
            t.extend(id);
            t.extend((v.chars().count() as u32 + 1).to_be_bytes());
            t.extend([0, 0, 0]);
            t.extend(v.chars().map(|c| c as u8));
        }
        let mut p = vec![0x21, 0, 0x51, 1, 0];
        p.extend(b"ID3\x03\0\0\0\0");
        p.extend([(t.len() >> 7) as u8, (t.len() & 127) as u8]);
        p.extend(t);
        p.extend(b"UF");
        let sum = !fcs(&p);
        p.extend(sum.to_le_bytes());
        let mut out: Vec<u8> = p.iter().flat_map(|&x| if x == 0x7d || x == 0x7e { vec![0x7d, x ^ 0x20] } else { vec![x] }).collect();
        out.push(0x7e);
        out
    }

    /// The main channel of frame `n` with the titles and the sound of every programme. A packet of sound in the middle of
    /// two frames is split between them.
    fn main_channel(st: &SynthStation, n: usize, sounds: &[Vec<Vec<u8>>]) -> Vec<u8> {
        const TITLES: usize = 128;
        let code = ReedSolomon::new(0x11d, 1, 1, 8);
        let mut out = Vec::new();
        for (i, p) in st.programs.iter().enumerate() {
            let all = &sounds[i];
            let halves = |k: usize| {
                let (whole, middle) = (&all[k % all.len()], all[k % all.len()].len() / 2);
                [&whole[..middle], &whole[middle..whole.len() - 1]].map(|h| [h, &[crc8(h)]].concat())
            };
            let first = n * PACKETS;
            let mut here = vec![halves(first)[1].clone()];
            here.extend((first + 1..first + PACKETS).map(|k| all[k % all.len()].clone()));
            here.push(halves(first + PACKETS)[0].clone());
            let table = 2 * here.len();
            let last = 14 + table + 3 + TITLES - 1;
            let mut b = vec![0u8; 8];
            // both of its ends are open
            b.extend([(n as u8 & 1) << 6, 0, 0, 6, 0x80 | (here.len() as u8) << 1, last as u8]);
            let mut end = last;
            for h in &here {
                end += h.len();
                b.extend((end as u16).to_le_bytes());
            }
            b.extend([0x90 | (i as u8) << 1, 0x20 | p.0 >> 7, p.0 & 127]);
            b[8 + 6 + table + 1] |= 0x80;
            let t = titles(p);
            b.extend((0..TITLES).map(|k| t[(n * TITLES + k) % t.len()]));
            b.extend(here.concat());
            let word: Vec<u8> = b[8..96].iter().rev().copied().collect();
            code.parity(&word).iter().enumerate().for_each(|(k, &v)| b[7 - k] = v);
            out.extend(b);
        }
        out.resize((P1_BITS - 24) / 8, 0);
        let mut rest = out.iter().flat_map(|&x| (0..8).rev().map(move |i| x >> i & 1));
        let from = P1_BITS - 30_000;
        (0..P1_BITS)
            .map(|i| {
                if i >= from && (i - from).is_multiple_of(1248) && (i - from) / 1248 < 24 {
                    (WITH_PROGRAMS[0] >> (23 - (i - from) / 1248) & 1) as u8
                } else {
                    rest.next().unwrap()
                }
            })
            .collect()
    }

    fn scrambled(bits: &[u8]) -> Vec<u8> {
        let mut b = bits.to_vec();
        b.chunks_mut(8).for_each(<[u8]>::reverse);
        // the scrambler undoes itself, and turning the octets round does too
        descramble(&mut b);
        b.chunks_mut(8).for_each(<[u8]>::reverse);
        encode(&b)
    }

    /// `frames` frames of the station's sidebands at `FS`, a second and a half each, of power 1.
    pub fn signal(st: &SynthStation, frames: usize) -> Vec<Complex32> {
        let ifft = FftPlanner::new().plan_fft_inverse(N);
        let sounds = sounds(st, frames);
        let refs: [(i32, u8); REFS] = std::array::from_fn(reference);
        let unit = Complex32::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
        let power = 1.0 / ((REFS + 2 * PARTITIONS * 18) as f32).sqrt();
        let mut out = Vec::with_capacity(frames * BLOCKS * BLOCK * SYMBOL);
        for frame in 0..frames {
            let mut bits = vec![0u8; BLOCKS * BLOCK * ROW];
            for (i, b) in scrambled(&main_channel(st, frame, &sounds)).into_iter().enumerate() {
                bits[p1_place(i)] = b;
            }
            for block in 0..BLOCKS {
                for (i, b) in scrambled(&information(st, frame * BLOCKS + block)).into_iter().enumerate() {
                    bits[block * BLOCK * ROW + pids_place(i)] = b;
                }
                let mut signs = [-1f32; REFS];
                for n in 0..BLOCK {
                    let mut y = vec![Complex32::default(); N];
                    for (i, &(k, id)) in refs.iter().enumerate() {
                        if bit_of(id, block, st.psmi, n) == 1 {
                            signs[i] = -signs[i];
                        }
                        y[k.rem_euclid(N as i32) as usize] = unit * signs[i];
                    }
                    let row = &bits[(block * BLOCK + n) * ROW..][..ROW];
                    for p in 0..2 * PARTITIONS {
                        let k0 = refs[p + (p >= PARTITIONS) as usize].0;
                        for j in 0..18 {
                            let v = |b: u8| if b == 1 { FRAC_1_SQRT_2 } else { -FRAC_1_SQRT_2 };
                            let at = (k0 + 1 + j as i32).rem_euclid(N as i32) as usize;
                            y[at] = Complex32::new(v(row[p * 36 + 2 * j]), v(row[p * 36 + 2 * j + 1]));
                        }
                    }
                    ifft.process(&mut y);
                    out.extend((0..SYMBOL).map(|i| {
                        let fade = |i: usize| (PI / 2.0 * i as f32 / CP as f32).sin_cos();
                        let k = if i < CP { fade(i).0 } else if i < N { 1.0 } else { fade(i - N).1 };
                        y[i % N].conj() * (k * power)
                    }));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{PACKETS, SynthStation, signal};
    use super::*;
    use crate::hdc::synth::Encoder;
    use crate::ofdm::synth::{Rng, drift};

    /// How a capture has a station: `offset_hz` from the middle, the clock off by `ppm`, the noise `snr_db` under the
    /// digital sidebands in their own width, and an FM signal `fm_db` over them.
    #[derive(Clone, Copy)]
    struct Path {
        fs: f64,
        offset_hz: f64,
        ppm: f64,
        snr_db: f32,
        fm_db: Option<f32>,
    }

    fn received(x: &[Complex32], p: Path) -> Vec<Complex32> {
        let flat: Vec<f32> = drift(x, p.ppm).iter().flat_map(|v| [v.re, v.im]).collect();
        let mut out = Vec::new();
        Resampler::falling(FS, p.fs, 210e3, 370e3).push(&flat, &mut out);
        let mut rng = Rng(5);
        // a tone and hiss, as loud as FM may be
        let (mut phase, mut hiss, mut t) = (0f64, 0f64, 0f64);
        let fm = p.fm_db.map_or(0.0, |db| 10f32.powf(db / 20.0));
        let mut y: Vec<Complex32> = out
            .chunks_exact(2)
            .map(|v| {
                t += 1.0 / p.fs;
                hiss += (rng.gauss() as f64 - hiss) * (std::f64::consts::TAU * 15e3 / p.fs);
                let sound = 0.5 * (std::f64::consts::TAU * 700.0 * t).sin() + 0.1 * (std::f64::consts::TAU * 19e3 * t).cos() + 2.0 * hiss;
                phase += std::f64::consts::TAU * 75e3 * sound.clamp(-1.0, 1.0) / p.fs;
                Complex32::new(v[0], v[1]) + Complex32::from_polar(fm, (phase % std::f64::consts::TAU) as f32)
            })
            .collect();
        Mixer::new(-p.offset_hz, p.fs).process(&mut y);
        // 382 carriers of the sidebands
        let sigma = (10f32.powf(-p.snr_db / 10.0) * (p.fs / (382.0 * FS / N as f64)) as f32 / 2.0).sqrt();
        y.iter().map(|v| v + Complex32::new(rng.gauss(), rng.gauss()) * sigma).collect()
    }

    const PLAIN: Path = Path { fs: 2.28e6, offset_hz: 300e3, ppm: 0.0, snr_db: 14.0, fm_db: Some(20.0) };

    fn listen(x: &[Complex32], p: Path) -> Option<Station> {
        let mut l = Listener::new(p.fs, 300e3);
        x.chunks(131_072).for_each(|c| l.push(c));
        l.station()
    }

    #[test]
    fn a_station_is_read_beside_its_fm_signal() {
        let st = SynthStation::example();
        let x = signal(&st, 4);
        let paths = [
            PLAIN,
            // a cheap crystal, and a weaker station
            Path { offset_hz: 300e3 + 3_900.0, ppm: 45.0, snr_db: 9.0, ..PLAIN },
            Path { offset_hz: 300e3 - 2_750.0, ppm: -45.0, snr_db: 9.0, fm_db: Some(14.0), ..PLAIN },
            Path { fs: 2.4e6, offset_hz: 300e3 + 150.0, ppm: 8.0, fm_db: None, ..PLAIN },
        ];
        for (i, p) in paths.into_iter().enumerate() {
            // it starts anywhere in a frame
            let s = listen(&received(&x[170_000 * i + 777..], p), p).unwrap_or_else(|| panic!("path {i}"));
            assert_eq!((s.mode, s.name.as_deref(), s.slogan.as_deref()), (1, Some("DEMO-FM"), Some(&*st.slogan)), "path {i}");
            assert_eq!((s.message.as_deref(), &s.alert), (Some(&*st.message), &None), "path {i}");
            let text = |t: &str| (!t.is_empty()).then(|| t.to_string());
            let programs: Vec<Program> = (1..).zip(&st.programs).map(|(number, (kind, t, a, l))| Program { number, kind: Some(*kind), title: text(t), artist: text(a), album: text(l), sound: Some(true) }).collect();
            assert_eq!(s.programs, programs, "path {i}");
            assert!((s.freq_offset_hz + 300e3 - p.offset_hz).abs() < 15.0, "path {i}: {}", s.freq_offset_hz);
            // the FM signal reaches into the sidebands
            let less = if p.fm_db.is_some() { 6.0 } else { 1.0 };
            assert!((p.snr_db - less..p.snr_db + 1.0).contains(&s.mer_db), "path {i}: {} dB", s.mer_db);
        }
    }

    /// What a listener gives of a programme's sound out of `x`, and the station at its end.
    fn play(x: &[Complex32], p: Path, program: u8) -> (Vec<Vec<u8>>, Listener) {
        let mut l = Listener::new(p.fs, 300e3);
        l.select(Some(program));
        let frames = x.chunks(131_072).flat_map(|c| {
            l.push(c);
            l.take_frames()
        });
        (frames.collect(), l)
    }

    /// The sound that a programme of `frames` frames was sent with, as AAC.
    fn sent(st: &SynthStation, frames: usize, program: u8) -> Vec<Vec<u8>> {
        synth::sounds(st, frames)[program as usize - 1].iter().map(|p| hdc::to_aac(&p[..p.len() - 1]).unwrap().0).collect()
    }

    #[test]
    fn the_sound_of_each_programme_comes_out() {
        let st = SynthStation::example();
        // the first frame has begun before the station is found, and the last one needs a symbol after it
        let x = signal(&st, 4);
        for (i, p) in [PLAIN, Path { offset_hz: 300e3 + 3_900.0, ppm: 45.0, snr_db: 9.0, ..PLAIN }].into_iter().enumerate() {
            let program = 1 + i as u8;
            let (frames, l) = play(&received(&x, p), p, program);
            // the first packet began in the frame that was missed
            let sent = sent(&st, 4, program);
            assert!(frames == sent[PACKETS + 1..3 * PACKETS], "path {i}");
            assert_eq!(l.sound_stats(), (2 * PACKETS as u32 - 1, 1));
            let codec = l.codec().unwrap();
            assert_eq!((codec.sample_rate, codec.channels, codec.frame_samples), (44_100, 2, 2048));
        }
        // a programme that the station doesn't have
        let (frames, l) = play(&received(&x, PLAIN), PLAIN, 3);
        assert!(frames.is_empty() && l.codec().is_none());
    }

    #[test]
    fn a_fade_costs_no_more_than_the_frame_it_was_in() {
        let st = SynthStation::example();
        let (whole, frame) = (signal(&st, 5), BLOCKS * BLOCK * SYMBOL);
        let sent = sent(&st, 5, 1);
        let faded = |from: usize, to: usize| {
            let mut x = whole.clone();
            x[2 * frame + from * frame / 16..2 * frame + to * frame / 16].iter_mut().for_each(|v| *v *= 0.01);
            play(&received(&x, PLAIN), PLAIN, 1).0
        };
        // the frame is spread wide enough to lose six blocks of sixteen
        assert!(faded(4, 10) == sent[PACKETS + 1..4 * PACKETS]);
        // but not eleven, and the packet that ends in the next frame goes with it
        let (frames, silent) = (faded(1, 12), hdc::silence(true));
        assert!(frames[..PACKETS - 1] == sent[PACKETS + 1..2 * PACKETS]);
        assert!(frames[PACKETS - 1] == silent && frames[PACKETS..] == sent[3 * PACKETS + 1..4 * PACKETS]);
    }

    #[test]
    fn the_demo_starts_over_without_a_break() {
        let fs = PLAIN.fs;
        let mut x = vec![Complex32::default(); (synth::LOOP_S * fs) as usize];
        synth::add_demo(&mut x, fs, PLAIN.offset_hz);
        let (frames, l) = play(&[x.clone(), x.clone(), x].concat(), PLAIN, 2);
        // nine frames of the main channel without the first and the last, and half a packet
        assert_eq!((frames.len(), l.sound_stats()), (7 * PACKETS - 1, (7 * PACKETS as u32 - 1, 1)));
    }

    #[test]
    fn packets_are_told_apart_by_their_checksums() {
        let mut one = Encoder::new(1);
        let mut two = Encoder::new(2);
        let tone: Vec<f32> = (0..1024).map(|i| (i as f32 * 0.3).sin() * 0.3).collect();
        let sum = |mut p: Vec<u8>| {
            p.push(crc8(&p));
            p
        };
        let mono: Vec<Vec<u8>> = (0..4).map(|_| sum(one.packet(&[tone.clone()], 200))).collect();
        let stereo = sum(two.packet(&[tone.clone(), tone], 200));
        let mut broken = mono[1].clone();
        broken[9] ^= 4;
        let mut s = Sound::new(1);
        s.packets(&[&broken, &mono[0], &broken, &mono[2]], false, false);
        let aac = |p: &[u8]| hdc::to_aac(&p[..p.len() - 1]).unwrap().0;
        // before the first that was good nobody knows how many channels there are
        assert_eq!(std::mem::take(&mut s.frames), [aac(&mono[0]), hdc::silence(false), aac(&mono[2])]);
        assert_eq!((s.ok, s.lost), (2, 2));
        // cut in the middle by the end of a frame
        let (a, b) = mono[3][..mono[3].len() - 1].split_at(20);
        let (a, b) = (sum(a.to_vec()), sum(b.to_vec()));
        s.packets(&[&mono[0], &a], false, true);
        s.packets(&[&b, &mono[2]], true, false);
        assert_eq!(std::mem::take(&mut s.frames), [aac(&mono[0]), aac(&mono[3]), aac(&mono[2])]);
        // a programme that goes over to stereo
        s.packets(&[&mono[0], &stereo], false, false);
        assert_eq!((s.stereo, std::mem::take(&mut s.frames)), (Some(true), vec![hdc::silence(true), aac(&stereo)]));
    }

    #[test]
    fn a_capture_of_a_second_tells_the_name() {
        let x = signal(&SynthStation::example(), 1);
        let p = Path { fs: 8e6, offset_hz: -1.7e6 + 900.0, ..PLAIN };
        let r = report(&received(&x[100_000..850_000], p), p.fs, -1.7e6).expect("a station");
        assert_eq!((r.name.as_deref(), r.programs.len()), (Some("DEMO-FM"), 2));
        // a frame of the main channel is longer
        assert!(r.programs.iter().all(|p| p.sound.is_none()));
        assert!((r.freq_offset_hz - 900.0).abs() < 15.0);
        // the capture has to hold both sidebands
        assert!(!fits(2.28e6, 900e3) && fits(2.28e6, 300e3));
    }

    #[test]
    fn long_names_and_alerts_are_put_together() {
        let st = SynthStation {
            psmi: 3,
            name: "Zoë 101.5".into(),
            fm: false,
            alert: Some("Test of a made-up alert: nothing is wrong".into()),
            ..SynthStation::example()
        };
        let p = Path { snr_db: 12.0, ..PLAIN };
        let s = listen(&received(&signal(&st, 5), p), p).unwrap();
        assert_eq!((s.mode, s.name, s.alert), (3, Some("Zoë 101.5".into()), st.alert));
    }

    #[test]
    fn noise_fm_and_other_ofdm_are_no_station() {
        let mut rng = Rng(9);
        let noise: Vec<Complex32> = (0..3_000_000).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert_eq!(report(&noise, 2.28e6, 300e3), None);
        let silent = vec![Complex32::default(); 1_200_000];
        let fm = received(&silent, Path { snr_db: 10.0, ..PLAIN });
        assert_eq!(report(&fm, 2.28e6, 300e3), None);
        let dab = crate::dab::modulate(&crate::dab::demo_ensemble(), 12, 4);
        assert_eq!(report(&dab, 2.048e6, 300e3), None);
        assert_eq!(listen(&dab, Path { fs: 2.048e6, ..PLAIN }), None);
    }

    #[test]
    fn the_code_mends_a_tenth_of_the_bits() {
        let mut rng = Rng(4);
        let bits: Vec<u8> = (0..4096).map(|_| (rng.gauss() > 0.0) as u8).collect();
        let soft: Vec<f32> = encode(&bits).iter().map(|&b| 1.0 - 2.0 * b as f32 + rng.gauss() * 0.7).collect();
        assert!(soft.iter().zip(encode(&bits)).filter(|(s, b)| (**s < 0.0) != (*b == 1)).count() > soft.len() / 20);
        assert_eq!(viterbi(&soft, bits.len()).0, bits);
    }

    #[test]
    fn an_alert_ends_with_its_repeats() {
        let mut info = Info { alert_text: Some("Test".into()), ..Info::default() };
        let idle = [0u8; PIDS_BITS];
        (0..ALERT_OVER).for_each(|_| info.read(&idle));
        assert!(info.station().alert.is_some());
        info.read(&idle);
        assert_eq!(info.station().alert, None);
    }
}
