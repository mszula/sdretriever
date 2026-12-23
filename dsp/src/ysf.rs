//! Yaesu System Fusion (C4FM), the amateur voice mode: the call signs of a transmission, the repeaters it came through
//! and where the radio says it is. Voice (AMBE+2) is not decoded, and neither are the texts and pictures its data modes
//! carry.
//!
//! Four-level FSK at 4800 symbols/s (±900 and ±2700 Hz) through a root raised cosine (α 0.2). A frame is 480 symbols
//! (100 ms): 20 of sync, 100 of FICH (what kind of frame it is, 32 bits with a CRC, four Golay words and the K=5
//! rate 1/2 convolutional code) and 360 that five times alternate data (DCH) with voice. A transmission opens with a
//! header and ends with a terminator, whose DCH has the destination, the source, the downlink and the uplink station;
//! voice frames of modes 1 and 2 repeat them in turn, by frame number. The DCH has the same code, a CRC, and is
//! whitened with a PN9 sequence. The last frame numbers have the position instead: its first bytes say so, digits and
//! signs share bytes much as in APRS's Mic-E, and a sum of all bytes ends it.
//!
//! Modelled on G4KLX's MMDVMHost (YSFFICH.cpp, YSFPayload.cpp, YSFConvolution.cpp, YSFDefines.h) and checked with
//! dsd-fme's ysf.c. The position's fields are those of YSFClients (GPS.cpp). It calls the bits for north and east a
//! guess, but they and the ranges of the longitude are Mic-E's to the letter (aprs.rs). The code is our own.

use rustfft::num_complex::Complex32;

use crate::dmr::{bits_of, bytes_of, crc_ccitt, rrc, symbol_of};
use crate::voice::{Air, Fit, Lcg, PULSE_SPS, SYMBOL_RATE, Sign, Track};
use crate::voice::{bits_msb, conv_encode, golay24, modulate, name, number, viterbi};

pub const MODE: &str = "YSF";
const SYNC: u64 = 0xD4_71C9_634D;
const SYNC_SYMBOLS: usize = 20;
const FICH_SYMBOLS: usize = 100;
const FRAME_SYMBOLS: usize = 480;
/// The five parts the rest of the frame has, each with data first.
const PART_SYMBOLS: usize = 72;
/// 1 + D³ + D⁴ and 1 + D + D² + D⁴
const CODE: [u32; 2] = [0b11001, 0b10111];
const MEMORY: u32 = 4;
const SYNC_MATCH: f32 = 0.7;

const HEADER: u8 = 0;
const COMMUNICATION: u8 = 1;
const TERMINATOR: u8 = 2;

/// The frame information channel, as far as it is used.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fich {
    /// 0 header, 1 communication, 2 terminator, 3 test
    pub frame: u8,
    /// 0 general call, 1 by radio ID, 3 individual
    pub call: u8,
    pub block: u8,
    pub number: u8,
    pub total: u8,
    /// 0 voice and data mode 1, 1 data, 2 voice and data mode 2, 3 full-rate voice
    pub data: u8,
}

impl Fich {
    fn parse(b: &[u8]) -> Option<Fich> {
        let (number, total) = ((b[1] >> 3) & 7, b[1] & 7);
        let f = Fich { frame: b[0] >> 6, call: (b[0] >> 2) & 3, block: b[0] & 3, number, total, data: b[2] & 3 };
        let crc = u16::from_be_bytes([b[4], b[5]]);
        (!crc_ccitt(&b[..4], 0) == crc && f.number <= f.total).then_some(f)
    }

    fn bytes(&self) -> Vec<u8> {
        let mut b = vec![(self.frame << 6) | (self.call << 2) | self.block, (self.number << 3) | self.total, self.data, 0];
        let crc = !crc_ccitt(&b, 0);
        b.extend(crc.to_be_bytes());
        b
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Seconds into the stream.
    pub t: f64,
    pub until: f64,
    pub fich: Fich,
    pub dest: Option<String>,
    pub source: Option<String>,
    pub downlink: Option<String>,
    pub uplink: Option<String>,
    /// Latitude and longitude, degrees, with the frame that completes them.
    pub place: Option<(f64, f64)>,
    /// Its symbols in levels (±1, ±3), for the picture.
    pub levels: Vec<f32>,
}

impl Frame {
    pub(crate) fn sign(&self) -> Sign {
        let group = match self.fich.call {
            0 => Some(true),
            3 => Some(false),
            _ => None,
        };
        let mut via: Vec<String> = Vec::new();
        for r in [&self.downlink, &self.uplink].into_iter().flatten() {
            if !via.contains(r) {
                via.push(r.clone());
            }
        }
        Sign {
            mode: MODE,
            first_s: self.t,
            last_s: self.until,
            call: self.fich.frame <= TERMINATOR,
            from: self.source.clone(),
            // newer radios fill the field with asterisks for everybody
            to: self.dest.as_ref().map(|d| if d.starts_with("*****") && group != Some(false) { "ALL".into() } else { d.clone() }),
            via,
            group,
            place: self.place,
            end: self.fich.frame == TERMINATOR,
            ..Sign::default()
        }
    }
}

/// The PN9 sequence x⁹+x⁴+1 that whitens the DCH.
fn whitening(n: usize) -> Vec<u8> {
    let mut r = 0x1C9u16;
    (0..n)
        .map(|_| {
            let b = (r & 1) as u8;
            r = (r >> 1) | ((((r >> 4) ^ r) & 1) << 8);
            b
        })
        .collect()
}

/// Where the i-th coded dibit of `n` is sent: they fill a table of 20 columns by columns and leave it by rows.
fn place(i: usize, n: usize) -> usize {
    let rows = n / 20;
    i / rows + 20 * (i % rows)
}

fn undo(soft: &[f32]) -> Vec<u8> {
    let n = soft.len() / 2;
    let coded: Vec<f32> = (0..n).flat_map(|i| [soft[2 * place(i, n)], soft[2 * place(i, n) + 1]]).collect();
    viterbi(&coded, CODE, MEMORY)
}

fn read_fich(soft: &[f32]) -> Option<Fich> {
    let bits = undo(soft);
    let mut data = Vec::with_capacity(48);
    let mut wrong = 0;
    for w in bits[..96].chunks(24) {
        let w = number(w) as u32;
        let (errors, d) = (0..4096).map(|d| ((golay24(d) ^ w).count_ones(), d)).min().unwrap();
        wrong += errors;
        data.extend(bits_msb(d as u64, 12));
    }
    // each word can lose three bits; four of them at their limit are more likely noise
    (wrong <= 6).then(|| Fich::parse(&bytes_of(&data))).flatten()
}

/// The bytes of a DCH (20 or 10) when its CRC is right. The CRC covers them whitened.
fn read_dch(soft: &[f32]) -> Option<Vec<u8>> {
    let bits = undo(soft);
    let bytes = bytes_of(&bits[..bits.len() - MEMORY as usize]);
    let (data, crc) = bytes.split_at(bytes.len() - 2);
    if !crc_ccitt(data, 0) != u16::from_be_bytes([crc[0], crc[1]]) {
        return None;
    }
    let white = bytes_of(&whitening(8 * data.len()));
    Some(data.iter().zip(white).map(|(d, w)| d ^ w).collect())
}

/// The radio's position in what the frames after the names carry.
fn position(b: &[u8]) -> Option<(f64, f64)> {
    let end = b.iter().rposition(|&c| c == 0x03).filter(|&e| e >= 14)?;
    if b[..=end].iter().fold(0u8, |a, &c| a.wrapping_add(c)) != *b.get(end + 1)? || !matches!(b[1..3], [0x22, 0x62] | [0x47, 0x64]) {
        return None;
    }
    // six digits of latitude; the upper halves of the last three are north, the range of the longitude and west
    let digits = &b[5..11];
    // the last one is 10 now and then: some radios' firmware rounds up without a carry
    if !digits.iter().enumerate().all(|(k, c)| matches!(c >> 4, 3 | 5) && c & 15 <= 9 + (k == 5) as u8) {
        return None;
    }
    let two = |k: usize| (10 * (digits[k] & 15) + (digits[k + 1] & 15)) as f64;
    let high = |k: usize| digits[k] >> 4 == 5;
    let lat = two(0) + (two(2) + two(4) / 100.0) / 60.0;
    let degrees = match (high(4), b[11]) {
        (true, c @ 0x76..=0x7F) => c - 0x76,
        (true, c @ 0x6C..=0x75) => c - 0x6C + 100,
        (true, c @ 0x26..=0x6B) => c - 0x26 + 110,
        (false, c @ 0x26..=0x7F) => c - 0x26 + 10,
        _ => return None,
    };
    let minutes = match b[12] {
        c @ 0x58..=0x61 => c - 0x58,
        c @ 0x26..=0x57 => c - 0x26 + 10,
        _ => return None,
    };
    let hundredths = b[13].checked_sub(0x1C).filter(|h| *h < 100)?;
    let lon = degrees as f64 + (minutes as f64 + hundredths as f64 / 100.0) / 60.0;
    (lat <= 90.0 && two(2) < 60.0 && lon <= 180.0).then_some((if high(3) { lat } else { -lat }, if high(5) { -lon } else { lon }))
}

pub struct Decoder {
    track: Track,
    sync: Vec<f32>,
    from: f64,
    /// Data of the frames after the names, and the number the next one has to have.
    data: Vec<u8>,
    next: u8,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let sync = bits_msb(SYNC, 40).chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
        Self { track: Track::new(rate, rrc(rate / SYMBOL_RATE)), sync, from: 0.0, data: Vec::new(), next: 0 }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<Frame> {
        let mut out = Vec::new();
        for piece in audio.chunks(4096) {
            self.track.push(piece);
            let to = self.track.back(FRAME_SYMBOLS as f64);
            while let Some((at, fit)) = self.track.hunt(self.from, to, &self.sync, SYNC_MATCH) {
                self.from = at + match self.read(at, &fit) {
                    Some((mut f, data)) => {
                        f.place = self.collect(&f.fich, data);
                        out.push(f);
                        // a little before the next sync
                        (FRAME_SYMBOLS - 2) as f64 * self.track.sps
                    }
                    None => self.track.sps / 2.0,
                };
            }
            self.from = self.from.max(to);
            self.track.forget(self.from);
        }
        out
    }

    /// One more frame's data: the position, when it was the last of a turn that came whole.
    fn collect(&mut self, fich: &Fich, data: Option<Vec<u8>>) -> Option<(f64, f64)> {
        let first = if fich.data == 0 { 3 } else { 6 };
        if fich.number == first {
            self.data.clear();
            self.next = first;
        }
        let data = data.filter(|_| fich.number == self.next)?;
        self.next += 1;
        self.data.extend(data);
        (fich.number == fich.total).then(|| position(&self.data)).flatten()
    }

    /// A frame, and what it has instead of names.
    fn read(&self, at: f64, fit: &Fit) -> Option<(Frame, Option<Vec<u8>>)> {
        let sps = self.track.sps;
        let soft = |from: usize, n: usize| self.track.soft_dibits(at + from as f64 * sps, n, fit);
        let fich = read_fich(&soft(SYNC_SYMBOLS, FICH_SYMBOLS))?;
        // `n` symbols, `skip` into each of the five parts
        let dch = |skip: usize, n: usize| {
            let s: Vec<f32> = (0..5).flat_map(|k| soft(SYNC_SYMBOLS + FICH_SYMBOLS + k * PART_SYMBOLS + skip, n)).collect();
            read_dch(&s)
        };
        let until = self.track.seconds(at + FRAME_SYMBOLS as f64 * sps);
        let levels = self.track.levels(at, FRAME_SYMBOLS, &self.track.refine(at, FRAME_SYMBOLS, fit));
        let mut f = Frame { t: self.track.seconds(at), until, fich, dest: None, source: None, downlink: None, uplink: None, place: None, levels };
        let mut data = None;
        let two = |d: Option<Vec<u8>>| d.map_or((None, None), |d| (name(&d[..10]), name(&d[10..])));
        match (fich.frame, fich.data, fich.number) {
            (HEADER | TERMINATOR, ..) => {
                (f.dest, f.source) = two(dch(0, 36));
                (f.downlink, f.uplink) = two(dch(36, 36));
            }
            (COMMUNICATION, 0, 0) => (f.dest, f.source) = two(dch(0, 36)),
            (COMMUNICATION, 0, 1) => (f.downlink, f.uplink) = two(dch(0, 36)),
            (COMMUNICATION, 2, n @ 0..=3) => {
                let field = dch(0, 20).and_then(|d| name(&d));
                *[&mut f.dest, &mut f.source, &mut f.downlink, &mut f.uplink][n as usize] = field;
            }
            (COMMUNICATION, 0, 3..) => data = dch(0, 36),
            (COMMUNICATION, 2, 6..) => data = dch(0, 20),
            // data frames are left alone: MMDVMHost finds call signs in the first, dsd-fme takes them all for text
            _ => {}
        }
        Some((f, data))
    }
}

// ---------- synthesis (tests) ----------

fn encode(info: &[u8]) -> Vec<u8> {
    let mut bits = info.to_vec();
    bits.extend([0; MEMORY as usize]);
    let coded = conv_encode(&bits, CODE);
    let n = bits.len();
    let mut out = vec![0u8; 2 * n];
    for i in 0..n {
        out[2 * place(i, n)..][..2].copy_from_slice(&coded[2 * i..2 * i + 2]);
    }
    out
}

fn write_dch(data: &[u8]) -> Vec<u8> {
    let white = bytes_of(&whitening(8 * data.len()));
    let mut b: Vec<u8> = data.iter().zip(white).map(|(d, w)| d ^ w).collect();
    let crc = !crc_ccitt(&b, 0);
    b.extend(crc.to_be_bytes());
    encode(&bits_of(&b))
}

/// A position in 20 bytes, as a radio's two frames of mode 2 have them.
fn write_place(lat: f64, lon: f64) -> [u8; 20] {
    let hundredths = |v: f64| {
        let v = (v.abs() * 6000.0).round() as u32;
        (v / 6000, v / 100 % 60, v % 100)
    };
    let ((a, m, h), (d, e, i)) = (hundredths(lat), hundredths(lon));
    let mut b = [0x31, 0x22, 0x62, 0x5F, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x6C, 0x20, 0x1C, 0x20, 0x03, 0];
    for (k, v) in [a / 10, a % 10, m / 10, m % 10, h / 10, h % 10].into_iter().enumerate() {
        let high = match k {
            3 => lat >= 0.0,
            4 => !(10..100).contains(&d),
            5 => lon < 0.0,
            _ => true,
        };
        b[5 + k] = if high { 0x50 } else { 0x30 } | v as u8;
    }
    b[11] = match d {
        0..=9 => 0x76 + d,
        10..=99 => 0x26 + d - 10,
        100..=109 => 0x6C + d - 100,
        _ => 0x26 + d - 110,
    } as u8;
    b[12] = if e < 10 { 0x58 + e } else { 0x26 + e - 10 } as u8;
    b[13] = 0x1C + i as u8;
    b[19] = b[..19].iter().fold(0, |s, &c| s.wrapping_add(c));
    b
}

/// The names of a synthetic call, and where it comes from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Names {
    pub call: u8,
    pub dest: &'static str,
    pub source: &'static str,
    pub downlink: &'static str,
    pub uplink: &'static str,
    pub place: (f64, f64),
}

fn frame_bits(fich: Fich, who: &Names, g: &mut Lcg) -> Vec<u8> {
    let mut bits = bits_msb(SYNC, 40);
    let words = bits_of(&fich.bytes());
    let golay: Vec<u8> = words.chunks(12).flat_map(|w| bits_msb(golay24(number(w) as u32) as u64, 24)).collect();
    bits.extend(encode(&golay));
    let mut parts: Vec<Vec<u8>> = (0..5).map(|_| (0..2 * PART_SYMBOLS).map(|_| g.bit()).collect()).collect();
    let mut put = |skip: usize, dch: Vec<u8>| {
        for (p, d) in parts.iter_mut().zip(dch.chunks(dch.len() / 5)) {
            p[2 * skip..][..d.len()].copy_from_slice(d);
        }
    };
    let csd = |a: &str, b: &str| write_dch(format!("{a:<10}{b:<10}").as_bytes());
    let at = write_place(who.place.0, who.place.1);
    match (fich.frame, fich.data, fich.number) {
        (HEADER | TERMINATOR, ..) => {
            put(0, csd(who.dest, who.source));
            put(36, csd(who.downlink, who.uplink));
        }
        (_, 0, 0) => put(0, csd(who.dest, who.source)),
        (_, 0, 1) => put(0, csd(who.downlink, who.uplink)),
        (_, 0, 2) => put(0, csd("", "")),
        // the position first, then nothing
        (_, 0, n) => put(0, write_dch(&if n == 3 { at } else { [0; 20] })),
        (_, 2, n @ 6..) => put(0, write_dch(&at[10 * (n as usize - 6)..][..10])),
        (_, 2, n) => {
            let fields = [who.dest, who.source, who.downlink, who.uplink];
            put(0, write_dch(format!("{:<10}", fields.get(n as usize).unwrap_or(&"")).as_bytes()));
        }
        _ => {}
    }
    bits.extend(parts.concat());
    bits
}

/// A header, `frames` of voice of the given type (0 or 2) and a terminator.
pub(crate) fn synth(who: &Names, data: u8, frames: usize, air: &Air, g: &mut Lcg) -> Vec<Complex32> {
    let kind = |frame: u8, number: usize| Fich { frame, call: who.call, block: 0, number: (number % 8) as u8, total: 7, data };
    // something before the first sync, as a radio's carrier has
    let mut bits: Vec<u8> = (0..40).map(|_| g.bit()).collect();
    bits.extend(frame_bits(kind(HEADER, 0), who, g));
    for k in 0..frames {
        bits.extend(frame_bits(kind(COMMUNICATION, k), who, g));
    }
    bits.extend(frame_bits(kind(TERMINATOR, 0), who, g));
    bits.extend([0; 8]);
    let symbols: Vec<f32> = bits.chunks(2).map(|d| symbol_of((d[0] << 1) | d[1])).collect();
    modulate(&symbols, &rrc(PULSE_SPS as f64), 900.0, air, g)
}

pub(crate) const DEMO: Names =
    Names { call: 0, dest: "**********", source: "N0CALL", downlink: "N0CALL-RPT", uplink: "N0CALL-RPT", place: (52.235, 21.02) };

/// A general call through a repeater, on air from 0.15 s until just before the end.
pub fn synth_capture(seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let air = Air { seconds, fs, offset_hz, noise, drift_ppm: 0.0, start_s: 0.15 };
    let frames = ((seconds - air.start_s - 0.25) / 0.1).max(1.0) as usize;
    synth(&DEMO, 2, frames, &air, &mut Lcg(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::report;

    const FS: f64 = 240_000.0;

    #[test]
    fn tables_match_the_published_ones() {
        // WHITENING_DATA of MMDVMHost
        assert_eq!(bytes_of(&whitening(160)), [
            0x93, 0xD7, 0x51, 0x21, 0x9C, 0x2F, 0x6C, 0xD0, 0xEF, 0x0F, 0xF8, 0x3D, 0xF1, 0x73, 0x20, 0x94, 0xED, 0x1E, 0x7C, 0xD8,
        ]);
        // ENCODING_TABLE_24128
        assert_eq!([1, 2, 3, 4, 15].map(golay24), [0x18EB, 0x293E, 0x31D5, 0x4A97, 0xF684]);
        // INTERLEAVE_TABLE_9_20 (in bits there): 0, 40, 80 … 2, 42
        assert_eq!([0, 1, 2, 9, 10, 179].map(|i| 2 * place(i, 180)), [0, 40, 80, 2, 42, 358]);
    }

    #[test]
    fn both_voice_modes() {
        for data in [0, 2] {
            for (noise, tuned, drift_ppm) in [(0.02, 0.0, 0.0), (0.3, 1000.0, 40.0), (0.3, -1000.0, -40.0)] {
                let air = Air { seconds: 1.8, fs: FS, offset_hz: 30e3, noise, drift_ppm, start_s: 0.2 };
                let x = synth(&DEMO, data, 12, &air, &mut Lcg(5));
                let s = report(&x, FS, 30e3 + tuned).expect("frames");
                assert_eq!((s.modes.as_slice(), s.frames, s.calls.len()), (["YSF"].as_slice(), 14, 1), "{s:?}");
                let c = &s.calls[0];
                assert_eq!((c.from.as_deref(), c.to.as_deref(), c.group), (Some("N0CALL"), Some("ALL"), Some(true)));
                assert_eq!(c.via, ["N0CALL-RPT"]);
                assert!((c.lat.unwrap() - 52.235).abs() < 1e-4 && (c.lon.unwrap() - 21.02).abs() < 1e-4, "{c:?}");
                assert!(c.ended && (c.last_s - c.first_s - 1.4).abs() < 0.02, "{c:?}");
            }
        }
    }

    #[test]
    fn a_call_joined_halfway_and_upside_down() {
        let who = Names { call: 3, dest: "Q0TEST", source: "N0CALL", downlink: "", uplink: "", place: (-10.5, -120.25) };
        let air = Air { seconds: 2.0, fs: FS, offset_hz: 30e3, noise: 0.1, drift_ppm: 20.0, start_s: 0.0 };
        let x: Vec<Complex32> = synth(&who, 2, 16, &air, &mut Lcg(6)).iter().map(|v| v.conj()).collect();
        let s = report(&x[(0.55 * FS) as usize..], FS, -30e3).expect("frames");
        assert_eq!(s.calls.len(), 1, "{s:?}");
        let c = &s.calls[0];
        assert_eq!((c.from.as_deref(), c.to.as_deref(), c.group), (Some("N0CALL"), Some("Q0TEST"), Some(false)));
        assert!(c.via.is_empty() && c.ended);
        assert!((c.lat.unwrap() + 10.5).abs() < 1e-4 && (c.lon.unwrap() + 120.25).abs() < 1e-4, "{c:?}");
    }

    #[test]
    fn positions_in_every_range_of_longitude() {
        for (lat, lon) in [(0.0, 0.0), (10.5, 9.99), (-10.5, 10.0), (45.0, -99.5), (-45.0, 105.75), (89.5, -110.0), (1.0, 179.9)] {
            let b = write_place(lat, lon);
            let (a, o) = position(&b).expect("a place");
            assert!((a - lat).abs() < 1e-4 && (o - lon).abs() < 1e-4, "{lat} {lon}: {a} {o}");
            let mut wrong = b;
            wrong[7] ^= 1;
            assert_eq!(position(&wrong), None);
        }
        // hundredths of a minute that a radio rounded up without a carry: 0.0 and ten of them
        let mut b = write_place(0.0, 0.0);
        let end = b.iter().rposition(|&c| c == 0x03).unwrap();
        (b[10], b[end + 1]) = (b[10] + 10, b[end + 1].wrapping_add(10));
        assert!((position(&b).expect("a place").0 - 0.1 / 60.0).abs() < 1e-9);
        // a radio without GPS, as DMR2YSF has it
        let none = [0x31, 0x22, 0x62, 0x5F, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x6C, 0x20, 0x1C, 0x20, 0x03, 0x08];
        assert_eq!(none[..19].iter().fold(0u8, |a, &c| a.wrapping_add(c)), none[19]);
        assert_eq!((position(&none), position(&[]), position(&[3; 30])), (None, None, None));
    }

    #[test]
    fn the_symbol_levels() {
        crate::voice::check_levels("c4fm", 12_500.0, 1.8, |air, g| synth(&DEMO, 2, 13, air, g));
    }
}
