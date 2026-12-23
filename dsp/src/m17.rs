//! M17, the radio amateurs' open digital voice: the call signs of a transmission, whether it is encrypted, and the text
//! or the position that goes with it. Voice (Codec 2) is not decoded, and packets, M17's text messages from one station
//! to another, are left alone.
//!
//! Four-level FSK at 4800 symbols/s (±800 and ±2400 Hz) through a root raised cosine (α 0.5). Every frame is 192
//! symbols (40 ms): 8 of sync and 184 of content, interleaved and with a fixed pattern over it. After a preamble comes
//! the link setup frame (LSF): both call signs in base 40, a type field, 14 bytes of other data and a CRC of 16 bits,
//! in the K=5 rate 1/2 convolutional code, punctured. Each voice frame has, in four Golay words, a sixth of the same
//! LSF and which sixth it is (the LICH), so someone who tunes in late has it all after 240 ms. A last frame is
//! marked, and 40 ms of an end pattern follow it.
//!
//! The 14 bytes of other data (META) have a part of a text, a position, or call signs from further away, and may be
//! others in every round of six frames. A text is read when it goes to everybody or to a reflector.
//!
//! The syncs of 8 symbols, all of them outer ones, fit chance signals often. So the LSF counts by its CRC, between the
//! preamble and the sync of the next frame, and a voice frame when the LSF is known or when others in step with it
//! count their sixths in order.
//!
//! From the M17 specification 3.0.0-draft (spec.m17project.org), with the type field and the texts of version 2 as
//! well, because radios still send them; checked with libm17's tests and dsd-fme's m17.c. The code is our own.

use rustfft::num_complex::Complex32;

use crate::aprs;
use crate::dmr::{bits_of, bytes_of, symbol_of};
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, SYMBOL_RATE, Sign, Track};
use crate::voice::{bits_msb, conv_encode, crc_bits, golay24, hard, modulate, name, number, root_raised_cosine, shaped, viterbi};

pub const MODE: &str = "M17";
const SETUP_SYNC: u64 = 0x55F7;
/// The setup sync upside down.
const STREAM_SYNC: u64 = 0xFF5D;
const PACKET_SYNC: u64 = 0x75FF;
const END_PATTERN: u64 = 0x555D;
const SYNC_SYMBOLS: usize = 8;
/// As much of the preamble as has to be there before the setup sync.
const LEAD_SYMBOLS: usize = 16;
const FRAME_SYMBOLS: usize = 192;
const CONTENT_BITS: usize = 368;
const LICH_BITS: usize = 96;
/// 1 + D³ + D⁴ and 1 + D + D² + D⁴
const CODE: [u32; 2] = [0b11001, 0b10111];
const MEMORY: u32 = 4;
/// Of the preamble with the setup sync, or of two rounds of the end pattern.
const LONG_MATCH: f32 = 0.7;
/// Of the 8 of a stream sync, which chance fits more easily.
const SHORT_MATCH: f32 = 0.8;
/// Of the sync a frame before or after it, before anything is decoded.
const NEIGHBOUR_MATCH: f32 = 0.6;
const ROLLOFF: f64 = 0.5;
/// Frames that a fade may take out of a transmission before it has to prove itself again.
const MOST_LOST: i64 = 50;
/// How many voice frames without the LSF have to count in order.
const ENOUGH: usize = 3;

const ALPHABET: &[u8; 40] = b" ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-/.";
/// 40⁹: the addresses from here on are not nine characters.
const CALLS_END: u64 = 0xEE6B_2800_0000;
const EVERYBODY: u64 = 0xFFFF_FFFF_FFFF;

/// What goes over a frame's content, so that it has no long runs of one symbol.
const RANDOM: [u8; 46] = [
    0xD6, 0xB5, 0xE2, 0x30, 0x82, 0xFF, 0x84, 0x62, 0xBA, 0x4E, 0x96, 0x90, 0xD8, 0x98, 0xDD, 0x5D, 0x0C, 0xC8, 0x52, 0x43, 0x91, 0x1D, 0xF8,
    0x6E, 0x68, 0x2F, 0x35, 0xDA, 0x14, 0xEA, 0xCD, 0x76, 0x19, 0x8D, 0xD5, 0x80, 0xD1, 0x33, 0x87, 0x13, 0x57, 0x18, 0x2D, 0x29, 0x78, 0xC3,
];

/// An address of 48 bits as text. The specification leaves those over nine characters to the applications; libm17
/// writes the ones just above as "#" and eight characters.
fn address(v: u64) -> Option<String> {
    let text = |mut v: u64| {
        let mut b = Vec::new();
        while v > 0 {
            b.push(ALPHABET[(v % 40) as usize]);
            v /= 40;
        }
        name(&b)
    };
    match v {
        EVERYBODY => Some("ALL".into()),
        v if v < CALLS_END => text(v),
        v if v < CALLS_END + 40u64.pow(8) => text(v - CALLS_END).map(|t| format!("#{t}")),
        _ => None,
    }
}

/// What the 14 bytes after the type say.
#[derive(Clone, Debug, PartialEq)]
enum Meta {
    /// Call signs, the start of a key, or nothing.
    Other,
    /// Which part of a text, of how many.
    Text { part: usize, of: usize, bytes: [u8; 13] },
    Place(f64, f64),
}

impl Meta {
    fn parse(kind: u64, encrypted: bool, b: &[u8]) -> Meta {
        let old = kind >> 12 == 0;
        // text, position in version 2, where the field is the key's length when there is one, and in version 3
        let (text, place) = if old { (kind >> 5 & 3 == 0, kind >> 5 & 3 == 1) } else { (kind >> 4 & 15 == 3, kind >> 4 & 15 == 1) };
        if encrypted {
            return Meta::Other;
        }
        if text {
            let (high, low) = ((b[0] >> 4) as usize, (b[0] & 15) as usize);
            // version 2 has a bit for each part, version 3 numbers
            let (of, part) = match (old, high) {
                (true, 1 | 3 | 7 | 15) if low.is_power_of_two() => (high.count_ones() as usize, low.trailing_zeros() as usize + 1),
                (false, _) => (high, low),
                _ => return Meta::Other,
            };
            return if (1..=of).contains(&part) { Meta::Text { part, of, bytes: b[1..14].try_into().unwrap() } } else { Meta::Other };
        }
        // the first bit of the second byte: latitude and longitude hold
        if place && b[1] & 0x80 != 0 {
            let part = |k: usize| (i32::from_be_bytes([b[k], b[k + 1], b[k + 2], 0]) >> 8) as f64 / 8_388_607.0;
            return Meta::Place(90.0 * part(3), 180.0 * part(6));
        }
        Meta::Other
    }
}

/// The link setup, as far as it is used.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub dest: Option<String>,
    pub source: String,
    pub voice: bool,
    pub encrypted: bool,
    /// Packets follow, and not a stream.
    packets: bool,
    meta: Meta,
}

impl Setup {
    fn parse(bits: &[u8]) -> Option<Setup> {
        if crc_bits(bits, 16, 0x5935, 0xFFFF) != 0 {
            return None;
        }
        let (dest, source, kind) = (number(&bits[..48]), number(&bits[48..96]), number(&bits[96..112]));
        let (voice, encrypted, packets) = match kind >> 12 {
            // before version 3: a stream and not a packet, what is in it, and the encryption's type
            0 => (kind & 0b101 == 0b101, kind & 1 == 1 && (kind >> 3) & 3 != 0, kind & 1 == 0),
            payload @ (1..=3 | 15) => (payload == 2 || payload == 3, (kind >> 9) & 7 != 0, payload == 15),
            _ => return None,
        };
        // only the called address may be everybody's or one of the special ones
        let source = address(source).filter(|_| source < CALLS_END)?;
        let meta = Meta::parse(kind, encrypted, &bytes_of(&bits[112..224]));
        (dest != 0).then(|| Setup { dest: address(dest), source, voice, encrypted, packets, meta })
    }

    /// Whether it goes to everybody who listens, and not to a station, as far as its name says.
    fn open(&self) -> bool {
        self.dest.as_deref().is_some_and(|d| d == "ALL" || ["M17-", "URF"].iter().any(|r| d.starts_with(r)))
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Seconds into the stream.
    pub t: f64,
    pub until: f64,
    /// None while a late listener has not heard all of it.
    pub setup: Option<Setup>,
    /// With the frame that completes it.
    pub text: Option<String>,
    pub end: bool,
    /// Its symbols in levels (±1, ±3), for the picture.
    pub levels: Vec<f32>,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let s = self.setup.as_ref();
        Sign {
            mode: MODE,
            first_s: self.t,
            last_s: self.until,
            call: s.is_none_or(|s| s.voice),
            from: s.map(|s| s.source.clone()),
            to: s.and_then(|s| s.dest.clone()),
            // another call sign may be a person's or a reflector's
            group: s.filter(|s| s.open()).map(|_| true),
            text: self.text.clone(),
            place: s.and_then(|s| if let Meta::Place(lat, lon) = s.meta { Some((lat, lon)) } else { None }),
            encrypted: s.map(|s| s.encrypted),
            end: self.end,
            ..Sign::default()
        }
    }
}

// ---------- coding ----------

/// Where bit i of a frame's content is sent. The same again brings it back.
fn place(i: usize) -> usize {
    (45 * i + 92 * i * i) % CONTENT_BITS
}

/// Which coded bits of the LSF are not sent: from each 61 the third of every four after the first.
fn left_out_of_setup(k: usize) -> bool {
    k % 61 % 4 == 2
}

/// And of a voice frame: every twelfth.
fn left_out_of_stream(k: usize) -> bool {
    k % 12 == 11
}

/// Soft bits with nothing in the places that were not sent, `coded` of them.
fn restore(sent: &[f32], coded: usize, left_out: fn(usize) -> bool) -> Vec<f32> {
    let mut next = sent.iter();
    (0..coded).map(|k| if left_out(k) { 0.0 } else { next.next().copied().unwrap_or(0.0) }).collect()
}

/// One sixth of the LSF: which, and its 40 bits.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Part {
    index: usize,
    bits: u64,
}

// ---------- reading ----------

#[derive(Clone, Debug)]
struct Stream {
    part: Part,
    /// Marked as the last one.
    last: bool,
}

pub struct Decoder {
    track: Track,
    /// The end of the preamble with the setup sync, and the end pattern twice.
    setup_sync: Vec<f32>,
    stream_sync: Vec<f32>,
    packet_sync: Vec<f32>,
    end_pattern: Vec<f32>,
    random: Vec<u8>,
    golay: Vec<u32>,
    /// How far the setup and the stream sync were looked for.
    from: [f64; 2],
    /// Voice frames that have not proved themselves, and where they were.
    waiting: Vec<(f64, Part)>,
    /// The last frame of a transmission that did, and its LSF when all of it was heard.
    known: Option<(f64, Part, Option<Setup>)>,
    /// The newest of each sixth.
    parts: [Option<(f64, u64)>; 6],
    /// The parts of a text that came, and the whole one once told.
    text: Vec<Option<[u8; 13]>>,
}

fn symbols(word: u64, n: usize) -> Vec<f32> {
    bits_msb(word, 2 * n).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect()
}

fn pulse(sps: f64) -> Vec<f32> {
    shaped(sps, 4.0, (1.0 + ROLLOFF) / 2.0, |f| root_raised_cosine(f, ROLLOFF))
}

enum Heard {
    Setup(Setup),
    Stream(Stream),
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        Self {
            track: Track::new(rate, pulse(rate / SYMBOL_RATE)),
            setup_sync: [vec![3.0, -3.0].repeat(LEAD_SYMBOLS / 2), symbols(SETUP_SYNC, SYNC_SYMBOLS)].concat(),
            stream_sync: symbols(STREAM_SYNC, SYNC_SYMBOLS),
            packet_sync: symbols(PACKET_SYNC, SYNC_SYMBOLS),
            end_pattern: symbols(END_PATTERN, SYNC_SYMBOLS).repeat(2),
            random: bits_of(&RANDOM),
            golay: (0..4096).map(golay24).collect(),
            from: [0.0; 2],
            waiting: Vec::new(),
            known: None,
            parts: [None; 6],
            text: Vec::new(),
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        for piece in audio.chunks(4096) {
            self.track.push(piece);
            let sps = self.track.sps;
            // a frame and the start of what follows it
            let to = self.track.back((FRAME_SYMBOLS + self.end_pattern.len()) as f64);
            let mut heard: Vec<(f64, Heard)> = Vec::new();
            // the frame starts at the sync, inside the pattern
            let skip = LEAD_SYMBOLS as f64 * sps;
            while let Some((at, fit)) = self.track.hunt(self.from[0], to - skip, &self.setup_sync, LONG_MATCH) {
                let setup = self.read_setup(at + skip, &fit);
                self.from[0] = at + if setup.is_some() { (FRAME_SYMBOLS - 2) as f64 } else { 0.5 } * sps;
                heard.extend(setup.map(|s| (at + skip, Heard::Setup(s))));
            }
            self.from[0] = self.from[0].max(to - skip);
            while let Some((at, fit)) = self.track.hunt(self.from[1], to, &self.stream_sync, SHORT_MATCH) {
                let stream = self.has_neighbour(at, &fit).then(|| self.read_stream(at, &fit)).flatten();
                self.from[1] = at + if stream.is_some() { 4.0 } else { 0.5 } * sps;
                heard.extend(stream.map(|s| (at, Heard::Stream(s))));
            }
            self.from[1] = self.from[1].max(to);
            heard.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (at, h) in heard {
                self.judge(at, h, &mut out);
            }
            // with the frame before the next one
            self.track.forget(to - (FRAME_SYMBOLS + LEAD_SYMBOLS) as f64 * sps);
        }
        out
    }

    /// A frame's content as soft bits, in the order they had before the interleaver.
    fn content(&self, at: f64, fit: &Fit) -> Vec<f32> {
        let sent = self.track.soft_dibits(at + SYNC_SYMBOLS as f64 * self.track.sps, FRAME_SYMBOLS - SYNC_SYMBOLS, fit);
        (0..CONTENT_BITS).map(place).map(|p| if self.random[p] == 1 { -sent[p] } else { sent[p] }).collect()
    }

    fn read_setup(&self, at: f64, fit: &Fit) -> Option<Setup> {
        let bits = self.content(at, &self.track.refine(at, FRAME_SYMBOLS, fit));
        let setup = Setup::parse(&viterbi(&restore(&bits, 488, left_out_of_setup), CODE, MEMORY)[..240])?;
        let next = if setup.packets { &self.packet_sync } else { &self.stream_sync };
        (self.frame_away(1.0, at, fit, next) >= NEIGHBOUR_MATCH).then_some(setup)
    }

    /// How well a sync fits so many frames from `at`, the same way up as `fit`.
    fn frame_away(&self, frames: f64, at: f64, fit: &Fit, sync: &[f32]) -> f32 {
        self.track.fit(at + frames * FRAME_SYMBOLS as f64 * self.track.sps, sync).score * fit.unit.signum()
    }

    /// Whether there is a sync a frame away, too, on either side: a voice frame is never alone, and most chance fits
    /// are. A setup's sync is the stream's upside down.
    fn has_neighbour(&self, at: f64, fit: &Fit) -> bool {
        let away = |frames: f64| self.frame_away(frames, at, fit, &self.stream_sync);
        away(-1.0).abs() >= NEIGHBOUR_MATCH || away(1.0) >= NEIGHBOUR_MATCH
    }

    fn read_stream(&self, at: f64, fit: &Fit) -> Option<Stream> {
        let bits = self.content(at, &self.track.refine(at, FRAME_SYMBOLS, fit));
        let mut lich = Vec::with_capacity(48);
        let mut wrong = 0;
        for w in bits[..LICH_BITS].chunks(24) {
            let w = hard(w) as u32;
            let (errors, data) = self.golay.iter().zip(0u64..).map(|(g, d)| ((g ^ w).count_ones(), d)).min().unwrap();
            wrong += errors;
            lich.extend(bits_msb(data, 12));
        }
        let index = number(&lich[40..43]) as usize;
        // each word can lose three bits; four of them at their limit are more likely noise
        if wrong > 6 || index > 5 {
            return None;
        }
        // what follows is the frame's number, whose first bit marks the last one, and the voice: only that bit is taken
        // (the code needs some more bits after it to be sure)
        let start = restore(&bits[LICH_BITS..], 80, left_out_of_stream);
        Some(Stream { part: Part { index, bits: number(&lich[..40]) }, last: viterbi(&start, CODE, MEMORY)[0] == 1 })
    }

    /// Whether the transmission is over after the frame at `at`: the end pattern follows, or nothing after a last frame.
    fn ends(&self, at: f64, last: bool) -> bool {
        let next = at + FRAME_SYMBOLS as f64 * self.track.sps;
        let pattern = |p: &[f32]| self.track.settle(next, p).1;
        // upside down the sync and the end pattern would be others, so the sign has to be the frame's own
        let sign = self.track.fit(at, &self.stream_sync).unit;
        let fits = |f: Fit, least: f32| f.score.abs() >= least && f.unit * sign > 0.0;
        fits(pattern(&self.end_pattern), LONG_MATCH) || (last && !fits(pattern(&self.stream_sync), SHORT_MATCH))
    }

    /// A frame's symbols in levels, while the track still has them (a setup's sync is the stream's upside down).
    fn levels(&self, at: f64) -> Vec<f32> {
        let fit = self.track.refine(at, FRAME_SYMBOLS, &self.track.fit(at, &self.stream_sync));
        self.track.levels(at, FRAME_SYMBOLS, &fit)
    }

    /// A setup's part of a text: all of it, when it was the last one missing.
    fn text(&mut self, setup: &Setup) -> Option<String> {
        let Meta::Text { part, of, bytes } = setup.meta else { return None };
        if self.text.len() != of {
            self.text = vec![None; of];
        }
        self.text[part - 1] = Some(bytes);
        let all: Vec<u8> = self.text.iter().copied().collect::<Option<Vec<_>>>()?.concat();
        // zeroes or spaces fill the last one up
        Some(aprs::text(&all)).filter(|t| !t.is_empty() && setup.open())
    }

    fn judge(&mut self, at: f64, heard: Heard, out: &mut Vec<Frame>) {
        // the setup came whole, on its own or in the last six frames
        let whole = match &heard {
            Heard::Setup(s) => {
                self.text.clear();
                Some(s.clone())
            }
            Heard::Stream(s) => {
                self.parts[s.part.index] = Some((at, s.part.bits));
                self.assembled(at, s.part.index)
            }
        };
        let text = whole.as_ref().and_then(|s| self.text(s));
        let sps = self.track.sps;
        // frames that waited for this one have left the track, and go without their levels
        let frame = |p: f64, setup: Option<Setup>, end: bool, levels: Vec<f32>| {
            Frame { t: p / self.track.rate, until: (p + FRAME_SYMBOLS as f64 * sps) / self.track.rate, setup, text: None, end, levels }
        };
        let (part, last) = match heard {
            Heard::Setup(s) => {
                self.waiting.clear();
                self.parts = [None; 6];
                // the first voice frame counts from zero, as if a sixth part had gone before it
                self.known = Some((at, Part { index: 5, bits: 0 }, Some(s.clone())));
                out.push(Frame { text, ..frame(at, Some(s), false, self.levels(at)) });
                return;
            }
            Heard::Stream(s) => (s.part, s.last),
        };
        // frames in step, whose count went on by as many as lie between them
        let follows = |p: f64, index: usize| {
            self.track.steps(p, at, FRAME_SYMBOLS, MOST_LOST).is_some_and(|n| (index as i64 + n) % 6 == part.index as i64)
        };
        let known = self.known.as_ref().filter(|k| follows(k.0, k.1.index));
        let before = self.waiting.iter().filter(|(p, w)| follows(*p, w.index));
        let before: Vec<(f64, usize)> = before.map(|(p, w)| (*p, w.index)).collect();
        // different ones: what repeats itself in other modes comes back as the same
        let different = (0..6).filter(|k| *k == part.index || before.iter().any(|b| b.1 == *k)).count();
        // the newest, whose other data may have changed
        let setup = whole.or_else(|| known.and_then(|k| k.2.clone()));
        if known.is_none() && setup.is_none() && different < ENOUGH {
            let oldest = at - (MOST_LOST as usize * FRAME_SYMBOLS) as f64 * sps;
            self.waiting.retain(|(p, _)| *p > oldest);
            self.waiting.push((at, part));
            return;
        }
        self.waiting.clear();
        out.extend(before.into_iter().map(|(p, _)| frame(p, None, false, Vec::new())));
        let end = self.ends(at, last);
        out.push(Frame { text, ..frame(at, setup.clone(), end, self.levels(at)) });
        self.known = (!end).then_some((at, part, setup));
        if end {
            self.parts = [None; 6];
            self.text.clear();
        }
    }

    /// The LSF from its six parts, when they came in step with the one at `at` and their CRC is right.
    fn assembled(&self, at: f64, index: usize) -> Option<Setup> {
        let mut bits = Vec::with_capacity(240);
        for (k, p) in self.parts.iter().enumerate() {
            let (p, part) = (*p)?;
            let steps = if k == index { 0 } else { self.track.steps(p, at, FRAME_SYMBOLS, MOST_LOST)? };
            if (k as i64 + steps) % 6 != index as i64 {
                return None;
            }
            bits.extend(bits_msb(part, 40));
        }
        Setup::parse(&bits)
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A synthetic call.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Talk {
    pub dest: &'static str,
    pub source: &'static str,
    pub kind: u16,
    /// The other data, round after round of six frames, and what it adds to the type.
    pub meta: &'static [(u16, [u8; 14])],
}

fn encode_address(text: &str) -> u64 {
    if text == "ALL" {
        return EVERYBODY;
    }
    text.bytes().rev().fold(0, |v, c| 40 * v + ALPHABET.iter().position(|a| *a == c).unwrap() as u64)
}

fn frame_symbols(sync: u64, content: &[u8]) -> Vec<f32> {
    assert_eq!(content.len(), CONTENT_BITS);
    let random = bits_of(&RANDOM);
    let mut sent = vec![0u8; CONTENT_BITS];
    for (i, b) in content.iter().enumerate() {
        sent[place(i)] = b ^ random[place(i)];
    }
    let mut out = symbols(sync, SYNC_SYMBOLS);
    out.extend(sent.chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])));
    out
}

fn protect(data: &[u8], left_out: fn(usize) -> bool) -> Vec<u8> {
    let mut bits = data.to_vec();
    bits.extend([0; MEMORY as usize]);
    conv_encode(&bits, CODE).into_iter().enumerate().filter(|(k, _)| !left_out(*k)).map(|(_, b)| b).collect()
}

fn setup_bits(talk: &Talk, round: usize) -> Vec<u8> {
    let (more, meta) = talk.meta.get(round % talk.meta.len().max(1)).copied().unwrap_or_default();
    let mut bits = [talk.dest, talk.source].map(|a| bits_msb(encode_address(a), 48)).concat();
    bits.extend(bits_msb((talk.kind | more) as u64, 16));
    bits.extend(bits_of(&meta));
    let crc = crc_bits(&bits, 16, 0x5935, 0xFFFF);
    bits.extend(bits_msb(crc as u64, 16));
    bits
}

/// The preamble, the link setup, `frames` of voice and the end pattern.
pub(crate) fn synth(talk: &Talk, frames: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let setup = setup_bits(talk, 0);
    let mut all: Vec<f32> = [3.0, -3.0].repeat(FRAME_SYMBOLS / 2);
    all.extend(frame_symbols(SETUP_SYNC, &protect(&setup, left_out_of_setup)));
    for k in 0..frames {
        let part = [&setup_bits(talk, k / 6)[40 * (k % 6)..][..40], &bits_msb((k as u64 % 6) << 5, 8)].concat();
        let mut content: Vec<u8> = part.chunks(12).flat_map(|w| bits_msb(golay24(number(w) as u32) as u64, 24)).collect();
        let mut data = bits_msb(k as u64 | if k + 1 == frames { 0x8000 } else { 0 }, 16);
        data.extend((0..128).map(|_| g.bit()));
        content.extend(protect(&data, left_out_of_stream));
        all.extend(frame_symbols(STREAM_SYNC, &content));
    }
    all.extend(symbols(END_PATTERN, SYNC_SYMBOLS).repeat(FRAME_SYMBOLS / SYNC_SYMBOLS));
    all.extend([0.0; 4]);
    modulate(&all, &pulse(PULSE_SPS as f64), 800.0, air, g)
}

/// Voice in the clear, as version 3 writes it, with a text in one part and a position in the demo's city.
pub(crate) const DEMO: Talk = Talk {
    dest: "ALL",
    source: "N0CALL",
    kind: 0x2000,
    meta: &[(0x30, *b"\x11SDRetriever  "), (0x10, [0x02, 0x80, 0, 0x4A, 0x48, 0x5C, 0x0E, 0xF0, 0xC1, 0, 0, 0, 0, 0])],
};

/// A call to everybody, on air from 0.15 s until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let frames = ((seconds - air.start_s - 0.2) / 0.04).max(1.0) as usize;
    synth(&DEMO, frames, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{Summary, report};

    const FS: f64 = 240_000.0;

    #[test]
    fn vectors_of_the_specification() {
        // the CRC's, and those of libm17's tests for the Golay code and the addresses
        let crc = |b: &[u8]| crc_bits(&bits_of(b), 16, 0x5935, 0xFFFF);
        let every: Vec<u8> = (0..=255).collect();
        assert_eq!([crc(b""), crc(b"A"), crc(b"123456789"), crc(&every)], [0xFFFF, 0x206E, 0x772B, 0x1C31]);
        assert_eq!(golay24(0xD78), 0xD7880F);
        assert_eq!((encode_address("AB1CD"), encode_address("N0CALL")), (0x9FDD51, 0x4B13D106));
        assert_eq!(address(0x9FDD51), Some("AB1CD".into()));
        assert_eq!(address(0xEE6B_8D41_B093), Some("#SP5WWP".into()));
        assert_eq!((address(0), address(EVERYBODY), address(EVERYBODY - 1)), (None, Some("ALL".into()), None));
        assert_eq!(address(CALLS_END - 1), Some(".........".into()));
        // the interleaver
        assert_eq!([0, 1, 2, 3, 4, 9, 100].map(place), [0, 137, 90, 227, 180, 129, 84]);
        assert!((0..CONTENT_BITS).all(|i| place(place(i)) == i));
        // as many bits stay as fit into a frame
        assert_eq!((0..488).filter(|k| !left_out_of_setup(*k)).count(), CONTENT_BITS);
        assert_eq!((0..296).filter(|k| !left_out_of_stream(*k)).count(), CONTENT_BITS - LICH_BITS);
        // the pattern that goes over a frame is close to balanced
        let ones = bits_of(&RANDOM).iter().filter(|b| **b == 1).count();
        assert!((160..208).contains(&ones), "{ones}");
    }

    #[test]
    fn type_fields_of_both_versions() {
        let read = |kind: u16| {
            let s = Setup::parse(&setup_bits(&Talk { kind, meta: &[], ..DEMO }, 0)).unwrap();
            (s.voice, s.encrypted)
        };
        // version 3: voice, voice with data, voice under AES, data, a packet
        let (clear, secret, no_voice) = ((true, false), (true, true), (false, false));
        assert_eq!([0x2000, 0x3000, 0x2800, 0x1000, 0xF000].map(read), [clear, clear, secret, no_voice, no_voice]);
        // version 2: voice on channel 2, voice under a scrambler, data, a packet
        assert_eq!([0x0105, 0x000D, 0x0003, 0x0002].map(read), [clear, secret, no_voice, no_voice]);
        // a caller has to be a call sign, and the type one that is defined
        assert_eq!(Setup::parse(&setup_bits(&Talk { source: "ALL", ..DEMO }, 0)), None);
        assert_eq!(Setup::parse(&setup_bits(&Talk { kind: 0x7000, ..DEMO }, 0)), None);
    }

    fn who(s: &Summary) -> (Option<&str>, Option<&str>, Option<bool>, Option<bool>, bool) {
        let c = &s.calls[0];
        (c.from.as_deref(), c.to.as_deref(), c.group, c.encrypted, c.ended)
    }

    #[test]
    fn a_whole_call() {
        for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.2, 1000.0, 40.0), (0.2, -1000.0, -40.0)] {
            let air = Air { seconds: 1.8, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
            let s = report(&synth(&DEMO, 25, &air, &mut Lcg(5)), FS, 30e3 + tuned).expect("frames");
            assert_eq!((s.modes.as_slice(), s.frames, s.calls.len()), (["M17"].as_slice(), 26, 1), "{noise} {s:?}");
            assert_eq!(who(&s), (Some("N0CALL"), Some("ALL"), Some(true), Some(false), true));
            let c = &s.calls[0];
            assert_eq!(c.text.as_deref(), Some("SDRetriever"));
            assert!((c.lat.unwrap() - 52.23).abs() < 1e-4 && (c.lon.unwrap() - 21.01).abs() < 1e-4, "{c:?}");
            assert!((c.last_s - c.first_s - 1.04).abs() < 0.02, "{c:?}");
        }
    }

    #[test]
    fn a_call_joined_halfway_and_upside_down() {
        const META: &[(u16, [u8; 14])] = &[(0, *b"\x11not for you..")];
        let talk = Talk { dest: "Q0TEST C", source: "N0CALL/P", kind: 0x000D, meta: META };
        let air = Air { seconds: 1.8, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        let x: Vec<Complex32> = synth(&talk, 38, &air, &mut Lcg(6)).iter().map(|v| v.conj()).collect();
        let s = report(&x[(0.55 * FS) as usize..], FS, -30e3).expect("frames");
        assert_eq!(s.calls.len(), 1, "{s:?}");
        assert_eq!(who(&s), (Some("N0CALL/P"), Some("Q0TEST C"), None, Some(true), true));
        assert_eq!((&s.calls[0].text, s.calls[0].lat), (&None, None));
        // three voice frames are enough for the mode, but not for the names
        let s = report(&x[(0.60 * FS) as usize..(0.86 * FS) as usize], FS, -30e3).expect("frames");
        assert_eq!((s.modes.as_slice(), s.calls.len(), who(&s).0), (["M17"].as_slice(), 1, None), "{s:?}");
    }

    #[test]
    fn texts_and_positions_of_both_versions() {
        let meta = |kind: u16, b: &[u8; 14]| Meta::parse(kind as u64, false, b);
        let text = |part: usize, of: usize| Meta::Text { part, of, bytes: *b"thirteen char" };
        // the third part of three: a bit each in version 2, numbers in version 3
        assert_eq!(meta(0x0005, b"\x74thirteen char"), text(3, 3));
        assert_eq!(meta(0x2030, b"\x33thirteen char"), text(3, 3));
        // no part, one that is not there, one of none
        for b in [b"\x00thirteen char", b"\x34thirteen char"] {
            assert_eq!((meta(0x0005, b), meta(0x2030, b)), (Meta::Other, Meta::Other), "{b:?}");
        }
        let mut place = [0x02, 0x80, 0, 0xF1, 0x11, 0x11, 0x0E, 0x38, 0xE4, 0, 0, 0, 0, 0];
        for kind in [0x0025, 0x2010] {
            let Meta::Place(lat, lon) = meta(kind, &place) else { panic!("{kind:04X}") };
            assert!((lat + 10.5).abs() < 1e-4 && (lon - 20.0).abs() < 1e-4, "{lat} {lon}");
        }
        // zeroes that don't count, and what may be a key's start
        assert_eq!(Meta::parse(0x2A10, true, &place), Meta::Other);
        place[1] = 0;
        assert_eq!(meta(0x2010, &place), Meta::Other);
    }

    /// A text in two parts, to a reflector, from halfway through; and the same to a station.
    #[test]
    fn a_text_in_parts() {
        const META: &[(u16, [u8; 14])] = &[(0x30, *b"\x21Hello from th"), (0x30, *b"\x22e tests\0\0\0\0\0\0")];
        let air = Air { seconds: 1.8, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        for (dest, want) in [("M17-TST C", Some("Hello from the tests")), ("Q0TEST", None)] {
            let x = synth(&Talk { dest, meta: META, ..DEMO }, 38, &air, &mut Lcg(6));
            let s = report(&x[(0.4 * FS) as usize..], FS, 30e3).expect("frames");
            assert_eq!((s.calls.len(), s.calls[0].to.as_deref(), s.calls[0].text.as_deref()), (1, Some(dest), want), "{s:?}");
        }
    }

    #[test]
    fn two_calls_one_after_another() {
        let mut x = synth_capture(1.0, FS, 30e3, 0.05, 1);
        x.extend(synth_capture(1.0, FS, 30e3, 0.05, 2));
        let s = report(&x, FS, 30e3).expect("frames");
        assert_eq!((s.calls.len(), s.calls.iter().all(|c| c.ended)), (2, true), "{s:?}");
    }

    #[test]
    fn the_symbol_levels() {
        crate::voice::check_levels("fsk4", 12_500.0, 1.8, |air, g| synth(&DEMO, 35, air, g));
    }
}
