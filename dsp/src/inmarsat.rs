//! SafetyNET over Inmarsat-C: warnings, forecasts and rescue calls that satellites over the equator broadcast to ships on
//! the open sea, beyond the reach of NAVTEX, as text. They come on the common channel of an ocean region (NCS_HZ), which
//! is always on the air, as enhanced group calls. After the IMO's International SafetyNET Services Manual
//! (MSC.1/Circ.1364/Rev.2: services, priorities, areas and their units); the frame and the packets, which no public
//! standard describes, after the decoders inmarsatc (cropinghigh) and inmarsat-sniffer (alphafox02), both GPL-3 and from
//! Scytale-C, and the notes on STD-C of xng (airframes.io). The facts are theirs, the code is not.
//!
//! BPSK at 1200 symbols a second, 600 bit/s after a convolutional code (K = 7, 133 before 171 octal). A frame is 10 368
//! symbols, 8.64 s: 64 rows of 162, each beginning with a bit of the unique word sent twice; the rows are in another
//! order (23·i mod 64), and the rest is written by columns. Out of it come 640 bytes, the lowest bit first, turned over
//! four at a time by a scrambler. They hold packets with a Fletcher checksum each; the first, the bulletin board, says
//! which region and station it is and the frame's number since midnight.
//!
//! The way in: what stands over the noise around the channel and gives a line when squared; the frequency, with its drift,
//! from that line; the symbols' clock from their power; the phase from the squares of 80 symbols; the unique word, in
//! eight parts so that a phase that slipped by half a turn costs an eighth of a frame; then the code and the checksums.
//!
//! Only what goes to every ship in an area is read. Messages and calls to one ship, which share the channel, and FleetNET,
//! which is for subscribers, are passed over.

use std::collections::BTreeMap;
use std::f64::consts::TAU;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::psk;
use crate::voice::{conv_encode, viterbi};

/// The common channels: the Indian Ocean, the Atlantic's west, and the Atlantic's east and the Pacific, which can't be
/// heard at once from anywhere.
pub const NCS_HZ: [f64; 3] = [1537.10e6, 1537.70e6, 1541.45e6];

const BAUD: f64 = 1200.0;
const ROWS: usize = 64;
const COLUMNS: usize = 162;
/// Symbols in a frame.
const FRAME: usize = ROWS * COLUMNS;
pub const FRAME_S: f64 = FRAME as f64 / BAUD;
/// Frames in a day.
const DAY: u32 = 10_000;
const BYTES: usize = 640;
const UNIQUE: u64 = 0x07EA_CDDA_4E2F_28C2;
/// 133 and 171 octal, by the register of voice::conv_encode, which takes a new bit in at the bottom.
const POLYS: [u32; 2] = [0x6D, 0x4F];
const MEMORY: u32 = 6;
/// The satellites' pulses, about.
const ROLL_OFF: f64 = 0.6;

/// How far off its channel a carrier is looked for: 30 millionths, a radio without a correction.
const REACH_HZ: f64 = 46e3;
/// What is received around a channel, and what is kept of a carrier, about, Hz. The first is far more than the reach, for
/// a short filter: it sees every sample.
const WIDE: f64 = 250e3;
const NARROW: f64 = 6e3;
/// Carriers are looked for in this much at a time, s, and so many of them followed.
const LOOK_S: f64 = 1.6;
const FOLLOWED: usize = 4;
/// One that gave no frame isn't tried again for so long, s.
const REST_S: f64 = 90.0;
/// Symbols taken on either side of a frame whose place is known.
const MARGIN: usize = 80;
/// Rows whose half turn of phase is found out together.
const TOGETHER: usize = 8;
/// How much of the unique word has to be there, 0–1. Of 10 368 places in noise the best gives about 0.45.
const ENOUGH: f32 = 0.62;

// ---------- frames ----------

/// Whether the scrambler turns over each group of four bytes: 1 + x³ + x⁴ + x⁵ + x⁷.
fn turned() -> impl Iterator<Item = bool> {
    let mut r = 0x80u8;
    std::iter::repeat_with(move || {
        let out = r & 1 == 1;
        let new = (r ^ r >> 2 ^ r >> 3 ^ r >> 4) & 1;
        r = r >> 1 | new << 7;
        out
    })
}

fn scramble(bytes: &mut [u8]) {
    for (four, _) in bytes.chunks_mut(4).zip(turned()).filter(|(_, t)| *t) {
        four.iter_mut().for_each(|b| *b = !*b);
    }
}

/// What the unique word has in a row, +1 or −1.
fn unique(row: usize) -> f32 {
    if UNIQUE >> (63 - row) & 1 == 1 { 1.0 } else { -1.0 }
}

/// The bytes of a frame from its soft symbols, positive for a 1, and how strong it is: Es/N0, dB.
fn unpack(soft: &[f32]) -> (Vec<u8>, f32) {
    let mut coded = Vec::with_capacity(FRAME);
    for column in 2..COLUMNS {
        coded.extend((0..ROWS).map(|i| soft[i * 23 % ROWS * COLUMNS + column]));
    }
    let bits = viterbi(&coded, POLYS, MEMORY);
    let again = conv_encode(&bits, POLYS);
    let n = coded.len() as f32;
    let meant = |k: usize| if again[k] == 1 { coded[k] } else { -coded[k] };
    let level = (0..coded.len()).map(meant).sum::<f32>() / n;
    let noise = (0..coded.len()).map(|k| (meant(k) - level).powi(2)).sum::<f32>() / n;
    let mut bytes: Vec<u8> = bits.chunks(8).map(|c| c.iter().rev().fold(0, |v, &b| v << 1 | b)).collect();
    scramble(&mut bytes);
    (bytes, 10.0 * (level.max(1e-3).powi(2) / (2.0 * noise).max(1e-6)).log10())
}

/// The two bytes at the end of a packet that make it right.
fn checksum(packet: &[u8]) -> [u8; 2] {
    let (mut a, mut b) = (0u8, 0u8);
    for k in 0..packet.len() {
        a = a.wrapping_add(if k + 2 < packet.len() { packet[k] } else { 0 });
        b = b.wrapping_add(a);
    }
    [a.wrapping_sub(b), b.wrapping_sub(a.wrapping_mul(2))]
}

fn right(packet: &[u8]) -> bool {
    packet.len() > 2 && packet[packet.len() - 2..] == checksum(packet)
}

/// How long the packet at the beginning of `d` says it is.
fn length(d: &[u8]) -> Option<usize> {
    Some(match *d.first()? {
        0 => return None,
        b if b < 0x80 => (b & 0x0F) as usize + 1,
        b if b < 0xC0 => *d.get(1)? as usize + 2,
        _ => (*d.get(1)? as usize) << 8 | *d.get(2)? as usize + 3,
    })
}

/// The packets of a frame that are right.
fn packets(frame: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut rest = frame;
    while let Some(p) = length(rest).and_then(|n| rest.get(..n)) {
        if right(p) {
            out.push(p);
        }
        rest = &rest[p.len()..];
    }
    out
}

/// The bulletin board, a frame's first packet.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Board {
    /// Frames since midnight UTC.
    number: u16,
    /// 1: an ocean region's common channel, 2: a land station's own, 3: both in one, 4: a common channel in reserve.
    channel: u8,
    /// 0 Atlantic West, 1 Atlantic East, 2 Pacific, 3 Indian Ocean.
    region: u8,
}

fn board(p: &[u8]) -> Option<Board> {
    (p[0] == 0x7D).then(|| Board { number: u16::from_be_bytes([p[2], p[3]]), channel: p[6] >> 5, region: p[7] >> 6 })
}

// ---------- messages ----------

/// Which ships a message is for.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
pub enum Area {
    /// One of the 21 areas the seas are divided into for warnings (NAVAREA, METAREA).
    Navarea { number: u8 },
    /// A stretch of coast in one of them, and what the message is about, by NAVTEX's letters.
    Coast { number: u8, coast: char, subject: char },
    /// Degrees, and nautical miles around.
    Circle { lat: i16, lon: i16, nm: u16 },
    /// Its south-west corner, and how far it goes from there, all in degrees.
    Rectangle { lat: i16, lon: i16, north: u8, east: u8 },
}

/// The kind of a message to all ships in an area, and how long its address is. None: for somebody in particular, or not
/// text.
fn service(code: u8) -> Option<(&'static str, usize)> {
    Some(match code {
        0x00 => ("general", 3),
        0x31 => ("warning", 4),
        0x13 => ("warning", 6),
        0x04 | 0x24 => ("warning", 7),
        0x14 => ("distress", 7),
        0x34 | 0x44 => ("rescue", 7),
        _ => return None,
    })
}

/// The address, whose first byte only says the service again.
fn area(code: u8, a: &[u8]) -> Option<Area> {
    let corner = || {
        let (lat, lon) = ((a[1] & 0x7F) as i16, a[2] as i16);
        (lat <= 90 && lon <= 180).then_some((if a[1] & 0x80 != 0 { -lat } else { lat }, if a[3] & 0x80 != 0 { -lon } else { lon }))
    };
    let number = |n: u8| (1..=21).contains(&n).then_some(n);
    let letter = |b: u8| b.is_ascii_uppercase().then_some(b as char);
    match code {
        0x31 => Some(Area::Navarea { number: number(a[1])? }),
        0x13 => Some(Area::Coast { number: number(a[1])?, coast: letter(a[2] & 0x7F)?, subject: letter(a[3] & 0x7F)? }),
        0x14 | 0x24 | 0x44 => corner().map(|(lat, lon)| Area::Circle { lat, lon, nm: (a[3] as u16 & 0x7F) << 8 | a[4] as u16 }),
        0x04 | 0x34 => corner().map(|(lat, lon)| Area::Rectangle { lat, lon, north: a[3] & 0x7F, east: a[4] }),
        _ => None,
    }
}

/// A packet's piece of a message.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    code: u8,
    priority: u8,
    id: u16,
    area: Option<Area>,
    /// Its place, two to a number: a long message goes out in pairs of packets.
    place: u16,
    /// Alone under its number.
    single: bool,
    /// The place of the last one, in a packet of the last pair.
    last: Option<u16>,
    text: String,
}

/// The piece in a packet, if it goes to everybody.
fn piece(p: &[u8]) -> Option<Piece> {
    if !matches!(p[0], 0xB0..=0xB2) || p.len() < 10 {
        return None;
    }
    let (_, address) = service(p[2])?;
    let text = p.get(8 + address..p.len() - 2)?;
    // International Alphabet No. 5 is what the manual has safety information sent in
    if p[7] != 0 || p[6] == 0 {
        return None;
    }
    let pair = 2 * (p[6] as u16 - 1);
    let single = p[0] == 0xB0;
    Some(Piece {
        code: p[2],
        priority: p[3] >> 5 & 3,
        id: u16::from_be_bytes([p[4], p[5]]),
        area: area(p[2], &p[8..8 + address]),
        place: pair + (p[0] == 0xB2) as u16,
        single,
        last: (p[3] & 0x80 == 0).then_some(pair + !single as u16),
        text: text.iter().map(|b| (b & 0x7F) as char).filter(|c| *c == '\n' || (' '..='~').contains(c)).collect(),
    })
}

/// A message, or what was heard of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    /// The channel it came on, and the ocean region (Board).
    pub hz: f64,
    pub region: Option<u8>,
    pub id: u16,
    /// "warning" (forecasts too), "distress", "rescue", or "general" to all ships of the region.
    pub kind: &'static str,
    /// 0 routine, 1 safety, 2 urgency, 3 distress.
    pub priority: u8,
    pub area: Option<Area>,
    /// `[…]` where a piece is missing.
    pub text: String,
    /// When it began and when a piece of it last came, s of the stream.
    pub at_s: f64,
    pub last_s: f64,
    /// Heard from its beginning to its end.
    pub whole: bool,
    #[serde(skip)]
    code: u8,
    #[serde(skip)]
    pieces: BTreeMap<u16, Piece>,
}

impl Message {
    fn add(&mut self, p: Piece, at_s: f64) {
        self.last_s = at_s;
        self.pieces.entry(p.place).or_insert(p);
        let (mut next, mut whole, mut text) = (0, true, String::new());
        for (&place, p) in &self.pieces {
            if place != next {
                whole = false;
                text.push_str("[…]");
            }
            text.push_str(&p.text);
            next = place + 1 + p.single as u16;
        }
        let ends = self.pieces.values().find_map(|p| p.last).is_some_and(|last| self.pieces.contains_key(&last));
        if !ends {
            text.push_str("[…]");
        }
        self.whole = whole && ends;
        self.text = text.trim().to_string();
    }
}

/// A carrier that frames come on now.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OnAir {
    /// Its channel, and how far off it is, with the radio's own error.
    pub hz: f64,
    pub off_hz: f64,
    pub region: Option<u8>,
    /// Frames read, and those that were lost since.
    pub frames: u32,
    pub lost: u32,
    /// Es/N0 of the last one, dB.
    pub db: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub on_air: Vec<OnAir>,
    pub messages: Vec<Message>,
}

/// More messages than this are not kept: they are the app's by then.
const MOST: usize = 60;

// ---------- a carrier ----------

/// Soft symbols, and the sample each was taken at.
struct Symbols {
    soft: Vec<f32>,
    at: Vec<f64>,
}

/// How the frequency of a BPSK signal within `reach` of zero goes, Hz and Hz/s from the beginning: the line that its
/// square has, piece by piece, and a straight line through them that a few wrong ones don't bend.
fn course(y: &[Complex32], rate: f64, reach: f64) -> Option<(f64, f64)> {
    let y2: Vec<Complex32> = y.iter().map(|v| v * v).collect();
    let n = 4096.min(y2.len());
    let hop = (n / 2).max(1);
    let points: Vec<(f64, f64)> = (0..=(y2.len() - n) / hop)
        .map(|k| ((k * hop + n / 2) as f64 / rate, psk::line(&y2[k * hop..k * hop + n], rate, 2.0 * reach, n / 2) / 2.0))
        .collect();
    let middle = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied()
    };
    let apart = points.len() / 3;
    let slope = middle((apart.max(1)..points.len()).map(|k| (points[k].1 - points[k - apart.max(1)].1) / (points[k].0 - points[k - apart.max(1)].0)).collect()).unwrap_or(0.0);
    middle(points.iter().map(|(t, f)| f - slope * t).collect()).map(|f| (f, slope))
}

/// The symbols of a carrier near zero, and its frequency in the middle.
fn demodulate(y: &[Complex32], rate: f64) -> Option<(Symbols, f64)> {
    let sps = rate / BAUD;
    let block = (256.0 * sps) as usize;
    if y.len() < 2 * block {
        return None;
    }
    let (f, slope) = course(y, rate, 400.0)?;
    let turned: Vec<Complex32> = y
        .iter()
        .enumerate()
        .map(|(n, v)| {
            let t = n as f64 / rate;
            v * Complex32::from_polar(1.0, -((TAU * (f * t + slope * t * t / 2.0)) % TAU) as f32)
        })
        .collect();
    let mut x = psk::filtered(&turned, &crate::blind::rrc(ROLL_OFF, sps, 6));
    psk::normalise(&mut x);

    // the clock: how the power swings with the symbols, block by block
    let blocks = x.len() / block;
    let mut late: Vec<f64> = Vec::with_capacity(blocks);
    for b in 0..blocks {
        let e: Complex32 = (b * block..(b + 1) * block).map(|n| Complex32::from_polar(x[n].norm_sqr(), -(TAU * (n as f64 / sps).fract()) as f32)).sum();
        let turn = -e.arg() as f64 / TAU;
        let before = late.last().copied().unwrap_or(turn);
        late.push(before + (turn - before + 0.5).rem_euclid(1.0) - 0.5);
    }
    let late_at = |n: f64| {
        let c = (n / block as f64 - 0.5).clamp(0.0, (blocks - 1) as f64);
        let i = (c as usize).min(blocks - 1);
        let j = (i + 1).min(blocks - 1);
        late[i] + (late[j] - late[i]) * (c - i as f64)
    };
    let (mut z, mut at) = (Vec::new(), Vec::new());
    for k in 1.. {
        let n = (k as f64 + late_at(k as f64 * sps)) * sps;
        let i = n.floor() as usize;
        if n < 1.0 {
            continue;
        }
        if i + 2 >= x.len() {
            break;
        }
        // through the four samples around it
        let u = (n - i as f64) as f32;
        let (a, b, c, d) = (x[i - 1], x[i], x[i + 1], x[i + 2]);
        z.push(b + (c - a) * (0.5 * u) + (a * 2.0 - b * 5.0 + c * 4.0 - d) * (0.5 * u * u) + ((b - c) * 3.0 + d - a) * (0.5 * u * u * u));
        at.push(n);
    }

    // the phase, but for half a turn
    const AROUND: usize = 40;
    let squares: Vec<Complex32> = z.iter().map(|v| v * v).collect();
    let mut sum: Complex32 = squares.iter().take(AROUND).sum();
    let mut phase = 0f32;
    let half = std::f32::consts::PI;
    let mut soft: Vec<f32> = (0..z.len())
        .map(|k| {
            if let Some(v) = squares.get(k + AROUND) {
                sum += v;
            }
            if k > AROUND {
                sum -= squares[k - AROUND - 1];
            }
            let p = sum.arg() / 2.0;
            phase += (p - phase + half / 2.0).rem_euclid(half) - half / 2.0;
            (z[k] * Complex32::from_polar(1.0, -phase)).re
        })
        .collect();
    let level = soft.iter().map(|v| v.abs()).sum::<f32>() / soft.len().max(1) as f32;
    soft.iter_mut().for_each(|v| *v /= level.max(1e-12));
    Some((Symbols { soft, at }, f + slope * y.len() as f64 / rate / 2.0))
}

/// What the unique word gives in each group of rows when a frame begins at `start`, which may be before the symbols do.
fn groups(soft: &[f32], start: i64) -> impl Iterator<Item = (f32, usize)> + '_ {
    (0..ROWS / TOGETHER).map(move |g| {
        (g * TOGETHER..(g + 1) * TOGETHER)
            .filter_map(|row| {
                let k = usize::try_from(start + (row * COLUMNS) as i64).ok()?;
                Some((soft.get(k)? + soft.get(k + 1)?) * unique(row))
            })
            .fold((0.0, 0), |(s, n), v| (s + v, n + 1))
    })
}

/// Where a frame begins, of the places `from..to`, and how much of the unique word is there. The part of the frame before
/// it that the symbols hold counts too.
fn find(soft: &[f32], from: usize, to: usize) -> Option<(usize, f32)> {
    (from..to)
        .map(|o| {
            let (s, n) = groups(soft, o as i64).chain(groups(soft, o as i64 - FRAME as i64)).fold((0.0, 0), |(s, n), (v, k)| (s + v.abs(), n + k));
            (o, s / (2 * n).max(1) as f32)
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .filter(|(_, s)| *s >= ENOUGH)
}

/// The symbols of the frame at `start`, the right way up.
fn upright(soft: &[f32], start: usize) -> Vec<f32> {
    let signs: Vec<f32> = groups(soft, start as i64).map(|(s, _)| if s < 0.0 { -1.0 } else { 1.0 }).collect();
    (0..FRAME).map(|k| soft[start + k] * signs[k / COLUMNS / TOGETHER]).collect()
}

struct Carrier {
    /// From the middle of the channel, as it was found; and as it is.
    found_hz: f64,
    off_hz: f64,
    mixer: Mixer,
    down: ComplexDecimator,
    rate: f64,
    /// When its first sample came, s of the stream.
    since_s: f64,
    y: Vec<Complex32>,
    /// Samples dropped from the front of `y`.
    gone: u64,
    /// The sample of all at which the next frame begins.
    next: Option<f64>,
    failed: u32,
    frames: u32,
    lost: u32,
    db: f32,
    board: Option<Board>,
    /// A packet that goes on in the next ones, and how long it will be.
    going: Option<(Vec<u8>, usize)>,
}

impl Carrier {
    fn new(hz: f64, wide: f64, since_s: f64) -> Self {
        let b = ((wide / NARROW).round() as usize).max(1);
        Self {
            found_hz: hz,
            off_hz: hz,
            mixer: Mixer::new(hz, wide),
            down: narrow(wide, b),
            rate: wide / b as f64,
            since_s,
            y: Vec::new(),
            gone: 0,
            next: None,
            failed: 0,
            frames: 0,
            lost: 0,
            db: 0.0,
            board: None,
            going: None,
        }
    }

    /// Not a frame in all this time, or not a channel that has anything for everybody.
    fn useless(&self) -> bool {
        self.failed > 3 || self.board.is_some_and(|b| b.channel == 2)
    }

    /// New samples; `heard` gets the pieces of messages in them, with the time their frame began.
    fn push(&mut self, wide: &[Complex32], mut heard: impl FnMut(Piece, f64)) {
        let mut x = wide.to_vec();
        self.mixer.process(&mut x);
        self.down.process(&x, &mut self.y);
        let symbol = self.rate / BAUD;
        let (frame, margin) = (FRAME as f64 * symbol, MARGIN as f64 * symbol);
        loop {
            let from = self.next.map_or(self.gone as f64, |n| (n - margin).max(self.gone as f64));
            let to = self.next.map_or(from + 1.1 * frame, |n| n + frame + margin);
            let index = |at: f64| (at - self.gone as f64) as usize;
            if index(to) > self.y.len() {
                return;
            }
            let Some((s, f)) = demodulate(&self.y[index(from)..index(to)], self.rate) else { return };
            let place = |k: usize| from.floor() + s.at.get(k).copied().unwrap_or_else(|| s.at[0] + k as f64 * symbol);
            let found = if self.next.is_some() { find(&s.soft, 0, 2 * MARGIN) } else { find(&s.soft, 0, FRAME) };
            self.next = match found {
                Some((o, _)) if o + FRAME <= s.soft.len() => {
                    self.off_hz = self.found_hz + f;
                    let (bytes, db) = unpack(&upright(&s.soft, o));
                    let at_s = self.since_s + place(o) / self.rate;
                    if self.read(&bytes, at_s, &mut heard) {
                        (self.failed, self.frames, self.db) = (0, self.frames + 1, db);
                    } else {
                        (self.failed, self.lost) = (self.failed + 1, self.lost + 1);
                    }
                    Some(place(o + FRAME))
                }
                // it begins in what is still to come
                Some((o, _)) => Some(place(o)),
                None => {
                    // where samples went missing the frames moved, and one of them begins in the frame before this place
                    let moved = self.next.and_then(|n| {
                        let back = (n - frame + margin).max(self.gone as f64);
                        let (s, _) = demodulate(&self.y[index(back)..index(to)], self.rate)?;
                        let (o, _) = find(&s.soft, 0, ((n - margin - back).max(0.0) / symbol) as usize)?;
                        Some(back.floor() + s.at[o])
                    });
                    self.failed += 1;
                    if moved.is_none() {
                        self.going = None;
                        self.lost += (self.frames > 0) as u32;
                    }
                    // the clock keeps the place for a while; without one, on to what hasn't been looked at
                    moved.or(self.next.map(|n| n + frame).filter(|_| self.failed < 3))
                }
            };
            let keep = self.next.map_or(from + 0.5 * frame, |n| n - frame);
            let drop = ((keep - self.gone as f64).max(0.0) as usize).min(self.y.len());
            self.y.drain(..drop);
            self.gone += drop as u64;
            if self.failed > 3 {
                return;
            }
        }
    }

    /// Reads a frame; false if nothing in it is right.
    fn read(&mut self, bytes: &[u8], at_s: f64, heard: &mut impl FnMut(Piece, f64)) -> bool {
        let all = packets(bytes);
        for p in &all {
            if let Some(b) = board(p) {
                // a packet that goes on needs every frame
                if self.board.is_none_or(|was| (was.number as u32 + 1) % DAY != b.number as u32) {
                    self.going = None;
                }
                self.board = Some(b);
            }
            let inner = &p[2..p.len() - 2];
            match p[0] {
                0xBD => self.going = length(inner).map(|n| (inner.to_vec(), n)),
                0xBE => {
                    if let Some((d, _)) = &mut self.going {
                        d.extend(inner);
                    }
                }
                _ => {
                    if let Some(x) = piece(p) {
                        heard(x, at_s);
                    }
                }
            }
            // the packet inside may come without its own checksum, those around it have theirs
            if let Some((mut d, n)) = self.going.take_if(|(d, n)| d.len() + 2 >= *n) {
                d.resize(n, 0);
                if d[n - 2..] == [0, 0] || right(&d) {
                    if let Some(x) = piece(&d) {
                        heard(x, at_s);
                    }
                }
            }
        }
        !all.is_empty()
    }
}

/// From the rate of a channel to a carrier's, `b` times lower.
fn narrow(wide: f64, b: usize) -> ComplexDecimator {
    ComplexDecimator::new(lowpass(6 * b + 1, 0.45 * wide / b as f64, wide), b)
}

/// What may be a carrier of 1200 symbols a second within `reach` of the middle, the likeliest first.
fn carriers(x: &[Complex32], rate: f64, reach: f64) -> Vec<f64> {
    let n = 1024;
    let psd = psk::spectrum(x, n);
    let bin = rate / n as f64;
    let hz = |k: usize| (k as f64 - (n / 2) as f64) * bin;
    let side = (0.4 * BAUD / bin).round() as usize;
    let smooth: Vec<f32> = (0..n).map(|k| psd[k.saturating_sub(side)..(k + side + 1).min(n)].iter().sum::<f32>() / (2 * side + 1) as f32).collect();
    let floor = {
        let mut s = psd.clone();
        s.sort_by(f32::total_cmp);
        s[n / 2]
    };
    let mut order: Vec<usize> = (0..n).filter(|&k| hz(k).abs() <= reach && smooth[k] > 1.4 * floor).collect();
    order.sort_by(|&a, &b| smooth[b].total_cmp(&smooth[a]));
    let mut peaks: Vec<f64> = Vec::new();
    for k in order {
        if peaks.len() < 8 && peaks.iter().all(|p| (p - hz(k)).abs() > 2.0 * BAUD) {
            peaks.push(hz(k));
        }
    }
    let b = ((rate / NARROW).round() as usize).max(1);
    let mut out: Vec<(f64, f32)> = peaks
        .into_iter()
        .filter_map(|f| {
            let mut y = x.to_vec();
            Mixer::new(f, rate).process(&mut y);
            let mut z = Vec::new();
            narrow(rate, b).process(&y, &mut z);
            // squared, its two phases are one: a line
            z.iter_mut().for_each(|v| *v = *v * *v);
            let s = psk::spectrum(&z, 2048);
            let bin = rate / b as f64 / 2048.0;
            let near = (800.0 / bin) as usize;
            let part = &s[1024 - near..=1024 + near];
            let (k, &peak) = part.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
            let ratio = peak / (part.iter().sum::<f32>() / part.len() as f32);
            (ratio > 8.0).then(|| (f + (k as f64 - near as f64) * bin / 2.0, ratio))
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1));
    out.into_iter().map(|(f, _)| f).collect()
}

struct Channel {
    hz: f64,
    mixer: Mixer,
    down: ComplexDecimator,
    rate: f64,
    reach: f64,
    /// Samples at the lower rate so far, and those carriers are looked for in.
    samples: u64,
    looked_at: Vec<Complex32>,
    carriers: Vec<Carrier>,
    /// Where nothing came of one, and until when it rests, s.
    resting: Vec<(f64, f64)>,
}

impl Channel {
    fn new(fs: f64, center_hz: f64, hz: f64) -> Self {
        let a = ((fs / WIDE).round() as usize).max(1);
        let rate = fs / a as f64;
        // the whole of the reach has to be in the stream
        let reach = REACH_HZ.min(0.42 * rate).min(0.49 * fs - (hz - center_hz).abs());
        Self {
            hz,
            mixer: Mixer::new(hz - center_hz, fs),
            down: ComplexDecimator::new(lowpass(5 * a + 1, 0.5 * rate, fs), a),
            rate,
            reach,
            samples: 0,
            looked_at: Vec::new(),
            carriers: Vec::new(),
            resting: Vec::new(),
        }
    }

    fn push(&mut self, iq: &[Complex32], heard: &mut impl FnMut(Piece, Option<u8>, f64)) {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        let mut y = Vec::new();
        self.down.process(&x, &mut y);
        self.samples += y.len() as u64;
        let now = self.samples as f64 / self.rate;
        for c in &mut self.carriers {
            // the region is in the frame's first packet, before anything else
            let mut pieces = Vec::new();
            c.push(&y, |p, at_s| pieces.push((p, at_s)));
            for (p, at_s) in pieces {
                heard(p, c.board.map(|b| b.region), at_s);
            }
        }
        let rest = &mut self.resting;
        self.carriers.retain(|c| {
            // one that had been there may come back any time
            if c.useless() && (c.frames == 0 || c.board.is_some_and(|b| b.channel == 2)) {
                rest.push((c.found_hz, now + REST_S));
            }
            !c.useless()
        });
        rest.retain(|(_, until)| *until > now);

        // a channel has one common carrier, and once it is there nothing else is looked for
        if self.carriers.iter().any(|c| c.frames > 0) {
            self.looked_at = Vec::new();
            self.carriers.retain(|c| c.frames > 0);
            return;
        }
        self.looked_at.extend(y);
        if self.looked_at.len() < (LOOK_S * self.rate) as usize {
            return;
        }
        for hz in carriers(&std::mem::take(&mut self.looked_at), self.rate, self.reach) {
            let taken = self.carriers.iter().map(|c| c.found_hz).chain(self.resting.iter().map(|r| r.0)).any(|f| (f - hz).abs() < BAUD);
            if !taken && self.carriers.len() < FOLLOWED {
                self.carriers.push(Carrier::new(hz, self.rate, now));
            }
        }
    }
}

/// Every common channel in a stream, listened to at once.
pub struct Listener {
    fs: f64,
    samples: u64,
    channels: Vec<Channel>,
    pub summary: Summary,
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let channels = NCS_HZ.iter().filter(|hz| (*hz - center_hz).abs() < 0.46 * fs).map(|&hz| Channel::new(fs, center_hz, hz)).collect();
        Self { fs, samples: 0, channels, summary: Summary::default() }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many pieces of messages came with them.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let messages = &mut self.summary.messages;
        let mut read = 0;
        for c in &mut self.channels {
            let hz = c.hz;
            c.push(iq, &mut |p, region, at_s| {
                read += 1;
                let known = messages.iter_mut().find(|m| m.hz == hz && m.region == region && m.id == p.id && m.code == p.code && m.area == p.area);
                match known {
                    Some(m) => m.add(p, at_s),
                    None => {
                        let mut m = Message {
                            hz,
                            region,
                            id: p.id,
                            kind: service(p.code).map_or("general", |s| s.0),
                            priority: p.priority,
                            area: p.area.clone(),
                            text: String::new(),
                            at_s,
                            last_s: at_s,
                            whole: false,
                            code: p.code,
                            pieces: BTreeMap::new(),
                        };
                        m.add(p, at_s);
                        messages.push(m);
                    }
                }
            });
        }
        messages.drain(..messages.len().saturating_sub(MOST));
        self.summary.on_air = self
            .channels
            .iter()
            .flat_map(|c| c.carriers.iter().filter(|x| x.frames > 0).map(|x| (c.hz, x)))
            .map(|(hz, x)| OnAir { hz, off_hz: x.off_hz, region: x.board.map(|b| b.region), frames: x.frames, lost: x.lost, db: x.db })
            .collect();
        read
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A message to send: its service and address (Area) as they go on air.
#[derive(Clone, Copy, Debug)]
pub struct Broadcast<'a> {
    pub code: u8,
    pub priority: u8,
    pub id: u16,
    pub address: &'a [u8],
    pub text: &'a str,
}

fn sealed(mut p: Vec<u8>) -> Vec<u8> {
    p.extend([0, 0]);
    if p[0] >= 0x80 {
        p[1] = (p.len() - 2) as u8;
    }
    let sum = checksum(&p);
    let n = p.len();
    p[n - 2..].copy_from_slice(&sum);
    p
}

/// A message's packets, in pairs with `each` characters to a packet.
fn sent(b: &Broadcast, each: usize) -> Vec<Vec<u8>> {
    let halves: Vec<&[u8]> = b.text.as_bytes().chunks(each).collect();
    let pairs = halves.len().div_ceil(2);
    (0..2 * pairs)
        .map(|k| {
            let more = if k / 2 + 1 < pairs { 0x80 } else { 0 };
            let [hi, lo] = b.id.to_be_bytes();
            let mut p = vec![0xB1 + (k % 2) as u8, 0, b.code, more | b.priority << 5, hi, lo, (k / 2 + 1) as u8, 0, b.code];
            p.extend(b.address);
            p.extend(*halves.get(k).unwrap_or(&&b""[..]));
            sealed(p)
        })
        .collect()
}

/// The bulletin board of frame `number` of the day on a region's common channel.
fn opening(number: u16, channel: u8, region: u8) -> Vec<u8> {
    let [hi, lo] = number.to_be_bytes();
    sealed(vec![0x7D, 1, hi, lo, 0, 0, channel << 5, region << 6 | 44, 0x60, 0, 0, 0])
}

/// A frame's 10 368 symbols, ones and zeros.
fn framed(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes: Vec<u8> = packets.concat();
    assert!(bytes.len() < BYTES, "{} bytes in a frame", bytes.len());
    bytes.resize(BYTES, 0);
    scramble(&mut bytes);
    // the code ends where it began
    bytes[BYTES - 1] = 0;
    let bits: Vec<u8> = bytes.iter().flat_map(|b| (0..8).map(move |k| b >> k & 1)).collect();
    let coded = conv_encode(&bits, POLYS);
    let mut out = vec![0u8; FRAME];
    for i in 0..ROWS {
        let row = i * 23 % ROWS;
        let word = (UNIQUE >> (63 - row) & 1) as u8;
        out[row * COLUMNS..row * COLUMNS + 2].fill(word);
        for column in 0..COLUMNS - 2 {
            out[row * COLUMNS + 2 + column] = coded[column * ROWS + i];
        }
    }
    out
}

/// Made-up messages for the demo.
const DEMO: [Broadcast; 4] = [
    Broadcast {
        code: 0x31,
        priority: 1,
        id: 2101,
        address: &[2, 0, 0],
        text: "NAVAREA II 417/26\nBAY OF BISCAY.\nOCEAN DATA BUOY ADRIFT IN 46-12N 007-40W.\nWIDE BERTH REQUESTED.\n",
    },
    Broadcast {
        code: 0x24,
        priority: 2,
        id: 2102,
        address: &[48, 20, 0x81, 44, 0, 0],
        text: "GALE WARNING\nLOW 978 HPA NEAR 48N 021W MOVING NORTHEAST 25 KNOTS.\nWEST TO SOUTHWEST WINDS FORCE 9, LOCALLY STORM 10, WITHIN 300 NAUTICAL MILES OF THE CENTRE.\nSEA HIGH TO VERY HIGH.\n",
    },
    Broadcast {
        code: 0x14,
        priority: 3,
        id: 2103,
        address: &[41, 15, 0x80, 200, 0, 0],
        text: "DISTRESS RELAY\nSAILING YACHT DEMO ONE, TWO PERSONS ON BOARD, TAKING WATER IN 41-05N 015-20W.\nSHIPS IN THE VICINITY ARE REQUESTED TO KEEP A SHARP LOOKOUT, ASSIST IF POSSIBLE AND REPORT TO THE RESCUE CENTRE.\n",
    },
    Broadcast {
        code: 0x31,
        priority: 1,
        id: 2104,
        address: &[3, 0, 0],
        text: "METAREA III\nHIGH SEAS FORECAST FOR 24 HOURS.\nGULF OF LION: NORTHWEST 7 OR 8, DECREASING 5 OR 6 LATER. SEA ROUGH. VISIBILITY GOOD.\nBALEARIC SEA: NORTH 5 OR 6. SEA MODERATE.\n",
    },
];

/// Where the demo's channel is, from the centre: a radio's own error among it.
const DEMO_OFF_HZ: f64 = 1150.0;

/// The demo's channel around `hz` from `start_s`: a message begins every other frame.
pub fn demo(start_s: f64, seconds: f64, fs: f64) -> Vec<Complex32> {
    const SPAN: i64 = 6;
    let (first, last) = ((start_s * BAUD).floor() as i64 - SPAN, ((start_s + seconds) * BAUD).ceil() as i64 + SPAN);
    let frames = first.max(0) as usize / FRAME..=last.max(0) as usize / FRAME;
    let from = (frames.start() * FRAME) as i64;
    let bits: Vec<u8> = frames
        .flat_map(|n| {
            let mut p = vec![opening((n % DAY as usize) as u16, 1, 1)];
            let pieces = sent(&DEMO[n / 2 % DEMO.len()], 60);
            let half = pieces.len().div_ceil(2);
            p.extend_from_slice(if n % 2 == 0 { &pieces[..half] } else { &pieces[half..] });
            framed(&p)
        })
        .collect();
    let fine = 32;
    let pulse = crate::tetra::rrc(ROLL_OFF, fine, SPAN as usize);
    let mut r = crate::voice::Lcg((start_s * 1000.0) as u64 + 11);
    (0..(seconds * fs) as usize)
        .map(|i| {
            let t = start_s + i as f64 / fs;
            let k0 = (t * BAUD).floor() as i64;
            let level: f32 = (k0 - SPAN + 1..=k0 + SPAN)
                .map(|k| {
                    let bit = usize::try_from(k - from).ok().filter(|_| k >= 0).and_then(|j| bits.get(j));
                    let at = ((t * BAUD - k as f64 + SPAN as f64) * fine as f64).round() as usize;
                    bit.map_or(0.0, |b| (2.0 * *b as f32 - 1.0) * pulse.get(at).copied().unwrap_or(0.0))
                })
                .sum();
            let phase = (TAU * DEMO_OFF_HZ * t) % TAU;
            Complex32::from_polar(1.1 * level, phase as f32) + Complex32::new(0.5 * r.next(), 0.5 * r.next())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::psk::{Pass, place};

    const FS: f64 = 240e3;
    const HZ: f64 = 1541.45e6;
    const TEXT: &str = "NAVAREA XIII 88/26\nDERELICT FISHING VESSEL ADRIFT IN 21-30S 041-10W.\nDANGEROUS TO NAVIGATION.\nALL SHIPS KEEP CLEAR, AND REPORT TO THE COORDINATOR.\n";
    const WARNING: Broadcast = Broadcast { code: 0x31, priority: 1, id: 700, address: &[13, 0, 0], text: TEXT };

    /// Frames from number 100 on, each with these packets after its bulletin board, as they are heard.
    fn on_air(frames: &[Vec<Vec<u8>>], channel: u8, pass: Pass) -> Vec<Complex32> {
        let bits: Vec<u8> = frames
            .iter()
            .enumerate()
            .flat_map(|(n, packets)| {
                let mut p = vec![opening(100 + n as u16, channel, 1)];
                p.extend_from_slice(packets);
                framed(&p)
            })
            .collect();
        let symbols: Vec<Complex32> = bits.iter().map(|&b| Complex32::new(2.0 * b as f32 - 1.0, 0.0)).collect();
        place(&symbols, BAUD, ROLL_OFF, false, &pass, 3)
    }

    /// The channel 30 kHz above the centre, and the radio's error on top.
    fn heard_at(error_hz: f64, seconds: f64) -> Pass {
        Pass { seconds, fs: FS, offset_hz: 30e3 + error_hz, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 1.0, start_s: 0.3 }
    }

    fn listen(iq: &[Complex32]) -> Listener {
        let mut l = Listener::new(FS, HZ - 30e3);
        for c in iq.chunks(FS as usize / 4) {
            l.push(c);
        }
        l
    }

    /// Nothing for two frames while the listener finds its way, then the message, and one frame more.
    fn after_a_while(b: &Broadcast) -> Vec<Vec<Vec<u8>>> {
        let p = sent(b, 50);
        let (first, second) = p.split_at(p.len() / 2);
        vec![vec![], vec![], vec![], first.to_vec(), second.to_vec(), vec![]]
    }

    #[test]
    fn the_scrambler_and_the_checksum() {
        let first: Vec<u8> = turned().take(24).map(|t| t as u8).collect();
        assert_eq!(first, [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0, 1, 1]);
        // the sum of a right packet's bytes, and of its running sums, is zero
        let p = opening(5987, 1, 1);
        let (a, b) = p.iter().fold((0u8, 0u8), |(a, b), x| (a.wrapping_add(*x), b.wrapping_add(a.wrapping_add(*x))));
        assert_eq!((a, b, p.len()), (0, 0, 14));
        assert!(right(&p));
        assert_eq!(board(&p), Some(Board { number: 5987, channel: 1, region: 1 }));
    }

    #[test]
    fn a_frame_and_back() {
        let packets_in: Vec<Vec<u8>> = std::iter::once(opening(1, 1, 3)).chain(sent(&WARNING, 60)).collect();
        let soft: Vec<f32> = framed(&packets_in).iter().map(|&b| 2.0 * b as f32 - 1.0).collect();
        let (bytes, _) = unpack(&soft);
        assert_eq!(packets(&bytes), packets_in.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }

    #[test]
    fn a_warning_through_noise_an_offset_and_a_drifting_clock() {
        // Es/N0 about 3 dB: a small patch antenna
        for (error_hz, noise) in [(0.0, 1.0), (-31_300.0, 2.4), (18_250.0, 2.4)] {
            let l = listen(&on_air(&after_a_while(&WARNING), 1, Pass { doppler_hz_s: 1.5, drift_ppm: 25.0, noise, ..heard_at(error_hz, 53.0) }));
            let [m] = &l.summary.messages[..] else { panic!("{error_hz}: {:?}", l.summary) };
            assert_eq!((m.text.as_str(), m.whole, m.kind, m.priority, m.id, m.region), (TEXT.trim(), true, "warning", 1, 700, Some(1)));
            assert_eq!(m.area, Some(Area::Navarea { number: 13 }));
            assert!((m.at_s - (0.3 + 3.0 * FRAME_S)).abs() < 0.1 && (m.last_s - m.at_s - FRAME_S).abs() < 0.1, "{} {}", m.at_s, m.last_s);
            let [on] = &l.summary.on_air[..] else { panic!("{:?}", l.summary.on_air) };
            assert!((on.off_hz - error_hz - 1.5 * 45.0).abs() < 20.0 && on.frames >= 4 && on.lost == 0, "{on:?}");
            assert!(if noise > 2.0 { (1.5..5.0).contains(&on.db) } else { on.db > 8.0 }, "{on:?}");
        }
    }

    #[test]
    fn where_the_messages_go() {
        let at = |code: u8, a: &[u8]| area(code, &[&[code], a].concat());
        // the manual's own examples: 60N010W30025, 26S054W070, 67N120W23085
        assert_eq!(at(0x04, &[60, 10, 0x80 | 30, 25, 0, 0]), Some(Area::Rectangle { lat: 60, lon: -10, north: 30, east: 25 }));
        assert_eq!(at(0x24, &[0x80 | 26, 54, 0x80, 70, 0, 0]), Some(Area::Circle { lat: -26, lon: -54, nm: 70 }));
        assert_eq!(at(0x04, &[67, 120, 0x80 | 23, 85, 0, 0]), Some(Area::Rectangle { lat: 67, lon: -120, north: 23, east: 85 }));
        assert_eq!(at(0x14, &[10, 160, 0x03, 0xE7, 0, 0]), Some(Area::Circle { lat: 10, lon: 160, nm: 999 }));
        assert_eq!(at(0x13, &[1, b'C', b'E', 0, 0]), Some(Area::Coast { number: 1, coast: 'C', subject: 'E' }));
        assert_eq!(at(0x31, &[21, 0, 0]), Some(Area::Navarea { number: 21 }));
        // nowhere
        assert_eq!((at(0x31, &[22, 0, 0]), at(0x24, &[91, 0, 0, 10, 0, 0]), at(0x00, &[0, 0])), (None, None, None));
    }

    #[test]
    fn an_echo_brings_what_was_missed() {
        let p = sent(&WARNING, 30);
        assert!(p.len() == 6, "{}", p.len());
        let hear = |which: &[usize]| {
            let mut all = which.iter().map(|&k| piece(&p[k]).unwrap());
            let first = all.next().unwrap();
            let mut m = Message { hz: HZ, region: None, id: 700, kind: "warning", priority: 1, area: None, text: String::new(), at_s: 0.0, last_s: 0.0, whole: false, code: 0x31, pieces: BTreeMap::new() };
            m.add(first, 0.0);
            all.for_each(|x| m.add(x, 1.0));
            m
        };
        let half = hear(&[0, 1, 3]);
        assert!(!half.whole);
        assert_eq!(half.text, format!("{}[…]{}[…]", &TEXT[..60], &TEXT[90..120]));
        assert!(!hear(&[1, 2, 3, 4, 5]).whole && !hear(&[0, 1, 2, 3, 4]).whole);
        let whole = hear(&[0, 1, 3, 0, 1, 2, 3, 4, 5]);
        assert!(whole.whole);
        assert_eq!(whole.text, TEXT.trim());
    }

    #[test]
    fn a_message_that_goes_on_in_the_next_frame() {
        // one packet of it cut in two, wrapped in packets of their own
        let p = sent(&Broadcast { text: &TEXT[..100], ..WARNING }, 50);
        let (a, b) = p[1].split_at(20);
        let wrapped = |d: u8, part: &[u8]| sealed([&[d, 0][..], part].concat());
        // the second without the checksum that is inside
        let frames = [vec![], vec![], vec![], vec![p[0].clone(), wrapped(0xBD, a)], vec![wrapped(0xBE, &b[..b.len() - 2])], vec![]];
        let l = listen(&on_air(&frames, 1, heard_at(500.0, 53.0)));
        assert_eq!(l.summary.messages.iter().map(|m| (m.text.as_str(), m.whole)).collect::<Vec<_>>(), [(TEXT[..100].trim(), true)]);
    }

    #[test]
    fn what_is_for_one_ship_or_a_group_is_passed_over() {
        // a message to one ship, a confirmation, and a call to a group of subscribers
        let frames = [
            vec![],
            vec![],
            vec![],
            vec![
                sealed([&[0xAA, 0, 0x41, 7, 1][..], b"PRIVATE MESSAGE TO ONE SHIP"].concat()),
                sealed([&[0xA8, 0, 1, 2, 3, 0x41, 0][..], b"SHORT PRIVATE"].concat()),
                sent(&Broadcast { code: 0x02, priority: 0, id: 9, address: &[1, 2, 3, 4], text: "FOR SUBSCRIBERS OF A FLEET ONLY" }, 40).concat(),
            ],
            vec![],
        ];
        let l = listen(&on_air(&frames, 1, heard_at(0.0, 44.0)));
        assert!(l.summary.on_air[0].frames >= 3, "{:?}", l.summary);
        assert!(l.summary.messages.is_empty());
        // and a land station's own channel, which carries nothing else, isn't followed
        let l = listen(&on_air(&after_a_while(&WARNING), 2, heard_at(0.0, 53.0)));
        assert!(l.summary.on_air.is_empty() && l.summary.messages.is_empty(), "{:?}", l.summary);
    }

    #[test]
    fn half_a_turn_in_the_middle_of_a_frame() {
        let mut iq = on_air(&after_a_while(&WARNING), 1, heard_at(0.0, 53.0));
        let from = ((0.3 + 3.4 * FRAME_S) * FS) as usize;
        iq[from..].iter_mut().for_each(|v| *v = -*v);
        let l = listen(&iq);
        assert_eq!(l.summary.messages.iter().map(|m| m.whole).collect::<Vec<_>>(), [true]);
    }

    #[test]
    fn samples_that_went_missing() {
        // in the middle of the frame before the message, which is lost with them, and at its very end, where it can still
        // be read and only the next one isn't where the clock has it
        for (at, seconds, lost) in [(2.5, 3.0, 1), (2.95, 0.4, 0)] {
            let mut iq = on_air(&after_a_while(&WARNING), 1, heard_at(0.0, 53.0));
            let from = ((0.3 + at * FRAME_S) * FS) as usize;
            iq.drain(from..from + (seconds * FS) as usize);
            let l = listen(&iq);
            assert_eq!(l.summary.messages.iter().map(|m| (m.text.as_str(), m.whole)).collect::<Vec<_>>(), [(TEXT.trim(), true)], "{at}");
            assert_eq!(l.summary.on_air[0].lost, lost, "{at}");
        }
    }

    #[test]
    fn a_carrier_that_comes_back() {
        let mut frames = after_a_while(&WARNING);
        frames.extend(after_a_while(&Broadcast { id: 701, ..WARNING }));
        frames.extend([vec![], vec![]]);
        let mut iq = on_air(&frames, 1, heard_at(0.0, 121.0));
        // a hand before the antenna for a frame and a half
        let quiet = ((0.3 + 6.2 * FRAME_S) * FS) as usize..((0.3 + 7.7 * FRAME_S) * FS) as usize;
        let mut r = crate::voice::Lcg(5);
        iq[quiet].iter_mut().for_each(|v| *v = Complex32::new(r.next(), r.next()));
        let l = listen(&iq);
        assert_eq!(l.summary.messages.iter().map(|m| (m.id, m.whole)).collect::<Vec<_>>(), [(700, true), (701, true)]);
        assert!(l.summary.on_air[0].lost >= 2, "{:?}", l.summary.on_air);
    }

    #[test]
    fn nothing_out_of_noise_and_other_signals() {
        let mut r = crate::voice::Lcg(8);
        // noise, a steady carrier, and four phases at the same rate
        let mut q = crate::voice::Lcg(9);
        let four: Vec<Complex32> = (0..60_000).map(|_| Complex32::new(2.0 * q.bit() as f32 - 1.0, 2.0 * q.bit() as f32 - 1.0)).collect();
        let other = place(&four, BAUD, ROLL_OFF, false, &heard_at(-9_000.0, 40.0), 4);
        let iq: Vec<Complex32> = other
            .iter()
            .enumerate()
            .map(|(i, v)| v + Complex32::from_polar(0.2, (TAU * (34e3 * i as f64 / FS).fract()) as f32) + Complex32::new(r.next(), r.next()))
            .collect();
        let l = listen(&iq);
        assert!(l.summary.on_air.is_empty() && l.summary.messages.is_empty(), "{:?}", l.summary);
    }

    #[test]
    fn the_demo_is_read() {
        let fs = 96e3;
        let mut l = Listener::new(fs, HZ);
        for s in 0..95 {
            l.push(&demo(s as f64, 1.0, fs));
        }
        let mut whole: Vec<u16> = l.summary.messages.iter().filter(|m| m.whole).map(|m| m.id).collect();
        whole.sort();
        assert_eq!(whole, [2101, 2102, 2103, 2104], "{:#?}", l.summary);
        assert_eq!(l.summary.messages.iter().filter(|m| m.kind == "distress").count(), 1);
    }
}
