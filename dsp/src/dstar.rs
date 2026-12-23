//! D-STAR's digital voice mode (JARL's standard for radio amateurs): who calls whom and through which repeaters, the
//! short text a radio sends along and where it says it is. Voice (AMBE) is not decoded.
//!
//! GMSK at 4800 bit/s, a 1 below the carrier, bytes LSB first. A transmission opens with alternating bits, a 15-bit
//! frame sync and the header: 41 bytes (three of flags, RPT2, RPT1, URCALL, MYCALL and its suffix, CRC-16/X-25) through
//! the K=3 rate 1/2 convolutional code (7, 5), a 24-bit wide interleaver and the scrambler x⁷+x⁴+1. Frames of 72 bits
//! of voice and 24 of data follow, 20 ms each. In every 21st the data is a sync pattern; the others carry slow data,
//! where radios repeat the header, so a transmission joined halfway gets its names too. A 48-bit pattern ends it.
//!
//! Slow data comes in blocks of six bytes over two frames; the first says what the other five are. The text is 20
//! characters in four blocks, with no check, so another one replaces it only when it comes twice. The position is a
//! line of text, either an APRS packet behind its own CRC ("$$CRC", for the DPRS gateways) or a GPS receiver's NMEA.
//!
//! The constants and the order of the fields are those of G4KLX's MMDVM (DStarRX.cpp, DStarTX.cpp) and MMDVMHost
//! (DStarDefines.h, DStarHeader.cpp, DStarSlowData.cpp), and dsd's dstar_header.c agrees on the fields; the position's
//! are those of ircDDBGateway (APRSCollector.cpp). The code is our own.

use rustfft::num_complex::Complex32;

use crate::aprs::{self, fcs};
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, SYMBOL_RATE, Sign, Steady, Track, bits_msb, conv_encode, modulate, name, viterbi};

pub const MODE: &str = "D-STAR";
/// The last 9 bits of the preamble and the 15 of the frame sync, in the order they are sent.
const FRAME_SYNC: u64 = 0x557650;
const DATA_SYNC: u64 = 0xAAB468;
const END: u64 = 0xAAAA_AAAA_135E;
const HEADER_BYTES: usize = 41;
/// The header and two zero bits of tail, coded.
const HEADER_BITS: usize = 660;
const CODE: [u32; 2] = [0b111, 0b101];
const VOICE_BITS: usize = 72;
const FRAME_BITS: usize = 96;
/// Frames from one data sync to the next.
const SUPERFRAME: usize = 21;
/// What a block of slow data has, in the upper half of its first byte. The lower has how many bytes count, or for the
/// text which quarter it is.
const SLOW_POSITION: u8 = 0x30;
const SLOW_TEXT: u8 = 0x40;
const SLOW_HEADER: u8 = 0x50;
/// Urgent: the transmission may break in on others (Icom's EMR).
const FLAG_URGENT: u8 = 0x08;

/// The least match a sync may have. The header's is checked by the CRC, a data sync alone only by its length.
const HEADER_MATCH: f32 = 0.7;
const SYNC_MATCH: f32 = 0.85;
const EXPECTED_MATCH: f32 = 0.55;
const END_MATCH: f32 = 0.8;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    pub flags: [u8; 3],
    /// The repeater the radio talks to, and the one (or the gateway) the call goes on to.
    pub rpt1: Option<String>,
    pub rpt2: Option<String>,
    pub urcall: Option<String>,
    pub mycall: Option<String>,
    pub suffix: Option<String>,
}

impl Header {
    /// From the 41 bytes, when the CRC is right and there is a caller.
    fn parse(b: &[u8]) -> Option<Header> {
        if fcs(&b[..39]).to_le_bytes() != b[39..41] || !b[3..39].iter().all(|c| (0x20..0x7F).contains(c)) {
            return None;
        }
        let h = Header {
            flags: [b[0], b[1], b[2]],
            rpt2: name(&b[3..11]),
            rpt1: name(&b[11..19]),
            urcall: name(&b[19..27]),
            mycall: name(&b[27..35]),
            suffix: name(&b[35..39]),
        };
        h.mycall.is_some().then_some(h)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = self.flags.to_vec();
        for (s, n) in [(&self.rpt2, 8), (&self.rpt1, 8), (&self.urcall, 8), (&self.mycall, 8), (&self.suffix, 4)] {
            b.extend(format!("{:<n$}", s.as_deref().unwrap_or("")).bytes().take(n));
        }
        let crc = fcs(&b).to_le_bytes();
        b.extend(crc);
        b
    }

    fn sign(&self) -> Sign {
        let mut via: Vec<String> = Vec::new();
        // without a repeater the fields say DIRECT
        for r in [&self.rpt1, &self.rpt2].into_iter().flatten().filter(|r| *r != "DIRECT") {
            if !via.contains(r) {
                via.push(r.clone());
            }
        }
        let to = self.urcall.as_deref().unwrap_or("");
        Sign {
            from: self.mycall.as_ref().map(|m| self.suffix.iter().fold(m.clone(), |m, s| m + "/" + s)),
            to: self.urcall.clone(),
            via,
            group: match to {
                // a slash asks a distant repeater for a general call
                _ if to == "CQCQCQ" || to.starts_with('/') => Some(true),
                // commands to the gateway: echo, information, link (with the reflector's name before it), unlink
                "E" | "I" | "U" | "" => None,
                _ if to.len() == 8 && to.ends_with('L') => None,
                _ => Some(false),
            },
            emergency: self.flags[0] & FLAG_URGENT != 0,
            ..Sign::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Header(Header),
    /// The header as the slow data repeats it, when its own was missed.
    Repeated(Header),
    /// Voice going on, after a header.
    Sync,
    End,
}

/// What the slow data brought besides the header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub text: Option<String>,
    /// Latitude and longitude, degrees.
    pub place: Option<(f64, f64)>,
}

/// The position in one line of the slow data, when its check holds.
fn place(line: &[u8]) -> Option<(f64, f64)> {
    let from = |head: &[u8]| line.windows(head.len()).position(|w| w == head).map(|k| &line[k..]);
    if let Some(l) = from(b"$$CRC") {
        // "$$CRC1A2B,N0CALL>API51,DSTAR*:!5213.80N/02100.60E[": the CRC covers what is behind the comma, with the
        // carriage return that ended the line
        let packet = l.get(10..)?;
        let crc = u16::from_str_radix(std::str::from_utf8(&l[5..9]).ok()?, 16).ok()?;
        if fcs(&[packet, b"\r"].concat()) != crc {
            return None;
        }
        let p = aprs::parse(&aprs::from_text(packet)?);
        // an object is somewhere else than who reports it
        return p.lat.zip(p.lon).filter(|_| p.kind == "position");
    }
    // "$GPGGA,120000,5213.80,N,02100.60,E,1,...*5C": XOR of what is between the dollar and the asterisk
    let l = std::str::from_utf8(from(b"$G")?).ok()?;
    let (body, sum) = l[1..].split_once('*')?;
    if u8::from_str_radix(sum.trim_end(), 16).ok()? != body.bytes().fold(0, |a, b| a ^ b) {
        return None;
    }
    let f: Vec<&str> = body.split(',').collect();
    let at = match f[0].get(2..)? {
        "GGA" if f.get(6).is_some_and(|q| *q != "0") => 2,
        "RMC" if f.get(2) == Some(&"A") => 3,
        _ => return None,
    };
    let degrees = |k: usize, digits: usize, limit: f64, minus: &str| {
        let v: f64 = f.get(k)?.get(..digits)?.parse::<f64>().ok()? + f[k].get(digits..)?.parse::<f64>().ok()? / 60.0;
        (v <= limit).then_some(if *f.get(k + 1)? == minus { -v } else { v })
    };
    Some((degrees(at, 2, 90.0, "S")?, degrees(at + 2, 3, 180.0, "W")?))
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Seconds into the stream: the start (for `Repeated`, of the voice it came with) and the end.
    pub t: f64,
    pub until: f64,
    pub what: What,
    /// With a sync or the end: what came since the last one.
    pub said: Said,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let s = match &self.what {
            What::Header(h) | What::Repeated(h) => h.sign(),
            What::Sync => Sign::default(),
            What::End => Sign { end: true, ..Sign::default() },
        };
        Sign { mode: MODE, first_s: self.t, last_s: self.until, call: true, text: self.said.text.clone(), place: self.said.place, ..s }
    }
}

/// Voice frames being followed.
struct Stream {
    /// Where the next frame starts, and its place in the superframe (0 has the sync).
    next: f64,
    place: usize,
    fit: Fit,
    since: f64,
    /// A header passed its CRC.
    known: bool,
    missed: u32,
    /// The first half of a slow data block, and what the header's blocks brought.
    half: Vec<u8>,
    slow: Vec<u8>,
    /// The text's quarters, as many as came in order, the last whole one, and the line being read.
    quarters: Vec<u8>,
    text: Steady<[u8; 20]>,
    texts: u32,
    line: Vec<u8>,
    said: Said,
}

impl Stream {
    fn new(next: f64, place: usize, fit: Fit, since: f64, known: bool) -> Self {
        Self {
            next,
            place,
            fit,
            since,
            known,
            missed: 0,
            half: Vec::new(),
            slow: Vec::new(),
            quarters: Vec::new(),
            text: Steady::new(),
            texts: 0,
            line: Vec::new(),
            said: Said::default(),
        }
    }

    /// A quarter of the text.
    fn hear_text(&mut self, index: usize, bytes: &[u8]) {
        if index == 0 {
            self.quarters.clear();
        }
        if self.quarters.len() != 5 * index {
            return;
        }
        self.quarters.extend(bytes.iter().map(|b| b & 0x7F));
        if let Ok(all) = <[u8; 20]>::try_from(&self.quarters[..]) {
            self.texts += 1;
            self.said.text = self.text.hear(all, self.texts == 1).and_then(|t| name(&t)).or(self.said.text.take());
        }
    }

    /// Some more of a line with a position.
    fn hear_line(&mut self, bytes: &[u8]) {
        for &b in bytes {
            match b & 0x7F {
                b'\r' | b'\n' => self.said.place = place(&std::mem::take(&mut self.line)).or(self.said.place),
                // no line is this long: its end was lost
                _ if self.line.len() >= 200 => self.line.clear(),
                b => self.line.push(b),
            }
        }
    }
}

fn levels(bits: &[u8]) -> Vec<f32> {
    bits.iter().map(|&b| if b == 1 { -1.0 } else { 1.0 }).collect()
}

/// The scrambler's sequence, from all ones.
fn scrambler(n: usize) -> Vec<u8> {
    let mut s = [1u8; 7];
    (0..n)
        .map(|_| {
            let b = s[6] ^ s[3];
            s.rotate_right(1);
            s[0] = b;
            b
        })
        .collect()
}

/// Which coded bit each of the header's bits on air is: columns of a table 24 bits wide, whose last row has only 12.
fn interleaver() -> Vec<usize> {
    (0..24).flat_map(|c| (c..HEADER_BITS).step_by(24)).collect()
}

fn bytes_lsb(bits: &[u8]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| c.iter().rev().fold(0, |a, &b| (a << 1) | b)).collect()
}

fn bits_lsb(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|&b| (0..8).map(move |i| (b >> i) & 1)).collect()
}

/// The Gaussian filter of GMSK (BT 0.5), also what the receiver filters with.
fn gaussian(sps: f64) -> Vec<f32> {
    let sigma = 2f64.ln().sqrt() / (2.0 * std::f64::consts::PI * 0.5) * sps;
    let half = (1.5 * sps).ceil() as i64;
    let h: Vec<f64> = (-half..=half).map(|n| (-0.5 * (n as f64 / sigma).powi(2)).exp()).collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

pub struct Decoder {
    track: Track,
    frame_sync: Vec<f32>,
    data_sync: Vec<f32>,
    end: Vec<f32>,
    /// How far the search for headers got, and the one for data syncs while no voice is followed.
    header_at: f64,
    sync_at: f64,
    stream: Option<Stream>,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        Self {
            track: Track::new(rate, gaussian(rate / SYMBOL_RATE)),
            frame_sync: levels(&bits_msb(FRAME_SYNC, 24)),
            data_sync: levels(&bits_msb(DATA_SYNC, 24)),
            end: levels(&bits_msb(END, 48)),
            header_at: 0.0,
            sync_at: 0.0,
            stream: None,
        }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        // in small pieces, so that a header always comes before the voice after it
        for piece in audio.chunks(256) {
            self.track.push(piece);
            self.headers(&mut out);
            self.voice(&mut out);
            let voice = self.stream.as_ref().map_or(self.sync_at, |s| s.next);
            self.track.forget(voice.min(self.header_at));
        }
        out
    }

    fn headers(&mut self, out: &mut Vec<Frame>) {
        let to = self.track.back((24 + HEADER_BITS) as f64);
        while let Some((at, fit)) = self.track.hunt(self.header_at, to, &self.frame_sync, HEADER_MATCH) {
            let start = at + 24.0 * self.track.sps;
            let Some(h) = self.read_header(start, &fit) else {
                self.header_at = at + self.track.sps / 2.0;
                continue;
            };
            let end = start + HEADER_BITS as f64 * self.track.sps;
            let t = self.track.seconds(at);
            out.push(Frame { t, until: self.track.seconds(end), what: What::Header(h), said: Said::default() });
            self.stream = Some(Stream::new(end, 0, fit, t, true));
            self.header_at = end;
        }
        self.header_at = self.header_at.max(to);
    }

    fn read_header(&self, start: f64, fit: &Fit) -> Option<Header> {
        let mut coded = vec![0f32; HEADER_BITS];
        for (i, (k, x)) in interleaver().into_iter().zip(scrambler(HEADER_BITS)).enumerate() {
            let v = self.track.symbol(start + i as f64 * self.track.sps, fit).clamp(-1.5, 1.5);
            coded[k] = if x == 1 { v } else { -v };
        }
        Header::parse(&bytes_lsb(&viterbi(&coded, CODE, 2)))
    }

    fn voice(&mut self, out: &mut Vec<Frame>) {
        loop {
            match self.stream.take() {
                None => {
                    let to = self.track.back(24.0);
                    let Some((at, fit)) = self.track.hunt(self.sync_at, to, &self.data_sync, SYNC_MATCH) else {
                        self.sync_at = self.sync_at.max(to);
                        return;
                    };
                    let next = at + 24.0 * self.track.sps;
                    let since = self.track.seconds(at);
                    self.stream = Some(Stream::new(next, 1, fit, since, false));
                }
                // the end pattern may start anywhere in the frame, so its length is needed on top
                Some(s) if s.next > self.track.back((FRAME_BITS + 48) as f64) => {
                    self.stream = Some(s);
                    return;
                }
                Some(s) => {
                    self.sync_at = s.next;
                    self.stream = self.frame(s, out);
                }
            }
        }
    }

    /// One frame of voice; what is left to follow after it.
    fn frame(&mut self, mut s: Stream, out: &mut Vec<Frame>) -> Option<Stream> {
        let (track, sps) = (&self.track, self.track.sps);
        let upright = s.fit.unit.signum();
        for k in 0..FRAME_BITS {
            let at = s.next + k as f64 * sps;
            if track.fit(at, &self.end).score * upright > END_MATCH {
                let until = at + 48.0 * sps;
                if s.known {
                    out.push(Frame { t: track.seconds(s.next), until: track.seconds(until), what: What::End, said: s.said });
                }
                self.sync_at = until;
                return None;
            }
        }
        let data = s.next + VOICE_BITS as f64 * sps;
        let end = s.next + FRAME_BITS as f64 * sps;
        if s.place == 0 {
            let (at, fit) = track.settle(data, &self.data_sync);
            if fit.score * upright > EXPECTED_MATCH {
                if s.known {
                    out.push(Frame { t: track.seconds(s.next), until: track.seconds(end), what: What::Sync, said: std::mem::take(&mut s.said) });
                }
                s.next = at + 24.0 * sps;
                s.fit = fit;
                s.missed = 0;
            } else {
                s.next = end;
                s.missed += 1;
                if s.missed == 2 {
                    return None;
                }
            }
            s.half.clear();
        } else {
            let bits: Vec<u8> = (0..24).map(|k| (track.symbol(data + k as f64 * sps, &s.fit) < 0.0) as u8).collect();
            let plain: Vec<u8> = bits.iter().zip(scrambler(24)).map(|(b, x)| b ^ x).collect();
            s.half.extend(bytes_lsb(&plain));
            s.next = end;
            if s.half.len() == 6 {
                let block = std::mem::take(&mut s.half);
                let low = (block[0] & 0x0F) as usize;
                match block[0] & 0xF0 {
                    SLOW_HEADER => self.slow_header(&mut s, &block[1..], end, out),
                    SLOW_TEXT if low < 4 => s.hear_text(low, &block[1..]),
                    SLOW_POSITION if low <= 5 => s.hear_line(&block[1..=low]),
                    _ => {}
                }
            }
        }
        s.place = (s.place + 1) % SUPERFRAME;
        Some(s)
    }

    /// Five more bytes of a header sent as slow data: nine blocks hold all 41, but nothing says which one is the first.
    fn slow_header(&self, s: &mut Stream, bytes: &[u8], end: f64, out: &mut Vec<Frame>) {
        s.slow.extend(bytes);
        if s.slow.len() > 45 {
            s.slow.drain(..5);
        }
        if s.slow.len() == 45 && !s.known {
            if let Some(h) = Header::parse(&s.slow[..HEADER_BYTES]) {
                s.known = true;
                out.push(Frame { t: s.since, until: self.track.seconds(end), what: What::Repeated(h), said: Said::default() });
            }
        }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// What the synthetic radio says besides the header, in the middle of the demo's city.
const TEXT: &str = "SDRetriever demo";
const PACKET: &str = "N0CALL>API51,DSTAR*:!5213.80N/02100.60E[demo\r";

/// The bits of a whole transmission: preamble, header, `frames` of voice and the end.
fn transmission(h: &Header, frames: usize, g: &mut Lcg) -> Vec<u8> {
    let mut bits: Vec<u8> = (0..64).map(|k| 1 - (k % 2) as u8).collect();
    bits.extend(bits_msb(FRAME_SYNC & 0x7FFF, 15));
    let header = h.bytes();
    let mut info = bits_lsb(&header);
    info.extend([0, 0]);
    let coded = conv_encode(&info, CODE);
    bits.extend(interleaver().into_iter().zip(scrambler(HEADER_BITS)).map(|(k, x)| coded[k] ^ x));
    // the header again in the slow data: eight blocks of five bytes, one with the last, and a filler; then the text and
    // the position, and all over again
    let mut slow: Vec<u8> = Vec::new();
    for block in header.chunks(5) {
        slow.push(SLOW_HEADER | block.len() as u8);
        slow.extend(block);
    }
    let turn = 3 * (SUPERFRAME - 1);
    slow.resize(turn, 0x66);
    for (k, quarter) in format!("{TEXT:<20}").as_bytes().chunks(5).enumerate() {
        slow.push(SLOW_TEXT | k as u8);
        slow.extend(quarter);
    }
    for block in format!("$$CRC{:04X},{PACKET}", fcs(PACKET.as_bytes())).as_bytes().chunks(5) {
        slow.push(SLOW_POSITION | block.len() as u8);
        slow.extend(block);
        slow.resize(slow.len().next_multiple_of(6), 0x66);
    }
    slow.resize(slow.len().next_multiple_of(turn), 0x66);
    let turns = slow.len() / turn;
    for k in 0..frames {
        bits.extend((0..VOICE_BITS).map(|_| g.bit()));
        match k % SUPERFRAME {
            0 => bits.extend(bits_msb(DATA_SYNC, 24)),
            p => bits.extend(bits_lsb(&slow[turn * (k / SUPERFRAME % turns) + 3 * (p - 1)..][..3]).iter().zip(scrambler(24)).map(|(b, x)| b ^ x)),
        }
    }
    bits.extend(bits_msb(END, 48));
    bits
}

/// A square pulse of one bit through the Gaussian filter.
fn pulse() -> Vec<f32> {
    let g = gaussian(PULSE_SPS as f64);
    // eleven points with halved ends, so that the middle falls on a sample
    let square: Vec<f32> = (0..=PULSE_SPS).map(|k| if k % PULSE_SPS == 0 { 0.5 } else { 1.0 } / PULSE_SPS as f32).collect();
    let mut p = vec![0f32; g.len() + PULSE_SPS];
    for (i, a) in g.iter().enumerate() {
        for (j, b) in square.iter().enumerate() {
            p[i + j] += a * b;
        }
    }
    p
}

pub(crate) fn synth(h: &Header, frames: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let bits = transmission(h, frames, g);
    modulate(&levels(&bits), &pulse(), 1200.0, air, g)
}

pub(crate) fn demo_header() -> Header {
    let s = |v: &str| Some(v.to_string());
    Header { flags: [0x40, 0, 0], rpt1: s("N0CALL B"), rpt2: s("N0CALL G"), urcall: s("CQCQCQ"), mycall: s("N0CALL"), suffix: s("DEMO") }
}

/// A general call through a repeater, on air from 0.15 s (a receiver needs a moment) until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let others = (64 + 15 + HEADER_BITS + 48) as f64 / SYMBOL_RATE;
    let frames = ((seconds - air.start_s - others - 0.05) / 0.02).max(1.0) as usize;
    synth(&demo_header(), frames, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::report;

    const FS: f64 = 240_000.0;

    #[test]
    fn tables_match_the_published_ones() {
        // DSTAR_SCRAMBLER_BYTES of MMDVMHost
        assert_eq!(bytes_lsb(&scrambler(72)), [0x70, 0x4F, 0x93, 0x40, 0x64, 0x74, 0x6D, 0x30, 0x2B]);
        // INTERLEAVE_TABLE_RX of MMDVM starts with bytes 0, 3, 6…, bit 0
        let t = interleaver();
        assert_eq!(t[..4], [0, 24, 48, 72]);
        let mut sorted = t.clone();
        sorted.sort();
        assert!(sorted.iter().enumerate().all(|(i, &k)| i == k), "every bit has its place");
    }

    #[test]
    fn a_header_survives_its_coding() {
        let h = demo_header();
        assert_eq!(Header::parse(&h.bytes()), Some(h.clone()));
        let mut b = h.bytes();
        b[30] ^= 1;
        assert_eq!(Header::parse(&b), None);
    }

    #[test]
    fn who_a_header_calls() {
        let to = |ur: &str| {
            let s = Header { urcall: Some(ur.to_string()), ..demo_header() }.sign();
            (s.from.unwrap(), s.group)
        };
        assert_eq!(to("CQCQCQ"), ("N0CALL/DEMO".into(), Some(true)));
        assert_eq!(to("/N0CALL"), ("N0CALL/DEMO".into(), Some(true)));
        assert_eq!(to("Q0TEST").1, Some(false));
        assert_eq!(to("REF999CL").1, None);
        assert_eq!(to("U").1, None);
        let direct = Header { rpt1: Some("DIRECT".into()), rpt2: Some("DIRECT".into()), ..demo_header() };
        assert!(direct.sign().via.is_empty());
    }

    #[test]
    fn a_transmission_from_its_start() {
        for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.3, 1000.0, 40.0), (0.3, -1000.0, -40.0)] {
            let air = Air { seconds: 2.2, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
            let x = synth(&demo_header(), 80, &air, &mut Lcg(5));
            let s = report(&x, FS, 30e3 + tuned).expect("a header");
            assert_eq!((s.modes.as_slice(), s.calls.len()), (["D-STAR"].as_slice(), 1), "{s:?}");
            let c = &s.calls[0];
            assert_eq!((c.from.as_deref(), c.to.as_deref(), c.group), (Some("N0CALL/DEMO"), Some("CQCQCQ"), Some(true)));
            assert_eq!(c.via, ["N0CALL B", "N0CALL G"]);
            assert!(c.ended && !c.emergency && c.encrypted.is_none());
            assert_eq!(c.text.as_deref(), Some(TEXT));
            assert!((c.lat.unwrap() - 52.23).abs() < 1e-4 && (c.lon.unwrap() - 21.01).abs() < 1e-4, "{c:?}");
            // 1.6 s of voice after the header
            assert!((c.first_s - 0.21).abs() < 0.02 && (c.last_s - c.first_s - 1.75).abs() < 0.03, "{c:?}");
            // the header, a sync each 0.42 s and the end
            assert_eq!(s.frames, 6);
        }
    }

    #[test]
    fn a_transmission_joined_halfway() {
        let air = Air { seconds: 3.0, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        let x = synth(&demo_header(), 130, &air, &mut Lcg(6));
        let s = report(&x[(0.4 * FS) as usize..], FS, 30e3).expect("the header in the slow data");
        assert_eq!((s.calls.len(), s.calls[0].from.as_deref()), (1, Some("N0CALL/DEMO")), "{s:?}");
        // since the first sync heard, although the names came later
        assert!(s.calls[0].ended && s.calls[0].first_s < 0.25, "{s:?}");
    }

    #[test]
    fn a_text_for_one_station_is_left_alone() {
        let air = Air { seconds: 2.2, fs: FS, offset_hz: 30e3, noise: 0.02, drift_ppm: 0.0, start_s: 0.2 };
        let h = Header { urcall: Some("Q0TEST".into()), ..demo_header() };
        let s = report(&synth(&h, 80, &air, &mut Lcg(5)), FS, 30e3).expect("a header");
        assert_eq!((s.calls.len(), s.calls[0].group, s.calls[0].text.as_deref()), (1, Some(false), None), "{s:?}");
    }

    #[test]
    fn lines_with_a_position() {
        let dprs = |packet: &str, crc: u16| place(format!("$$CRC{crc:04X},{packet}").as_bytes());
        let packet = "N0CALL>API51,DSTAR*:!1030.00S/02015.00W>";
        let crc = fcs(format!("{packet}\r").as_bytes());
        assert_eq!((dprs(packet, crc), dprs(packet, crc ^ 1)), (Some((-10.5, -20.25)), None));
        let nmea = |body: &str| place(format!("${body}*{:02X}", body.bytes().fold(0, |a, b| a ^ b)).as_bytes());
        assert_eq!(nmea("GPGGA,120000.00,1030.0000,S,02015.0000,W,1,08,1.0,100.0,M,,,,"), Some((-10.5, -20.25)));
        assert_eq!(nmea("GPRMC,120000.00,A,1030.0000,N,02015.0000,E,0.0,0.0,010126,,"), Some((10.5, 20.25)));
        // no fix, and a wrong checksum
        assert_eq!(nmea("GPGGA,120000.00,1030.0000,S,02015.0000,W,0,00,,,M,,,,"), None);
        assert_eq!(nmea("GPRMC,120000.00,V,,,,,,,010126,,"), None);
        assert_eq!(place(b"$GPRMC,120000.00,A,1030.0000,N,02015.0000,E,0.0,0.0,010126,,*00"), None);
        assert_eq!((place(b"$$CRC"), place(b"$GP"), place(b"")), (None, None, None));
    }

    #[test]
    fn upside_down_and_urgent() {
        let air = Air { seconds: 1.0, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 0.0, start_s: 0.2 };
        let h = Header { flags: [FLAG_URGENT, 0, 0], ..demo_header() };
        let x: Vec<Complex32> = synth(&h, 25, &air, &mut Lcg(7)).iter().map(|v| v.conj()).collect();
        let s = report(&x, FS, -30e3).expect("a header");
        assert!(s.calls.len() == 1 && s.calls[0].emergency && s.calls[0].ended, "{s:?}");
    }
}
