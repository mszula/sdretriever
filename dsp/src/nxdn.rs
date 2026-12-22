//! NXDN, the narrow digital voice of businesses and railways (Kenwood NEXEDGE, Icom IDAS): who talks to whom, the
//! radio access number (RAN) that keeps the users of a channel apart, and whether the voice is encrypted. Voice
//! (AMBE+2) is not decoded and data transmissions are not read.
//!
//! Four-level FSK in two speeds: 2400 symbols/s in 6.25 kHz (±350 and ±1050 Hz) and 4800 in 12.5 kHz (±800 and
//! ±2400 Hz). The pulse is a root raised cosine (α 0.2) averaged over one symbol, which the receiver's filter undoes.
//! A frame is 192 symbols: 10 of sync, 8 of LICH (what the frame has in it: seven bits and a parity), 30 of SACCH and
//! two halves of 72, each of them voice or one FACCH1. The first bit of every symbol after the sync is scrambled.
//! SACCH has the RAN and a quarter of a message, with a CRC of six bits; FACCH1 has a whole message with a CRC of
//! twelve. Both have the K=5 rate 1/2 convolutional code, punctured. A transmission opens with the voice call message
//! in FACCH1, repeats it in the SACCHs of each four frames, and closes with a release message in FACCH1.
//!
//! These CRCs are short, and other modes repeat themselves: what passes one by chance passes it again a few frames
//! later. So frames count when the checks of one, or of several in step with the same RAN, add up to enough bits, and
//! each quarter of the message adds to them once.
//!
//! From NXDN TS 1-A 1.3 (Common Air Interface), checked with G4KLX's MMDVMHost (NXDNLICH.cpp, NXDNSACCH.cpp,
//! NXDNFACCH1.cpp, NXDNCRC.cpp, NXDNDefines.h) and dsd-fme's nxdn_deperm.c. The code is our own.

use rustfft::num_complex::Complex32;

use crate::dmr::symbol_of;
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, Sign, Steady, Track};
use crate::voice::{bits_msb, conv_encode, crc_bits, modulate_at, number, root_raised_cosine, shaped, viterbi};

pub const MODE: &str = "NXDN";
const SYNC: u64 = 0xCDF59;
const SYNC_SYMBOLS: usize = 10;
const LICH_SYMBOLS: usize = 8;
const FRAME_SYMBOLS: usize = 192;
const SACCH_BITS: usize = 60;
const FACCH_BITS: usize = 144;
/// 1 + D³ + D⁴ and 1 + D + D² + D⁴
const CODE: [u32; 2] = [0b11001, 0b10111];
const MEMORY: u32 = 4;
const SYNC_MATCH: f32 = 0.7;
const ROLLOFF: f64 = 0.2;
/// Frames that a fade may take out of a transmission before it has to prove itself again.
const MOST_LOST: i64 = 50;
/// As many bits have to be right: three quarters of a message, or a whole one with a known content and a SACCH.
const ENOUGH: usize = 18;
/// What it is worth that a message is one of the few kinds that are read.
const KNOWN_KIND: usize = 4;
/// Of the sync a frame before or after, before anything is decoded.
const NEIGHBOUR_MATCH: f32 = 0.6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Speed {
    pub symbols_per_s: f64,
    unit_hz: f64,
}

/// For 6.25 kHz channels ("NXDN48").
pub const SLOW: Speed = Speed { symbols_per_s: 2400.0, unit_hz: 350.0 };
/// For 12.5 kHz channels ("NXDN96").
pub const FAST: Speed = Speed { symbols_per_s: 4800.0, unit_hz: 800.0 };

/// What the LICH says about a frame, as far as it is used.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lich {
    /// The SACCH is a quarter of a message, and not a message of its own.
    quarters: bool,
    /// Sent to keep the channel, with nobody talking.
    idle: bool,
    /// Which halves are FACCH1 and not voice.
    signalling: [bool; 2],
}

impl Lich {
    /// From the seven bits: two of the channel's kind, two of what is mapped on it, two of what replaces voice, one of
    /// the direction. Control channels, data and the values that table 5.2-2 does not have give None.
    fn parse(v: u8) -> Option<Lich> {
        let (channel, kind, option, outbound) = (v >> 5, (v >> 3) & 3, (v >> 1) & 3, v & 1 == 1);
        let known = match channel {
            0 => false,
            // the composite control channel is only sent by a trunking site
            3 => outbound,
            _ => true,
        };
        let known = known && (kind == 2 || (kind != 1 && option == 0));
        known.then_some(Lich { quarters: kind == 2, idle: kind == 3, signalling: [option & 2 == 0, option & 1 == 0] })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The voice call message.
    Call,
    /// The end of a transmission.
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Message {
    pub kind: Kind,
    pub emergency: bool,
    /// 0 broadcast, 1 conference (both to a group), 2 not said, 4 individual, 6 telephone, 7 telephone by speed dial
    pub call: u8,
    pub source: u16,
    pub dest: u16,
    /// 0 none, 1 scrambler, 2 DES, 3 AES. Only the call message says.
    pub cipher: Option<u8>,
}

impl Message {
    fn parse(bits: &[u8]) -> Option<Message> {
        let octet = |k: usize| number(&bits[8 * k..8 * k + 8]) as u8;
        let kind = match octet(0) & 0x3F {
            0x01 => Kind::Call,
            0x07 | 0x08 => Kind::Release,
            _ => return None,
        };
        let call = octet(2) >> 5;
        if call == 3 || call == 5 {
            return None;
        }
        let cipher = (kind == Kind::Call).then(|| octet(7) >> 6);
        let (source, dest) = (number(&bits[24..40]) as u16, number(&bits[40..56]) as u16);
        Some(Message { kind, emergency: octet(1) & 0x80 != 0, call, source, dest, cipher })
    }

    fn bits(&self) -> Vec<u8> {
        let kind = if self.kind == Kind::Call { 0x01 } else { 0x08 };
        let head = [kind, if self.emergency { 0x80 } else { 0 }, self.call << 5];
        let mut b: Vec<u8> = head.iter().flat_map(|&o| bits_msb(o as u64, 8)).collect();
        b.extend(bits_msb(self.source as u64, 16));
        b.extend(bits_msb(self.dest as u64, 16));
        // the cipher type and the key's number
        b.extend(bits_msb(self.cipher.map_or(0, |c| (c as u64) << 6 | (c > 0) as u64), 8));
        b
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Seconds into the stream.
    pub t: f64,
    pub until: f64,
    /// None when only the FACCH1 came through.
    pub ran: Option<u8>,
    pub voice: bool,
    pub message: Option<Message>,
    /// Its symbols in levels (±1, ±3), for the picture.
    pub levels: Vec<f32>,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let m = self.message;
        let group = m.and_then(|m| match m.call {
            0 | 1 => Some(true),
            4 => Some(false),
            _ => None,
        });
        let id = |v: u16| match v {
            0 => None,
            0xFFFF => Some("ALL".to_string()),
            v => Some(v.to_string()),
        };
        Sign {
            mode: MODE,
            first_s: self.t,
            last_s: self.until,
            call: self.voice,
            from: m.and_then(|m| id(m.source)),
            to: m.and_then(|m| id(m.dest)),
            group,
            encrypted: m.and_then(|m| m.cipher).map(|c| c != 0),
            emergency: m.is_some_and(|m| m.emergency),
            end: m.is_some_and(|m| m.kind == Kind::Release),
            ..Sign::default()
        }
    }
}

// ---------- coding ----------

/// Which symbols after the sync have their first bit turned over: x⁹+x⁴+1 from a fixed start in every frame.
fn scrambling() -> Vec<bool> {
    let mut r = 0x0E4u16;
    (SYNC_SYMBOLS..FRAME_SYMBOLS)
        .map(|_| {
            let b = r & 1 == 1;
            r = (r >> 1) | ((((r >> 4) ^ r) & 1) << 8);
            b
        })
        .collect()
}

/// How a channel's bits are coded: the CRC, which coded bits are left out, and the interleaver's columns.
struct Channel {
    data: usize,
    crc: usize,
    poly: u32,
    /// Of every so many coded bits the one at `skip` is not sent.
    every: usize,
    skip: usize,
    columns: usize,
}

const SACCH: Channel = Channel { data: 26, crc: 6, poly: 0x27, every: 6, skip: 5, columns: 12 };
const FACCH: Channel = Channel { data: 80, crc: 12, poly: 0x80F, every: 4, skip: 1, columns: 16 };

impl Channel {
    fn check(&self, data: &[u8]) -> u32 {
        crc_bits(data, self.crc, self.poly, (1 << self.crc) - 1)
    }

    /// Where the i-th of `n` bits is sent: they fill a table by columns and leave it by rows.
    fn place(&self, i: usize, n: usize) -> usize {
        i % self.columns * (n / self.columns) + i / self.columns
    }

    /// The data bits when their CRC is right, and how many of the bits received were wrong.
    fn read(&self, soft: &[f32]) -> Option<(Vec<u8>, usize)> {
        let coded = 2 * (self.data + self.crc + MEMORY as usize);
        let mut sent = 0;
        let full: Vec<f32> = (0..coded)
            .map(|k| {
                if k % self.every == self.skip {
                    return 0.0;
                }
                sent += 1;
                soft[self.place(sent - 1, soft.len())]
            })
            .collect();
        let mut bits = viterbi(&full, CODE, MEMORY);
        let crc = number(&bits[self.data..self.data + self.crc]) as u32;
        bits.truncate(self.data);
        (self.check(&bits) == crc).then(|| {
            let wrong = self.write(&bits).iter().zip(soft).filter(|(b, s)| (**b == 1) != (**s > 0.0)).count();
            (bits, wrong)
        })
    }

    fn write(&self, data: &[u8]) -> Vec<u8> {
        let mut bits = data.to_vec();
        bits.resize(self.data, 0);
        bits.extend(bits_msb(self.check(&bits) as u64, self.crc));
        bits.extend([0; MEMORY as usize]);
        let coded = conv_encode(&bits, CODE).into_iter().enumerate();
        let sent: Vec<u8> = coded.filter(|(k, _)| k % self.every != self.skip).map(|(_, b)| b).collect();
        let mut out = vec![0; sent.len()];
        for (i, b) in sent.iter().enumerate() {
            out[self.place(i, sent.len())] = *b;
        }
        out
    }
}

fn parity(v: u8) -> u8 {
    // only the first four bits are protected
    ((v >> 3).count_ones() & 1) as u8
}

/// The LICH from its soft dibits. Each bit is sent as an outer symbol, so the second bit of every dibit is 1.
fn read_lich(soft: &[f32]) -> Option<Lich> {
    let outer: f32 = soft.iter().skip(1).step_by(2).sum();
    let v = soft.iter().step_by(2).fold(0u8, |a, &s| (a << 1) | (s > 0.0) as u8);
    (outer > 0.25 * LICH_SYMBOLS as f32 && parity(v >> 1) == v & 1).then(|| Lich::parse(v >> 1)).flatten()
}

// ---------- reading ----------

/// One quarter of the message that voice frames carry.
#[derive(Clone, Copy, Debug)]
struct Quarter {
    at: f64,
    ran: u8,
    bits: u64,
    /// Hardly a bit of its SACCH was wrong.
    clean: bool,
}

/// A frame whose checks passed, and how much they say.
struct Heard {
    at: f64,
    frame: Frame,
    /// Which quarter of a message its SACCH has.
    quarter: Option<usize>,
    checked: usize,
}

pub struct Decoder {
    track: Track,
    sync: Vec<f32>,
    scrambling: Vec<bool>,
    from: f64,
    /// Frames that did not say enough yet.
    waiting: Vec<Heard>,
    /// The last frame of a transmission that proved itself, and its RAN.
    known: Option<(f64, Option<u8>)>,
    quarters: [Option<Quarter>; 4],
    said: Steady<Message>,
    released: Option<f64>,
}

impl Decoder {
    pub fn new(rate: f64, speed: Speed) -> Self {
        let sync = bits_msb(SYNC, 20).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
        // the transmitter's averaging over a symbol undone
        let sps = rate / speed.symbols_per_s;
        let filter = shaped(sps, 5.0, (1.0 + ROLLOFF) / 2.0, |f| root_raised_cosine(f, ROLLOFF) / averaging(f));
        Self {
            track: Track::with_symbols(rate, speed.symbols_per_s, filter),
            sync,
            scrambling: scrambling(),
            from: 0.0,
            waiting: Vec::new(),
            known: None,
            quarters: [None; 4],
            said: Steady::new(),
            released: None,
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        for piece in audio.chunks(4096) {
            self.track.push(piece);
            let to = self.track.back((FRAME_SYMBOLS + SYNC_SYMBOLS) as f64);
            while let Some((at, fit)) = self.track.hunt(self.from, to, &self.sync, SYNC_MATCH) {
                let heard = self.read(at, &fit).map(|h| self.judge(h)).unwrap_or_default();
                // a little before the next sync, or only past this one when it may have been chance
                self.from = at + if heard.is_empty() { 0.5 } else { (FRAME_SYMBOLS - 2) as f64 } * self.track.sps;
                out.extend(heard);
            }
            self.from = self.from.max(to);
            // with the frame before the next one
            self.track.forget(self.from - (FRAME_SYMBOLS + SYNC_SYMBOLS) as f64 * self.track.sps);
        }
        out
    }

    /// A frame is never alone: there is another sync before or after it.
    fn has_neighbour(&self, at: f64, fit: &Fit) -> bool {
        let frame = FRAME_SYMBOLS as f64 * self.track.sps;
        let score = |at: f64| self.track.fit(at, &self.sync).score * fit.unit.signum();
        score(at - frame).max(score(at + frame)) >= NEIGHBOUR_MATCH
    }

    fn read(&mut self, at: f64, fit: &Fit) -> Option<Heard> {
        let sps = self.track.sps;
        let soft = |n: usize, fit: &Fit| {
            let mut s = self.track.soft_dibits(at + SYNC_SYMBOLS as f64 * sps, n, fit);
            for (d, _) in s.chunks_mut(2).zip(&self.scrambling).filter(|(_, turned)| **turned) {
                d[0] = -d[0];
            }
            s
        };
        // the cheap checks first
        read_lich(&soft(LICH_SYMBOLS, fit)).filter(|_| self.has_neighbour(at, fit))?;
        let refined = self.track.refine(at, FRAME_SYMBOLS, fit);
        let bits = soft(FRAME_SYMBOLS - SYNC_SYMBOLS, &refined);
        let (lich, rest) = bits.split_at(2 * LICH_SYMBOLS);
        let lich = read_lich(lich)?;
        let (sacch, halves) = rest.split_at(SACCH_BITS);
        // the first two bits count the quarters down
        let sacch = SACCH.read(sacch).map(|(b, wrong)| {
            let q = Quarter { at, ran: number(&b[2..8]) as u8, bits: number(&b[8..]), clean: wrong <= 1 };
            (3 - number(&b[..2]) as usize, q)
        });
        let halves = halves.chunks(FACCH_BITS).zip(lich.signalling).filter(|(_, s)| *s);
        let whole: Vec<Vec<u8>> = halves.filter_map(|(h, _)| FACCH.read(h)).map(|(b, _)| b).collect();
        let mut message = whole.iter().find_map(|b| Message::parse(b));
        let mut checked = sacch.map_or(0, |_| SACCH.crc);
        if message.is_some() {
            checked += FACCH.crc + KNOWN_KIND;
        }
        if whole.len() == 2 && whole[0] == whole[1] {
            checked += FACCH.crc;
        }
        let quarter = sacch.filter(|_| lich.quarters).map(|s| s.0);
        if let Some(m) = message {
            message = self.said.hear(m, true);
        }
        if let Some((k, q)) = sacch.filter(|_| lich.quarters) {
            self.quarters[k] = Some(q);
            if k == 3 {
                let whole = self.assembled(&q).and_then(|(bits, clean)| Some((Message::parse(&bits)?, clean)));
                message = message.or(whole.and_then(|(m, clean)| self.said.hear(m, clean)));
                self.quarters = [None; 4];
            }
        }
        if sacch.is_none() && message.is_none() {
            return None;
        }
        let until = self.track.seconds(at + FRAME_SYMBOLS as f64 * sps);
        let voice = !lich.idle && (lich.quarters || message.is_some());
        let levels = self.track.levels(at, FRAME_SYMBOLS, &refined);
        let frame = Frame { t: self.track.seconds(at), until, ran: sacch.map(|s| s.1.ran), voice, message, levels };
        Some(Heard { at, frame, quarter, checked })
    }

    /// The four quarters as one message, when they came in the four frames that end with `last`, and whether all were
    /// clean.
    fn assembled(&self, last: &Quarter) -> Option<(Vec<u8>, bool)> {
        let mut bits = Vec::with_capacity(72);
        let mut clean = true;
        for (k, q) in self.quarters.iter().enumerate() {
            let q = (*q)?;
            if q.ran != last.ran || (k < 3 && self.track.steps(q.at, last.at, FRAME_SYMBOLS, 3) != Some(3 - k as i64)) {
                return None;
            }
            bits.extend(bits_msb(q.bits, 18));
            clean &= q.clean;
        }
        Some((bits, clean))
    }

    /// The frames that count now: this one and those that waited for it, or none yet.
    fn judge(&mut self, heard: Heard) -> Vec<Frame> {
        let at = heard.at;
        let same = |ran: Option<u8>| ran.is_none() || heard.frame.ran.is_none() || ran == heard.frame.ran;
        let steps = |p: f64| self.track.steps(p, at, FRAME_SYMBOLS, MOST_LOST);
        let known = self.known.filter(|&(p, ran)| steps(p).is_some() && same(ran));
        // in step also with the quarters, which go round
        let agrees = |w: &Heard| {
            let turned = |n: i64| w.quarter.zip(heard.quarter).is_none_or(|(a, b)| (a as i64 + n) % 4 == b as i64);
            same(w.frame.ran) && steps(w.at).is_some_and(turned)
        };
        // the most that was checked of each quarter, and of frames that have none
        let mut checked = [0; 5];
        for h in self.waiting.iter().filter(|w| agrees(w)).chain([&heard]) {
            let k = h.quarter.unwrap_or(4);
            checked[k] = h.checked.max(checked[k]);
        }
        if known.is_none() && checked.iter().sum::<usize>() < ENOUGH {
            let oldest = at - (MOST_LOST as usize * FRAME_SYMBOLS) as f64 * self.track.sps;
            self.waiting.retain(|w| w.at > oldest);
            self.waiting.push(heard);
            return Vec::new();
        }
        let mut out: Vec<Frame> = self.waiting.iter().filter(|w| agrees(w)).map(|w| w.frame.clone()).collect();
        self.waiting.clear();
        let mut f = heard.frame;
        self.known = Some((at, f.ran.or(known.and_then(|k| k.1))));
        // a release is sent more than once, and must not look like a call of its own
        if let Some(m) = f.message.as_mut() {
            if m.kind == Kind::Release {
                if self.released.is_some_and(|p| self.track.steps(p, at, FRAME_SYMBOLS, MOST_LOST).is_some()) {
                    *m = Message { call: 2, source: 0, dest: 0, ..*m };
                }
                self.released = Some(at);
            } else {
                self.released = None;
            }
        }
        out.push(f);
        out
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The response of averaging over one symbol, which the transmitter adds.
fn averaging(f: f64) -> f64 {
    let x = std::f64::consts::PI * f;
    if x == 0.0 { 1.0 } else { x.sin() / x }
}

/// A synthetic call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Talk {
    pub ran: u8,
    pub message: Message,
}

fn frame_symbols(lich: u8, sacch: &[u8], halves: [Option<&Message>; 2], g: &mut Lcg) -> Vec<f32> {
    let mut bits: Vec<u8> = bits_msb((lich << 1 | parity(lich)) as u64, 8).into_iter().flat_map(|b| [b, 1]).collect();
    bits.extend(SACCH.write(sacch));
    for h in halves {
        match h {
            Some(m) => bits.extend(FACCH.write(&m.bits())),
            None => bits.extend((0..FACCH_BITS).map(|_| g.bit())),
        }
    }
    let turned = scrambling();
    let mut all = bits_msb(SYNC, 20);
    all.extend(bits.iter().enumerate().map(|(k, b)| b ^ (k % 2 == 0 && turned[k / 2]) as u8));
    all.chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect()
}

/// A conventional radio's call: a frame with the call message, `rounds` of four voice frames, and two with the release.
pub(crate) fn synth(talk: &Talk, speed: Speed, rounds: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let sacch = |structure: u8, part: &[u8]| [&bits_msb(((structure << 6) | talk.ran) as u64, 8), part].concat();
    let release = Message { kind: Kind::Release, cipher: None, ..talk.message };
    // +3 +3 −3 −3 over and over, then the preamble the first frame has
    let mut symbols: Vec<f32> = [3.0, 3.0, -3.0, -3.0].repeat(8);
    symbols.extend(bits_msb(0x5775FD, 24).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])));
    symbols.extend(frame_symbols(0b10_00_00_0, &sacch(0, &[]), [Some(&talk.message); 2], g));
    let mut parts = talk.message.bits();
    parts.resize(72, 0);
    for k in 0..4 * rounds {
        symbols.extend(frame_symbols(0b10_10_11_0, &sacch(3 - (k % 4) as u8, &parts[18 * (k % 4)..][..18]), [None; 2], g));
    }
    for _ in 0..2 {
        symbols.extend(frame_symbols(0b10_00_00_0, &sacch(0, &[]), [Some(&release); 2], g));
    }
    symbols.extend([0.0; 4]);
    let pulse = shaped(PULSE_SPS as f64, 5.0, (1.0 + ROLLOFF) / 2.0, |f| root_raised_cosine(f, ROLLOFF) * averaging(f));
    modulate_at(speed.symbols_per_s, &symbols, &pulse, speed.unit_hz, air, g)
}

pub(crate) const DEMO: Talk =
    Talk { ran: 7, message: Message { kind: Kind::Call, emergency: false, call: 1, source: 1234, dest: 100, cipher: Some(0) } };

/// A group call at the slow speed, on air from 0.15 s until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let rounds = ((seconds - air.start_s - 0.4) / 0.32).max(0.0) as usize;
    synth(&DEMO, SLOW, rounds, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dmr::bytes_of;
    use crate::voice::{Summary, report};

    const FS: f64 = 240_000.0;

    #[test]
    fn tables_match_the_published_ones() {
        // SCRAMBLER of MMDVMHost's NXDNDefines.h: which bits of a frame are turned over, the sync included
        let mut bits = vec![0u8; 20];
        bits.extend(scrambling().iter().flat_map(|&t| [t as u8, 0]));
        assert_eq!(bytes_of(&bits), [
            0x00, 0x00, 0x00, 0x82, 0xA0, 0x88, 0x8A, 0x00, 0xA2, 0xA8, 0x82, 0x8A, 0x82, 0x02, 0x20, 0x08, 0x8A, 0x20, 0xAA, 0xA2, 0x82, 0x08,
            0x22, 0x8A, 0xAA, 0x08, 0x28, 0x88, 0x28, 0x28, 0x00, 0x0A, 0x02, 0x82, 0x20, 0x28, 0x82, 0x2A, 0xAA, 0x20, 0x22, 0x80, 0xA8, 0x8A,
            0x08, 0xA0, 0xAA, 0x02,
        ]);
        // the interleavers are permutations, and the first bits of a column are a row apart
        for (c, n) in [(&SACCH, SACCH_BITS), (&FACCH, FACCH_BITS)] {
            let mut to: Vec<usize> = (0..n).map(|i| c.place(i, n)).collect();
            assert_eq!(to[..3], [0, n / c.columns, 2 * n / c.columns]);
            to.sort();
            assert!(to.into_iter().eq(0..n));
        }
        // the parity over the LICH values that MMDVMHost lists as odd
        assert_eq!([0x80u8, 0xB0, 0x90, 0xA0].map(|v| parity(v >> 1)), [1, 1, 0, 0]);
    }

    #[test]
    fn channels_round_trip_and_check() {
        let mut g = Lcg(3);
        for (c, n) in [(&SACCH, SACCH_BITS), (&FACCH, FACCH_BITS)] {
            let data: Vec<u8> = (0..c.data).map(|_| g.bit()).collect();
            let sent = c.write(&data);
            assert_eq!(sent.len(), n);
            let mut soft: Vec<f32> = sent.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
            for i in (3..n).step_by(29) {
                soft[i] = -soft[i];
            }
            assert_eq!(c.read(&soft), Some((data, (3..n).step_by(29).count())));
            // random bits pass as often as a CRC of that length lets them
            let mut passes = || c.read(&(0..n).map(|_| g.next()).collect::<Vec<_>>()).is_some();
            let passed = (0..100_000).filter(|_| passes()).count();
            assert!(passed < 140_000 >> c.crc, "{passed}");
        }
        let m = Message { kind: Kind::Call, emergency: true, call: 4, source: 0x1234, dest: 0xFFFF, cipher: Some(2) };
        assert_eq!(Message::parse(&m.bits()), Some(m));
    }

    fn who(s: &Summary) -> (Option<&str>, Option<&str>, Option<bool>, Option<bool>) {
        let c = &s.calls[0];
        (c.from.as_deref(), c.to.as_deref(), c.group, c.encrypted)
    }

    #[test]
    fn both_speeds() {
        for (speed, frame_s) in [(SLOW, 0.08), (FAST, 0.04)] {
            for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.2, 700.0, 40.0), (0.2, -700.0, -40.0)] {
                let air = Air { seconds: 2.0, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
                let x = synth(&DEMO, speed, 4, &air, &mut Lcg(5));
                let s = report(&x, FS, 30e3 + tuned).expect("frames");
                assert_eq!((s.modes.as_slice(), s.frames, s.calls.len()), (["NXDN"].as_slice(), 19, 1), "{speed:?} {noise} {s:?}");
                assert_eq!((s.rans.as_slice(), who(&s)), ([7].as_slice(), (Some("1234"), Some("100"), Some(true), Some(false))));
                let c = &s.calls[0];
                assert!(c.ended && !c.emergency && (c.last_s - c.first_s - 19.0 * frame_s).abs() < 0.1, "{c:?}");
            }
        }
    }

    #[test]
    fn a_call_joined_halfway_and_upside_down() {
        let message = Message { kind: Kind::Call, emergency: true, call: 4, source: 21, dest: 4711, cipher: Some(3) };
        for (speed, rounds) in [(SLOW, 5), (FAST, 10)] {
            let air = Air { seconds: 2.2, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
            let x = synth(&Talk { ran: 63, message }, speed, rounds, &air, &mut Lcg(6));
            let x: Vec<Complex32> = x.iter().map(|v| v.conj()).collect();
            let s = report(&x[(0.5 * FS) as usize..], FS, -30e3).expect("frames");
            assert_eq!((s.calls.len(), s.rans.as_slice()), (1, [63].as_slice()), "{s:?}");
            assert_eq!(who(&s), (Some("21"), Some("4711"), Some(false), Some(true)));
            assert!(s.calls[0].ended && s.calls[0].emergency);
        }
    }

    #[test]
    fn two_calls_and_a_short_piece() {
        // the release is sent twice, and the second time is not a call
        let mut x = synth_capture(1.6, FS, 30e3, 0.05, 1);
        x.extend(synth_capture(1.6, FS, 30e3, 0.05, 2));
        let s = report(&x, FS, 30e3).expect("frames");
        assert_eq!((s.calls.len(), s.calls.iter().all(|c| c.ended)), (2, true), "{s:?}");
        // three voice frames, without a whole message: the mode and the RAN, but no names
        let s = report(&x[(0.40 * FS) as usize..(0.88 * FS) as usize], FS, 30e3).expect("frames");
        assert_eq!((s.modes.as_slice(), s.rans.as_slice(), s.calls.len()), (["NXDN"].as_slice(), [7].as_slice(), 1), "{s:?}");
    }

    #[test]
    fn the_symbol_levels() {
        crate::voice::check_levels("fsk4", 6_250.0, 2.0, |air, g| synth(&DEMO, SLOW, 4, air, g));
    }
}
