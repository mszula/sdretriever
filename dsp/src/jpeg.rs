//! Pieces of JPEG (ITU T.81) for the pictures that weather satellites send: Meteor's strips (msumr.rs), which are coded
//! like it but have none of its markers, the packets that balloons send (ssdv.rs), and whole greyscale files (xrit.rs),
//! baseline or extended with Huffman codes, of 8 or 12 bits. Of a file in colour only the first component, its light, is
//! drawn. Written from the standard and checked against libjpeg.

use std::sync::OnceLock;

/// ITU T.81, table K.1, in the order of the rows.
pub(crate) const LUMA: [u8; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51,
    87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92, 49, 64, 78, 87, 103, 121, 120, 101,
    72, 92, 95, 98, 112, 100, 103, 99,
];

/// The coefficient at each place of the zig-zag order.
pub(crate) const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21,
    28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54,
    47, 55, 62, 63,
];

/// Tables K.3 and K.5: how many codes of each length, then the values in the order of their codes.
const DC_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
pub(crate) const AC_VALS: [u8; 162] = [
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

/// Tables K.4 and K.6, the same for the colours.
const COLOUR_DC_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const COLOUR_AC_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const COLOUR_AC_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71, 0x13, 0x22, 0x32,
    0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16,
    0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26, 0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39,
    0x3A, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4A, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5A, 0x63, 0x64,
    0x65, 0x66, 0x67, 0x68, 0x69, 0x6A, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x82, 0x83, 0x84, 0x85, 0x86,
    0x87, 0x88, 0x89, 0x8A, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9A, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7,
    0xA8, 0xA9, 0xAA, 0xB2, 0xB3, 0xB4, 0xB5, 0xB6, 0xB7, 0xB8, 0xB9, 0xBA, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8,
    0xC9, 0xCA, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8, 0xD9, 0xDA, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9,
    0xEA, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, 0xFA,
];

/// A table of Huffman codes, built as T.81 builds it (annex C), to read codes (F.2.2.3) and to write them.
pub(crate) struct Huffman {
    /// For each length, the last code of it (-1 for none), the first, and where its values start.
    max: [i32; 17],
    min: [i32; 17],
    at: [usize; 17],
    vals: Vec<u8>,
    /// Each value's code and length.
    pub code: [(u16, u8); 256],
}

impl Huffman {
    /// `bits`: how many codes of each length there are, no more of them all than `vals`.
    fn new(bits: &[u8; 16], vals: &[u8]) -> Huffman {
        let mut h = Huffman { max: [-1; 17], min: [0; 17], at: [0; 17], vals: vals.to_vec(), code: [(0, 0); 256] };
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
                return self.vals.get(self.at[len] + (code - self.min[len]) as usize).copied();
            }
        }
        None
    }
}

/// The standard's tables for light: of the DC differences and of the AC coefficients.
pub(crate) fn tables() -> &'static (Huffman, Huffman) {
    static T: OnceLock<(Huffman, Huffman)> = OnceLock::new();
    T.get_or_init(|| (Huffman::new(&DC_BITS, &DC_VALS), Huffman::new(&AC_BITS, &AC_VALS)))
}

/// And for the colours.
pub(crate) fn colour_tables() -> &'static (Huffman, Huffman) {
    static T: OnceLock<(Huffman, Huffman)> = OnceLock::new();
    T.get_or_init(|| (Huffman::new(&COLOUR_DC_BITS, &DC_VALS), Huffman::new(&COLOUR_AC_BITS, &COLOUR_AC_VALS)))
}

/// The bits of compressed data, the first one the highest of its octet; none past the end.
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bits { data, at: 0 }
    }

    pub fn bit(&mut self) -> Option<u8> {
        let b = *self.data.get(self.at / 8)? >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(b)
    }

    pub fn take(&mut self, n: u8) -> Option<i32> {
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
pub(crate) fn quant(quality: u8) -> [i32; 64] {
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

/// The values of a block's coefficients (rows of frequencies, as the rows of the picture), about zero.
pub(crate) fn idct(f: &[f32; 64]) -> [f32; 64] {
    let c = cosines();
    let mut t = [0f32; 64];
    for v in 0..8 {
        for x in 0..8 {
            t[v * 8 + x] = (0..8).map(|u| c[x][u] * f[v * 8 + u]).sum();
        }
    }
    std::array::from_fn(|i| (0..8).map(|v| c[i / 8][v] * t[v * 8 + i % 8]).sum())
}

/// The coefficients of a block of values about zero.
pub(crate) fn fdct(p: &[f32; 64]) -> [f32; 64] {
    let c = cosines();
    let mut t = [0f32; 64];
    for y in 0..8 {
        for u in 0..8 {
            t[y * 8 + u] = (0..8).map(|x| c[x][u] * p[y * 8 + x]).sum();
        }
    }
    std::array::from_fn(|i| (0..8).map(|y| c[y][i / 8] * t[y * 8 + i % 8]).sum())
}

/// The next block's coefficients, multiplied by their steps `q`; `prev`, the DC level of the block before. None when the
/// data ends or makes no sense.
pub(crate) fn block(r: &mut Bits, dc: &Huffman, ac: &Huffman, q: &[i32; 64], prev: &mut i32) -> Option<[f32; 64]> {
    let mut f = [0f32; 64];
    let size = dc.read(r)?;
    // 11 for samples of 8 bits, 15 for those of 12
    if size > 15 {
        return None;
    }
    *prev = prev.wrapping_add(extend(r.take(size)?, size));
    f[0] = prev.wrapping_mul(q[0]) as f32;
    let mut k = 1;
    while k < 64 {
        let rs = ac.read(r)?;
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
    Some(f)
}

// ---------- files ----------

/// A picture in shades of grey: its samples row by row, of `precision` bits, and how many of its rows came before the data
/// broke off.
pub(crate) struct Grey {
    pub width: usize,
    pub height: usize,
    pub precision: u8,
    pub samples: Vec<u16>,
    pub rows: usize,
}

/// More pixels than any of these pictures has.
const MOST_PIXELS: usize = 1 << 27;

/// A component of a scan: which it is, how many blocks of it a unit has each way, and its tables.
#[derive(Clone, Copy, Default)]
struct Component {
    id: u8,
    across: usize,
    down: usize,
    q: usize,
    dc: usize,
    ac: usize,
}

/// A JPEG file, as much of it as reads. None for one that is progressive, lossless or no JPEG.
pub(crate) fn decode(data: &[u8]) -> Option<Grey> {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut q = [[1i32; 64]; 4];
    let mut codes: [[Option<Huffman>; 4]; 2] = Default::default();
    let mut frame: Option<(usize, usize, u8, Vec<Component>)> = None;
    let mut every = 0usize;
    let mut at = 2;
    loop {
        // the next marker, however many times its first octet is filled up
        while *data.get(at)? != 0xFF || matches!(*data.get(at + 1)?, 0 | 0xFF) {
            at += 1;
        }
        let marker = data[at + 1];
        at += 2;
        if matches!(marker, 0xD0..=0xD8 | 0x01) {
            continue;
        }
        let len = u16::from_be_bytes([*data.get(at)?, *data.get(at + 1)?]) as usize;
        let seg = data.get(at + 2..at + len)?;
        at += len;
        match marker {
            0xDB => {
                let mut s = seg;
                while let Some((&pt, rest)) = s.split_first() {
                    let wide = pt >> 4 != 0;
                    let t = rest.get(..if wide { 128 } else { 64 })?;
                    for (k, &z) in ZIGZAG.iter().enumerate() {
                        let v = if wide { u16::from_be_bytes([t[2 * k], t[2 * k + 1]]) as i32 } else { t[k] as i32 };
                        q[pt as usize & 3][z as usize] = v;
                    }
                    s = &rest[t.len()..];
                }
            }
            0xC4 => {
                let mut s = seg;
                while s.len() >= 17 {
                    let bits: [u8; 16] = s[1..17].try_into().ok()?;
                    let n = bits.iter().map(|&b| b as usize).sum::<usize>();
                    let vals = s.get(17..17 + n).filter(|_| n <= 256)?;
                    codes[(s[0] >> 4 & 1) as usize][s[0] as usize & 3] = Some(Huffman::new(&bits, vals));
                    s = &s[17 + n..];
                }
            }
            0xC0 | 0xC1 => {
                let word = |k: usize| Some(u16::from_be_bytes([*seg.get(k)?, *seg.get(k + 1)?]) as usize);
                let (height, width, n) = (word(1)?, word(3)?, *seg.get(5)? as usize);
                let parts: Vec<Component> = seg.get(6..6 + 3 * n)?.chunks(3).map(|c| Component { id: c[0], across: (c[1] >> 4) as usize, down: (c[1] & 15) as usize, q: c[2] as usize & 3, ..Component::default() }).collect();
                // the light at least as fine as the colours
                let sound = parts.iter().all(|c| (1..=4).contains(&c.across) && (1..=4).contains(&c.down) && c.across <= parts[0].across && c.down <= parts[0].down);
                if parts.is_empty() || !sound || !matches!(seg[0], 8 | 12) || width * height == 0 || width * height > MOST_PIXELS {
                    return None;
                }
                frame = Some((width, height, seg[0], parts));
            }
            // the other ways of coding, and the end before any scan
            0xC2..=0xCF | 0xD9 => return None,
            0xDD => every = u16::from_be_bytes([*seg.first()?, *seg.get(1)?]) as usize,
            0xDA => {
                let (width, height, precision, mut parts) = frame?;
                let n = *seg.first()? as usize;
                for c in seg.get(1..1 + 2 * n)?.chunks(2) {
                    let p = parts.iter_mut().find(|p| p.id == c[0])?;
                    (p.dc, p.ac) = ((c[1] >> 4) as usize & 3, c[1] as usize & 3);
                }
                // the light comes first, alone or with the colours between its blocks
                parts.truncate(if n == 1 { 1 } else { parts.len() });
                if n != parts.len() {
                    return None;
                }
                return Some(scan(&data[at..], (width, height, precision), &parts, every, &q, &codes));
            }
            _ => {}
        }
    }
}

/// The pieces of a scan between its restart markers, the octets stuffed in taken out: each with its marker's number.
fn pieces(data: &[u8]) -> Vec<(Option<u8>, Vec<u8>)> {
    let mut out = vec![(None, Vec::new())];
    let mut at = 0;
    while let Some(&b) = data.get(at) {
        if b != 0xFF {
            out.last_mut().unwrap().1.push(b);
            at += 1;
            continue;
        }
        match data.get(at + 1) {
            Some(0) => out.last_mut().unwrap().1.push(0xFF),
            Some(&m @ 0xD0..=0xD7) => out.push((Some(m & 7), Vec::new())),
            Some(0xFF) => {
                at += 1;
                continue;
            }
            _ => break,
        }
        at += 2;
    }
    out
}

/// The rows of the first component, block after block; `parts` share the units when there are several.
fn scan(data: &[u8], (width, height, precision): (usize, usize, u8), parts: &[Component], every: usize, q: &[[i32; 64]; 4], codes: &[[Option<Huffman>; 4]; 2]) -> Grey {
    let mut g = Grey { width, height, precision, samples: vec![0; width * height], rows: 0 };
    // a single component goes block by block, whatever its share of a unit would be
    let blocks = |c: &Component| if parts.len() == 1 { (1, 1) } else { (c.across, c.down) };
    let (ax, dy) = blocks(&parts[0]);
    let (across, down) = (width.div_ceil(8 * ax), height.div_ceil(8 * dy));
    let (middle, top) = ((1 << (precision - 1)) as f32, ((1u32 << precision) - 1) as f32);
    let (mut from, mut turn) = (0, 0u8);
    for (marker, piece) in pieces(data) {
        if let Some(m) = marker {
            // the pieces lost before this one, by its number
            from += every * (1 + (m.wrapping_sub(turn) & 7) as usize);
            turn = (m + 1) & 7;
        }
        let end = if every > 0 { (from + every).min(across * down) } else { across * down };
        let mut r = Bits::new(&piece);
        let mut prev = vec![0i32; parts.len()];
        'units: for u in from..end {
            for (i, c) in parts.iter().enumerate() {
                let (Some(dc), Some(ac)) = (&codes[0][c.dc], &codes[1][c.ac]) else { return g };
                let (bx, by) = blocks(c);
                for b in 0..bx * by {
                    let Some(f) = block(&mut r, dc, ac, &q[c.q], &mut prev[i]) else { break 'units };
                    if i > 0 {
                        continue;
                    }
                    let (x0, y0) = ((u % across * ax + b % ax) * 8, (u / across * dy + b / ax) * 8);
                    for (k, v) in idct(&f).iter().enumerate() {
                        let (x, y) = (x0 + k % 8, y0 + k / 8);
                        if x < width && y < height {
                            g.samples[y * width + x] = (v + middle).round().clamp(0.0, top) as u16;
                        }
                    }
                }
            }
            g.rows = g.rows.max(((u + 1) / across * 8 * dy).min(height));
        }
    }
    g
}

// ---------- synthesis (tests and the demo) ----------

/// The coefficients `f` as `block` reads them, one bit an octet; `prev`, the DC level of the block before.
pub(crate) fn put_block(bits: &mut Vec<u8>, f: &[f32; 64], dc: &Huffman, ac: &Huffman, q: &[i32; 64], prev: &mut i32) {
    let mut put = |v: u32, n: u8| (0..n).rev().for_each(|i| bits.push((v >> i & 1) as u8));
    let size = |v: i32| (32 - v.unsigned_abs().leading_zeros()) as u8;
    let value = |v: i32, s: u8| if v < 0 { (v + (1 << s) - 1) as u32 } else { v as u32 };
    let c: Vec<i32> = (0..64).map(|z| (f[z] / q[z] as f32).round() as i32).collect();
    let d = c[0] - *prev;
    *prev = c[0];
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

/// Blocks coded as `block` reads them, with the standard tables, the last octet filled with ones.
pub(crate) fn encode(blocks: &[[u8; 64]], quality: u8) -> Vec<u8> {
    let (dc, ac) = tables();
    let q = quant(quality);
    let mut bits: Vec<u8> = Vec::new();
    let mut prev = 0i32;
    for b in blocks {
        put_block(&mut bits, &fdct(&b.map(|v| v as f32 - 128.0)), dc, ac, &q, &mut prev);
    }
    while bits.len() % 8 != 0 {
        bits.push(1);
    }
    bits.chunks(8).map(|c| c.iter().fold(0, |v, &b| v << 1 | b)).collect()
}

/// A picture `width` across as a baseline file.
pub(crate) fn file(width: usize, pixels: &[u8], quality: u8) -> Vec<u8> {
    let height = pixels.len() / width;
    let blocks: Vec<[u8; 64]> = (0..width.div_ceil(8) * height.div_ceil(8))
        .map(|b| {
            let (x0, y0) = (b % width.div_ceil(8) * 8, b / width.div_ceil(8) * 8);
            std::array::from_fn(|i| pixels[(y0 + i / 8).min(height - 1) * width + (x0 + i % 8).min(width - 1)])
        })
        .collect();
    let mut out = vec![0xFF, 0xD8];
    let mut segment = |marker: u8, body: &[u8]| {
        out.extend([0xFF, marker]);
        out.extend((body.len() as u16 + 2).to_be_bytes());
        out.extend(body);
    };
    let q = quant(quality);
    segment(0xDB, &[&[0][..], &ZIGZAG.map(|z| q[z as usize] as u8)].concat());
    segment(0xC0, &[8, (height >> 8) as u8, height as u8, (width >> 8) as u8, width as u8, 1, 1, 0x11, 0]);
    segment(0xC4, &[&[0x00][..], &DC_BITS, &DC_VALS].concat());
    segment(0xC4, &[&[0x10][..], &AC_BITS, &AC_VALS].concat());
    segment(0xDA, &[1, 1, 0x00, 0, 63, 0]);
    for b in encode(&blocks, quality) {
        out.push(b);
        if b == 0xFF {
            out.push(0);
        }
    }
    out.extend([0xFF, 0xD9]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // tables K.4 and K.6, a few
        let (dc, ac) = colour_tables();
        assert_eq!((0..12).map(|s| code(dc, s)).collect::<Vec<_>>(), [
            "00", "01", "10", "110", "1110", "11110", "111110", "1111110", "11111110", "111111110", "1111111110", "11111111110"
        ]);
        for (v, c) in [(0x00, "00"), (0x01, "01"), (0x02, "100"), (0x11, "1011"), (0x21, "11010"), (0xF0, "1111111010")] {
            assert_eq!(code(ac, v), c, "{v:02X}");
        }
        // every run of 0 to 15 with sizes 1 to 10 once, the end of block and the run of sixteen
        let mut want: Vec<u8> = (0..16u8).flat_map(|r| (1..=10u8).map(move |s| r << 4 | s)).chain([0x00, 0xF0]).collect();
        want.sort_unstable();
        for mut all in [AC_VALS, COLOUR_AC_VALS] {
            all.sort_unstable();
            assert_eq!(all[..], want);
        }
        // libjpeg's tables at qualities 50, 80 and 35, as its files write them (in zig-zag order)
        let zz = |t: [i32; 64]| ZIGZAG.map(|z| t[z as usize]);
        assert_eq!(quant(50), LUMA.map(|v| v as i32));
        assert_eq!(zz(quant(80))[..16], [6, 4, 5, 6, 5, 4, 6, 6, 5, 6, 7, 7, 6, 8, 10, 16]);
        assert_eq!(zz(quant(35))[48..], [135, 139, 146, 148, 146, 88, 109, 160, 172, 159, 142, 170, 131, 143, 146, 141]);
    }

    /// 24 × 19 pixels made up for the purpose, coded by libjpeg-turbo's cjpeg with its own Huffman tables and decoded by
    /// its djpeg: with a restart after every block; in colour, with half as many colours each way (djpeg's grey); and of
    /// 12 bits, three digits a sample.
    const RESTARTS: &[&str] = &[
        "ffd8ffe000104a46494600010100000100010000ffdb004300080606070605080707070909080a0c140d0c0b0b0c1912130f141d1a1f1e1d",
        "1a1c1c20242e2720222c231c1c2837292c30313434341f27393d38323c2e333432ffc0000b080013001801011100ffc40015000101000000",
        "00000000000000000000000607ffc4002110000201040203010100000000000000000102040003050611211213224191ffdd00040001ffda",
        "0008010100003f00a7e23311e14305801c0affd04bb7ef3145b74f215fffd1157f2b1b27378e8f26bfffd26bb1e34c18aca8dc702bffd39d",
        "6d1625c892caacc7baffd49c6b3ab4ebd2558ab1eebfffd551b94bbfe2e3d86bffd6280fb66fdfd77fb5ffd75ba5c48e5509b4bfcaffd9",
    ];
    const RESTARTS_PIXELS: &[&str] = &[
        "a6b8cedde9f5fdfffffaf0e5d7c2ab9b87766354483e3939afc0d5e3eef9fffffff8ede2d3bfa999857664574e464445b5c5d8e6f0f9fdfd",
        "f8efe4d7c9b5a0907e706258514d4e52b3c2d3e0e9f1f3f1eae0d3c5b7a49081706559524e4d5258acbacad6dee4e3dfd7cdbeafa08e7b6e",
        "5f564c474548505aa8b3c1cad1d4d0c9c0b5a494857462564a423c3a3a404c58a4aeb8bfc2c2bab1a69a87766757463b322c28292d364654",
        "a1a9b2b6b7b4aa9f92867361524232271f1b191c222d3f4fa3aab1b1aea79a8f80705c4b392719140d0b0c1219253848abb1b4b2aba29386",
        "71614d3c2c1b0e090302050c16233748babdbcb5ab9e8d7e66554131211106020000030d19283c4dcdcdc7bcb0a08d7c6655413021120906",
        "03040b1724344859dfdcd3c6b8a893816b5a45342619110f0f11192634435667ede8ddcebfaf99876e5c48392c221c1c20232d3b49586a7a",
        "f6efe2d1c2b19b8871614e4137302e2f373b465665758897faf3e4d2c3b19a8677675549433e3d404b505c6d7d8da1b0f5ebdbccbca99486",
        "736759504a474b525965778898a9bac6e8ddcdbeae9b8678665c524e4c4e555e6d798c9dadbfd0dddacfc0b0a08d796b5d544d4b4e535d67",
        "788598abbbcddfeb",
    ];
    const COLOUR: &[&str] = &[
        "ffd8ffe000104a46494600010100000100010000ffdb0043000d090a0b0a080d0b0a0b0e0e0d0f13201513121213271c1e17202e2931302e",
        "292d2c333a4a3e333646372c2d405741464c4e525352323e5a615a50604a51524fffdb0043010e0e0e131113261515264f352d354f4f4f4f",
        "4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4fffc00011080013001803",
        "012200021101031101ffc40017000101010100000000000000000000000000050304ffc4001c100003000301010100000000000000000000",
        "0102030421111251ffc4001501010100000000000000000000000000000506ffc4001f110002020104030000000000000000000001030002",
        "0504111321123132ffda000c03010002110311003f009378dd51d7abab5ea663af7f54bd2ceb395282977351b4473392d46955c551118ea2",
        "41a66cf0a408a8135df692a85bdf5f3b5244d495ce1497238005afdc7330497f738f669fe8007d1f129b1d5af00ea7ffd9",
    ];
    const COLOUR_PIXELS: &[&str] = &[
        "63605b56535150505355585b5e656f767b7f848a8f91939362605b56535151515356595c5f666f767b7e84898d909191625f5b5653525253",
        "54575b5e626871777c7f84888c8e8e8e615f5b5855555556575b6063676d757a7f8286898c8d8c8c62605d5a58595a5b5d62676b6f747b80",
        "85878a8d8e8e8c8b64625f5d5c5d5f60656a7075787d83888c8e909292918f8d66646260606163656c71787d81858b8f9395969797959290",
        "676664626264666870767d82868a8f9397999a9b9a9794926566686767696f74767d858c9093989b9f9f9f9e9b97939162646666666a7075",
        "787f878e9295999ca0a1a1a09d9894925d606264666a71777c828a9094979b9ea2a2a2a19e999592585b5f61646a72787e848c9295989c9f",
        "a2a2a1a09c97939054585c5f636971787e848c9194979a9d9e9e9d9b97928d8a5255595d616770767c828a8f91949799979796948f8a8582",
        "5154585c5f656e747a7f878c8e90939590908f8c87827c795154585b5e646d73787d84898b8d90938b8b8a87827c77744e53595f63686f74",
        "7b7e83888a8a89878684807b75706c6a51565d62666c72777c7f84888a89878683817d77726d6967555a61666a70767b7f82858889888583",
        "7f7d79736e696563",
    ];
    const DEEP: &[&str] = &[
        "ffd8ffe000104a46494600010100000100010000ffdb0043000a07070807060a0808080b0a0a0b0e18100e0d0d0e1d15161118231f252422",
        "1f2221262b372f26293429212230413134393b3e3e3e252e4449433c48373d3e3bffc1000b0c0013001801011100ffc40016000101010000",
        "00000000000000000000000b0a05ffc4002a10000005020503030500000000000000000102030405070800060a1112092231134161141633",
        "7172ffda0008010100003f00bfce993d52a895a7dae473c9e8f60c546ec0a6309c00a21b1713cbaa0f58adb7c7650cc595d1cc118437a6a2",
        "7c4ab143d84306f357ba8ddbf750aba955bacab07c57d2021b0f136fb9b0aa3d792c3a46d16dda72272dcc0b43b5667214a929b6c2051c0e",
        "e6a24a3b7395babdcf42e5c9b9576455da842824a1cde444318ba7e34e45e4d55ae7099857849a5c877443fe3388790fde166b5585ca5655",
        "a1732a0a67e92325c14ede29ede3f9c1ebb15cf506ecc3eed04e639c8777d42651dfbbe00308d5a4d2daa8abb88cb2e5c5368255612243cc",
        "cdf71f6f9c7fffd9",
    ];
    const DEEP_PIXELS: &[&str] = &[
        "a86bb5ccfdcaeb1f51fc7ff6ff1fa2f0ce4dd5fc38b119c988f75662f53c46c3da37936bb0bc39d52e46f1bfa2ff9fffffef9cef2e20d24b",
        "f7acf98f86a74c64957d4d847444545cb3fc68d7fe69f29f9afd5fcdf92f18e5bd79c76b4da2e9027e46e760f56e4f94c94d551cb14c32d3",
        "be0deaff0bf30f10eb2e1fd56c6bb67a4693381f71a63f59051c4d84d851858dabebcccbfd70deae27e2edeed77cc7befaf79ef8d27c76cc",
        "5f653e4bd47d4724a55175b7a58b50c28cb9d0fd2bd08c9fc13b46a5c95584b73763a55a49d4093b53a23c84264c7591a23af7b9fc01c2ac",
        "1bbc6b31a8a9a38a77926885834993d43312c02962ad2fb383453546a1bac9b3eb6cb68b2fab09f991d8257195fa4ee3f131425f1ea19318",
        "c1c52352e03d84eaa5dad1b20b1daeca689c18e87f96dd5b74a238828a1db12e0b60a20ac1131a5271375495aeab37b4eb15ab6a0b93a83f",
        "7145ee4bf3a72951a30fe06001e0170330ae15723f357481bd1bedbc4b53ac49ee8f07ce6a656f43231220912408a00300000a03d0c717e2",
        "7138d4b3cd0cc2c6dbd4b1fa2990c7cd6885474072e71f11200980320150450a4151221326443563dd4d9fd25c6cb8fa779437f56a356142",
        "c3172381811100d30db1261a025b330433545657ecee6fdd0cfdbfdac998b83b6fd5c249e3962cd22c1d51c11d523c2d93ad4965a96be7cb",
        "f75eeee2ed4cc3baf99be87472c6014fe4153732fb2cc2e53393b846e54f63d74e858958faef0ce36d4cc36af19ba87774c6355574984263",
        "de3da41748551b5f16ee7ee907a0fb0bf70ec3dd8ce3bbaa8895283f72063e5714e44984844b252a5b469277a87a98eaadbb2c9beb4dfdd0",
        "3c04ae19bf89e7996b15ef5534f74db4f95575ef6af7a48ae9ccaefc0ed09de9d93cd4bcfacb9ad89978a6915cc5304cd4ad4ca5245bb679",
        "76c875997ac7bf2d0ddfced1",
    ];

    fn hex(s: &[&str], digits: usize) -> Vec<u16> {
        let s = s.concat();
        (0..s.len()).step_by(digits).map(|i| u16::from_str_radix(&s[i..i + digits], 16).unwrap()).collect()
    }

    #[test]
    fn files_decode_as_libjpeg_decodes_them() {
        for (file, want, digits, precision) in [(RESTARTS, RESTARTS_PIXELS, 2, 8), (COLOUR, COLOUR_PIXELS, 2, 8), (DEEP, DEEP_PIXELS, 3, 12)] {
            let file: Vec<u8> = hex(file, 2).iter().map(|&v| v as u8).collect();
            let want = hex(want, digits);
            let g = decode(&file).unwrap();
            assert_eq!((g.width, g.height, g.precision, g.rows), (24, 19, precision, 19));
            // libjpeg's inverse transform is in integers: a level apart at most
            assert!(g.samples.iter().zip(&want).all(|(a, b)| a.abs_diff(*b) <= 1), "{precision}");
        }
        // broken off, and with a piece between two restarts gone
        let file: Vec<u8> = hex(RESTARTS, 2).iter().map(|&v| v as u8).collect();
        let (whole, cut) = (decode(&file).unwrap(), decode(&file[..file.len() - 30]).unwrap());
        assert!(cut.rows < 19 && cut.samples[..24 * cut.rows] == whole.samples[..24 * cut.rows]);
        let marks: Vec<usize> = (0..file.len() - 1).filter(|&i| file[i] == 0xFF && (0xD0..=0xD7).contains(&file[i + 1])).collect();
        let gap = decode(&[&file[..marks[2]], &file[marks[3]..]].concat()).unwrap();
        let off: Vec<usize> = (0..24 * 19).filter(|&i| gap.samples[i] != whole.samples[i]).map(|i| i / 24 / 8 * 3 + i % 24 / 8).collect();
        assert!(off.iter().all(|&b| b == 3) && !off.is_empty());
    }

    #[test]
    fn our_own_files_read_back() {
        let pixels: Vec<u8> = (0..70 * 33).map(|i| ((i % 70) * 3 + i / 70) as u8).collect();
        let g = decode(&file(70, &pixels, 90)).unwrap();
        assert_eq!((g.width, g.height, g.rows), (70, 33, 33));
        assert!(g.samples.iter().zip(&pixels).all(|(a, &b)| a.abs_diff(b as u16) <= 12));
        assert!(decode(b"GIF89a").is_none() && decode(&[0xFF, 0xD8, 0xFF]).is_none());
    }
}
