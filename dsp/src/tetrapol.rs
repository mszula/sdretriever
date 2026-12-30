//! TETRAPOL, the trunked radio of police, rescue services and utilities in France, Spain, Switzerland, Czechia and
//! elsewhere (PAS 0001): which network and cell a control channel belongs to, from what it tells every radio. Calls,
//! their messages and the radios' numbers are not touched; of a traffic channel only the frames are counted.
//!
//! GMSK (BT 0.25) at 8000 bit/s in frames of 20 ms: 8 bits of synchronisation and 152 of data, scrambled with one of 127
//! shifts of a sequence, or not at all. The first 52 bits and the other 100 are each a convolutional code (7, 5) whose
//! end runs into its beginning, spread over the frame by one of two tables. One table is for VHF, the other, with a sum
//! of neighbouring bits on top, for UHF. Speech has only the first 52 coded. A frame of data has 64 bits of a message
//! and a CRC-5; a message of three frames and more ends with one that is the sum of the others. Messages are HDLC with
//! its CRC-16. The base station introduces itself in the first four frames of every hundred.
//!
//! The bits are read coherently: a GMSK signal squared has two lines, whose mean is the carrier and whose phases tell the
//! clock. The tables and the fields are as in tetrapol-kit (jswo's copy), the code is our own.

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::constellation::{self, Eye};
use crate::voice::{bits_msb, conv_encode, crc_bits, number, viterbi};

pub const BAUD: f64 = 8000.0;
const SPB: usize = 4;
const RATE: f64 = BAUD * SPB as f64;
const BT: f64 = 0.25;
const HEADER: [u8; 8] = [0, 1, 1, 0, 0, 0, 1, 0];
const DATA: usize = 152;
const FRAME: usize = 8 + DATA;
/// The bits of a frame's first code. Speech has only this one, and bits without any behind it.
const FIRST: usize = 52;
const CODE: [u32; 2] = [0b111, 0b101];
/// Frames that have to pass their check, and what share of all.
const LEAST_FRAMES: usize = 8;
const LEAST_SHARE: f32 = 0.3;
/// The header has to match this well, averaged over the frames, and this share of the first code's checks has to hold.
const SYNC_MATCH: f32 = 0.7;
const CODE_MATCH: f32 = 0.7;
/// Frames that are enough to tell the scrambling.
const TRIED: usize = 40;
/// D_SYSTEM_INFO, and where it goes: to every radio, as unnumbered information.
const SYSTEM_INFO: u8 = 0x90;
const TO_ALL: [u8; 2] = [0x7F, 0xFF];
const UNNUMBERED: u8 = 0x03;
/// The most frames a message is looked for in.
const LONGEST: usize = 8;

/// Where each coded bit goes in a frame.
#[rustfmt::skip]
const SPREAD_VHF: [u8; DATA] = [
    0, 76, 38, 114, 19, 95, 57, 133, 3, 79, 41, 117, 22, 98, 60, 136, 6, 82, 44, 120, 25, 101, 63, 139,
    9, 85, 47, 123, 28, 104, 66, 142, 12, 88, 50, 126, 31, 107, 69, 145, 15, 91, 53, 129, 34, 110, 72, 148,
    18, 94, 56, 132, 37, 113, 75, 151, 2, 78, 40, 116, 21, 97, 59, 135, 5, 81, 43, 119, 24, 100, 62, 138,
    8, 84, 46, 122, 27, 103, 65, 141, 11, 87, 49, 125, 30, 106, 68, 144, 14, 90, 52, 128, 33, 109, 71, 147,
    17, 93, 55, 131, 36, 112, 74, 150, 1, 77, 39, 115, 20, 96, 58, 134, 4, 80, 42, 118, 23, 99, 61, 137,
    7, 83, 45, 121, 26, 102, 64, 140, 10, 86, 48, 124, 29, 105, 67, 143, 13, 89, 51, 127, 32, 108, 70, 146,
    16, 92, 54, 130, 35, 111, 73, 149,
];
#[rustfmt::skip]
const SPREAD_UHF: [u8; DATA] = [
    1, 77, 38, 114, 20, 96, 59, 135, 3, 79, 41, 117, 23, 99, 62, 138, 5, 81, 44, 120, 26, 102, 65, 141,
    8, 84, 47, 123, 29, 105, 68, 144, 11, 87, 50, 126, 32, 108, 71, 147, 14, 90, 53, 129, 35, 111, 74, 150,
    17, 93, 56, 132, 37, 112, 76, 148, 2, 88, 40, 115, 19, 97, 58, 133, 4, 75, 43, 118, 22, 100, 61, 136,
    7, 85, 46, 121, 25, 103, 64, 139, 10, 82, 49, 124, 28, 106, 67, 142, 13, 91, 52, 127, 31, 109, 73, 145,
    16, 94, 55, 130, 34, 113, 70, 151, 0, 80, 39, 116, 21, 95, 57, 134, 6, 78, 42, 119, 24, 98, 60, 137,
    9, 83, 45, 122, 27, 101, 63, 140, 12, 86, 48, 125, 30, 104, 66, 143, 15, 89, 51, 128, 33, 107, 69, 146,
    18, 92, 54, 131, 36, 110, 72, 149,
];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// Coded as in UHF, or as in VHF.
    pub uhf: bool,
    /// Frames of data and of speech whose check held, and all there were time for.
    pub data: u32,
    pub speech: u32,
    pub frames: u32,
    pub system: Option<System>,
    pub freq_offset_hz: f64,
    pub seconds: f32,
    #[serde(skip)]
    pub eye: Option<Eye>,
}

/// What a cell says of itself (D_SYSTEM_INFO).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct System {
    /// The cell works, but its connection to the network is down, and it does not say which network that is.
    pub cut_off: bool,
    pub country: Option<u8>,
    pub network: Option<u8>,
    pub area: Option<u8>,
    /// The part of the network under one exchange.
    pub base_network: u8,
    /// The cell: its radio switch and the base station there.
    pub switch: u8,
    pub station: u8,
}

/// The sequence that scrambles, over its period.
fn scrambler() -> [u8; 127] {
    let mut s = [1u8; 127];
    (7..127).for_each(|k| s[k] = s[k - 1] ^ s[k - 7]);
    s
}

/// Which bit before each is added to it in UHF: the one beside it, or the one beyond.
fn back(j: usize) -> usize {
    let twos = (7..=76).contains(&j) && (j - 7) % 3 == 0 || (83..=149).contains(&j) && (j - 83) % 3 == 0;
    1 + twos as usize
}

// ---------- from samples to bits ----------

/// The bits of a signal at `RATE`: positive for a 0, counted from the first one the signal has whole. And the carrier's
/// offset, Hz, and when bit 0 is, in samples.
struct Bits {
    soft: Vec<f32>,
    off_hz: f64,
    start: f64,
}

fn read_bits(x: &[Complex32]) -> Option<Bits> {
    const BLOCK: usize = 1 << 14;
    const PART: usize = 100 * SPB * 8;
    if x.len() < 4 * PART {
        return None;
    }
    let squared: Vec<Complex32> = x.iter().map(|v| v * v / v.norm_sqr().max(1e-20).sqrt()).collect();
    // the two lines, half a bit rate either side of twice the carrier
    let n = BLOCK.min(x.len().next_power_of_two() / 2);
    let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(2 * n);
    let win = crate::sweep::hann(n);
    let mut power = vec![0f32; 2 * n];
    let mut starts: Vec<usize> = (0..=x.len() - n).step_by(n / 2).collect();
    starts.truncate(16);
    for &s in &starts {
        let mut b: Vec<Complex32> = squared[s..s + n].iter().zip(&win).map(|(v, w)| v * *w).collect();
        b.resize(2 * n, Complex32::default());
        fft.process(&mut b);
        power.iter_mut().zip(&b).for_each(|(p, v)| *p += v.norm_sqr());
    }
    let bin = RATE / (2 * n) as f64;
    let half = (BAUD / 2.0 / bin).round() as i64;
    let at = |k: i64| power[k.rem_euclid(2 * n as i64) as usize] as f64;
    let both = |k: i64| (at(k - half) * at(k + half)).sqrt();
    let reach = (2.0 * 2_000.0 / bin) as i64;
    let k = (-reach..=reach).max_by(|&a, &b| both(a).total_cmp(&both(b)))?;
    let (l, c, h) = (both(k - 1), both(k), both(k + 1));
    let twice = (k as f64 + 0.5 * (l - h) / (l - 2.0 * c + h).min(-1e-30)) * bin;
    // each line along the capture, in parts that overlap by half: the phase of the carrier, and the time of the bits
    let line = |sign: f64, from: usize| -> Complex64 {
        let w = -std::f64::consts::TAU * (twice + sign * BAUD / 2.0) / RATE;
        let (mut z, step) = (Complex64::from_polar(1.0, w * from as f64), Complex64::from_polar(1.0, w));
        squared[from..from + PART]
            .iter()
            .map(|v| {
                let r = Complex64::new(v.re as f64, v.im as f64) * z;
                z *= step;
                r
            })
            .sum()
    };
    use std::f64::consts::{PI, TAU};
    let mut course: Vec<(f64, f64, f64)> = Vec::new(); // middle, twice the phase, time
    for from in (0..=x.len() - PART).step_by(PART / 2) {
        let (a, b) = (line(1.0, from).arg(), line(-1.0, from).arg());
        let (mut phase, mut time) = ((a + b) / 2.0, (b - a) / TAU * SPB as f64);
        if let Some(&(_, p, t)) = course.last() {
            // the same from one part to the next: a whole bit later is half a turn of the squared carrier
            let bits = ((t - time) / SPB as f64).round();
            time += bits * SPB as f64;
            phase += bits * PI;
            phase += ((p - phase) / TAU).round() * TAU;
        }
        course.push((from as f64 + PART as f64 / 2.0, phase, time));
    }
    let place = |t: f64| {
        let i = course.partition_point(|c| c.0 < t).clamp(1, course.len() - 1);
        let (a, b) = (course[i - 1], course[i]);
        let f = (t - a.0) / (b.0 - a.0);
        (a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f)
    };
    let (reach, turn) = (1.25 * SPB as f64, -PI * twice / RATE);
    let count = ((x.len() as f64 - 4.0 * SPB as f64) / SPB as f64) as usize;
    let first = 2.0 * SPB as f64;
    let mut soft = Vec::with_capacity(count);
    for k in 0..count {
        let nominal = first + (k * SPB) as f64;
        let (phase, time) = place(nominal);
        let t = nominal + time;
        let (i, j) = ((t - reach).ceil().max(0.0) as usize, ((t + reach).floor().max(0.0) as usize).min(x.len() - 1));
        let sum: Complex32 = (i..=j).map(|n| x[n] * Complex32::from_polar((PI * (n as f64 - t) / (2.0 * reach)).cos() as f32, (turn * n as f64 % TAU) as f32)).sum();
        // a quarter of a turn a bit undone; the squared lines have their phases at sample 0, where the bits' time is `time`
        let quarter = PI / 2.0 * (nominal / SPB as f64 % 4.0);
        soft.push((sum * Complex32::from_polar(1.0, (quarter - phase / 2.0) as f32)).re);
    }
    Some(Bits { soft, off_hz: twice / 2.0, start: first + place(first).1 })
}

// ---------- frames ----------

/// One frame's bits after the header, positive for a 0, brought from the air to the order of the code.
fn untangle(air: &[f32], scramble: Option<&[u8]>, uhf: bool) -> [f32; DATA] {
    let mut b = [0f32; DATA];
    for (j, v) in b.iter_mut().enumerate() {
        *v = if scramble.is_some_and(|s| s[j % 127] == 1) { -air[j] } else { air[j] };
    }
    if uhf {
        for j in (1..DATA).rev() {
            let (p, q) = (b[j], b[j - back(j)]);
            b[j] = p.abs().min(q.abs()) * p.signum() * q.signum();
        }
    }
    let table = if uhf { &SPREAD_UHF } else { &SPREAD_VHF };
    table.map(|at| b[at as usize])
}

/// The sequence from shift `s` on, twice round.
fn shifted(sequence: &[u8; 127], s: usize) -> Vec<u8> {
    (0..127).map(|k| sequence[(k + s) % 127]).collect()
}

/// Checks of the first code that hold, of 26: its second output through the first polynomial and the other way round give
/// the same.
fn holds(coded: &[f32]) -> usize {
    let n = FIRST / 2;
    let bit = |k: usize, which: usize| (coded[2 * (k % n) + which] < 0.0) as u8;
    (0..n).filter(|&k| bit(k + 2, 0) ^ bit(k, 0) ^ bit(k + 2, 1) ^ bit(k + 1, 1) ^ bit(k, 1) == 0).count()
}

/// The bits of a code that runs in a circle: decoded with its end before its beginning and the other way round.
fn circle(coded: &[f32]) -> Vec<u8> {
    const MORE: usize = 32;
    let soft: Vec<f32> = coded.iter().cycle().skip(coded.len() - MORE).take(coded.len() + 2 * MORE).map(|v| -v).collect();
    viterbi(&soft, CODE, 2)[MORE / 2..][..coded.len() / 2].to_vec()
}

enum Frame {
    /// Which part of a message it is, and 64 bits of it.
    Data(u8, Vec<u8>),
    Speech,
}

fn frame(coded: &[f32]) -> Option<Frame> {
    let mut b = circle(&coded[..FIRST]);
    if b[0] == 0 {
        return (crc_bits(&b[..23], 3, 0b011, 0) as u64 ^ 7 == number(&b[23..26])).then_some(Frame::Speech);
    }
    b.extend(circle(&coded[FIRST..]));
    (crc_bits(&b[..69], 5, 0b00101, 0) as u64 == number(&b[69..74])).then(|| Frame::Data(b[1] | b[2] << 1, b[3..67].to_vec()))
}

/// The octets of a message that ends with the last of `frames` and takes them all, if its CRC holds. One of a message of
/// three frames and more may be missing: the last is the sum of the others.
fn message(frames: &[Option<(u8, &[u8])>]) -> Option<Vec<u8>> {
    let n = frames.len();
    let lost = frames.iter().filter(|f| f.is_none()).count();
    let part = |i: usize| frames[i].map(|f| f.0);
    let whole = match n {
        1 => part(0) == Some(0),
        2 => (part(0), part(1)) == (Some(1), Some(3)),
        _ => part(0).is_none_or(|p| p == 1) && part(n - 1) == Some(1) && lost <= 1,
    };
    if !whole {
        return None;
    }
    let mut parts: Vec<Vec<u8>> = frames.iter().map(|f| f.map_or(vec![0; 64], |f| f.1.to_vec())).collect();
    if n > 2 {
        let sum = (0..64).map(|k| parts.iter().fold(0, |a, p| a ^ p[k])).collect();
        match frames.iter().position(|f| f.is_none()) {
            Some(i) => parts[i] = sum,
            None if sum.iter().any(|b| *b == 1) => return None,
            None => {}
        }
        parts.pop();
    }
    // the first bit of an octet is its lowest
    let octets: Vec<u8> = parts.concat().chunks_exact(8).map(|c| c.iter().rev().fold(0, |a, b| a << 1 | b)).collect();
    let end = octets.len() - 2;
    (crate::aprs::fcs(&octets[..end]) == u16::from_le_bytes([octets[end], octets[end + 1]])).then(|| octets[..end].to_vec())
}

/// What a cell says of itself, from a message to all.
fn system(m: &[u8]) -> Option<System> {
    // address, command, then a header of one or two octets
    if m.len() < 6 || m[..2] != TO_ALL || m[2] & 0xEF != UNNUMBERED || m[3] & 0xC0 != 0 {
        return None;
    }
    let t = m.get(5..)?;
    if t[0] != SYSTEM_INFO || t.len() < 9 {
        return None;
    }
    // two ways to share ten bits between the switch and the station
    let cell = |kind: u8, six: u8, four: u8| match kind {
        0 => Some((four, six)),
        1 => Some((six, four)),
        _ => None,
    };
    if t[1] >> 5 != 0 {
        let (switch, station) = cell(t[2] >> 6, t[2] & 63, t[1] & 15)?;
        return Some(System { cut_off: true, country: None, network: None, area: None, base_network: t[3], switch, station });
    }
    let (switch, station) = cell(t.get(7)? >> 6, t[7] & 63, t[8] >> 4)?;
    Some(System { cut_off: false, country: Some(t[3]), network: Some(t[4] >> 4), area: Some(t[5] & 63), base_network: t[6], switch, station })
}

/// The channel `offset_hz` from the centre of a capture.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    if fs < RATE || offset_hz.abs() + 9e3 > fs / 2.0 {
        return None;
    }
    let x = crate::filter::cut_out(iq.len(), fs, offset_hz, (5e3, 8e3), RATE, |at, out| out.copy_from_slice(&iq[at..at + out.len()]));
    let bits = read_bits(&x)?;
    let count = |p: usize| (bits.soft.len() - p) / FRAME;
    if bits.soft.len() < FRAME * (LEAST_FRAMES + 1) {
        return None;
    }
    // where the frames begin; upside down (a radio's own transmission, or a spectrum turned over) every other bit changes
    let turned = |k: usize, over: bool| if over && k % 2 == 1 { -bits.soft[k] } else { bits.soft[k] };
    let matched = |at: usize, over: bool| {
        let (mut sum, mut all) = (0f32, 1e-20f32);
        for (i, &h) in HEADER.iter().enumerate() {
            let v = turned(at + i, over);
            sum += if h == 0 { v } else { -v };
            all += v.abs();
        }
        sum / all
    };
    let (at, over, share) = (0..FRAME)
        .flat_map(|p| [(p, false), (p, true)])
        .map(|(p, over)| (p, over, (0..count(p)).map(|m| matched(p + m * FRAME, over).abs()).sum::<f32>() / count(p) as f32))
        .max_by(|a, b| a.2.total_cmp(&b.2))?;
    if share < SYNC_MATCH {
        return None;
    }
    let frames: Vec<Vec<f32>> = (0..count(at))
        .map(|m| {
            let from = at + m * FRAME;
            let sign = matched(from, over).signum();
            (8..FRAME).map(|i| sign * turned(from + i, over)).collect()
        })
        .collect();
    // the scrambling and the band, by the code's checks
    let sequence = scrambler();
    let tried = &frames[..frames.len().min(TRIED)];
    let (scramble, uhf, held) = std::iter::once(None)
        .chain((1..=127).map(Some))
        .flat_map(|s| [(s, false), (s, true)])
        .map(|(s, uhf)| {
            let s = s.map(|s| shifted(&sequence, s));
            let held: usize = tried.iter().map(|f| holds(&untangle(f, s.as_deref(), uhf))).sum();
            (s, uhf, held)
        })
        .max_by_key(|c| c.2)?;
    if (held as f32) < CODE_MATCH * (tried.len() * FIRST / 2) as f32 {
        return None;
    }
    let read: Vec<Option<Frame>> = frames.iter().map(|f| frame(&untangle(f, scramble.as_deref(), uhf))).collect();
    let speech = read.iter().filter(|f| matches!(f, Some(Frame::Speech))).count();
    let data = read.iter().filter(|f| matches!(f, Some(Frame::Data(..)))).count();
    if data + speech < LEAST_FRAMES || ((data + speech) as f32) < LEAST_SHARE * read.len() as f32 {
        return None;
    }
    let parts: Vec<Option<(u8, &[u8])>> = read.iter().map(|f| if let Some(Frame::Data(n, b)) = f { Some((*n, b.as_slice())) } else { None }).collect();
    let system = (1..=parts.len()).find_map(|end| (1..=LONGEST.min(end)).find_map(|n| system(&message(&parts[end - n..end])?)));
    // the frequency over the runs of frames that held
    let f = constellation::frequency(&x);
    let sample = |m: usize| ((bits.start as usize) + (at + m * FRAME) * SPB).min(f.len());
    let mut good: Vec<&[f32]> = Vec::new();
    let mut m = 0;
    for run in read.chunk_by(|a, b| a.is_some() == b.is_some()) {
        if run[0].is_some() {
            good.push(&f[sample(m)..sample(m + run.len().min(20))]);
        }
        m += run.len();
    }
    good.truncate(8);
    Some(Report {
        uhf,
        data: data as u32,
        speech: speech as u32,
        frames: read.len() as u32,
        system,
        freq_offset_hz: offset_hz + bits.off_hz,
        eye: constellation::eye("gmsk", &good, SPB as f64, BT, Some(RATE / std::f64::consts::TAU)),
        seconds: (iq.len() as f64 / fs) as f32,
    })
}

// ---------- synthesis (tests and the demo) ----------

/// A made-up cell.
#[derive(Clone, Copy, Debug)]
pub struct SynthCell {
    pub uhf: bool,
    /// The scrambling, 0 for none.
    pub scramble: usize,
    pub country: u8,
    pub network: u8,
    pub area: u8,
    pub base_network: u8,
    pub switch: u8,
    pub station: u8,
    pub cut_off: bool,
}

pub const DEMO: SynthCell = SynthCell { uhf: true, scramble: 57, country: 250, network: 9, area: 21, base_network: 200, switch: 13, station: 42, cut_off: false };

/// Runs of 64 bits as frames of one message, the sum of them behind three or more, by which part each is.
fn cut(octets: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let bits: Vec<u8> = octets.iter().flat_map(|o| (0..8).map(move |i| o >> i & 1)).collect();
    let mut parts: Vec<Vec<u8>> = bits.chunks_exact(64).map(<[u8]>::to_vec).collect();
    if parts.len() > 2 {
        parts.push((0..64).map(|k| parts.iter().fold(0, |a, p| a ^ p[k])).collect());
    }
    let last = parts.len() - 1;
    parts.into_iter().enumerate().map(|(i, p)| (if last == 0 { 0 } else if i == 0 || i == last && last > 1 { 1 } else if last == 1 { 3 } else { 2 + (i % 2 == 0) as u8 }, p)).collect()
}

impl SynthCell {
    /// D_SYSTEM_INFO behind its headers, with its CRC, filled up to whole frames.
    fn introduction(&self) -> Vec<u8> {
        let (kind, six, four) = if self.station < 64 && self.switch < 16 { (0, self.station, self.switch) } else { (1, self.switch, self.station) };
        let said = if self.cut_off {
            vec![SYSTEM_INFO, 2 << 5 | four, kind << 6 | six, self.base_network, 0, 0, 0, 0, 0]
        } else {
            let (net, cell) = (self.network << 4 | 2, kind << 6 | six);
            vec![SYSTEM_INFO, 0, 0, self.country, net, self.area, self.base_network, cell, four << 4, 0, 0, 0, 0, 0, 0, 0, 0]
        };
        let mut m = TO_ALL.to_vec();
        m.extend([UNNUMBERED, 1, said.len() as u8]);
        m.extend(said);
        let whole = (m.len() + 2).next_multiple_of(8) - 2;
        m.resize(whole, 0);
        let crc = crate::aprs::fcs(&m);
        m.extend(crc.to_le_bytes());
        m
    }

    /// The bits of frames `from`.. on air: the cell's introduction at the head of every hundred, random data between,
    /// or speech all along.
    fn bits(&self, from: usize, frames: usize, speech: bool, next: &mut impl FnMut() -> u8) -> Vec<u8> {
        let (sequence, table) = (scrambler(), if self.uhf { &SPREAD_UHF } else { &SPREAD_VHF });
        let introduction = cut(&self.introduction());
        let mut out = Vec::new();
        for m in from..from + frames {
            let mut coded;
            if speech {
                let mut b: Vec<u8> = std::iter::once(0).chain((1..23).map(|_| next())).collect();
                b.extend(bits_msb(crc_bits(&b, 3, 0b011, 0) as u64 ^ 7, 3));
                coded = around(&b);
                coded.extend((FIRST..DATA).map(|_| next()));
            } else {
                let (part, data) = introduction.get(m % 100).cloned().unwrap_or_else(|| (0, (0..64).map(|_| next()).collect()));
                let mut b = vec![1, part & 1, part >> 1];
                b.extend(data);
                b.extend([0, 0]);
                b.extend(bits_msb(crc_bits(&b, 5, 0b00101, 0) as u64, 5));
                b.extend([0, 0]);
                coded = around(&b[..FIRST / 2]);
                coded.extend(around(&b[FIRST / 2..]));
            }
            let mut air = vec![0u8; DATA];
            table.iter().zip(&coded).for_each(|(&at, &b)| air[at as usize] = b);
            if self.uhf {
                (1..DATA).for_each(|j| air[j] ^= air[j - back(j)]);
            }
            if self.scramble > 0 {
                air.iter_mut().enumerate().for_each(|(j, b)| *b ^= sequence[(j + self.scramble) % 127]);
            }
            out.extend(HEADER);
            out.extend(air);
        }
        out
    }

    /// `seconds` of the channel from `t0` on, `offset_hz` from the centre of a capture at `fs`, by a clock `ppm` fast.
    #[allow(clippy::too_many_arguments)]
    pub fn on_air(&self, speech: bool, t0: f64, seconds: f64, fs: f64, offset_hz: f64, ppm: f64, amp: f32, seed: u64) -> Vec<Complex32> {
        let mut g = crate::voice::Lcg(seed);
        let from = (t0 * BAUD / FRAME as f64) as usize;
        let bits = self.bits(from, (seconds * BAUD * 1.001) as usize / FRAME + 3, speech, &mut || g.bit());
        modulate(&bits, t0 * BAUD - (from * FRAME) as f64 + 2.0, seconds, fs, offset_hz, ppm, amp)
    }
}

/// Bits as GMSK, from `start` bits in: one unlike the one before raises the frequency, one like it lowers it.
fn modulate(bits: &[u8], start: f64, seconds: f64, fs: f64, offset_hz: f64, ppm: f64, amp: f32) -> Vec<Complex32> {
    const STEPS: usize = 64;
    let level: Vec<f64> = (0..bits.len()).map(|k| if k > 0 && bits[k] != bits[k - 1] { 1.0 } else { -1.0 }).collect();
    let pulse: Vec<f64> = (0..=4 * STEPS).map(|i| constellation::gaussian_pulse(BT, i as f64 / STEPS as f64 - 2.0)).collect();
    let rate = BAUD * (1.0 + ppm * 1e-6) / fs;
    let mut phase = 1f64;
    (0..(seconds * fs) as usize)
        .map(|i| {
            let t = start + i as f64 * rate;
            let near = t as usize;
            let f: f64 = (near.saturating_sub(2)..(near + 3).min(level.len()))
                .map(|k| (k, t - k as f64 + 1.5))
                .filter(|(_, tau)| (0.0..4.0).contains(tau))
                .map(|(k, tau)| level[k] * pulse[(tau * STEPS as f64) as usize])
                .sum();
            phase = (phase + std::f64::consts::TAU * (offset_hz + BAUD / 4.0 * f) / fs) % std::f64::consts::TAU;
            Complex32::from_polar(amp, phase as f32)
        })
        .collect()
}

/// The convolutional code in a circle.
fn around(b: &[u8]) -> Vec<u8> {
    let twice: Vec<u8> = b[b.len() - 2..].iter().chain(b).copied().collect();
    conv_encode(&twice, CODE)[4..].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;

    /// The noise in the channel's 10 kHz.
    fn noisy(mut x: Vec<Complex32>, fs: f64, snr_db: f32, seed: u64) -> Vec<Complex32> {
        let sigma = (fs / 10e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(seed);
        x.iter_mut().for_each(|v| *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma));
        x
    }

    const VHF: SynthCell = SynthCell { uhf: false, scramble: 0, country: 7, network: 3, area: 62, base_network: 1, switch: 50, station: 9, cut_off: false };

    fn told(c: &SynthCell) -> System {
        let some = |v: u8| (!c.cut_off).then_some(v);
        System { cut_off: c.cut_off, country: some(c.country), network: some(c.network), area: some(c.area), base_network: c.base_network, switch: c.switch, station: c.station }
    }

    #[test]
    fn the_tables_take_every_bit_once() {
        for table in [SPREAD_VHF, SPREAD_UHF] {
            let mut t = table.to_vec();
            t.sort_unstable();
            assert!(t.iter().enumerate().all(|(i, &v)| i == v as usize));
        }
        assert_eq!((1..DATA).filter(|&j| back(j) == 2).count(), 47);
        // the scrambler's period, and its start as published
        let s = scrambler();
        assert_eq!(s[..16], [1, 1, 1, 1, 1, 1, 1, 0, 1, 0, 1, 0, 1, 0, 0, 1]);
        assert_eq!(s.iter().map(|&b| b as u32).sum::<u32>(), 64);
    }

    #[test]
    fn frames_come_back_from_their_coding() {
        for c in [DEMO, VHF] {
            let mut g = crate::voice::Lcg(3);
            let bits = c.bits(0, 12, false, &mut || g.bit());
            let s = (c.scramble > 0).then(|| shifted(&scrambler(), c.scramble));
            let frames: Vec<Frame> = bits
                .chunks_exact(FRAME)
                .map(|f| f[8..].iter().map(|&b| 1.0 - 2.0 * b as f32).collect::<Vec<f32>>())
                .map(|f| untangle(&f, s.as_deref(), c.uhf))
                .map(|f| {
                    assert_eq!(holds(&f), 26);
                    frame(&f).expect("a frame")
                })
                .collect();
            let mut parts: Vec<Option<(u8, &[u8])>> = frames.iter().map(|f| if let Frame::Data(n, b) = f { Some((*n, b.as_slice())) } else { None }).collect();
            // three frames and their sum, of which any may be lost but that one
            assert_eq!(system(&message(&parts[..4]).unwrap()), Some(told(&c)));
            parts[1] = None;
            assert_eq!(system(&message(&parts[..4]).unwrap()), Some(told(&c)));
            parts[2] = None;
            assert_eq!(message(&parts[..4]), None);
        }
    }

    #[test]
    fn a_control_channel_is_read_through_noise_offset_and_drift() {
        for (i, (c, snr_db)) in [(DEMO, 14.0), (VHF, 10.0), (SynthCell { cut_off: true, scramble: 127, ..DEMO }, 14.0)].into_iter().enumerate() {
            let (fs, off, ppm) = [(240e3, 31e3, 20.0), (96e3, -7.3e3, -40.0), (2.28e6, 250e3, 5.0)][i];
            let x = noisy(c.on_air(false, 1.7, 1.5, fs, off, ppm, 1.0, 5 + i as u64), fs, snr_db, 3);
            let r = report(&x, fs, off + [700.0, -900.0, 300.0][i]).unwrap_or_else(|| panic!("{i}"));
            assert_eq!((r.uhf, r.speech, r.system), (c.uhf, 0, Some(told(&c))), "{} of {}", r.data, r.frames);
            assert!(r.data as f32 > 0.8 * r.frames as f32 && r.frames >= 72, "{} of {}", r.data, r.frames);
            assert!((r.freq_offset_hz - off).abs() < 5.0, "{}", r.freq_offset_hz - off);
            assert!(r.eye.is_some());
        }
    }

    #[test]
    fn its_eye_is_open_in_a_clean_channel() {
        let fs = 96e3;
        for c in [DEMO, VHF] {
            let e = report(&noisy(c.on_air(false, 1.7, 1.5, fs, 1e3, 10.0, 1.0, 5), fs, 35.0, 3), fs, 1e3).and_then(|r| r.eye).expect("an eye");
            assert!((e.deviation_hz.unwrap() / 2000.0 - 1.0).abs() < 0.03 && e.error < 0.1, "{:?} {}", e.deviation_hz, e.error);
        }
    }

    #[test]
    fn speech_is_only_counted_and_the_spectrum_may_be_turned_over() {
        let fs = 96e3;
        let x: Vec<Complex32> = noisy(DEMO.on_air(true, 0.3, 1.0, fs, 4e3, 0.0, 1.0, 8), fs, 15.0, 4).iter().map(|v| v.conj()).collect();
        let r = report(&x, fs, -4e3).expect("speech");
        assert_eq!((r.data, r.system), (0, None));
        assert!(r.speech as f32 > 0.8 * r.frames as f32, "{} of {}", r.speech, r.frames);
    }

    #[test]
    fn nothing_in_noise_or_in_other_gmsk() {
        let fs = 96e3;
        let mut r = Rng(9);
        let noise: Vec<Complex32> = (0..(1.5 * fs) as usize).map(|_| Complex32::new(r.gauss(), r.gauss())).collect();
        assert_eq!(report(&noise, fs, 0.0), None);
        // bits at random, and the header with bits at random behind it
        let carrier: Vec<Complex32> = (0..(1.5 * fs) as usize).map(|i| Complex32::from_polar(1.0, i as f32 * 0.1)).collect();
        assert_eq!(report(&noisy(carrier, fs, 20.0, 1), fs, 0.0), None);
        for headed in [false, true] {
            let bits: Vec<u8> = (0..13_000).map(|k| if headed && k % FRAME < 8 { HEADER[k % FRAME] } else { (r.next() < 0.5) as u8 }).collect();
            assert_eq!(report(&noisy(modulate(&bits, 3.0, 1.5, fs, 0.0, 0.0, 1.0), fs, 20.0, 2), fs, 0.0), None);
        }
    }

    #[test]
    #[ignore = "prints how many frames survive the noise"]
    fn frames_that_hold_by_noise() {
        for c in [VHF, DEMO] {
            for snr in [-2.0, 0.0, 2.0, 4.0, 8.0, 14.0, 20.0, 40.0] {
                let fs = 96e3;
                let x = noisy(c.on_air(false, 1.7, 1.5, fs, 1e3, 10.0, 1.0, 5), fs, snr, 3);
                println!("uhf {} {snr} dB: {:?}", c.uhf, report(&x, fs, 1.2e3).map(|r| (r.data, r.frames, r.system.is_some(), r.freq_offset_hz, r.eye.map(|e| (e.deviation_hz, e.error)))));
            }
        }
    }
}
