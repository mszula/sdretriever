//! The pictures of MSU-MR, the scanner of the Meteor-M satellites, as LRPT carries them (`meteor.rs` reads the frames
//! and puts their packets together). Each channel goes as strips of 8 lines, 1568 pixels across, in packets of 14
//! blocks of 8×8; the packet's application (APID 64 to 69) is the channel (1 to 6). The blocks are coded like baseline
//! JPEG without its markers: the standard luminance tables of Huffman codes, a DC difference from the block before,
//! from zero at each packet, the AC coefficients in zig-zag order, and the standard luminance quantisation table scaled
//! by the packet's quality factor as libjpeg scales it. One loop of the packet counter is a strip in every channel sent
//! and a packet of telemetry, so the counter places each strip, and one that was lost stays black.
//!
//! After a packet's primary header: the time (8 octets), the number of its first block (1, a multiple of 14), the scan
//! header (2), the segment header (2, 0xFFF0 when a quality factor follows) and that factor (1); the compressed blocks
//! come next. From descriptions of the format and ITU T.81 (Annex K for the tables); the code is our own. The tables,
//! the scaling and the decoding of blocks are checked against libjpeg; the rest on synthetic passes only, since we
//! have no recording of one.

use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Pixels across a picture: 196 blocks of 8.
pub const WIDTH: usize = 1568;
/// Blocks across a picture, and in a packet.
const ACROSS: usize = WIDTH / 8;
const BLOCKS: usize = 14;
/// Where a packet's compressed blocks start.
const DATA: usize = 20;
/// The scanner's channels.
pub const APIDS: std::ops::RangeInclusive<u16> = 64..=69;
/// Strips a channel keeps at most, 12.5 kB each: some 20 minutes, longer than a pass from horizon to horizon.
const MOST_STRIPS: i64 = 1000;

/// ITU T.81, table K.1, in the order of the rows.
const LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51,
    87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101,
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// The coefficient at each place of the zig-zag order.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

/// Tables K.3 and K.5: how many codes of each length, then the values in the order of their codes.
const DC_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14,
    0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09,
    0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A,
    0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64, 0x65,
    0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88,
    0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9,
    0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xCA,
    0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE1, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, 0xEA,
    0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
];

/// A table of Huffman codes, built as T.81 builds it (annex C), to read codes (F.2.2.3) and to write them.
struct Huffman {
    /// For each length, the last code of it (-1 for none), the first, and where its values start.
    max: [i32; 17],
    min: [i32; 17],
    at: [usize; 17],
    vals: &'static [u8],
    /// Each value's code and length.
    code: [(u16, u8); 256],
}

impl Huffman {
    fn new(bits: &[u8; 16], vals: &'static [u8]) -> Huffman {
        let mut h = Huffman { max: [-1; 17], min: [0; 17], at: [0; 17], vals, code: [(0, 0); 256] };
        let (mut code, mut k) = (0i32, 0usize);
        for len in 1..=16 {
            let n = bits[len - 1] as usize;
            if n > 0 {
                (h.at[len], h.min[len]) = (k, code);
                for _ in 0..n {
                    h.code[vals[k] as usize] = (code as u16, len as u8);
                    (code, k) = (code + 1, k + 1);
                }
                h.max[len] = code - 1;
            }
            code <<= 1;
        }
        h
    }

    fn read(&self, r: &mut Bits) -> Option<u8> {
        let mut code = 0i32;
        for len in 1..=16 {
            code = code << 1 | r.bit()? as i32;
            if code <= self.max[len] {
                return Some(self.vals[self.at[len] + (code - self.min[len]) as usize]);
            }
        }
        None
    }
}

fn tables() -> &'static (Huffman, Huffman) {
    static T: OnceLock<(Huffman, Huffman)> = OnceLock::new();
    T.get_or_init(|| (Huffman::new(&DC_BITS, &DC_VALS), Huffman::new(&AC_BITS, &AC_VALS)))
}

/// The bits of compressed data, the first one the highest of its octet; none past the end.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u8> {
        let b = *self.data.get(self.at / 8)? >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(b)
    }

    fn take(&mut self, n: u8) -> Option<i32> {
        (0..n).try_fold(0, |v, _| Some(v << 1 | self.bit()? as i32))
    }
}

/// A value of `size` bits as T.81 codes it (F.2.2.1): the lower half of the range is the negative one.
fn extend(v: i32, size: u8) -> i32 {
    if size == 0 {
        0
    } else if v < 1 << (size - 1) {
        v - (1 << size) + 1
    } else {
        v
    }
}

/// The quantisation table of a quality factor, in the order of the rows, as libjpeg scales the standard one.
fn quant(quality: u8) -> [i32; 64] {
    let q = (quality as i32).clamp(1, 100);
    let scale = if q < 50 { 5000 / q } else { 200 - 2 * q };
    LUMA.map(|t| ((t as i32 * scale + 50) / 100).clamp(1, 255))
}

/// c[x][u] = C(u)/2 · cos((2x + 1)uπ/16), which the inverse transform and the forward one share.
fn cosines() -> &'static [[f32; 8]; 8] {
    static C: OnceLock<[[f32; 8]; 8]> = OnceLock::new();
    C.get_or_init(|| {
        let mut c = [[0f32; 8]; 8];
        for (x, row) in c.iter_mut().enumerate() {
            for (u, v) in row.iter_mut().enumerate() {
                let cu = if u == 0 { std::f64::consts::FRAC_1_SQRT_2 } else { 1.0 };
                *v = (cu / 2.0 * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / 16.0).cos()) as f32;
            }
        }
        c
    })
}

/// The pixels of a block's coefficients (rows of frequencies, as the rows of the picture), shifted back by 128.
fn idct(f: &[f32; 64]) -> [u8; 64] {
    let c = cosines();
    let mut t = [0f32; 64];
    for v in 0..8 {
        for x in 0..8 {
            t[v * 8 + x] = (0..8).map(|u| c[x][u] * f[v * 8 + u]).sum();
        }
    }
    let mut out = [0u8; 64];
    for y in 0..8 {
        for x in 0..8 {
            let s: f32 = (0..8).map(|v| c[y][v] * t[v * 8 + x]).sum();
            out[y * 8 + x] = (s + 128.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn fdct(p: &[u8; 64]) -> [f32; 64] {
    let c = cosines();
    let mut t = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            t[y * 8 + u] = (0..8).map(|x| c[x][u] * (p[y * 8 + x] as f32 - 128.0)).sum();
        }
    }
    let mut out = [0f32; 64];
    for v in 0..8 {
        for u in 0..8 {
            out[v * 8 + u] = (0..8).map(|y| c[y][v] * t[y * 8 + u]).sum();
        }
    }
    out
}

/// The 14 blocks of a packet's compressed data, each 8 rows of 8 pixels; None for those after the data broke off.
fn blocks(data: &[u8], quality: u8) -> Vec<Option<[u8; 64]>> {
    let (dc, ac) = tables();
    let q = quant(quality);
    let mut r = Bits { data, at: 0 };
    let mut prev = 0i32;
    let mut one = || -> Option<[u8; 64]> {
        let mut f = [0f32; 64];
        let size = dc.read(&mut r)?;
        if size > 11 {
            return None;
        }
        prev += extend(r.take(size)?, size);
        f[0] = (prev * q[0]) as f32;
        let mut k = 1;
        while k < 64 {
            let rs = ac.read(&mut r)?;
            let (run, size) = (rs as usize >> 4, rs & 15);
            if size == 0 {
                if run != 15 {
                    break;
                }
                k += 16;
                continue;
            }
            k += run;
            let z = *ZIGZAG.get(k)? as usize;
            f[z] = (extend(r.take(size)?, size) * q[z]) as f32;
            k += 1;
        }
        Some(idct(&f))
    };
    let mut out = Vec::with_capacity(BLOCKS);
    for _ in 0..BLOCKS {
        let b = one();
        let broke = b.is_none();
        out.push(b);
        if broke {
            break;
        }
    }
    out.resize(BLOCKS, None);
    out
}

/// Blocks coded as `blocks` reads them, the last octet filled with ones.
fn encode(blocks: &[[u8; 64]], quality: u8) -> Vec<u8> {
    let (dc, ac) = tables();
    let q = quant(quality);
    let mut bits: Vec<u8> = Vec::new();
    let mut put = |v: u32, n: u8| (0..n).rev().for_each(|i| bits.push((v >> i & 1) as u8));
    let size = |v: i32| (32 - v.unsigned_abs().leading_zeros()) as u8;
    let value = |v: i32, s: u8| if v < 0 { (v + (1 << s) - 1) as u32 } else { v as u32 };
    let mut prev = 0i32;
    for b in blocks {
        let f = fdct(b);
        let c: Vec<i32> = (0..64).map(|z| (f[z] / q[z] as f32).round() as i32).collect();
        let d = c[0] - prev;
        prev = c[0];
        let s = size(d);
        put(dc.code[s as usize].0 as u32, dc.code[s as usize].1);
        put(value(d, s), s);
        let mut run = 0;
        for k in 1..64 {
            let v = c[ZIGZAG[k] as usize];
            if v == 0 {
                run += 1;
                continue;
            }
            while run > 15 {
                put(ac.code[0xF0].0 as u32, ac.code[0xF0].1);
                run -= 16;
            }
            let s = size(v);
            let (code, len) = ac.code[run << 4 | s as usize];
            put(code as u32, len);
            put(value(v, s), s);
            run = 0;
        }
        if run > 0 {
            put(ac.code[0].0 as u32, ac.code[0].1);
        }
    }
    while bits.len() % 8 != 0 {
        bits.push(1);
    }
    bits.chunks(8).map(|c| c.iter().fold(0, |v, &b| v << 1 | b)).collect()
}

// ---------- the pictures of a pass ----------

/// A channel's strip: 8 rows across the picture, and which of its blocks came.
struct Strip {
    pixels: Vec<u8>,
    got: [bool; ACROSS],
}

/// The scanner's strips of a pass, channel by channel, as their packets come.
#[derive(Default)]
pub struct Scanner {
    /// Each channel's strips, by the packet count the strip's first packet in that channel had.
    strips: BTreeMap<u16, BTreeMap<i64, Strip>>,
    /// The packet counter as last read, and with its wraps counted.
    count: Option<(u16, i64)>,
    /// The scanner's packets read, and those whose header or blocks did not read.
    pub packets: u32,
    pub broken: u32,
}

/// What the card draws: the channels as red, green and blue, `scale` pixels to one each way.
pub struct Composite {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
    /// The channels drawn (1 to 6), red, green and blue.
    pub channels: [u8; 3],
}

impl Scanner {
    /// A packet of the stream, of whatever application: they all move the counter.
    pub fn packet(&mut self, p: &[u8]) {
        if p.len() < 6 {
            return;
        }
        let apid = ((p[0] as u16 & 7) << 8) | p[1] as u16;
        let raw = ((p[2] as u16 & 0x3F) << 8) | p[3] as u16;
        let count = self.count.map_or(raw as i64, |(r, c)| c + (raw as i64 - r as i64).rem_euclid(1 << 14));
        self.count = Some((raw, count));
        if !APIDS.contains(&apid) {
            return;
        }
        let first = p.get(14).map_or(usize::MAX, |&m| m as usize);
        if p.len() <= DATA || p[17..19] != [0xFF, 0xF0] || first % BLOCKS != 0 || first >= ACROSS {
            self.broken += 1;
            return;
        }
        let strips = self.strips.entry(apid).or_default();
        let base = count - (first / BLOCKS) as i64;
        if !strips.contains_key(&base) && strips.len() as i64 >= MOST_STRIPS {
            return;
        }
        let strip = strips.entry(base).or_insert_with(|| Strip { pixels: vec![0; 8 * WIDTH], got: [false; ACROSS] });
        let decoded = blocks(&p[DATA..], p[19]);
        self.packets += 1;
        if decoded.iter().any(Option::is_none) {
            self.broken += 1;
        }
        for (b, px) in decoded.iter().enumerate() {
            let Some(px) = px else { break };
            let x = (first + b) * 8;
            for y in 0..8 {
                strip.pixels[y * WIDTH + x..y * WIDTH + x + 8].copy_from_slice(&px[y * 8..y * 8 + 8]);
            }
            strip.got[first + b] = true;
        }
    }

    /// The channels heard (APIDs).
    pub fn channels(&self) -> Vec<u16> {
        self.strips.keys().copied().collect()
    }

    /// Each strip's place, as (channel, its key, strip of the picture): a loop of the counter is 14 packets for each
    /// channel and one of telemetry, the channels in the order of their applications.
    fn layout(&self) -> Vec<(u16, i64, i64)> {
        let len = (BLOCKS * self.strips.len() + 1) as i64;
        let start = |rank: usize, base: i64| base - (BLOCKS * rank) as i64;
        let Some(origin) = self.strips.values().enumerate().filter_map(|(r, s)| s.keys().next().map(|&b| start(r, b))).min()
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (rank, (&apid, strips)) in self.strips.iter().enumerate() {
            for &base in strips.keys() {
                let k = (start(rank, base) - origin + len / 2).div_euclid(len);
                if (0..MOST_STRIPS).contains(&k) {
                    out.push((apid, base, k));
                }
            }
        }
        // the newest strip is one under way until every channel drawn has all of it
        let (Some(drawn), Some(last)) = (self.drawn(), out.iter().map(|p| p.2).max()) else { return out };
        let whole = |a: u16| out.iter().any(|&(apid, base, k)| apid == a && k == last && self.strips[&apid][&base].got.iter().all(|&g| g));
        if !drawn.iter().all(|&a| whole(a)) {
            out.retain(|p| p.2 != last);
        }
        out
    }

    /// Lines of the picture so far.
    pub fn lines(&self) -> usize {
        self.layout().iter().map(|p| 8 * (p.2 as usize + 1)).max().unwrap_or(0)
    }

    /// The channels the picture draws as red, green and blue (APIDs): 2, 2 and 1 where both came (the land
    /// green-yellow, the sea dark, clouds white), else the first channel heard in grey.
    pub fn drawn(&self) -> Option<[u16; 3]> {
        let heard = self.channels();
        let first = *heard.first()?;
        Some(if heard.contains(&64) && heard.contains(&65) { [65, 65, 64] } else { [first; 3] })
    }

    /// The picture of `drawn`, the thermal channels (4 to 6) turned over so that cold clouds are white. Blocks and
    /// strips that did not come stay black. `scale` divides 8.
    pub fn composite(&self, scale: usize) -> Option<Composite> {
        let scale = scale.clamp(1, 8);
        let layout = self.layout();
        let lines = layout.iter().map(|p| 8 * (p.2 as usize + 1)).max()?;
        let pick = self.drawn()?;
        let (w, h) = (WIDTH / scale, lines.div_ceil(scale));
        let mut rgba = vec![0u8; w * h * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[3] = 255;
        }
        for &(apid, base, k) in &layout {
            let Some(strip) = self.strips.get(&apid).and_then(|s| s.get(&base)) else { continue };
            let turn = apid >= 67;
            for (c, _) in pick.iter().enumerate().filter(|&(_, &a)| a == apid) {
                for y in (0..8).step_by(scale) {
                    let row = (8 * k as usize + y) / scale;
                    if row >= h {
                        continue;
                    }
                    for x in (0..WIDTH).step_by(scale) {
                        if !strip.got[x / 8] {
                            continue;
                        }
                        // the mean of the pixels this one stands for
                        let sum: u32 = (0..scale.min(8 - y))
                            .flat_map(|dy| (0..scale).map(move |dx| (dy, dx)))
                            .map(|(dy, dx)| strip.pixels[(y + dy) * WIDTH + x + dx] as u32)
                            .sum();
                        let v = (sum / (scale.min(8 - y) * scale) as u32) as u8;
                        rgba[(row * w + x / scale) * 4 + c] = if turn { 255 - v } else { v };
                    }
                }
            }
        }
        Some(Composite { width: w, height: h, rgba, channels: pick.map(|a| (a - 63) as u8) })
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A made-up scene for channel `apid`, in no real place: land and sea under fields of cloud.
pub(crate) fn scene(apid: u16, x: usize, y: usize) -> u8 {
    let (x, y) = (x as f32, y as f32);
    let shore = (x * 0.0042 + (y * 0.0031).sin() * 1.7).sin() + (y * 0.0023 + x * 0.0011).cos() * 0.8
        + ((x + 2.0 * y) * 0.009).sin() * 0.25;
    let land = ((shore - 0.3) * 6.0).clamp(0.0, 1.0);
    let cloud = ((x * 0.013 + (y * 0.007).sin() * 2.0).sin() * (y * 0.011 + (x * 0.004).cos()).sin()
        + ((x + y) * 0.031).sin() * 0.3
        + ((x - 3.0 * y) * 0.023).cos() * 0.2
        - 0.15)
        .clamp(0.0, 1.0)
        .powf(0.7);
    // sea and land, then the cloud over them, in each channel's light
    let (sea, ground, top) = match apid {
        64 => (40.0, 95.0, 235.0),
        65 => (18.0, 165.0, 230.0),
        66 => (12.0, 120.0, 170.0),
        _ => (120.0, 105.0, 30.0),
    };
    let grain = ((x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663)) % 9;
    let v = (sea + (ground - sea) * land) * (1.0 - cloud) + top * cloud + grain as f32 - 4.0;
    v.round().clamp(0.0, 255.0) as u8
}

/// A primary header: application `apid`, a packet of a group's middle (11 for none), `count`, and `len` octets after
/// the header.
fn header(apid: u16, count: u16, len: usize) -> [u8; 6] {
    [0x08 | (apid >> 8) as u8 & 7, apid as u8, 0xC0 | (count >> 8) as u8 & 0x3F, count as u8, ((len - 1) >> 8) as u8, (len - 1) as u8]
}

/// The packets of strip `n` of the scene for each of `apids`, and one of telemetry: one loop of the counter, which
/// goes on from `count`.
pub(crate) fn strip_packets(n: usize, apids: &[u16], count: &mut u16, quality: u8) -> Vec<Vec<u8>> {
    // made-up time of day: ten in the morning, a strip every 1.33 s
    let ms = 36_000_000 + n as u32 * 1333;
    let time = [0x2C, 0x5A, (ms >> 24) as u8, (ms >> 16) as u8, (ms >> 8) as u8, ms as u8, 0, 0];
    let mut out = Vec::new();
    let mut push = |apid: u16, body: Vec<u8>, count: &mut u16| {
        let mut p = header(apid, *count, 8 + body.len()).to_vec();
        p.extend(time);
        p.extend(body);
        out.push(p);
        *count = (*count + 1) & 0x3FFF;
    };
    for &apid in apids {
        for first in (0..ACROSS).step_by(BLOCKS) {
            let blocks: Vec<[u8; 64]> = (first..first + BLOCKS)
                .map(|b| std::array::from_fn(|i| scene(apid, b * 8 + i % 8, n * 8 + i / 8)))
                .collect();
            let mut body = vec![first as u8, 0, 0, 0xFF, 0xF0, quality];
            body.extend(encode(&blocks, quality));
            push(apid, body, count);
        }
    }
    push(70, (0..40).map(|i| (n * 7 + i * 13) as u8).collect(), count);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &[&str]) -> Vec<u8> {
        let s: String = s.concat();
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn the_tables_are_those_of_annex_k() {
        let (dc, ac) = tables();
        let code = |h: &Huffman, v: usize| format!("{:0w$b}", h.code[v].0, w = h.code[v].1 as usize);
        // table K.3: sizes 0 to 11
        assert_eq!((0..12).map(|s| code(dc, s)).collect::<Vec<_>>(), [
            "00", "010", "011", "100", "101", "110", "1110", "11110", "111110", "1111110", "11111110", "111111110"
        ]);
        // table K.5, a few: end of block, 0/1 to 0/5, 1/1, 0/A and the run of sixteen zeros
        let ks = [(0x00, "1010"), (0x01, "00"), (0x02, "01"), (0x03, "100"), (0x04, "1011"), (0x05, "11010"), (0x11, "1100")];
        for (v, c) in ks.into_iter().chain([(0x0A, "1111111110000011"), (0xF0, "11111111001")]) {
            assert_eq!(code(ac, v), c, "{v:02X}");
        }
        // every run of 0 to 15 with sizes 1 to 10 once, the end of block and the run of sixteen
        let mut all: Vec<u8> = AC_VALS.to_vec();
        all.sort_unstable();
        let mut want: Vec<u8> = (0..16u8).flat_map(|r| (1..=10u8).map(move |s| r << 4 | s)).chain([0x00, 0xF0]).collect();
        want.sort_unstable();
        assert_eq!(all, want);
        // libjpeg's tables at qualities 50, 80 and 35, as its files write them (in zig-zag order)
        let zz = |t: [i32; 64]| ZIGZAG.map(|z| t[z as usize]);
        assert_eq!(quant(50), LUMA.map(|v| v as i32));
        assert_eq!(zz(quant(80))[..16], [6, 4, 5, 6, 5, 4, 6, 6, 5, 6, 7, 7, 6, 8, 10, 16]);
        assert_eq!(zz(quant(35))[48..], [135, 139, 146, 148, 146, 88, 109, 160, 172, 159, 142, 170, 131, 143, 146, 141]);
    }

    /// 112 × 8 pixels made up for the purpose, coded by libjpeg-turbo's cjpeg (greyscale, baseline, standard tables, at
    /// qualities 80 and 35) and decoded by its djpeg: the scans with their stuffing taken out, and djpeg's pixels.
    const SCAN_80: &[&str] = &[
        "edb42bfd63542a22568d4fa76ff3fd6afe97e15b99a30f7d3607704ff9fa54ba8d968ba5c47cd65671fe7fcfb8ac2f1678ae18b7a58420f5",
        "e40ff3f5af9db5bbad67549582a346a4fd07f9ff1aa363e139a4903df4e7dc31e6bda7408344d2b6990abb0efebfe7ad69e91e2b440a9a7c",
        "2323a607f9ff26ba8b5935ad557015d10f1fe7f97e55da4fe132e85efae38f426bc7fc44ba2e94ac5b63b8efd7fcfad793f88fc5837347a7",
        "c18ec38e2a45fedbd566e43aa1ff3fe7e9527867c26a1964bfb8f7393f8fff5ebf",
    ];
    const SCAN_35: &[&str] = &[
        "bd0493cd8c022a48acdd86646a5923b78473c9a82eef5572235ae6e77b898f008151c764c4e646adcb75b78719c1352c37a0711ad5a43713",
        "762055e6b2c8cc8d58d73f67841e84d645cdef2446b4bfe9133770296dacb9cc8d5f",
    ];
    const DJPEG_80: &[&str] = &[
        "c0c2d0cbd6cdd6d4a5ac9da4a1959c90918c94948b9f8c9cc6b6c3bcb8c0b0af7f716e5f604841342f271c130f0e10113f3a4e4f5c767a8d",
        "7a849fa3b6b6cad1ccdcc8d8cac7c1b1cfcbc3bbb2a89f9a7c6f7466636d636e636a6e6c6a68615a7f7d6e705f615251331c3023273b2c45",
        "bbbdbcbfbcbdbaba949295949598969999a49ca7aba1b1a7d6d0cbccc3bab5a77e705c5141352722100e0c0a0b0e121544505b6a758296a0",
        "8f9ba7b2b4bcc2c9c3bec7b5bcb0aca0bebbb5b0aca8a5a381827e80818084827b7b766e68655e576d665e54504844401c151e2028353a4a",
        "acada1aba0aba0a38982958e92a39dadadb6b8bbcab6cabadfdfcbcfc0aaac92675d413e262514160305070a0e162028526b6f889293b1b2",
        "9ba5a4b4a9b4adb3b3a4b69ba2a09495b7b4b2b1b2b5b7b8949f929e9e90998b898276695f564b41564b4a363d3037330f191a2b353c545c",
        "91938e96929c9ca287899a9ca3b1b3c1c8c0d7ccd4d4c5c7ddd5c3bdab97927d48402f2d1f1b1010101315181d2736416c7d8497a0a3b5b6",
        "959a979f989d96979b9896988d9e8f99c0c0c0c3c8cccfd0abb0a7aba69895888077695c4f412f224139362a2f2c363719272e3f4b556c75",
        "777a87869194a6ae8e9ea3b5bdc0d0d1dcd6dfdcd2d9bcc1d5bfb9a48f88756d372c281d201416141f242a30353e4a53888694969da9a4ac",
        "87858a848b838782858f81958f99a0a3d0d2d7dce2e4e4e3bcb2b4a8a09b86836d6152453a2c1d123030282d2a383c452f364b545f727b8a",
        "6e7389879b9cb6bfa4b8b8d0d8d4e6dfe0eacfdecac0b8aac2a7a68c797962613225271a271f2d2e2e36414b51565a5d9185938b8f9c8d96",
        "726e776c7a727d7980888993a79bbab3e5e9eef4f7f6f2eec6b3b59e918c6e6e5547372b221b15142d322b3a354a4c58474d626771838591",
        "7881929dacb8c9d4c2cbd2dee4e3e5e1d9ddc3c4b6a2a18fa5948c80736f675f3c3634343a3b4449474b51575b5d5d5c7f7c7e7b7a7b7879",
        "5a5c61636b717c829193a3aabeb9cbcdf8fafcfefcf6eee9baac9e8c7c6d594f403428201b17191d3d42464f545f676f57646771787b8580",
        "86939ab4bad3dae6d6d0e1dde0e6d4d8d3bdc4a3a295827f918e7c80786e79674f514a564c534b515e5b5654535454536772676e695d6a63",
        "4c555566667d8492a7a7b9cac8dfd2e6fffffdfaf4eae0d89d9b807a6d55513d362f2a28242122275254636172707f815a715f7073667c66",
    ];
    const DJPEG_35: &[&str] = &[
        "c4c9cdcdcac9ced2adaaa5a09c9998988f8e8d8d8f929698c1bfbec0c2bfb6ae7f7b73685a4c4039262018110d0d1113384049535d6c7e8b",
        "828a98a9b7c2c9cccfd0d1d0cbc4bdb8cfcac1b6aca39e9b79736c6a6d6e6b68746f6c6c6d6a625c7d7a756e665f59562d2a27262a31393e",
        "b7bbbebcb7b5b8bc9a9998979798999a989a9da0a4a7a9abd2cec9c7c4beb3aa736c61524334292316120d0a0a0e141748515f6b788797a3",
        "9097a1adb8c0c4c6c1c1bebbb5afa9a6c3c0bab3ada8a5a38a8682838686827d7f79726e6b665c546c675f564d464240212020242b353f46",
        "a4a8aba8a3a1a3a785878c91989ea2a5acb0b7bdc1c2c2c1e3dcd1c9c0b4a69b635a4b39291d1511050505080e171f255a66778693a0aeb8",
        "9ea1a7adb1b4b6b6b0ada8a29e9b9999b8b8b7b7b6b6b6b69e9b9a9d9f9c948d8980746a62584c435852473b34303031181a1e2734424f57",
        "8e94999a98999ea481868f9ba6b0b7bac6cad1d5d6d2ccc8e4dacbbcaf9f8f834f4637271a13100f06080d15202b353b6b7788969fa7b0b7",
        "9b9c9d9e9e9e9e9d9c9995929295999cbcbfc3c7cbced0d0afadababa8a09287837868594e41332a4740362e2a2d32371d222b38495a6870",
        "757d878e939aa3ab9299a4b2bec8cfd2dbdddfddd7cdc3bdd2c6b5a49586766b3730261c161516181a1d242e39444d527e87949c9ea0a5a9",
        "87878685858586878686868a9099a2a7d0d4dae0e4e7e7e7c0bbb4aea59784776e61504135291d1437322d2a2e3640473338435162717e85",
        "6972808c97a3b0baadb3becad5dbdedfe1dfdad2c7b9aea7b8ac9b8c8074675e2a2723202022252735383e464e555a5d888e949592919397",
        "6e6e6e6f72767b7d7e8187909ba7b0b6e8ebf0f4f6f4f1efc5bdb1a5978673655549392c241d150e313030343b4752584c515a66727e878b",
        "75808f9daab8c7d2c3c9d2dbe0e2e1dfd8d3cabdafa29893a4998a7e766f6660363738393b3d3e3f4b4d505457595a5a7e80817e79787c81",
        "5b5c5e636b757e838f959facb8c1c8ccf8fafdfdfaf3ebe6b6ab9b8b7d6d5d5143392b23201f1b184042464d565f676c5d61676f767c8082",
        "8b96a5b3c0cedde8ced3dbe1e3e1dddacec7bbad9f938c889a90827975716b664c4e51545656555455565859585755536c6d6b666162686f",
        "525458606c79858ca8afbbc8d3dadee0fffffffef7ede2dba194827265584a413c3227222325252456595f666e757a7d65676c7074757676",
    ];

    #[test]
    fn blocks_decode_as_libjpeg_decodes_them() {
        for (scan, want, q) in [(SCAN_80, DJPEG_80, 80), (SCAN_35, DJPEG_35, 35)] {
            let got = blocks(&hex(scan), q);
            let want = hex(want);
            let mut worst = 0;
            for (b, px) in got.iter().enumerate() {
                let px = px.unwrap_or_else(|| panic!("Q {q}: block {b} did not read"));
                for i in 0..64 {
                    let w = want[(i / 8) * 112 + b * 8 + i % 8];
                    worst = worst.max((px[i] as i32 - w as i32).abs());
                }
            }
            // libjpeg's inverse transform is in integers: a level apart at most
            assert!(worst <= 1, "Q {q}: {worst} levels off");
        }
        // the data broken off: the blocks after it are not there
        let short = blocks(&hex(SCAN_80)[..60], 80);
        let n = short.iter().take_while(|b| b.is_some()).count();
        assert!((1..BLOCKS).contains(&n) && short[n..].iter().all(Option::is_none), "{n}");
    }

    #[test]
    fn coded_blocks_read_back_close_to_the_scene() {
        for q in [95u8, 80, 50] {
            let blocks_in: Vec<[u8; 64]> = (0..BLOCKS).map(|b| std::array::from_fn(|i| scene(64, 300 + b * 8 + i % 8, 40 + i / 8))).collect();
            let data = encode(&blocks_in, q);
            let out = blocks(&data, q);
            let se: f64 = out.iter().zip(&blocks_in).flat_map(|(o, i)| o.unwrap().into_iter().zip(*i)).map(|(a, b)| (a as f64 - b as f64).powi(2)).sum();
            let psnr = 10.0 * (255f64.powi(2) / (se / (64 * BLOCKS) as f64)).log10();
            assert!(psnr > if q >= 80 { 32.0 } else { 28.0 }, "Q {q}: {psnr} dB, {} octets", data.len());
        }
    }

    /// Three strips of channels 1 to 3 and telemetry from a counter about to wrap; `lose` packets left out.
    fn pass(strips: usize, from: u16, lose: &[usize]) -> Scanner {
        let mut count = from;
        let packets: Vec<Vec<u8>> = (0..strips).flat_map(|n| strip_packets(n, &[64, 65, 66], &mut count, 85)).collect();
        let mut s = Scanner::default();
        for (i, p) in packets.iter().enumerate() {
            if !lose.contains(&i) {
                s.packet(p);
            }
        }
        s
    }

    #[test]
    fn strips_fall_into_place_by_the_counter() {
        // 43 packets a strip; the counter wraps at 16 384 during the second
        let whole = pass(4, 16_384 - 60, &[]);
        assert_eq!((whole.packets, whole.broken, whole.channels()), (4 * 42, 0, vec![64, 65, 66]));
        assert_eq!(whole.lines(), 32);
        let c = whole.composite(1).unwrap();
        assert_eq!((c.width, c.height, c.channels), (WIDTH, 32, [2, 2, 1]));
        // each channel where the scene has it
        for (x, y) in [(10, 3), (800, 17), (1500, 30)] {
            let at = (y * WIDTH + x) * 4;
            assert!((c.rgba[at] as i32 - scene(65, x, y) as i32).abs() < 12, "{x} {y}");
            assert!((c.rgba[at + 2] as i32 - scene(64, x, y) as i32).abs() < 12, "{x} {y}");
        }
        // strip 1 lost whole, and channel 1's packet with blocks 28 to 41 of strip 2: black, the rest in place
        let lost: Vec<usize> = (43..86).chain([86 + 2]).collect();
        let s = pass(4, 16_384 - 60, &lost);
        let c = s.composite(1).unwrap();
        assert_eq!(c.height, 32);
        let px = |x: usize, y: usize| &c.rgba[(y * WIDTH + x) * 4..(y * WIDTH + x) * 4 + 3];
        assert_eq!(px(700, 12), [0, 0, 0]);
        assert_eq!(px(30 * 8, 20)[2], 0);
        assert!(px(30 * 8, 20)[0] > 0 && px(700, 28)[2] > 0);
        // a quarter of the size, each pixel the mean of sixteen
        let small = whole.composite(4).unwrap();
        assert_eq!((small.width, small.height), (WIDTH / 4, 8));
    }

    #[test]
    fn a_pass_begun_in_the_middle_of_a_loop_keeps_its_channels_in_step() {
        // the first packets heard are channel 2's of strip 0, from its fifth on
        let mut count = 200;
        let packets: Vec<Vec<u8>> = (0..3).flat_map(|n| strip_packets(n, &[64, 65, 66], &mut count, 85)).collect();
        let mut s = Scanner::default();
        packets[14 + 4..].iter().for_each(|p| s.packet(p));
        let c = s.composite(1).unwrap();
        assert_eq!(c.height, 24);
        // channel 1 of strip 0 never came; channel 2 of it did, from block 56 on
        let at = |x: usize, y: usize| (y * WIDTH + x) * 4;
        assert_eq!(c.rgba[at(1000, 4) + 2], 0);
        assert!((c.rgba[at(1000, 4)] as i32 - scene(65, 1000, 4) as i32).abs() < 12);
        assert!((c.rgba[at(1000, 12) + 2] as i32 - scene(64, 1000, 12) as i32).abs() < 12);
    }

    #[test]
    fn the_strip_under_way_waits_until_it_is_whole() {
        let mut count = 0;
        let packets: Vec<Vec<u8>> = (0..3).flat_map(|n| strip_packets(n, &[64, 65, 66], &mut count, 85)).collect();
        let mut s = Scanner::default();
        // the third strip's channel 1 and part of channel 2
        packets[..86 + 14 + 5].iter().for_each(|p| s.packet(p));
        assert_eq!(s.lines(), 16);
        packets[86 + 14 + 5..86 + 28].iter().for_each(|p| s.packet(p));
        assert_eq!(s.lines(), 24);
    }

    #[test]
    fn a_packet_without_its_segment_header_is_not_drawn() {
        let mut count = 0;
        let mut p = strip_packets(0, &[64], &mut count, 85).remove(0);
        p[17] = 0;
        let mut s = Scanner::default();
        s.packet(&p);
        assert_eq!((s.packets, s.broken, s.lines()), (0, 1, 0));
    }
}
