//! dPMR, the narrow digital voice of licence-free (dPMR446) and business radios: who talks to whom and the colour
//! code that keeps the users of a channel apart. Voice (AMBE+2) is not decoded, and neither are the slow data and the
//! messages the radios can send. The standard has no field that says whether voice is encrypted.
//!
//! Four-level FSK at 2400 symbols/s (±350 and ±1050 Hz) through a root raised cosine (α 0.2), in 6.25 kHz channels. A
//! transmission opens with a header: 24 symbols of sync (FS1, or its opposite FS4 before packet data), the message
//! block with both addresses and what follows, the colour code, and the message block again. Then come superframes of
//! four frames, 192 symbols each: a short sync (FS2, frames 1 and 3) or the colour code (2 and 4), a control channel
//! (CCH) with a half of an address, and voice. An end frame (FS3) closes it. Blocks have a Hamming(12,8) code and a
//! CRC of seven or eight bits, are interleaved, and whitened with a PN9 sequence.
//!
//! The CRCs are short, so frames 1 and 2, or 3 and 4, are read together: both control channels and the colour code
//! between them have to be right, or else a pair of the other kind, in step with this one, has to agree.
//!
//! From ETSI TS 102 658 2.6.1 (clauses 5 to 7 and 11, annex A for the addresses) and TS 102 490 1.9.1 (the simple radios'
//! addresses), checked with dsd-fme's dpmr.c and dsdcc's dpmr.cpp. The code is our own.

use rustfft::num_complex::Complex32;

use crate::dmr::symbol_of;
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, Sign, Steady, Track};
use crate::voice::{bits_msb, crc_bits, hard, modulate_at, nearest, number, root_raised_cosine, shaped};

pub const MODE: &str = "dPMR";
pub const SYMBOLS_PER_S: f64 = 2400.0;
/// FS1 opens a header, FS2 the first and third frame of a superframe, FS3 the end frame. FS4 is FS1 upside down.
const SYNCS: [(u64, usize); 3] = [(0x57FF_5F75_D577, 24), (0x5F_F77D, 12), (0x7D_DFF5, 12)];
const FRAME_SYMBOLS: usize = 192;
/// Two frames, from one FS2 to the next.
const PAIR_SYMBOLS: usize = 2 * FRAME_SYMBOLS;
const COLOUR_SYMBOLS: usize = 12;
const CCH_SYMBOLS: usize = 36;
const MESSAGE_SYMBOLS: usize = 60;
const END_SYMBOLS: usize = 18;
const HEADER_SYMBOLS: usize = 24 + 2 * MESSAGE_SYMBOLS + COLOUR_SYMBOLS;
/// As much of a pair as is read: its second control channel is the last.
const READ_SYMBOLS: usize = FRAME_SYMBOLS + COLOUR_SYMBOLS + CCH_SYMBOLS;
const SYNC_MATCH: f32 = 0.7;
const ROLLOFF: f64 = 0.2;
/// Pairs that a fade may take out of a transmission before it has to prove itself again.
const MOST_LOST: i64 = 12;

/// Radio numbers have three digits of ten and four that may also be an asterisk; the largest is 999****.
const LAST_NUMBER: u32 = 0xDF_6767;
/// All talkgroups, for each first digit and then for all of them.
const ALL_GROUPS: std::ops::RangeInclusive<u32> = 0xF8_339C..=0xF8_33A6;
const EVERYBODY: u32 = 0xFF_FDF0;

/// An address as a radio shows it, and whether it is a talkgroup when that can be told.
fn address(id: u32) -> (Option<String>, Option<bool>) {
    let (common, fixed) = (id >> 16, id & 0xFFFF);
    if ALL_GROUPS.contains(&id) || id == EVERYBODY || id == 0xFF_FFFF {
        (Some("ALL".into()), Some(true))
    } else if fixed == 0xFFFF && common > 0 {
        // radios out of the box have only a number of eight bits, for a radio and for a group alike
        (Some(common.to_string()), None)
    } else if (1..=LAST_NUMBER).contains(&id) {
        let last: String = [1331, 121, 11, 1].iter().map(|w| b"0123456789*"[(id / w % 11) as usize] as char).collect();
        let group = last.contains('*');
        (Some(format!("{:03}{last}", id / 14641)), Some(group))
    } else {
        // gateways and services of a trunked network
        (None, None)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Seconds into the stream.
    pub t: f64,
    pub until: f64,
    /// 0 to 63
    pub colour: Option<u8>,
    /// Somebody talks, or is about to: not data, and not signalling.
    pub voice: bool,
    /// The addresses as sent, 24 bits. A pair of voice frames has one of them.
    pub to: Option<u32>,
    pub from: Option<u32>,
    pub emergency: bool,
    pub end: bool,
    /// Its symbols in levels (±1, ±3), for the picture.
    pub levels: Vec<f32>,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let (to, group) = self.to.map_or((None, None), address);
        Sign {
            mode: MODE,
            first_s: self.t,
            last_s: self.until,
            call: self.voice,
            from: self.from.and_then(|id| address(id).0),
            to,
            group,
            emergency: self.emergency,
            end: self.end,
            ..Sign::default()
        }
    }
}

// ---------- coding ----------

/// Hamming(12,8): the eight bits and the remainder by x⁴+x+1.
fn hamming(data: u32) -> u32 {
    let mut r = data << 4;
    for i in (4..12).rev() {
        if (r >> i) & 1 == 1 {
            r ^= 0b1_0011 << (i - 4);
        }
    }
    (data << 4) | r
}

/// The PN9 sequence x⁹+x⁵+1 from all ones, which starts again in every block.
fn whitening(n: usize) -> Vec<bool> {
    let mut r = 0x1FFu16;
    (0..n)
        .map(|_| {
            let b = r & 1 == 1;
            r = (r >> 1) | ((((r >> 4) ^ r) & 1) << 8);
            b
        })
        .collect()
}

/// The twelve symbols of a colour code as signs, −3 being 1: a linear code with six choices, and an offset.
fn colour_word(code: u8) -> u32 {
    const CHOICES: [u32; 6] = [0x070, 0x091, 0x123, 0x236, 0x41C, 0x838];
    CHOICES.iter().enumerate().filter(|(i, _)| (code >> i) & 1 == 1).fold(0x135, |w, (_, c)| w ^ c)
}

/// The code from its symbols' values. All of them are outer ones: three units off zero.
fn read_colour(values: &[f32]) -> Option<u8> {
    let signs: Vec<f32> = values.iter().map(|v| -v).collect();
    let code = nearest(&signs, (0..64).map(colour_word)) as u8;
    let level = |k: usize| if (colour_word(code) >> (COLOUR_SYMBOLS - 1 - k)) & 1 == 1 { -3.0 } else { 3.0 };
    let off: f32 = values.iter().enumerate().map(|(k, v)| (v.clamp(-5.0, 5.0) - level(k)).powi(2)).sum();
    (off < 2.0 * COLOUR_SYMBOLS as f32).then_some(code)
}

/// A block of Hamming words sent once or more: the bits, and how many of those received were wrong.
fn read_block(copies: &[&[f32]]) -> (Vec<u8>, u32) {
    let n = copies[0].len();
    let words = n / 12;
    let white = whitening(n);
    // word k is a column of the interleaver, which is sent by rows
    let undone: Vec<Vec<f32>> = copies
        .iter()
        .map(|c| (0..n).map(|i| words * (i % 12) + i / 12).map(|at| if white[at] { -c[at] } else { c[at] }).collect())
        .collect();
    let mut bits = Vec::with_capacity(8 * words);
    let mut wrong = 0;
    for k in 0..words {
        let word = 12 * k..12 * k + 12;
        let sum: Vec<f32> = word.clone().map(|i| undone.iter().map(|c| c[i]).sum()).collect();
        let data = nearest(&sum, (0..256).map(hamming)) as u32;
        wrong += undone.iter().map(|c| (hard(&c[word.clone()]) as u32 ^ hamming(data)).count_ones()).sum::<u32>();
        bits.extend(bits_msb(data as u64, 8));
    }
    (bits, wrong)
}

/// What comes before the CRC at the end of the bits, when it is right. The remainder starts from zero, so a block of
/// zeros would pass too: it says nothing and is left out.
fn checked(mut bits: Vec<u8>, width: usize) -> Option<Vec<u8>> {
    let poly = if width == 7 { 0x09 } else { 0x07 };
    let data = bits.len() - width;
    let right = crc_bits(&bits[..data], width, poly, 0) == number(&bits[data..]) as u32;
    bits.truncate(data);
    (right && bits.contains(&1)).then_some(bits)
}

/// The control channel of a voice frame. Its last 18 bits are the users' data and are not looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Control {
    /// 0 to 3 in the superframe
    number: u8,
    /// Half of an address: the called one's in frames 0 and 1, the caller's in 2 and 3.
    half: u32,
    /// 0 voice, 1 voice with slow data, 5 voice with attached data, 2 to 4 data
    mode: u8,
    emergency: bool,
    /// Hardly a bit of it was wrong.
    clean: bool,
}

fn is_voice(mode: u8) -> bool {
    matches!(mode, 0 | 1 | 5)
}

impl Control {
    fn read(soft: &[f32]) -> Option<Control> {
        let (bits, wrong) = read_block(&[soft]);
        // one bit wrong in each word is what noise gives as well
        let b = checked(bits, 7).filter(|_| wrong <= 6)?;
        let (number, half, mode) = (number(&b[..2]) as u8, number(&b[2..14]) as u32, number(&b[14..17]) as u8);
        Some(Control { number, half, mode, emergency: b[21] == 1, clean: wrong <= 1 })
    }
}

// ---------- reading ----------

enum Heard {
    /// With whether its addresses can be relied on.
    Header(Frame, bool),
    /// Two voice or data frames.
    Pair(Pair),
    End,
}

struct Pair {
    frame: Frame,
    /// The superframe's first two, and not its last two.
    first: bool,
    /// Both control channels were right.
    sure: bool,
    /// And clean, so that the address in them can be relied on.
    clean: bool,
}

pub struct Decoder {
    track: Track,
    syncs: Vec<Vec<f32>>,
    /// How far each of the three syncs was looked for.
    from: [f64; 3],
    /// Pairs that have only one control channel right, and where they were.
    waiting: Vec<(f64, Pair)>,
    /// A transmission that proved itself: pairs follow this position in whole steps. Its colour code, and whether it
    /// is voice.
    known: Option<(f64, Option<u8>, bool)>,
    to: Steady<u32>,
    caller: Steady<u32>,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let filter = shaped(rate / SYMBOLS_PER_S, 5.0, (1.0 + ROLLOFF) / 2.0, |f| root_raised_cosine(f, ROLLOFF));
        let sync = |(word, n): (u64, usize)| bits_msb(word, 2 * n).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
        let track = Track::with_symbols(rate, SYMBOLS_PER_S, filter);
        Self {
            track,
            syncs: SYNCS.map(sync).to_vec(),
            from: [0.0; 3],
            waiting: Vec::new(),
            known: None,
            to: Steady::new(),
            caller: Steady::new(),
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        for piece in audio.chunks(4096) {
            self.track.push(piece);
            let to = self.track.back(READ_SYMBOLS as f64);
            let mut heard: Vec<(f64, Heard)> = Vec::new();
            for kind in 0..SYNCS.len() {
                while let Some((at, fit)) = self.track.hunt(self.from[kind], to, &self.syncs[kind], SYNC_MATCH) {
                    let found = match kind {
                        0 => self.read_header(at, &fit).map(|(f, clean)| (Heard::Header(f, clean), HEADER_SYMBOLS)),
                        1 => self.read_pair(at, &fit).map(|p| {
                            let symbols = if p.sure { PAIR_SYMBOLS } else { 4 };
                            (Heard::Pair(p), symbols)
                        }),
                        _ => self.read_end(at, &fit).then_some((Heard::End, COLOUR_SYMBOLS + 2 * END_SYMBOLS)),
                    };
                    self.from[kind] = at + match found {
                        Some((h, symbols)) => {
                            heard.push((at, h));
                            (symbols - 2) as f64
                        }
                        None => 0.5,
                    } * self.track.sps;
                }
                self.from[kind] = self.from[kind].max(to);
            }
            self.track.forget(to);
            heard.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (at, h) in heard {
                self.judge(at, h, &mut out);
            }
        }
        out
    }

    fn soft(&self, at: f64, symbols: std::ops::Range<usize>, fit: &Fit) -> Vec<f32> {
        self.track.soft_dibits(at + symbols.start as f64 * self.track.sps, symbols.len(), fit)
    }

    fn colour(&self, at: f64, first: usize, fit: &Fit) -> Option<u8> {
        let value = |k: usize| self.track.symbol(at + k as f64 * self.track.sps, fit);
        read_colour(&(first..first + COLOUR_SYMBOLS).map(value).collect::<Vec<_>>())
    }

    fn frame(&self, at: f64, symbols: usize) -> Frame {
        let until = self.track.seconds(at + symbols as f64 * self.track.sps);
        Frame { t: self.track.seconds(at), until, colour: None, voice: false, to: None, from: None, emergency: false, end: false, levels: Vec::new() }
    }

    fn read_header(&self, at: f64, fit: &Fit) -> Option<(Frame, bool)> {
        // upside down, or FS4 the right way up: only the CRC can tell
        let other = Fit { unit: -fit.unit, ..*fit };
        [fit, &other].into_iter().find_map(|fit| {
            let fit = self.track.refine(at, HEADER_SYMBOLS, fit);
            let (first, colour) = (24, 24 + MESSAGE_SYMBOLS);
            let second = colour + COLOUR_SYMBOLS;
            let one = self.soft(at, first..first + MESSAGE_SYMBOLS, &fit);
            let two = self.soft(at, second..second + MESSAGE_SYMBOLS, &fit);
            // one copy alone may have few bits wrong, because the Hamming words of noise have about one each
            let tries: [(&[&[f32]], u32); 3] = [(&[&one, &two], 40), (&[&one], 5), (&[&two], 5)];
            let (b, wrong) = tries.iter().find_map(|(copies, most)| {
                let (bits, wrong) = read_block(copies);
                checked(bits, 8).filter(|_| wrong <= *most).map(|b| (b, wrong))
            })?;
            let mut f = self.frame(at, HEADER_SYMBOLS);
            f.levels = self.track.levels(at, HEADER_SYMBOLS, &fit);
            f.colour = self.colour(at, colour, &fit);
            // type 0 opens a communication; the others are requests, answers and what a trunked network sends
            if number(&b[..4]) == 0 {
                f.voice = is_voice(number(&b[52..55]) as u8);
                (f.to, f.from) = (Some(number(&b[4..28]) as u32), Some(number(&b[28..52]) as u32));
                f.emergency = b[59] == 1;
            }
            Some((f, wrong <= 4))
        })
    }

    fn read_pair(&self, at: f64, fit: &Fit) -> Option<Pair> {
        let second = FRAME_SYMBOLS;
        // the cheapest check first
        self.colour(at, second, fit)?;
        let fit = self.track.refine(at, READ_SYMBOLS, fit);
        let colour = self.colour(at, second, &fit)?;
        let cch = |frame: usize| Control::read(&self.soft(at, frame + COLOUR_SYMBOLS..frame + COLOUR_SYMBOLS + CCH_SYMBOLS, &fit));
        let one = cch(0).filter(|c| c.number % 2 == 0);
        let two = cch(second).filter(|c| c.number % 2 == 1);
        let any = one.or(two)?;
        let mut f = self.frame(at, PAIR_SYMBOLS);
        // the first frame, and the second as far as it was read
        f.levels = self.track.levels(at, READ_SYMBOLS, &fit);
        f.colour = Some(colour);
        f.voice = is_voice(any.mode);
        f.emergency = any.emergency;
        let both = one.zip(two).filter(|(a, b)| a.number + 1 == b.number && a.mode == b.mode);
        if let Some((a, b)) = both {
            let id = (a.half << 12) | b.half;
            *if a.number == 0 { &mut f.to } else { &mut f.from } = Some(id);
        }
        Some(Pair { frame: f, first: any.number < 2, sure: both.is_some(), clean: both.is_some_and(|(a, b)| a.clean && b.clean) })
    }

    fn read_end(&self, at: f64, fit: &Fit) -> bool {
        let half = |k: usize| self.soft(at, COLOUR_SYMBOLS + k * END_SYMBOLS..COLOUR_SYMBOLS + (k + 1) * END_SYMBOLS, fit);
        let (bits, wrong) = read_block(&[&half(0), &half(1)]);
        // "normal end" is all zeros, and then only the few wrong bits speak for it
        wrong <= 10 && crc_bits(&bits[..17], 7, 0x09, 0) == number(&bits[17..]) as u32
    }

    fn judge(&mut self, at: f64, heard: Heard, out: &mut Vec<Frame>) {
        let follows = |p: f64| self.track.steps(p, at, PAIR_SYMBOLS, MOST_LOST).is_some();
        let known = self.known.filter(|k| follows(k.0));
        match heard {
            Heard::Header(mut f, clean) => {
                (self.to, self.caller) = (Steady::new(), Steady::new());
                f.to = f.to.and_then(|id| self.to.hear(id, clean));
                f.from = f.from.and_then(|id| self.caller.hear(id, clean));
                // so that the first pair is one step after it
                let before = at - (PAIR_SYMBOLS - HEADER_SYMBOLS) as f64 * self.track.sps;
                self.known = Some((before, f.colour, f.voice));
                out.push(f);
            }
            Heard::Pair(mut pair) => {
                let same = |c: Option<u8>| c.is_none() || c == pair.frame.colour;
                // the two kinds take turns. What repeats itself in other modes comes back as the same kind
                let agrees = |(p, w): &&(f64, Pair)| {
                    let turned = |n: i64| (n % 2 == 1) == (w.first != pair.first);
                    same(w.frame.colour) && self.track.steps(*p, at, PAIR_SYMBOLS, MOST_LOST).is_some_and(turned)
                };
                let other_kind = self.waiting.iter().any(|w| agrees(&w) && w.1.first != pair.first);
                if !(pair.sure || other_kind || known.is_some_and(|k| same(k.1))) {
                    let oldest = at - (MOST_LOST as usize * PAIR_SYMBOLS) as f64 * self.track.sps;
                    self.waiting.retain(|(p, _)| *p > oldest);
                    self.waiting.push((at, pair));
                    return;
                }
                out.extend(self.waiting.iter().filter(agrees).map(|(_, w)| w.frame.clone()));
                self.waiting.clear();
                self.known = Some((at, pair.frame.colour, pair.frame.voice));
                pair.frame.to = pair.frame.to.and_then(|id| self.to.hear(id, pair.clean));
                pair.frame.from = pair.frame.from.and_then(|id| self.caller.hear(id, pair.clean));
                out.push(pair.frame);
            }
            // it has nothing of its own to be known by, so only one in step with what came before counts
            Heard::End => {
                if let Some((_, _, voice)) = known {
                    let f = self.frame(at, COLOUR_SYMBOLS + 2 * END_SYMBOLS);
                    out.push(Frame { voice, end: true, ..f });
                    self.known = None;
                    (self.to, self.caller) = (Steady::new(), Steady::new());
                }
            }
        }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A synthetic call; the addresses are 24 bits as sent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Talk {
    pub colour: u8,
    pub to: u32,
    pub from: u32,
    pub mode: u8,
}

/// The number a radio shows as its address, the inverse of `address`.
pub(crate) fn dial(digits: &str) -> u32 {
    let weights = [1_464_100, 146_410, 14_641, 1331, 121, 11, 1];
    digits.bytes().zip(weights).map(|(d, w)| if d == b'*' { 10 } else { (d - b'0') as u32 } * w).sum()
}

fn write_block(data: &[u8], width: usize) -> Vec<u8> {
    let mut bits = data.to_vec();
    bits.extend(bits_msb(crc_bits(data, width, if width == 7 { 0x09 } else { 0x07 }, 0) as u64, width));
    let words = bits.len() / 8;
    let coded: Vec<u8> = bits.chunks(8).flat_map(|b| bits_msb(hamming(number(b) as u32) as u64, 12)).collect();
    let white = whitening(coded.len());
    let mut out = vec![0; coded.len()];
    for (i, b) in coded.iter().enumerate() {
        let at = words * (i % 12) + i / 12;
        out[at] = b ^ white[at] as u8;
    }
    out
}

/// A header, `superframes` of voice and an end frame.
pub(crate) fn synth(talk: &Talk, superframes: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let colour: Vec<u8> = bits_msb(colour_word(talk.colour) as u64, 12).into_iter().flat_map(|b| [b, 1]).collect();
    let common = [bits_msb(talk.mode as u64, 3), vec![0, 0, 0, 1, 0]].concat();
    let header = [bits_msb(0, 4), bits_msb(talk.to as u64, 24), bits_msb(talk.from as u64, 24), common.clone(), vec![0; 12]].concat();
    let message = write_block(&header, 8);
    // packet data has the opposite sync
    let sync = SYNCS[0].0 ^ if talk.mode == 4 { 0xAAAA_AAAA_AAAA } else { 0 };
    let mut bits = bits_msb(0x5F5F_5F5F_5F5F_5F5F, 64).repeat(2);
    bits.extend([bits_msb(sync, 48), message.clone(), colour.clone(), message].concat());
    for k in 0..4 * superframes {
        let half = [talk.to >> 12, talk.to & 0xFFF, talk.from >> 12, talk.from & 0xFFF][k % 4];
        bits.extend(if k % 2 == 0 { bits_msb(SYNCS[1].0, 24) } else { colour.clone() });
        let slow_data = (0..18).map(|_| g.bit()).collect();
        let control = [bits_msb(k as u64 % 4, 2), bits_msb(half as u64, 12), common.clone(), vec![0], slow_data].concat();
        bits.extend(write_block(&control, 7));
        bits.extend((0..2 * FRAME_SYMBOLS - 96).map(|_| g.bit()));
    }
    bits.extend(bits_msb(SYNCS[2].0, 24));
    bits.extend(write_block(&[0; 17], 7).repeat(2));
    bits.extend([0; 8]);
    let symbols: Vec<f32> = bits.chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
    let pulse = shaped(PULSE_SPS as f64, 5.0, (1.0 + ROLLOFF) / 2.0, |f| root_raised_cosine(f, ROLLOFF));
    modulate_at(SYMBOLS_PER_S, &symbols, &pulse, 350.0, air, g)
}

/// A call to a talkgroup, on air from 0.15 s until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let superframes = ((seconds - air.start_s - 0.3) / 0.32).max(0.0) as usize;
    synth(&Talk { colour: 50, to: dial("12300**"), from: dial("1230021"), mode: 0 }, superframes, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{Summary, report};

    const FS: f64 = 240_000.0;

    #[test]
    fn tables_match_the_published_ones() {
        // table 7.2 of TS 102 658: the parity of each data bit alone, the first bit first
        let parity = [7, 6, 5, 4, 3, 2, 1, 0].map(|i| hamming(1 << i) & 15);
        assert_eq!(parity, [0b1110, 0b0111, 0b1010, 0b0101, 0b1011, 0b1100, 0b0110, 0b0011]);
        // the channel codes of TS 102 658 as they are sent, a few of the 64
        let sent = |c: u8| bits_msb(colour_word(c) as u64, 12).iter().fold(0u32, |a, &b| (a << 2) | (b as u32) << 1 | 1);
        for (code, word) in [
            (0, 0x575F77), (1, 0x577577), (2, 0x57DD75), (3, 0x57F775), (4, 0x55577D), (8, 0x5F555F), (16, 0x775DD7), (27, 0x7FFFFD),
            (32, 0xD755F7), (45, 0xDD7DD5), (58, 0xFFDF7D), (63, 0xFDFD77),
        ] {
            assert_eq!(sent(code), word, "{code}");
        }
        // two codes never lie closer than this, in signs
        let apart = (0..64).flat_map(|a| (0..a).map(move |b| (colour_word(a) ^ colour_word(b)).count_ones())).min();
        assert!(apart >= Some(3), "{apart:?}");
        // FS4 is FS1 turned over
        assert_eq!(SYNCS[0].0 ^ 0xAAAA_AAAA_AAAA, 0xFD55_F5DF_7FDD);
        // a sequence of the full length, and the balance it must have
        let pn = whitening(1022);
        assert!(pn[..9].iter().all(|b| *b) && pn[..511] == pn[511..] && pn[..511].iter().filter(|b| **b).count() == 256);
    }

    #[test]
    fn addresses_as_the_standard_writes_them() {
        let examples = [("1234567", 0x1B91FD), ("468956*", 0x68BF08), ("012345*", 0x02C00A), ("0123460", 0x02C00B), ("999****", LAST_NUMBER)];
        for (digits, id) in examples {
            assert_eq!(dial(digits), id);
            assert_eq!(address(id), (Some(digits.into()), Some(digits.contains('*'))));
        }
        assert_eq!(address(0x21FFFF), (Some("33".into()), None));
        assert_eq!(address(0xFFFFFF), (Some("ALL".into()), Some(true)));
        assert_eq!(address(0xF833A6), (Some("ALL".into()), Some(true)));
        assert_eq!((address(0), address(0xFFFDC5)), ((None, None), (None, None)));
    }

    #[test]
    fn blocks_round_trip_and_check() {
        let mut g = Lcg(4);
        let data: Vec<u8> = (0..72).map(|_| g.bit()).collect();
        let sent = write_block(&data, 8);
        assert_eq!(sent.len(), 120);
        let mut soft: Vec<f32> = sent.iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
        // ten neighbours fall into ten words, and each word mends one
        soft[40..50].iter_mut().for_each(|v| *v = -*v);
        let (bits, wrong) = read_block(&[&soft]);
        assert_eq!((checked(bits, 8), wrong), (Some(data), 10));
        assert_eq!(checked(vec![0; 48], 7), None);
    }

    fn who(s: &Summary) -> (Option<&str>, Option<&str>, Option<bool>, bool) {
        let c = &s.calls[0];
        (c.from.as_deref(), c.to.as_deref(), c.group, c.ended)
    }

    #[test]
    fn a_whole_call() {
        for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.2, 700.0, 40.0), (0.2, -700.0, -40.0)] {
            let air = Air { seconds: 2.0, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
            let talk = Talk { colour: 50, to: dial("12300**"), from: dial("1230021"), mode: 0 };
            let s = report(&synth(&talk, 4, &air, &mut Lcg(5)), FS, 30e3 + tuned).expect("frames");
            // the header, eight pairs and the end
            assert_eq!((s.modes.as_slice(), s.frames, s.calls.len()), (["dPMR"].as_slice(), 10, 1), "{noise} {s:?}");
            assert_eq!((s.colours.as_slice(), who(&s)), ([50].as_slice(), (Some("1230021"), Some("12300**"), Some(true), true)));
            let c = &s.calls[0];
            assert!((c.last_s - c.first_s - 1.365).abs() < 0.02 && c.encrypted.is_none(), "{c:?}");
        }
    }

    #[test]
    fn a_call_joined_halfway_and_upside_down() {
        // a radio out of the box: number 33 calls everybody
        let talk = Talk { colour: 7, to: 0xFFFFFF, from: 0x21FFFF, mode: 1 };
        let air = Air { seconds: 2.4, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        let x: Vec<Complex32> = synth(&talk, 6, &air, &mut Lcg(6)).iter().map(|v| v.conj()).collect();
        for cut_s in [0.0, 0.7] {
            let s = report(&x[(cut_s * FS) as usize..], FS, -30e3).expect("frames");
            assert_eq!((s.calls.len(), s.colours.as_slice()), (1, [7].as_slice()), "{s:?}");
            assert_eq!(who(&s), (Some("33"), Some("ALL"), Some(true), true));
        }
    }

    #[test]
    fn data_is_not_a_call() {
        for mode in [2, 4] {
            let air = Air { seconds: 1.4, fs: FS, offset_hz: 30e3, noise: 0.05, drift_ppm: 0.0, start_s: 0.1 };
            let s = report(&synth(&Talk { colour: 20, to: 5, from: 6, mode }, 3, &air, &mut Lcg(7)), FS, 30e3).expect("frames");
            assert_eq!((s.modes.as_slice(), s.frames, s.calls.len()), (["dPMR"].as_slice(), 8, 0), "{mode} {s:?}");
        }
    }

    #[test]
    fn the_symbol_levels() {
        crate::voice::check_levels("fsk4", 6_250.0, 2.0, |air, g| synth(&Talk { colour: 50, to: dial("12300**"), from: dial("1230021"), mode: 0 }, 4, air, g));
    }
}
