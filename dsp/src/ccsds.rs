//! The link layer that CCSDS gives satellites (131.0 for the coding, 732.0 for the frames), as Meteor-M's LRPT
//! (meteor.rs) and the LRIT and HRIT of geostationary weather satellites (geosat.rs) use it. The convolutional code of
//! viterbi.rs carries frames one after another. A frame (CADU) is a sync word, 0x1ACFFC1D, and 1020 octets scrambled by
//! a fixed sequence: four interleaved Reed–Solomon words of 255, which hold a VCDU of 892 octets. A VCDU says which
//! spacecraft and virtual channel it is of and counts, and its packet zone is a piece of the channel's CCSDS packets,
//! which run on from one frame into the next.

use std::collections::VecDeque;

use crate::rs::ReedSolomon;
use crate::viterbi::{GX, GY, Viterbi};
use crate::voice::conv_encode;

pub(crate) const POLYS: [u32; 2] = [GX, GY];
pub(crate) const ASM: u32 = 0x1ACF_FC1D;
/// Bits of a frame with its sync word, and octets of its code words and of what they carry.
pub(crate) const CADU_BITS: usize = 8192;
pub(crate) const CODED: usize = 1020;
pub(crate) const VCDU: usize = 892;
/// Soft bits the pairings are tried on.
const TRIAL: usize = 6000;
/// The share of code bits that may disagree with the decoded stream coded again, on the best pairing.
const MOST_WRONG: f32 = 0.12;
/// Decisions kept back from each release of the Viterbi decoder: the paths have not merged there yet.
const TRACEBACK: usize = 96;

/// CCSDS's scrambling sequence for `n` octets: 1 + x³ + x⁵ + x⁷ + x⁸, from all ones.
fn scrambler(n: usize) -> Vec<u8> {
    let mut b: Vec<u8> = vec![1; 8];
    while b.len() < 8 * n {
        let k = b.len() - 8;
        b.push(b[k + 7] ^ b[k + 5] ^ b[k + 3] ^ b[k]);
    }
    b.chunks(8).map(|c| c.iter().fold(0, |v, &x| v << 1 | x)).collect()
}

/// The rows of the matrix that takes an octet from the usual basis of GF(256) to the dual one (131.0, annex F), the one
/// for the highest bit first.
const DUAL: [u8; 8] = [0x8D, 0xEF, 0xEC, 0x86, 0xFA, 0x99, 0xAF, 0x7B];

/// What a frame's code words go through, both ways.
pub(crate) struct Coding {
    code: ReedSolomon,
    pn: Vec<u8>,
    /// Octets of the usual basis in the one the code words are sent in, and back.
    sent: [u8; 256],
    usual: [u8; 256],
}

impl Coding {
    /// `dual`: the code words' octets are in the dual basis, as CCSDS has them; Meteor's are in the usual one.
    pub fn new(dual: bool) -> Self {
        let mut sent: [u8; 256] = std::array::from_fn(|v| v as u8);
        if dual {
            sent = std::array::from_fn(|v| (0..8).filter(|k| v >> (7 - k) & 1 == 1).fold(0, |a, k| a ^ DUAL[k]));
        }
        let mut usual = [0; 256];
        for (v, &s) in sent.iter().enumerate() {
            usual[s as usize] = v as u8;
        }
        Self { code: ReedSolomon::new(0x187, 11, 112, 32), pn: scrambler(CODED), sent, usual }
    }

    /// The VCDU in what follows a frame's sync word, and how many octets had to be put right; None when one of the four
    /// code words did not hold.
    pub fn open(&self, coded: &[u8]) -> Option<(Vec<u8>, usize)> {
        let mut vcdu = vec![0; VCDU];
        let mut fixed = 0;
        for j in 0..4 {
            let mut w: Vec<u8> = (0..255).map(|i| self.usual[(coded[4 * i + j] ^ self.pn[4 * i + j]) as usize]).collect();
            fixed += self.code.correct(&mut w)?;
            for (i, &v) in w[..VCDU / 4].iter().enumerate() {
                vcdu[4 * i + j] = self.sent[v as usize];
            }
        }
        Some((vcdu, fixed))
    }

    /// A frame as sent, its sync word first.
    fn close(&self, vcdu: &[u8]) -> Vec<u8> {
        let mut block = vec![0u8; CODED];
        for j in 0..4 {
            let data: Vec<u8> = (0..VCDU / 4).map(|i| self.usual[vcdu[4 * i + j] as usize]).collect();
            let parity = self.code.parity(&data);
            for (i, &o) in data.iter().chain(&parity).enumerate() {
                block[4 * i + j] = self.sent[o as usize];
            }
        }
        let mut out = ASM.to_be_bytes().to_vec();
        out.extend(block.iter().zip(&self.pn).map(|(b, p)| b ^ p));
        out
    }
}

pub(crate) fn spacecraft_of(v: &[u8]) -> u8 {
    v[0] << 2 | v[1] >> 6
}

pub(crate) fn channel_of(v: &[u8]) -> u8 {
    v[1] & 0x3F
}

pub(crate) fn counter_of(v: &[u8]) -> u32 {
    u32::from_be_bytes([0, v[2], v[3], v[4]])
}

/// Where in a packet zone the first packet that begins there does; past the zone when none does.
pub(crate) fn first_packet(v: &[u8], zone: usize) -> usize {
    ((v[zone - 2] as usize & 7) << 8) | v[zone - 1] as usize
}

// ---------- the convolutional code ----------

/// How the soft bits pair into the code's two outputs: from which one on, and whether every other one is turned over.
pub(crate) type Pairing = (usize, bool);

/// Bits decoded from soft ones (positive for 1) paired so.
pub(crate) fn decode(soft: &[f32], (offset, turned): Pairing) -> Vec<u8> {
    let mut v = Viterbi::new();
    for p in soft[offset.min(soft.len())..].chunks_exact(2) {
        step(&mut v, p, turned);
    }
    let mut bits = Vec::new();
    v.release(0, &mut bits);
    bits
}

/// The decoder counts a soft bit of one as 8 of its steps, which leaves room for the few that are several times as strong.
fn step(v: &mut Viterbi, p: &[f32], turned: bool) {
    v.step(-2.0 * p[0], if turned { 2.0 * p[1] } else { -2.0 * p[1] });
}

/// The pairing under which the code fits `soft`, if it does under any: tried on its middle, for a capture may begin before
/// the signal does or the receiver's loops have settled.
pub(crate) fn pairing(soft: &[f32]) -> Option<Pairing> {
    let tries = [(0, false), (1, true), (0, true), (1, false)];
    let soft = &soft[(soft.len().saturating_sub(TRIAL + 1) / 2) & !1..];
    // how much disagrees with what its decoding gives coded again; at the end the decoder is guessing
    let wrong = |(offset, turned): Pairing| {
        let soft = &soft[..(TRIAL + offset).min(soft.len())];
        let again = conv_encode(&decode(soft, (offset, turned)), POLYS);
        let sent = soft[offset..].iter().enumerate().map(|(k, &v)| (v > 0.0) != (turned && k % 2 == 1));
        let n = again.len().min(soft.len() - offset).saturating_sub(200);
        again[..n].iter().zip(sent).skip(40).filter(|&(&b, s)| (b == 1) != s).count() as f32 / n.max(1) as f32
    };
    let (best, err) = tries.iter().map(|&t| (t, wrong(t))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    (err <= MOST_WRONG).then_some(best)
}

fn word_at(bits: &[u8], at: usize) -> u32 {
    (0..32).fold(0, |v, i| v << 1 | bits[at + i] as u32)
}

fn octets(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0, |v, &b| v << 1 | b)).collect()
}

/// The VCDUs of the frames in `bits` whose four code words held, and the octets each needed put right.
pub(crate) fn frames(bits: &[u8], coding: &Coding) -> Vec<(Vec<u8>, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + CADU_BITS <= bits.len() {
        let held = ((word_at(bits, at) ^ ASM).count_ones() <= 3).then(|| coding.open(&octets(&bits[at + 32..at + CADU_BITS]))).flatten();
        at += if held.is_some() { CADU_BITS } else { 1 };
        out.extend(held);
    }
    out
}

/// How a stream's frames lie under the convolutional code: as they are, turned over (which the code does not mind and
/// a carrier loop half a turn off gives), or differentially (NRZ-M).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Line {
    Plain,
    Turned,
    Marks,
}

/// Soft bits as they come into frames. It finds how they pair, and whether the frames go differentially, by itself, and
/// starts again when frames stop coming.
pub(crate) struct Deframer {
    coding: Coding,
    pairing: Option<Pairing>,
    soft: Vec<f32>,
    viterbi: Viterbi,
    steps: usize,
    /// Bits decoded and not yet looked through, and how many since the last frame.
    bits: Vec<u8>,
    silent: usize,
    pub line: Option<Line>,
}

impl Deframer {
    pub fn new(dual: bool) -> Self {
        Self { coding: Coding::new(dual), pairing: None, soft: Vec::new(), viterbi: Viterbi::new(), steps: 0, bits: Vec::new(), silent: 0, line: None }
    }

    /// The VCDUs that these soft bits (positive for 1, one being their usual size) complete, and the octets put right.
    pub fn push(&mut self, soft: &[f32], out: &mut Vec<(Vec<u8>, usize)>) {
        self.soft.extend_from_slice(soft);
        if self.pairing.is_none() {
            if self.soft.len() < TRIAL + 1 {
                return;
            }
            self.pairing = pairing(&self.soft);
            let Some((offset, _)) = self.pairing else {
                self.soft.clear();
                return;
            };
            self.soft.drain(..offset);
            (self.viterbi, self.steps, self.silent) = (Viterbi::new(), 0, 0);
            self.bits.clear();
        }
        let turned = self.pairing.is_some_and(|p| p.1);
        let pairs = self.soft.len() / 2;
        for p in self.soft.chunks_exact(2) {
            step(&mut self.viterbi, p, turned);
            self.steps += 1;
            if self.steps % 1024 == 0 {
                self.viterbi.release(TRACEBACK, &mut self.bits);
            }
        }
        self.soft.drain(..2 * pairs);
        self.search(out);
        // three frames' worth of bits and no frame: a symbol slipped, or there is nothing here
        if self.silent > 3 * CADU_BITS {
            self.pairing = None;
            self.soft.clear();
        }
    }

    fn search(&mut self, out: &mut Vec<(Vec<u8>, usize)>) {
        // a frame's first bit under NRZ-M is told by the one before it
        let mut at = 1;
        while at + CADU_BITS <= self.bits.len() {
            let w = word_at(&self.bits, at);
            let marks = w ^ (w >> 1 | (self.bits[at - 1] as u32) << 31);
            let line = if (w ^ ASM).count_ones() <= 3 {
                Line::Plain
            } else if (w ^ !ASM).count_ones() <= 3 {
                Line::Turned
            } else if (marks ^ ASM).count_ones() <= 3 {
                Line::Marks
            } else {
                (at, self.silent) = (at + 1, self.silent + 1);
                continue;
            };
            let b = &self.bits[at + 31..at + CADU_BITS];
            let data: Vec<u8> = match line {
                Line::Plain => b[1..].to_vec(),
                Line::Turned => b[1..].iter().map(|b| b ^ 1).collect(),
                Line::Marks => b.windows(2).map(|p| p[0] ^ p[1]).collect(),
            };
            match self.coding.open(&octets(&data)) {
                Some(held) => {
                    out.push(held);
                    self.line = Some(line);
                    (at, self.silent) = (at + CADU_BITS, 0);
                }
                None => (at, self.silent) = (at + 1, self.silent + 1),
            }
        }
        self.bits.drain(..at - 1);
    }
}

// ---------- packets ----------

/// The packets of one virtual channel, put together from its frames in the order of their counter. A packet runs on
/// from one frame into the next; after a frame that was lost, the packets start again where a frame says the first
/// one in it begins.
pub(crate) struct Demux {
    /// Where the packet zone starts in a VCDU: after its header (6 octets), an insert zone where there is one, and the
    /// two octets that say where the first packet begins.
    zone: usize,
    last: Option<u32>,
    /// Octets of packets not yet whole, from the start of one; empty while out of step.
    pending: Vec<u8>,
    synced: bool,
}

impl Demux {
    pub fn new(zone: usize) -> Self {
        Self { zone, last: None, pending: Vec::new(), synced: false }
    }

    /// Whether a frame with `counter` comes after the last one taken (and was not taken in the block before).
    pub fn newer(&self, counter: u32) -> bool {
        self.last.is_none_or(|l| (1..1 << 23).contains(&(counter.wrapping_sub(l) & 0xFF_FFFF)))
    }

    pub fn take(&mut self, v: &[u8], out: &mut impl FnMut(&[u8])) {
        let counter = counter_of(v);
        if self.last.is_none_or(|l| counter.wrapping_sub(l) & 0xFF_FFFF != 1) {
            (self.pending, self.synced) = (Vec::new(), false);
        }
        self.last = Some(counter);
        let zone = &v[self.zone..VCDU];
        let first = first_packet(v, self.zone);
        let begins = first < zone.len();
        if self.synced && begins && self.pending.len() >= 6 {
            // where the packet under way ends has to be where the frame says the next begins
            let len = 7 + ((self.pending[4] as usize) << 8 | self.pending[5] as usize);
            if len.checked_sub(self.pending.len()) != Some(first) {
                self.synced = false;
            }
        }
        if self.synced {
            self.pending.extend_from_slice(zone);
        } else if begins {
            (self.pending, self.synced) = (zone[first..].to_vec(), true);
        } else {
            return;
        }
        let mut at = 0;
        while at + 6 <= self.pending.len() {
            // version 0, or this is no packet
            if self.pending[at] >> 5 != 0 {
                (self.pending, self.synced) = (Vec::new(), false);
                return;
            }
            let len = 7 + ((self.pending[at + 4] as usize) << 8 | self.pending[at + 5] as usize);
            if at + len > self.pending.len() {
                break;
            }
            out(&self.pending[at..at + len]);
            at += len;
        }
        self.pending.drain(..at);
    }
}

// ---------- synthesis (tests and the demo) ----------

/// Packets into frames, as the satellite puts them: one after another through the frames' packet zones, each frame
/// saying where the first packet that begins in it starts.
pub(crate) struct Framer {
    spacecraft: u8,
    channel: u8,
    zone: usize,
    counter: u32,
    queue: VecDeque<u8>,
    /// Where packets begin in `queue`.
    starts: VecDeque<usize>,
    coding: Coding,
}

impl Framer {
    pub fn new(spacecraft: u8, channel: u8, zone: usize, dual: bool) -> Self {
        Self { spacecraft, channel, zone, counter: 0, queue: VecDeque::new(), starts: VecDeque::new(), coding: Coding::new(dual) }
    }

    pub fn push(&mut self, packet: &[u8]) {
        self.starts.push_back(self.queue.len());
        self.queue.extend(packet);
    }

    /// Octets of a frame that packets have.
    pub fn room(&self) -> usize {
        VCDU - self.zone
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// The next frame as sent, the sync word and the scrambled code words, once enough is queued for one.
    pub fn frame(&mut self) -> Option<Vec<u8>> {
        let room = self.room();
        if self.queue.len() < room {
            return None;
        }
        let first = self.starts.front().filter(|&&s| s < room).map_or(0x7FF, |&s| s);
        let mut v = self.header();
        v[self.zone - 2..].copy_from_slice(&(first as u16).to_be_bytes());
        v.extend(self.queue.drain(..room));
        self.starts = self.starts.iter().filter_map(|&s| s.checked_sub(room)).collect();
        Some(self.coding.close(&v))
    }

    /// A frame of nothing, to fill the time.
    pub fn idle(&mut self) -> Vec<u8> {
        let mut v = self.header();
        v[self.zone - 2..].copy_from_slice(&[7, 0xFF]);
        v.resize(VCDU, 0);
        self.coding.close(&v)
    }

    /// The octets before the packet zone, and the counter one on.
    fn header(&mut self) -> Vec<u8> {
        let (sc, c) = (self.spacecraft, self.counter);
        self.counter = (c + 1) & 0xFF_FFFF;
        let mut v = vec![0; self.zone];
        v[..5].copy_from_slice(&[0x40 | sc >> 2, (sc & 3) << 6 | self.channel, (c >> 16) as u8, (c >> 8) as u8, c as u8]);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrambling_sequence() {
        assert_eq!(scrambler(8), [0xFF, 0x48, 0x0E, 0xC0, 0x9A, 0x0D, 0x70, 0xBC]);
    }

    /// Bit `z_i` of an octet in the dual basis is the trace of the octet times some element, and those elements are the
    /// powers β⁰ to β⁷ (β = α¹¹⁷) times one constant (131.0, annex F): a mistyped row would fit no such constant.
    #[test]
    fn the_dual_basis_is_one() {
        let mul = |a: u8, b: u8| (0..8).fold((0u8, a), |(r, a), i| (if b >> i & 1 == 1 { r ^ a } else { r }, a << 1 ^ if a & 0x80 != 0 { 0x87 } else { 0 })).0;
        let power = |n: usize| (0..n).fold(1u8, |v, _| mul(v, 2));
        let trace = |v: u8| (0..8).fold((0u8, v), |(s, x), _| (s ^ x, mul(x, x))).0;
        let sent = Coding::new(true).sent;
        let beta = power(117);
        let fits = (1..=255u8).filter(|&d| {
            let mut l = d;
            (0..8).all(|i| {
                let holds = (0..=255u8).all(|v| trace(mul(v, l)) == sent[v as usize] >> (7 - i) & 1);
                l = mul(l, beta);
                holds
            })
        });
        assert_eq!(fits.count(), 1);
    }

    #[test]
    fn frames_come_out_of_soft_bits_however_they_are_sent() {
        let mut g = crate::voice::Lcg(5);
        for (line, dual, turned, lead) in [(Line::Marks, true, false, 1), (Line::Plain, true, false, 0), (Line::Turned, true, true, 0), (Line::Plain, false, true, 1)] {
            let mut f = Framer::new(66, 0, 8, dual);
            (0..40).for_each(|k| f.push(&packet(k, 300 + 7 * k as usize)));
            let mut level = 0;
            let bits: Vec<u8> = std::iter::from_fn(|| f.frame()).flatten().flat_map(|o| (0..8).rev().map(move |i| o >> i & 1)).map(|b| match line {
                Line::Plain => b,
                Line::Turned => b ^ 1,
                Line::Marks => {
                    level ^= b;
                    level
                }
            }).collect();
            let coded = conv_encode(&bits, POLYS);
            // 5% of the code bits wrong
            let mut soft = vec![0.3; lead];
            soft.extend(coded.iter().enumerate().map(|(k, &b)| {
                let v = if (b == 1) != (turned && k % 2 == 1) { 1.0 } else { -1.0 };
                v + 1.2 * (g.next() + g.next() + g.next())
            }));
            let mut d = Deframer::new(dual);
            let mut got = Vec::new();
            soft.chunks(777).for_each(|c| d.push(c, &mut got));
            let sent = bits.len() / CADU_BITS;
            assert!(got.len() >= sent - 2 && got.len() <= sent, "{line:?}: {} of {sent}", got.len());
            assert_eq!(d.line, Some(line));
            let mut demux = Demux::new(8);
            let mut packets = Vec::new();
            got.iter().for_each(|(v, _)| demux.take(v, &mut |p| packets.push(p.to_vec())));
            assert!(packets.len() > 30 && packets.iter().all(|p| *p == packet(p[3], p.len() - 6)), "{line:?}: {}", packets.len());
            assert_eq!((spacecraft_of(&got[0].0), channel_of(&got[0].0)), (66, 0));
        }
    }

    fn packet(k: u8, len: usize) -> Vec<u8> {
        let mut p = vec![0, 9, 0xC0, k, ((len - 1) >> 8) as u8, (len - 1) as u8];
        p.extend((0..len).map(|i| (i * 31) as u8 ^ k));
        p
    }

    #[test]
    fn noise_has_no_pairing() {
        let mut g = crate::voice::Lcg(3);
        let soft: Vec<f32> = (0..60_000).map(|_| 2.0 * g.next()).collect();
        assert_eq!(pairing(&soft), None);
        let mut d = Deframer::new(true);
        let mut got = Vec::new();
        d.push(&soft, &mut got);
        assert!(got.is_empty() && d.pairing.is_none());
    }
}
