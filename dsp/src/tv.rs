//! Watching a programme of a digital TV multiplex: the PES packets of its streams, and of those the access units of its
//! video and the frames of its sound, with the codec strings that a browser's decoders ask for. What browsers do not
//! decode is decoded here: MPEG-2 and AVS video (`mpeg2`, `avs`), AC-3 and E-AC-3 sound (`eac3`).

use std::collections::VecDeque;

use serde::Serialize;

use crate::mpeg2::Bits;
use crate::mpeg_ts::PACKET;

/// One PES packet: its presentation time in 90 kHz ticks, if it has one, and what it carries.
pub struct PesPacket {
    pub pts: Option<u64>,
    pub data: Vec<u8>,
}

/// Joins the TS packets of one elementary stream into PES packets. A packet lost on the way drops the PES packet it
/// belonged to: a decoder takes a whole access unit or none.
#[derive(Default)]
pub struct Pes {
    buf: Vec<u8>,
    cc: Option<u8>,
    open: bool,
}

impl Pes {
    /// One TS packet of the stream; the PES packets it completed.
    pub fn push(&mut self, p: &[u8], out: &mut Vec<PesPacket>) {
        if p.len() < PACKET || p[0] != 0x47 || p[1] & 0x80 != 0 {
            self.open = false;
            return;
        }
        let start = p[1] & 0x40 != 0;
        let (afc, cc) = (p[3] >> 4 & 3, p[3] & 15);
        if afc & 1 == 0 || p[3] & 0xC0 != 0 {
            return;
        }
        if self.cc == Some(cc) {
            return; // a repeated packet
        }
        if self.cc.is_some_and(|c| (c + 1) & 15 != cc) {
            self.open = false;
        }
        self.cc = Some(cc);
        let at = if afc & 2 != 0 { 5 + p[4] as usize } else { 4 };
        let Some(pay) = p.get(at..PACKET) else { return };
        if start {
            if self.open {
                out.extend(parse(&self.buf));
            }
            self.buf.clear();
            self.open = true;
        }
        if !self.open {
            return;
        }
        self.buf.extend_from_slice(pay);
        // a PES packet that says how long it is ends there; video's usually say 0 and end where the next begins
        if self.buf.len() >= 6 {
            let len = u16::from_be_bytes([self.buf[4], self.buf[5]]) as usize;
            if len != 0 && self.buf.len() >= 6 + len {
                out.extend(parse(&self.buf[..6 + len]));
                self.buf.clear();
                self.open = false;
            }
        }
    }
}

/// A whole PES packet's time stamp and contents.
fn parse(b: &[u8]) -> Option<PesPacket> {
    if b.len() < 9 || b[..3] != [0, 0, 1] {
        return None;
    }
    let pts = (b[7] & 0x80 != 0 && b.len() >= 14).then(|| {
        (b[9] as u64 >> 1 & 7) << 30 | (b[10] as u64) << 22 | (b[11] as u64 >> 1) << 15 | (b[12] as u64) << 7 | b[13] as u64 >> 1
    });
    Some(PesPacket { pts, data: b.get(9 + b[8] as usize..)?.to_vec() })
}

/// The NAL units of an Annex B byte stream, without their start codes.
pub fn nal_units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|&s| s - 3).chain([b.len()]).collect();
    starts.into_iter().zip(ends).map(move |(s, e)| {
        // a four-byte start code leaves a zero behind the unit before it
        let mut e = e;
        while e > s && b[e - 1] == 0 {
            e -= 1;
        }
        &b[s..e]
    })
}

/// A NAL unit's contents without the bytes that keep start codes out of it.
fn unescaped(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &v in nal {
        if zeros >= 2 && v == 3 {
            zeros = 0;
            continue;
        }
        zeros = if v == 0 { zeros + 1 } else { 0 };
        out.push(v);
    }
    out
}

/// The HEVC NAL unit type (H.265 clause 7.4.2.2).
fn hevc_type(nal: &[u8]) -> Option<u8> {
    nal.first().map(|h| h >> 1 & 0x3F)
}

/// An HEVC access unit with an IRAP picture (NAL unit types 16 to 23), where decoding may begin.
pub fn hevc_key(au: &[u8]) -> bool {
    nal_units(au).any(|n| hevc_type(n).is_some_and(|t| (16..=23).contains(&t)))
}

/// The codec string of an HEVC stream (ISO/IEC 14496-15 annex E) from its sequence parameter set, as WebCodecs takes
/// it: "hev1", the profile, its compatibility flags, the tier and level, the constraint flags.
pub fn hevc_codec(au: &[u8]) -> Option<String> {
    let sps = nal_units(au).find(|n| hevc_type(n) == Some(33))?;
    let r = unescaped(sps.get(2..)?);
    // after the VPS id, the sub-layers and the nesting flag (one byte): the general profile, tier and level
    let ptl = r.get(1..13)?;
    let space = ["", "A", "B", "C"][(ptl[0] >> 6) as usize];
    let tier = if ptl[0] & 0x20 != 0 { "H" } else { "L" };
    let compat = u32::from_be_bytes([ptl[1], ptl[2], ptl[3], ptl[4]]).reverse_bits();
    let mut cons: Vec<u8> = ptl[5..11].to_vec();
    while cons.last() == Some(&0) {
        cons.pop();
    }
    let mut s = format!("hev1.{space}{}.{compat:X}.{tier}{}", ptl[0] & 0x1F, ptl[11]);
    for c in cons {
        s.push_str(&format!(".{c:X}"));
    }
    Some(s)
}

/// The H.264 NAL unit type (H.264 clause 7.4.1).
fn h264_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |h| h & 0x1F)
}

/// An H.264 access unit where decoding may begin: an IDR picture, or as most stations send, an I picture that says so
/// in a recovery point message (annex D).
pub fn h264_key(au: &[u8]) -> bool {
    nal_units(au).any(|n| match h264_type(n) {
        5 => true,
        6 => {
            // messages one after another, each with its type and size, 255 and what is over it
            let n = unescaped(&n[1..]);
            let mut b = Bits::new(&n);
            let number = |b: &mut Bits| {
                let mut v = 0;
                loop {
                    let x = b.take(8) as usize;
                    v += x;
                    if x < 255 {
                        return v;
                    }
                }
            };
            while b.at + 16 < 8 * n.len() {
                let (kind, size) = (number(&mut b), number(&mut b));
                if kind == 6 {
                    return true;
                }
                b.skip(8 * size);
            }
            false
        }
        _ => false,
    })
}

/// The codec string of an H.264 stream from its sequence parameter set (RFC 6381), and whether its pictures may be
/// interlaced.
pub fn h264_codec(au: &[u8]) -> Option<(String, bool)> {
    let sps = unescaped(nal_units(au).find(|n| h264_type(n) == 7)?);
    let head = sps.get(1..4)?;
    let mut b = Bits::new(&sps[4..]);
    let ue = |b: &mut Bits| {
        let n = b.look().leading_zeros().min(31) as usize;
        b.skip(n);
        b.take(n + 1).wrapping_sub(1)
    };
    ue(&mut b);
    if matches!(head[0], 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        let chroma = ue(&mut b);
        b.skip((chroma == 3) as usize);
        (ue(&mut b), ue(&mut b));
        b.skip(1);
        if b.flag() {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                let (mut last, mut next) = (8, 8);
                for _ in 0..if b.flag() { [16, 64][(i > 5) as usize] } else { 0 } {
                    if next != 0 {
                        let v = ue(&mut b) as i32;
                        next = (last + if v & 1 == 1 { (v + 1) / 2 } else { -(v / 2) } + 256) % 256;
                    }
                    last = if next == 0 { last } else { next };
                }
            }
        }
    }
    ue(&mut b);
    match ue(&mut b) {
        0 => _ = ue(&mut b),
        1 => {
            b.skip(1);
            (ue(&mut b), ue(&mut b));
            for _ in 0..ue(&mut b).min(255) {
                ue(&mut b);
            }
        }
        _ => {}
    }
    ue(&mut b);
    b.skip(1);
    (ue(&mut b), ue(&mut b));
    (!b.over()).then(|| (format!("avc1.{:02X}{:02X}{:02X}", head[0], head[1], head[2]), !b.flag()))
}

/// An access unit of the watched programme's video, as a decoder takes it.
pub struct Unit {
    /// Presentation time, µs, unwrapped from the 33-bit clock.
    pub pts_us: Option<i64>,
    /// Decoding may begin here.
    pub key: bool,
    pub data: Vec<u8>,
}

/// The 33-bit presentation clock of 90 kHz in µs, unwrapped: it wraps every 26.5 hours.
#[derive(Default)]
struct Clock {
    last: Option<u64>,
    wraps: i64,
}

impl Clock {
    fn us(&mut self, t: u64) -> i64 {
        if self.last.is_some_and(|l| l > t + (1 << 32)) {
            self.wraps += 1;
        }
        self.last = Some(t);
        ((t as i64 + (self.wraps << 33)) * 100) / 9
    }
}

/// A presentation time in µs, counted on past the 26 hours after which it starts again: the one nearest to `now`.
pub(crate) fn us_near(t: u64, now: Option<i64>) -> i64 {
    let round = (1i64 << 33) * 100 / 9;
    let us = t as i64 * 100 / 9;
    us + now.map_or(0, |now| (now - us + round / 2).div_euclid(round) * round)
}

/// The PES packets of `pid` among TS packets of the multiplex.
pub(crate) fn pes_of(pes: &mut Pes, pid: u16, packets: &[u8]) -> Vec<PesPacket> {
    let mut out = Vec::new();
    for p in packets.chunks_exact(PACKET) {
        if (p[1] as u16 & 0x1F) << 8 | p[2] as u16 == pid {
            pes.push(p, &mut out);
        }
    }
    out
}

/// The video of one programme, from the packets of its PID to access units.
pub struct Video {
    pub pid: u16,
    /// The stream type's name ("HEVC").
    pub kind: &'static str,
    pes: Pes,
    /// The codec string, once a sequence parameter set came by; "mpeg2" and "avs" for those decoded here.
    pub codec: Option<String>,
    /// H.264 whose pictures may be interlaced: they need to be deinterlaced after the browser's decoder.
    pub interlaced: bool,
    clock: Clock,
}

impl Video {
    pub fn new(pid: u16, kind: &'static str) -> Video {
        let codec = match kind {
            "MPEG-2" => Some("mpeg2".to_string()),
            "AVS" => Some("avs".to_string()),
            _ => None,
        };
        Video { pid, kind, pes: Pes::default(), codec, interlaced: false, clock: Clock::default() }
    }

    /// TS packets of the multiplex, one after another: the access units of this PID they completed.
    pub fn push(&mut self, packets: &[u8]) -> Vec<Unit> {
        pes_of(&mut self.pes, self.pid, packets)
            .into_iter()
            .map(|p| {
                match self.kind {
                    "HEVC" if self.codec.is_none() => self.codec = hevc_codec(&p.data),
                    "H.264" if self.codec.is_none() => {
                        (self.codec, self.interlaced) = h264_codec(&p.data).map_or((None, false), |(c, i)| (Some(c), i));
                    }
                    _ => {}
                }
                let begins = |code: u8| p.data.windows(4).any(|w| w == [0, 0, 1, code]);
                let key = match self.kind {
                    "HEVC" => hevc_key(&p.data),
                    "H.264" => h264_key(&p.data),
                    "MPEG-2" => begins(0xB3),
                    "AVS" => begins(0xB0),
                    _ => false,
                };
                Unit { pts_us: p.pts.map(|t| self.clock.us(t)), key, data: p.data }
            })
            .collect()
    }
}

/// A stretch of the watched programme's sound: one sync frame decoded.
pub struct Sound {
    /// Presentation time of its first sample, µs, unwrapped from the 33-bit clock.
    pub pts_us: Option<i64>,
    pub rate: u32,
    /// Stereo, left and right interleaved.
    pub samples: Vec<f32>,
}

/// A frame of sound that the browser decodes.
pub struct Coded {
    pub pts_us: Option<i64>,
    pub data: Vec<u8>,
}

/// What a browser's decoder needs to know of such sound.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SoundCodec {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// AAC's own configuration, for frames that do not repeat it.
    pub description: Vec<u8>,
}

/// The sound of one programme from the packets of its PID: AC-3 or E-AC-3 decoded to PCM, MPEG audio (Layer II) and AAC as
/// frames for the browser's decoder. The elementary stream is cut into frames wherever the PES packets end; a PES
/// packet's time stamp belongs to the first frame that begins in it (ISO/IEC 13818-1, 2.4.3.7), and the frames after that
/// one follow on.
pub struct Audio {
    pub pid: u16,
    /// The stream type's name ("E-AC-3", "AC-3", "MPEG audio", "AAC").
    pub kind: &'static str,
    pes: Pes,
    /// The elementary stream not yet cut, and where its first byte is in the whole stream.
    buf: Vec<u8>,
    at: u64,
    /// Where in the stream each PES packet with a time stamp began, and the stamp.
    marks: VecDeque<(u64, u64)>,
    /// Where the last frame ended, and when the next begins (µs).
    end: Option<u64>,
    next_us: Option<f64>,
    clock: Clock,
    dec: crate::eac3::Decoder,
    mux: Option<aac::Config>,
    /// The frames for the browser, to be taken, and what they are.
    pub coded: Vec<Coded>,
    pub codec: Option<SoundCodec>,
    /// Frames decoded or handed on, and those dropped: broken (a failed CRC), or using what the decoder does not decode.
    pub frames: u32,
    pub dropped: u32,
}

impl Audio {
    pub fn new(pid: u16, kind: &'static str) -> Audio {
        Audio { pid, kind, pes: Pes::default(), buf: Vec::new(), at: 0, marks: VecDeque::new(), end: None, next_us: None,
            clock: Clock::default(), dec: crate::eac3::Decoder::new(), mux: None, coded: Vec::new(), codec: None, frames: 0, dropped: 0 }
    }

    /// TS packets of the multiplex, one after another: the sound of the frames of this PID they completed. What the browser
    /// is to decode goes to `coded`.
    pub fn push(&mut self, packets: &[u8]) -> Vec<Sound> {
        let mut out = Vec::new();
        for p in pes_of(&mut self.pes, self.pid, packets) {
            if let Some(t) = p.pts {
                self.marks.push_back((self.at + self.buf.len() as u64, t));
            }
            self.buf.extend_from_slice(&p.data);
            if matches!(self.kind, "MPEG audio" | "AAC") {
                self.cut_coded();
            } else {
                self.cut(&mut out);
            }
        }
        out
    }

    fn cut_coded(&mut self) {
        let mut i = 0;
        while self.buf.len() >= i + 8 {
            let (b, start) = (&self.buf[i..], self.at + i as u64);
            let Some(f) = frame(self.kind, b, &mut self.mux) else {
                i += 1;
                continue;
            };
            if f.len > b.len() {
                break;
            }
            // its head is all there is to tell a frame by: the next one's has to follow
            let borne_out = b.get(f.len..f.len + 8).is_none_or(|n| frame(self.kind, n, &mut self.mux.clone()).is_some());
            let whole = f.data.filter(|_| borne_out);
            if whole.is_none() && self.end != Some(start) {
                i += 1;
                continue;
            }
            if self.end != Some(start) {
                // how long the sound was that got lost is not known
                self.next_us = None;
            }
            // the time of a broken one goes by too
            let t = self.time(start, f.us);
            match whole {
                Some(data) => {
                    self.frames += 1;
                    self.codec = Some(f.codec);
                    self.coded.push(Coded { pts_us: t.map(|t| t.round() as i64), data });
                    i += f.len;
                    self.end = Some(start + f.len as u64);
                }
                None => {
                    self.dropped += 1;
                    i += 1;
                }
            }
        }
        self.buf.drain(..i);
        self.at += i as u64;
    }

    fn cut(&mut self, out: &mut Vec<Sound>) {
        let mut i = 0;
        loop {
            while i + 1 < self.buf.len() && self.buf[i..i + 2] != [0x0B, 0x77] {
                i += 1;
            }
            if i + 8 > self.buf.len() {
                break;
            }
            let Some(info) = crate::eac3::info(&self.buf[i..]) else {
                i += 1;
                continue;
            };
            if i + info.len > self.buf.len() {
                break;
            }
            let (start, at) = (self.at + i as u64, i);
            let us = (info.blocks * crate::eac3::BLOCK) as f64 * 1e6 / info.rate as f64;
            if !crate::eac3::crc_ok(&self.buf[i..i + info.len], &info) {
                // a frame broken on the way, or a sync word that was none: look for the next
                if self.end == Some(start) && info.primary() {
                    // where the next one was due: its time goes with it, as the header of a broken frame most
                    // likely still says how long it was
                    self.dropped += 1;
                    self.time(start, us);
                }
                i += 1;
                continue;
            }
            i += info.len;
            if self.end != Some(start) {
                // what was lost leaves no overlap to add
                self.dec.reset();
            }
            self.end = Some(start + info.len as u64);
            if !info.primary() {
                continue;
            }
            let t = self.time(start, us);
            match self.dec.decode(&self.buf[at..at + info.len]) {
                Some(pcm) => {
                    self.frames += 1;
                    out.push(Sound { pts_us: t.map(|t| t.round() as i64), rate: pcm.rate, samples: pcm.samples });
                }
                None => self.dropped += 1,
            }
        }
        self.buf.drain(..i);
        self.at += i as u64;
    }

    /// When the frame at `start` in the stream begins, which lasts `us`: the time stamp of the PES packet it began in, if
    /// it is the first frame there, or else the end of the frame before it.
    fn time(&mut self, start: u64, us: f64) -> Option<f64> {
        let mut pts = None;
        while self.marks.front().is_some_and(|m| m.0 <= start) {
            pts = self.marks.pop_front().map(|m| m.1);
        }
        let t = pts.map(|t| self.clock.us(t) as f64).or(self.next_us);
        self.next_us = t.map(|t| t + us);
        t
    }
}

/// A frame for the browser at the start of a stream.
struct Frame {
    len: usize,
    /// How long it sounds, µs.
    us: f64,
    codec: SoundCodec,
    /// What the decoder takes; none if the frame is not all there or cannot be read.
    data: Option<Vec<u8>>,
}

/// The frame of MPEG audio or AAC that begins `b`; its head at least is there.
fn frame(kind: &str, b: &[u8], mux: &mut Option<aac::Config>) -> Option<Frame> {
    if kind == "AAC" {
        return aac::frame(b, mux);
    }
    let (len, f) = crate::dab_audio::mp2_header(b)?;
    // Layer II goes by the name of Layer III, whose decoders take it too
    let codec = SoundCodec { codec: "mp3".to_string(), sample_rate: f.sample_rate, channels: f.channels, description: Vec::new() };
    Some(Frame { len, us: 1152e6 / f.sample_rate as f64, codec, data: b.get(..len).map(|b| b.to_vec()) })
}

/// The two ways that television carries AAC: ADTS, where each frame has a header, and LATM in LOAS, where the configuration
/// comes now and then (ISO/IEC 14496-3, 1.7 and 1.A).
mod aac {
    use super::{Bits, Frame, SoundCodec};

    const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];

    /// What LATM's multiplexer said.
    #[derive(Clone)]
    pub struct Config {
        codec: SoundCodec,
        us: f64,
    }

    pub fn frame(b: &[u8], mux: &mut Option<Config>) -> Option<Frame> {
        if b[0] == 0x56 && b[1] >> 5 == 7 {
            latm(b, mux)
        } else if b[0] == 0xFF && b[1] & 0xF6 == 0xF0 {
            adts(b)
        } else {
            None
        }
    }

    fn adts(b: &[u8]) -> Option<Frame> {
        let sample_rate = *RATES.get((b[2] >> 2 & 15) as usize)?;
        let channels = (b[2] as u32 & 1) << 2 | b[3] as u32 >> 6;
        let len = (b[3] as usize & 3) << 11 | (b[4] as usize) << 3 | b[5] as usize >> 5;
        if channels == 0 || len < 8 {
            return None;
        }
        let codec = SoundCodec { codec: format!("mp4a.40.{}", (b[2] >> 6) + 1), sample_rate, channels, description: Vec::new() };
        let us = 1024e6 * ((b[6] & 3) + 1) as f64 / sample_rate as f64;
        Some(Frame { len, us, codec, data: b.get(..len).map(|b| b.to_vec()) })
    }

    fn latm(b: &[u8], mux: &mut Option<Config>) -> Option<Frame> {
        let len = 3 + ((b[1] as usize & 0x1F) << 8 | b[2] as usize);
        let Some(whole) = b.get(3..len) else {
            // of one that goes on in what is to come only the length counts
            let codec = SoundCodec { codec: String::new(), sample_rate: 0, channels: 0, description: Vec::new() };
            return Some(Frame { len, us: 0.0, codec, data: None });
        };
        let mut b = Bits::new(whole);
        if !b.flag() {
            *mux = Some(config(&mut b)?);
        }
        let c = mux.as_ref()?;
        let mut size = 0;
        loop {
            let n = b.take(8) as usize;
            size += n;
            if n < 255 {
                break;
            }
        }
        let data = (!b.over() && b.at + 8 * size <= 8 * whole.len()).then(|| (0..size).map(|_| b.take(8) as u8).collect());
        Some(Frame { len, us: c.us, codec: c.codec.clone(), data })
    }

    /// StreamMuxConfig, for one programme in one layer.
    fn config(b: &mut Bits) -> Option<Config> {
        let value = |b: &mut Bits| {
            let n = b.take(2) as usize + 1;
            b.take(8 * n) as usize
        };
        let version = b.flag();
        if version {
            if b.flag() {
                return None;
            }
            value(b);
        }
        b.skip(1);
        // more frames, programmes or layers than one
        if b.take(6 + 4 + 3) != 0 {
            return None;
        }
        let end = version.then(|| value(b)).map(|n| b.at + n);
        let from = b.at;
        let (kind, sample_rate, channels, us) = specific(b)?;
        let end = end.unwrap_or(b.at);
        b.at = from;
        let description = (from..end).step_by(8).map(|at| (b.take((end - at).min(8)) << (8 - (end - at).min(8))) as u8).collect();
        // frames of any length
        if b.take(3) != 0 {
            return None;
        }
        b.skip(8);
        // what other data comes after each frame
        let other = b.flag();
        if other && version {
            value(b);
        } else if other {
            while b.flag() {
                b.skip(8);
            }
            b.skip(8);
        }
        if b.flag() {
            b.skip(8);
        }
        let codec = SoundCodec { codec: format!("mp4a.40.{kind}"), sample_rate, channels, description };
        (!b.over()).then_some(Config { codec, us })
    }

    /// AudioSpecificConfig: the kind of AAC, its sample rate and channels, and how long a frame sounds (µs).
    fn specific(b: &mut Bits) -> Option<(u32, u32, u32, f64)> {
        let kind = |b: &mut Bits| match b.take(5) {
            31 => 32 + b.take(6),
            k => k,
        };
        let rate = |b: &mut Bits| match b.take(4) as usize {
            15 => Some(b.take(24)).filter(|r| *r > 0),
            i => RATES.get(i).copied(),
        };
        let first = kind(b);
        let core = rate(b)?;
        let channels = b.take(4);
        // with spectral band replication, and with parametric stereo
        let (mut inner, mut sounds) = (first, core);
        if matches!(first, 5 | 29) {
            sounds = rate(b)?;
            inner = kind(b);
        }
        if inner != 2 || !(1..=7).contains(&channels) {
            return None;
        }
        let samples = if b.flag() { 960.0 } else { 1024.0 };
        if b.flag() {
            b.skip(14);
        }
        if b.flag() {
            b.skip(1);
        }
        Some((first, sounds, channels, samples * 1e6 / core as f64))
    }
}

/// The access units of an elementary stream: of HEVC or H.264 in Annex B form each begins with its access unit delimiter,
/// of MPEG-2 with its picture or the sequence header before it.
pub fn access_units(kind: &str, b: &[u8]) -> Vec<Vec<u8>> {
    let mut starts = Vec::new();
    let mut i = 0;
    let mut headed = false;
    while i + 4 <= b.len() {
        let start = b[i..i + 3] == [0, 0, 1];
        let begins = start
            && match kind {
                "H.264" => b[i + 3] & 0x1F == 9,
                "MPEG-2" => {
                    let picture = b[i + 3] == 0;
                    let first = !headed && (picture || b[i + 3] == 0xB3);
                    headed = b[i + 3] == 0xB3 || headed && !picture;
                    first
                }
                _ => b[i + 3] >> 1 & 0x3F == 35,
            };
        if begins {
            // a four-byte start code goes with its unit
            starts.push(if i > 0 && b[i - 1] == 0 { i - 1 } else { i });
            i += 4;
        } else {
            i += 1;
        }
    }
    let ends = starts.iter().skip(1).copied().chain([b.len()]);
    starts.iter().zip(ends).map(|(&s, e)| b[s..e].to_vec()).collect()
}

/// TS packets and PES packets made up (the tests and the demo).
pub mod synth {
    use crate::mpeg_ts::PACKET;

    /// TS packets carrying `pes` on `pid`, continuity counting on from `cc`.
    pub fn packetize(pid: u16, pes: &[u8], cc: &mut u8) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, chunk) in pes.chunks(184).enumerate() {
            let mut p = vec![0x47, (i == 0) as u8 * 0x40 | (pid >> 8) as u8, pid as u8];
            if chunk.len() == 184 {
                p.push(0x10 | *cc);
            } else {
                // adaptation field stuffing fills the last packet
                let fill = 184 - chunk.len() - 1;
                p.push(0x30 | *cc);
                p.push(fill as u8);
                if fill > 0 {
                    p.push(0);
                    p.extend(std::iter::repeat_n(0xFF, fill - 1));
                }
            }
            p.extend_from_slice(chunk);
            assert_eq!(p.len(), PACKET);
            out.extend(p);
            *cc = (*cc + 1) & 15;
        }
        out
    }

    /// A video PES packet (stream id 0xE0) with a time stamp; its length left open, as video's may be.
    pub fn pes(pts: u64, es: &[u8]) -> Vec<u8> {
        let mut p = vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5];
        p.extend([0x21 | (pts >> 29 & 0x0E) as u8, (pts >> 22) as u8, (pts >> 14 | 1) as u8, (pts >> 7) as u8, (pts << 1 | 1) as u8]);
        p.extend_from_slice(es);
        p
    }

    /// An AC-3 or E-AC-3 PES packet: private_stream_1 (0xBD), as DVB carries them (ETSI TS 101 154, annex C), with
    /// its length.
    pub fn audio_pes(pts: u64, es: &[u8]) -> Vec<u8> {
        let mut p = pes(pts, es);
        p[3] = 0xBD;
        let len = (p.len() - 6) as u16;
        p[4..6].copy_from_slice(&len.to_be_bytes());
        p
    }


    /// An access unit: an access unit delimiter, an SPS of Main profile level 4 (made up after it), an IDR slice
    /// with `len` bytes, or a trailing picture.
    pub fn access_unit(key: bool, len: usize) -> Vec<u8> {
        let mut au = vec![0, 0, 0, 1, 0x46, 0x01, 0x50];
        if key {
            // SPS: header, VPS id 0 / one sub-layer / nesting, profile space 0 tier 0 Main (1), compat Main and Main 10,
            // progressive and frame only, level 120, and some of the rest; 00 00 03 inside to be skipped
            au.extend([0, 0, 1, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x78, 0xA0]);
            au.extend([0, 0, 1, 0x26, 0x01]);
        } else {
            au.extend([0, 0, 1, 0x02, 0x01]);
        }
        au.extend((0..len).map(|i| (i % 251 + 1) as u8));
        au
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn video_units_come_out_of_packets_with_time_keys_and_codec() {
        let mut cc = 3;
        let mut ts = Vec::new();
        let aus = [(true, 3000), (false, 900), (false, 184 - 14 - 12), (true, 5000), (false, 10)];
        for (i, &(key, len)) in aus.iter().enumerate() {
            ts.extend(packetize(0x101, &pes(8_589_934_000 + 3600 * i as u64, &access_unit(key, len)), &mut cc));
            // another stream between
            ts.extend(packetize(0x102, &pes(0, &[9; 300]), &mut 0));
        }
        let mut v = Video::new(0x101, "HEVC");
        // fed in odd pieces, as the streams hand them on
        let mut units = Vec::new();
        for piece in ts.chunks(PACKET * 7) {
            units.extend(v.push(piece));
        }
        // the last one ends only where the next would begin
        assert_eq!(units.len(), aus.len() - 1);
        for (u, (i, &(key, len))) in units.iter().zip(aus.iter().enumerate()) {
            assert_eq!(u.data, access_unit(key, len), "unit {i}");
            assert_eq!(u.key, key, "unit {i}");
        }
        // the 33-bit clock wrapped between the first and the second
        let t: Vec<i64> = units.iter().map(|u| u.pts_us.unwrap()).collect();
        assert!(t.windows(2).all(|w| w[1] - w[0] == 40_000), "{t:?}");
        assert_eq!(v.codec.as_deref(), Some("hev1.1.6.L120.90"));
    }

    #[test]
    fn a_lost_packet_drops_its_unit_only() {
        let mut cc = 0;
        let mut ts = Vec::new();
        for i in 0..4u64 {
            ts.extend(packetize(0x100, &pes(9000 * i, &access_unit(i == 0, 1500)), &mut cc));
        }
        // the third packet of the second unit (each unit takes 9 packets)
        let lost = 9 + 2;
        ts.drain(lost * PACKET..(lost + 1) * PACKET);
        let mut v = Video::new(0x100, "HEVC");
        let units = v.push(&ts);
        let times: Vec<i64> = units.iter().map(|u| u.pts_us.unwrap()).collect();
        assert_eq!(times, [0, 200_000]);
    }

    /// The demo's E-AC-3 frames (scripts/tv_demo_clip.py) two to a PES packet, which is stamped for the first: every
    /// frame keeps its time, also around one broken on the way, which is dropped.
    #[test]
    fn sound_frames_keep_their_times_around_a_broken_one() {
        let data = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/tv-eac3.bin")).unwrap();
        let n = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
        let mut es = &data[4..4 + n];
        let mut frames = Vec::new();
        while let Some(i) = crate::eac3::info(es) {
            frames.push(es[..i.len].to_vec());
            es = &es[i.len..];
        }
        let frames = &mut frames[..12];
        // the second frame of the third packet, then the first of the fifth
        for k in [5, 8] {
            let l = frames[k].len();
            frames[k][l / 2] ^= 0x10;
        }
        let (mut ts, mut cc) = (Vec::new(), 0);
        for (j, pair) in frames.chunks(2).enumerate() {
            ts.extend(packetize(0x112, &audio_pes(90_000 + 2880 * 2 * j as u64, &pair.concat()), &mut cc));
        }
        let mut a = Audio::new(0x112, "E-AC-3");
        let mut out = Vec::new();
        for piece in ts.chunks(PACKET * 5) {
            out.extend(a.push(piece));
        }
        // the last frame ends only where the next would begin, so it may wait
        let t: Vec<i64> = out.iter().map(|s| s.pts_us.unwrap()).collect();
        let want: Vec<i64> = (0..12).filter(|k| ![5, 8].contains(k)).map(|k| 1_000_000 + 32_000 * k).collect();
        assert_eq!(&want[..t.len()], &t[..], "{t:?}");
        assert!(t.len() >= 9 && a.dropped == 2, "{} decoded, {} dropped", t.len(), a.dropped);
    }

    /// A writer of bits, for heads made up.
    fn bits(fields: &[(usize, u32)]) -> Vec<u8> {
        let all: Vec<bool> = fields.iter().flat_map(|&(n, v)| (0..n).rev().map(move |i| v >> i & 1 == 1)).collect();
        all.chunks(8).map(|c| c.iter().enumerate().fold(0, |v, (i, b)| v | (*b as u8) << (7 - i))).collect()
    }

    /// Feeds PES packets of an audio stream, a time stamp on each.
    fn heard(kind: &'static str, pes: &[(u64, Vec<u8>)]) -> Audio {
        let (mut ts, mut cc) = (Vec::new(), 0);
        for (pts, es) in pes {
            ts.extend(packetize(0x112, &audio_pes(*pts, es), &mut cc));
        }
        let mut a = Audio::new(0x112, kind);
        ts.chunks(PACKET * 3).for_each(|p| assert!(a.push(p).is_empty()));
        a
    }

    #[test]
    fn mpeg_audio_goes_to_the_browser_frame_by_frame() {
        let clip = include_bytes!("../tests/data/dab-mp2.bin");
        let len = crate::dab_audio::mp2_header(clip).unwrap().0;
        // PES packets that end in the middle of a frame, the second of which gets lost
        let es = &clip[..14 * len];
        let cut = 3 * len + 50;
        // a time stamp is of the first frame that begins in its packet: 24 ms each
        let mut pes: Vec<(u64, Vec<u8>)> = es.chunks(cut).enumerate().map(|(i, c)| (90_000 + 2160 * (i * cut).div_ceil(len) as u64, c.to_vec())).collect();
        pes.remove(1);
        let a = heard("MPEG audio", &pes);
        let t: Vec<i64> = a.coded.iter().map(|c| c.pts_us.unwrap()).collect();
        let want: Vec<i64> = (0..14).filter(|k| !(3..7).contains(k)).map(|k| 1_000_000 + 24_000 * k).collect();
        assert_eq!(t, want);
        assert!(a.coded.iter().all(|c| c.data.len() == len));
        assert_eq!(a.codec, Some(SoundCodec { codec: "mp3".into(), sample_rate: 48_000, channels: 1, description: vec![] }));
    }

    #[test]
    fn aac_comes_out_of_both_of_its_wrappings() {
        // ADTS: AAC LC at 48 kHz in stereo, and one block a frame
        let payload = |i: usize| -> Vec<u8> { (0..200 + 7 * i).map(|k| (k * 31 + i) as u8).collect() };
        let adts = |i: usize| {
            let p = payload(i);
            [bits(&[(12, 0xFFF), (4, 1), (2, 1), (4, 3), (1, 0), (3, 2), (4, 0), (13, p.len() as u32 + 7), (11, 0x7FF), (2, 0)]), p].concat()
        };
        let pes: Vec<(u64, Vec<u8>)> = (0..4).map(|j| (1920 * 2 * j as u64, [adts(2 * j), adts(2 * j + 1)].concat())).collect();
        let a = heard("AAC", &pes);
        assert_eq!(a.codec, Some(SoundCodec { codec: "mp4a.40.2".into(), sample_rate: 48_000, channels: 2, description: vec![] }));
        assert_eq!(a.coded.len(), 8);
        for (i, c) in a.coded.iter().enumerate() {
            assert_eq!(c.data, adts(i));
            assert!((c.pts_us.unwrap() - i as i64 * 64_000 / 3).abs() < 2);
        }
        // LATM: HE-AAC, 24 kHz and 48 kHz with the band replicated; the configuration in every fourth frame
        let latm = |i: usize| {
            let p = payload(i);
            let mut f = vec![(1, (i % 4 != 0) as u32)];
            if i % 4 == 0 {
                f.extend([(1, 0), (1, 1), (13, 0)]);
                f.extend([(5, 5), (4, 6), (4, 2), (4, 3), (5, 2), (3, 0)]);
                f.extend([(3, 0), (8, 255), (1, 0), (1, 0)]);
            }
            f.extend(std::iter::repeat_n((8, 255), p.len() / 255));
            f.push((8, p.len() as u32 % 255));
            f.extend(p.iter().map(|b| (8, *b as u32)));
            let mux = bits(&f);
            [bits(&[(11, 0x2B7), (13, mux.len() as u32)]), mux].concat()
        };
        // it begins between two configurations, which the frames until the next one cannot do without
        let pes: Vec<(u64, Vec<u8>)> = (2..12).map(|i| (3840 * i as u64, latm(i))).collect();
        let a = heard("AAC", &pes);
        let codec = SoundCodec { codec: "mp4a.40.5".into(), sample_rate: 48_000, channels: 2, description: bits(&[(5, 5), (4, 6), (4, 2), (4, 3), (5, 2), (3, 0)]) };
        assert_eq!(a.codec, Some(codec));
        assert_eq!(a.coded.len(), 8);
        for (i, c) in (4..).zip(&a.coded) {
            assert_eq!(c.data, payload(i));
            assert!((c.pts_us.unwrap() - i as i64 * 128_000 / 3).abs() < 2);
        }
    }

    #[test]
    fn h264_tells_where_to_begin_and_what_it_is() {
        // high profile, level 4: 4:2:0 in 8 bits, no scaling lists; 120 macroblocks by 34 pairs of them, as fields or frames
        let sps = |frames_only: u32| {
            let mut s = vec![0, 0, 0, 1, 0x67, 100, 0, 40];
            s.extend(bits(&[(1, 1), (3, 0b010), (1, 1), (1, 1), (1, 0), (1, 0), (1, 1), (1, 1), (1, 1), (5, 0b00101), (1, 0), (13, 120), (11, 34), (1, frames_only), (8, 0xFF)]));
            s
        };
        let slice = |kind: u8| vec![0, 0, 1, kind, 0x88, 0x84, 7, 7];
        // messages of two kinds, the second a recovery point
        let recovery = [0, 0, 1, 6, 1, 4, 9, 9, 9, 9, 6, 1, 0xC4, 0x80];
        let other = [0, 0, 1, 6, 1, 4, 6, 1, 0xC4, 9, 0x80];
        assert!(h264_key(&slice(0x65)));
        assert!(h264_key(&[&recovery[..], &slice(0x41)].concat()));
        assert!(!h264_key(&[&other[..], &slice(0x41)].concat()));
        assert!(!h264_key(&slice(0x41)));
        for frames_only in [0, 1] {
            let au = [sps(frames_only), slice(0x65)].concat();
            assert_eq!(h264_codec(&au), Some(("avc1.640028".to_string(), frames_only == 0)));
        }
        assert_eq!(h264_codec(&slice(0x65)), None);
    }
}
