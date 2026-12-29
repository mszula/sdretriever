//! MPEG-2 video (ISO/IEC 13818-2, Main profile): what ATSC and most of the older DVB-T and DTMB stations send. No browser
//! decodes it, so it is decoded here, frames and fields alike. A picture is macroblocks of 16 × 16: each is predicted from
//! one or two pictures near it in time, from whole frames or from single fields, and corrected by blocks of 8 × 8 that
//! come as run and level codes of their cosine transform. What was lost on the way stays as it was in the picture before.
//!
//! The code tables (annex B) were checked against FFmpeg's.

use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

use crate::yuv::{Frame, Shown};

/// Bits of a unit, the first one the highest. Past the end there are zeros.
pub(crate) struct Bits<'a> {
    d: &'a [u8],
    pub at: usize,
}

impl<'a> Bits<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Bits { d, at: 0 }
    }

    /// The next 32 bits, not taken.
    #[inline(always)]
    pub fn look(&self) -> u32 {
        let (i, s) = (self.at >> 3, self.at & 7);
        let v = match self.d.get(i..i + 8) {
            Some(b) => u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            None => (0..8).fold(0, |v, k| v << 8 | self.d.get(i + k).copied().unwrap_or(0) as u64),
        };
        (v << s >> 32) as u32
    }

    #[inline(always)]
    pub fn skip(&mut self, n: usize) {
        self.at += n;
    }

    /// Up to 32 bits.
    #[inline(always)]
    pub fn take(&mut self, n: usize) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.look() >> (32 - n);
        self.at += n;
        v
    }

    #[inline(always)]
    pub fn flag(&mut self) -> bool {
        self.take(1) == 1
    }

    /// Whether it ran past the end.
    pub fn over(&self) -> bool {
        self.at > self.d.len() * 8
    }
}

// ---------- the code tables ----------

/// A code's length and what it stands for, by the bits it begins with.
type Lut = Vec<(u8, u8)>;

/// A table by `n` bits from codes given as (bits, length), each standing for its number.
fn lut(n: usize, codes: &[(u16, u8)]) -> Lut {
    let mut t = vec![(0, 0); 1 << n];
    for (i, &(code, len)) in codes.iter().enumerate().filter(|(_, c)| c.1 > 0) {
        let free = n - len as usize;
        t[(code as usize) << free..(code as usize + 1) << free].fill((len, i as u8));
    }
    t
}

const INCREMENT: [(u16, u8); 35] = [
    (1, 1), (3, 3), (2, 3), (3, 4), (2, 4), (3, 5), (2, 5), (7, 7), (6, 7), (11, 8), (10, 8), (9, 8), (8, 8), (7, 8), (6, 8), (23, 10), (22, 10), (21, 10),
    (20, 10), (19, 10), (18, 10), (35, 11), (34, 11), (33, 11), (32, 11), (31, 11), (30, 11), (29, 11), (28, 11), (27, 11), (26, 11), (25, 11), (24, 11),
    (8, 11), (15, 11),
];
const PATTERN: [(u16, u8); 64] = [
    (1, 9), (11, 5), (9, 5), (13, 6), (13, 4), (23, 7), (19, 7), (31, 8), (12, 4), (22, 7), (18, 7), (30, 8), (19, 5), (27, 8), (23, 8), (19, 8), (11, 4),
    (21, 7), (17, 7), (29, 8), (17, 5), (25, 8), (21, 8), (17, 8), (15, 6), (15, 8), (13, 8), (3, 9), (15, 5), (11, 8), (7, 8), (7, 9), (10, 4), (20, 7),
    (16, 7), (28, 8), (14, 6), (14, 8), (12, 8), (2, 9), (16, 5), (24, 8), (20, 8), (16, 8), (14, 5), (10, 8), (6, 8), (6, 9), (18, 5), (26, 8), (22, 8),
    (18, 8), (13, 5), (9, 8), (5, 8), (5, 9), (12, 5), (8, 8), (4, 8), (4, 9), (7, 3), (10, 5), (8, 5), (12, 6),
];
const MOTION: [(u16, u8); 17] = [
    (1, 1), (1, 2), (1, 3), (1, 4), (3, 6), (5, 7), (4, 7), (3, 7), (11, 9), (10, 9), (9, 9), (17, 10), (16, 10), (15, 10), (14, 10), (13, 10), (12, 10),
];
const DC_LUMA: [(u16, u8); 12] = [(4, 3), (0, 2), (1, 2), (5, 3), (6, 3), (14, 4), (30, 5), (62, 6), (126, 7), (254, 8), (510, 9), (511, 9)];
const DC_CHROMA: [(u16, u8); 12] = [(0, 2), (1, 2), (2, 2), (6, 3), (14, 4), (30, 5), (62, 6), (126, 7), (254, 8), (510, 9), (1022, 10), (1023, 10)];

/// What a macroblock brings (tables B.2 to B.4).
const QUANT: u8 = 1;
const FORWARD: u8 = 2;
const BACKWARD: u8 = 4;
const CODED: u8 = 8;
const INTRA: u8 = 16;

/// (code, length, what it brings) for I, P and B pictures.
const TYPES: [&[(u16, u8, u8)]; 3] = [
    &[(1, 1, INTRA), (1, 2, INTRA | QUANT)],
    &[
        (1, 1, FORWARD | CODED), (1, 2, CODED), (1, 3, FORWARD), (3, 5, INTRA), (2, 5, FORWARD | CODED | QUANT), (1, 5, CODED | QUANT), (1, 6, INTRA | QUANT),
    ],
    &[
        (2, 2, FORWARD | BACKWARD), (3, 2, FORWARD | BACKWARD | CODED), (2, 3, BACKWARD), (3, 3, BACKWARD | CODED), (2, 4, FORWARD), (3, 4, FORWARD | CODED),
        (3, 5, INTRA), (2, 5, FORWARD | BACKWARD | CODED | QUANT), (3, 6, FORWARD | CODED | QUANT), (2, 6, BACKWARD | CODED | QUANT), (1, 6, INTRA | QUANT),
    ],
];

/// The run and level codes: how many levels each run has, run after run from 0.
const LEVELS: [u8; 32] = [40, 18, 5, 4, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1];
/// Their codes and lengths, in that order, then the escape and the end of a block: tables B.14 and B.15.
const RUN_LEVEL: [[(u16, u8); 113]; 2] = [
    [
        (3, 2), (4, 4), (5, 5), (6, 7), (38, 8), (33, 8), (10, 10), (29, 12), (24, 12), (19, 12), (16, 12), (26, 13), (25, 13), (24, 13), (23, 13), (31, 14),
        (30, 14), (29, 14), (28, 14), (27, 14), (26, 14), (25, 14), (24, 14), (23, 14), (22, 14), (21, 14), (20, 14), (19, 14), (18, 14), (17, 14), (16, 14),
        (24, 15), (23, 15), (22, 15), (21, 15), (20, 15), (19, 15), (18, 15), (17, 15), (16, 15), (3, 3), (6, 6), (37, 8), (12, 10), (27, 12), (22, 13),
        (21, 13), (31, 15), (30, 15), (29, 15), (28, 15), (27, 15), (26, 15), (25, 15), (19, 16), (18, 16), (17, 16), (16, 16), (5, 4), (4, 7), (11, 10),
        (20, 12), (20, 13), (7, 5), (36, 8), (28, 12), (19, 13), (6, 5), (15, 10), (18, 12), (7, 6), (9, 10), (18, 13), (5, 6), (30, 12), (20, 16), (4, 6),
        (21, 12), (7, 7), (17, 12), (5, 7), (17, 13), (39, 8), (16, 13), (35, 8), (26, 16), (34, 8), (25, 16), (32, 8), (24, 16), (14, 10), (23, 16),
        (13, 10), (22, 16), (8, 10), (21, 16), (31, 12), (26, 12), (25, 12), (23, 12), (22, 12), (31, 13), (30, 13), (29, 13), (28, 13), (27, 13), (31, 16),
        (30, 16), (29, 16), (28, 16), (27, 16), (1, 6), (2, 2),
    ],
    [
        (2, 2), (6, 3), (7, 4), (28, 5), (29, 5), (5, 6), (4, 6), (123, 7), (124, 7), (35, 8), (34, 8), (250, 8), (251, 8), (254, 8), (255, 8), (31, 14),
        (30, 14), (29, 14), (28, 14), (27, 14), (26, 14), (25, 14), (24, 14), (23, 14), (22, 14), (21, 14), (20, 14), (19, 14), (18, 14), (17, 14), (16, 14),
        (24, 15), (23, 15), (22, 15), (21, 15), (20, 15), (19, 15), (18, 15), (17, 15), (16, 15), (2, 3), (6, 5), (121, 7), (39, 8), (32, 8), (22, 13),
        (21, 13), (31, 15), (30, 15), (29, 15), (28, 15), (27, 15), (26, 15), (25, 15), (19, 16), (18, 16), (17, 16), (16, 16), (5, 5), (7, 7), (252, 8),
        (12, 10), (20, 13), (7, 5), (38, 8), (28, 12), (19, 13), (6, 6), (253, 8), (18, 12), (7, 6), (4, 9), (18, 13), (6, 7), (30, 12), (20, 16), (4, 7),
        (21, 12), (5, 7), (17, 12), (120, 7), (17, 13), (122, 7), (16, 13), (33, 8), (26, 16), (37, 8), (25, 16), (36, 8), (24, 16), (5, 9), (23, 16),
        (7, 9), (22, 16), (13, 10), (21, 16), (31, 12), (26, 12), (25, 12), (23, 12), (22, 12), (31, 13), (30, 13), (29, 13), (28, 13), (27, 13), (31, 16),
        (30, 16), (29, 16), (28, 16), (27, 16), (1, 6), (6, 4),
    ],
];

/// A run and level code: its length without the sign (0 for none such), the run and the level.
#[derive(Clone, Copy, Default)]
struct RunLevel {
    len: u8,
    run: u8,
    level: u8,
}

/// Runs that mean something else.
const ESCAPE: u8 = 64;
const END: u8 = 65;

struct Tables {
    increment: Lut,
    pattern: Lut,
    motion: Lut,
    dc: [Lut; 2],
    types: [Vec<(u8, u8)>; 3],
    /// By the first 10 bits of 16, and by all 16 where those before the last 10 are zeros.
    coefficients: [(Vec<RunLevel>, Vec<RunLevel>); 2],
}

fn tables() -> &'static Tables {
    static T: OnceLock<Tables> = OnceLock::new();
    T.get_or_init(|| {
        let mut codes: Vec<(u8, u8)> = (0..32u8).flat_map(|run| (1..=LEVELS[run as usize]).map(move |l| (run, l))).collect();
        codes.extend([(ESCAPE, 0), (END, 0)]);
        let coefficients = RUN_LEVEL.each_ref().map(|t| {
            let (mut head, mut tail) = (vec![RunLevel::default(); 1024], vec![RunLevel::default(); 1024]);
            for (&(code, len), &(run, level)) in t.iter().zip(&codes) {
                let first = (code as usize) << (16 - len);
                let c = RunLevel { len, run, level };
                if first < 1024 {
                    tail[first..first + (1 << (16 - len))].fill(c);
                } else {
                    head[first >> 6..(first >> 6) + (1 << (10 - len))].fill(c);
                }
            }
            (head, tail)
        });
        let types = TYPES.map(|t| {
            let mut v = vec![(0, 0); 64];
            for &(code, len, what) in t {
                let free = 6 - len;
                v[(code as usize) << free..(code as usize + 1) << free].fill((len, what));
            }
            v
        });
        Tables {
            increment: lut(11, &INCREMENT),
            pattern: lut(9, &PATTERN),
            motion: lut(10, &MOTION),
            dc: [lut(9, &DC_LUMA), lut(10, &DC_CHROMA)],
            types,
            coefficients,
        }
    })
}

/// The next code of a table by `n` bits.
#[inline(always)]
fn code(b: &mut Bits, t: &[(u8, u8)], n: usize) -> Option<u8> {
    let (len, v) = t[(b.look() >> (32 - n)) as usize];
    b.skip(len as usize);
    (len > 0).then_some(v)
}

/// The order in which a block's coefficients come, as places in rows of eight (7.3).
pub(crate) const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29,
    22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
const ALTERNATE: [u8; 64] = [
    0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49, 41, 33, 26, 18, 3, 11, 4, 12, 19, 27, 34, 42, 50, 58, 35, 43, 51, 59, 20, 28, 5, 13, 6, 14, 21,
    29, 36, 44, 52, 60, 37, 45, 53, 61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
];
const DEFAULT_INTRA: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38, 22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40,
    48, 26, 27, 29, 32, 35, 40, 48, 58, 26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];
const STEPS: [u8; 32] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64, 72, 80, 88, 96, 104, 112];
/// Frames a second as a fraction.
pub(crate) const RATES: [(u32, u32); 9] = [(25, 1), (24000, 1001), (24, 1), (25, 1), (30000, 1001), (30, 1), (50, 1), (60000, 1001), (60, 1)];

// ---------- the transform ----------

/// Eight values across, one for each column.
pub(crate) type Row = [i32; 8];

/// One pass of the inverse cosine transform down the columns, `shift` bits taken off what comes out.
#[inline(always)]
fn pass(x: &mut [Row; 8], shift: i32) {
    // √2·cos(kπ/16) in 1/2048
    const C: [i32; 8] = [2048, 2841, 2676, 2408, 2048, 1609, 1108, 565];
    let round = 1 << (shift - 1);
    let (mut even, mut odd) = ([[0i32; 8]; 4], [[0i32; 8]; 4]);
    for i in 0..8 {
        let v: [i32; 8] = std::array::from_fn(|k| x[k][i]);
        let (a, b) = ((v[0] + v[4]) * C[0] + round, (v[0] - v[4]) * C[0] + round);
        let (c, d) = (v[2] * C[2] + v[6] * C[6], v[2] * C[6] - v[6] * C[2]);
        (even[0][i], even[1][i], even[2][i], even[3][i]) = (a + c, b + d, b - d, a - c);
        odd[0][i] = v[1] * C[1] + v[3] * C[3] + v[5] * C[5] + v[7] * C[7];
        odd[1][i] = v[1] * C[3] - v[3] * C[7] - v[5] * C[1] - v[7] * C[5];
        odd[2][i] = v[1] * C[5] - v[3] * C[1] + v[5] * C[7] + v[7] * C[3];
        odd[3][i] = v[1] * C[7] - v[3] * C[5] + v[5] * C[3] - v[7] * C[1];
    }
    for k in 0..4 {
        for i in 0..8 {
            x[k][i] = (even[k][i] + odd[k][i]) >> shift;
            x[7 - k][i] = (even[k][i] - odd[k][i]) >> shift;
        }
    }
}

/// The block whose coefficients are in `x`, a row for each horizontal frequency: its samples by lines.
fn inverse(x: &mut [Row; 8]) {
    pass(x, 8);
    let y: [Row; 8] = std::array::from_fn(|i| std::array::from_fn(|k| x[k][i]));
    *x = y;
    pass(x, 17);
}

// ---------- headers ----------

#[derive(Clone, Default)]
struct Sequence {
    width: usize,
    height: usize,
    aspect: u8,
    rate: (u32, u32),
    progressive: bool,
    /// No B pictures: each is shown as it comes.
    low_delay: bool,
    /// What the header said before its extension came, which tells MPEG-2 from MPEG-1.
    whole: bool,
}

/// Which lines a picture or a prediction is made of.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Lines {
    Top,
    Bottom,
    All,
}

impl Lines {
    fn of(parity: usize) -> Lines {
        if parity == 0 { Lines::Top } else { Lines::Bottom }
    }

    fn other(self) -> Lines {
        if self == Lines::Top { Lines::Bottom } else { Lines::Top }
    }
}

#[derive(Clone)]
struct Picture {
    /// 0 for I, 1 for P, 2 for B.
    kind: usize,
    lines: Lines,
    f_code: [[u8; 2]; 2],
    dc_precision: u8,
    top_first: bool,
    /// All macroblocks predicted from frames and transformed as frames.
    plain: bool,
    concealment: bool,
    steps: bool,
    intra_table: bool,
    alternate: bool,
    repeat: bool,
    progressive: bool,
    /// The second field of a frame whose first is in already.
    second: bool,
}

/// What a frame in the making is.
struct Making {
    frame: Frame,
    kind: usize,
    /// The field that is in, while the other is awaited.
    half: Option<Lines>,
    pts_us: Option<i64>,
    progressive: bool,
    top_first: bool,
    repeat: bool,
}

/// A frame done and when it is to be shown.
struct Done {
    frame: Arc<Frame>,
    pts_us: Option<i64>,
    progressive: bool,
    top_first: bool,
    repeat: bool,
}

#[derive(Default)]
pub struct Decoder {
    seq: Option<Sequence>,
    /// Quantiser weights of intra blocks and of others, in rows of eight.
    weights: Option<[[u8; 64]; 2]>,
    picture: Option<Picture>,
    making: Option<Making>,
    /// The two reference pictures: the older one and the later one, which is not shown yet.
    refs: [Option<Arc<Frame>>; 2],
    waiting: Option<Done>,
    units: Units,
    /// When the picture that begins next is shown, as far as a packet said it.
    pts_us: Option<i64>,
    next_us: Option<i64>,
}

impl Decoder {
    pub fn new() -> Decoder {
        Decoder::default()
    }

    /// The contents of a PES packet: the pictures that are ready to be shown.
    pub fn push(&mut self, data: &[u8], pts_us: Option<i64>, out: &mut Vec<Shown>) {
        for u in self.units.push(data, pts_us) {
            self.unit(&u, out);
        }
    }

    /// What is left when the stream ends.
    pub fn flush(&mut self, out: &mut Vec<Shown>) {
        if let Some(u) = self.units.rest() {
            self.unit(&u, out);
        }
        self.finish(out);
        if let Some(d) = self.waiting.take() {
            self.show(d, out);
        }
    }

    /// The stream was interrupted: nothing decoded before holds.
    pub fn reset(&mut self) {
        *self = Decoder { seq: self.seq.take(), weights: self.weights.take(), ..Decoder::default() };
    }

    fn unit(&mut self, u: &Unit, out: &mut Vec<Shown>) {
        let (code, body) = (u.data[0], &u.data[1..]);
        self.pts_us = u.pts_us.or(self.pts_us);
        match code {
            0x00 => self.picture = picture_header(body),
            0x01..=0xAF => self.slice(code as usize, body),
            0xB3 => {
                self.finish(out);
                self.sequence(body);
            }
            0xB5 => match body.first().map(|b| b >> 4) {
                Some(1) => self.sequence_extension(body),
                Some(3) => self.matrices(&mut Bits { d: body, at: 4 }),
                Some(8) => self.start(body, out),
                _ => {}
            },
            0xB7 => self.finish(out),
            _ => {}
        }
    }

    fn sequence(&mut self, d: &[u8]) {
        let mut b = Bits::new(d);
        let (width, height, aspect, rate) = (b.take(12) as usize, b.take(12) as usize, b.take(4) as u8, b.take(4) as usize);
        b.skip(18 + 1 + 10 + 1);
        self.weights = Some([DEFAULT_INTRA, [16; 64]]);
        self.matrices(&mut b);
        let rate = RATES.get(rate).copied().unwrap_or(RATES[0]);
        let same = self.seq.as_ref().is_some_and(|s| (s.width & 0xFFF, s.height & 0xFFF, s.rate) == (width, height, rate));
        if !same {
            // another picture size: the pictures so far predict nothing any more
            self.seq = Some(Sequence { width, height, aspect, rate, progressive: true, low_delay: false, whole: false });
            self.refs = [None, None];
        } else if let Some(s) = &mut self.seq {
            s.aspect = aspect;
        }
    }

    fn sequence_extension(&mut self, d: &[u8]) {
        let mut b = Bits { d, at: 4 + 8 };
        let Some(s) = &mut self.seq else { return };
        s.progressive = b.flag();
        let chroma = b.take(2);
        s.width = s.width & 0xFFF | (b.take(2) as usize) << 12;
        s.height = s.height & 0xFFF | (b.take(2) as usize) << 12;
        b.skip(12 + 1 + 8);
        s.low_delay = b.flag();
        // only 4:2:0, which is all that television sends to homes
        s.whole = chroma == 1 && s.width > 0 && s.height > 0 && s.width <= 4096 && s.height <= 2304;
    }

    /// The quantiser matrices that a sequence header and an extension may bring.
    fn matrices(&mut self, b: &mut Bits) {
        let Some(w) = &mut self.weights else { return };
        for m in w {
            if b.flag() {
                ZIGZAG.iter().for_each(|&i| m[i as usize] = b.take(8).max(1) as u8);
            }
        }
    }

    /// The picture coding extension: with it all is known of the picture that begins.
    fn start(&mut self, d: &[u8], out: &mut Vec<Shown>) {
        let mut b = Bits { d, at: 4 };
        let (Some(mut p), pts_us) = (self.picture.take(), self.pts_us.take()) else { return };
        p.f_code = [[b.take(4) as u8, b.take(4) as u8], [b.take(4) as u8, b.take(4) as u8]];
        p.dc_precision = b.take(2) as u8;
        p.lines = match b.take(2) {
            1 => Lines::Top,
            2 => Lines::Bottom,
            _ => Lines::All,
        };
        (p.top_first, p.plain, p.concealment) = (b.flag(), b.flag(), b.flag());
        (p.steps, p.intra_table, p.alternate, p.repeat) = (b.flag(), b.flag(), b.flag(), b.flag());
        b.skip(1);
        p.progressive = b.flag();
        let Some(seq) = self.seq.clone().filter(|s| s.whole) else { return };
        // the other field of the frame at hand, or a new frame
        p.second = p.lines != Lines::All && self.making.as_ref().is_some_and(|m| m.half == Some(p.lines.other()) && (m.kind == 2) == (p.kind == 2));
        if !p.second {
            self.finish(out);
            let needs = [0, 1, 2][p.kind];
            if self.refs.iter().flatten().count() < needs {
                return;
            }
            let (w, h) = (seq.width.next_multiple_of(16), seq.height.next_multiple_of(if seq.progressive { 16 } else { 32 }));
            // what does not come stays as it was
            let frame = self.refs[1].as_ref().filter(|f| (f.width, f.height) == (w, h)).map_or_else(|| Frame::new(w, h), |f| (**f).clone());
            self.making = Some(Making {
                frame,
                kind: p.kind,
                half: None,
                pts_us,
                progressive: p.progressive || seq.progressive,
                top_first: if p.lines == Lines::All { p.top_first } else { p.lines == Lines::Top },
                repeat: p.repeat,
            });
        }
        if let Some(m) = &mut self.making {
            m.half = if p.second || p.lines == Lines::All { None } else { Some(p.lines) };
            self.picture = Some(p);
        }
    }

    /// The frame at hand is complete, as far as it came.
    fn finish(&mut self, out: &mut Vec<Shown>) {
        let Some(m) = self.making.take() else { return };
        let frame = Arc::new(m.frame);
        let done = Done { frame: frame.clone(), pts_us: m.pts_us, progressive: m.progressive, top_first: m.top_first, repeat: m.repeat };
        if m.kind == 2 {
            self.show(done, out);
            return;
        }
        let [_, last] = std::mem::take(&mut self.refs);
        self.refs = [last, Some(frame)];
        if let Some(d) = self.waiting.replace(done) {
            self.show(d, out);
        }
        if self.seq.as_ref().is_some_and(|s| s.low_delay) {
            if let Some(d) = self.waiting.take() {
                self.show(d, out);
            }
        }
    }

    fn show(&mut self, d: Done, out: &mut Vec<Shown>) {
        let Some(s) = &self.seq else { return };
        let frame_us = 1_000_000 * s.rate.1 as i64 / s.rate.0 as i64;
        // three fields instead of two: film at 24 frames a second in 30
        let duration_us = if d.repeat && !s.progressive { frame_us * 3 / 2 } else { frame_us };
        let pts_us = d.pts_us.or(self.next_us);
        self.next_us = pts_us.map(|t| t + duration_us);
        let aspect = match s.aspect {
            2 => (4, 3),
            3 => (16, 9),
            4 => (221, 100),
            _ => (s.width as u32, s.height as u32),
        };
        out.push(Shown {
            frame: d.frame,
            width: s.width,
            height: s.height,
            aspect,
            pts_us,
            duration_us,
            interlaced: !d.progressive,
            top_first: d.top_first,
        });
    }

    fn slice(&mut self, number: usize, d: &[u8]) {
        let (Some(p), Some(m), Some(seq), Some(weights)) = (&self.picture, &mut self.making, &self.seq, &self.weights) else { return };
        let mut b = Bits::new(d);
        let row = if seq.height > 2800 { (b.take(3) as usize) << 7 | (number & 0x7F) } else { number } - 1;
        let step = b.take(5) as usize;
        while b.flag() {
            b.skip(8);
        }
        let mut s = Slice {
            p,
            weights,
            refs: &self.refs,
            cur: &mut m.frame,
            t: tables(),
            b,
            step: quantiser(p, step),
            dc: [128 << p.dc_precision; 3],
            mv: [[[0; 2]; 2]; 2],
            last: 0,
            pred: [0; 384],
            blocks: [[[0; 8]; 8]; 6],
        };
        s.decode(row);
    }
}

/// A unit of an elementary stream from after its start code's prefix on, a byte at least, and the time that the packet
/// said in which it is the first to begin.
pub(crate) struct Unit {
    pub data: Vec<u8>,
    pub pts_us: Option<i64>,
}

/// Cuts the contents of PES packets into units, from a start code to the next.
#[derive(Default)]
pub(crate) struct Units {
    buf: Vec<u8>,
    /// Where in it the packets with a time stamp began.
    marks: VecDeque<(usize, i64)>,
}

impl Units {
    /// The units that `data` completes.
    pub fn push(&mut self, data: &[u8], pts_us: Option<i64>) -> Vec<Unit> {
        self.marks.extend(pts_us.map(|t| (self.buf.len(), t)));
        self.buf.extend_from_slice(data);
        let (mut units, mut begun, mut i) = (Vec::new(), None, 0);
        while let Some(at) = start_code(&self.buf, i) {
            units.extend(begun.map(|from| self.unit(from, at)));
            begun = Some(at);
            i = at + 3;
        }
        // the last one goes on in what comes next
        let from = begun.unwrap_or(self.buf.len().saturating_sub(3));
        self.buf.drain(..from);
        self.marks.iter_mut().for_each(|m| m.0 = m.0.saturating_sub(from));
        units
    }

    /// The last one, when nothing comes any more.
    pub fn rest(&mut self) -> Option<Unit> {
        let unit = (start_code(&self.buf, 0) == Some(0)).then(|| self.unit(0, self.buf.len()));
        *self = Units::default();
        unit
    }

    fn unit(&mut self, from: usize, to: usize) -> Unit {
        let mut pts_us = None;
        while self.marks.front().is_some_and(|m| m.0 <= from) {
            pts_us = self.marks.pop_front().map(|m| m.1);
        }
        Unit { data: self.buf[from + 3..to].to_vec(), pts_us }
    }
}

/// Where the next start code's prefix is from `i` on.
pub(crate) fn start_code(d: &[u8], mut i: usize) -> Option<usize> {
    while i + 3 < d.len() {
        // the third byte says how far it is safe to go
        match d[i + 2] {
            0 => i += 1,
            1 if d[i] == 0 && d[i + 1] == 0 => return Some(i),
            _ => i += 3,
        }
    }
    None
}

fn picture_header(d: &[u8]) -> Option<Picture> {
    let mut b = Bits::new(d);
    b.skip(10);
    let kind = (b.take(3) as usize).checked_sub(1).filter(|k| *k < 3)?;
    Some(Picture {
        kind,
        lines: Lines::All,
        f_code: [[15; 2]; 2],
        dc_precision: 0,
        top_first: false,
        plain: true,
        concealment: false,
        steps: false,
        intra_table: false,
        alternate: false,
        repeat: false,
        progressive: true,
        second: false,
    })
}

fn quantiser(p: &Picture, code: usize) -> i32 {
    if p.steps { STEPS[code] as i32 } else { 2 * code as i32 }
}

// ---------- slices ----------

/// Half samples to the right and down.
type Vector = [i32; 2];

struct Slice<'a> {
    p: &'a Picture,
    weights: &'a [[u8; 64]; 2],
    refs: &'a [Option<Arc<Frame>>; 2],
    cur: &'a mut Frame,
    t: &'static Tables,
    b: Bits<'a>,
    step: i32,
    dc: [i32; 3],
    /// The vectors the next ones are given against: [first or second][forward or backward].
    mv: [[Vector; 2]; 2],
    /// The directions of the macroblock before, which a B picture's skipped ones take over.
    last: u8,
    /// The prediction: 16 × 16 of luma, then 8 × 8 of each colour.
    pred: [u8; 384],
    blocks: [[Row; 8]; 6],
}

impl Slice<'_> {
    fn decode(&mut self, row: usize) -> Option<()> {
        let columns = self.cur.width / 16;
        let rows = self.cur.height / if self.p.lines == Lines::All { 16 } else { 32 };
        if row >= rows {
            return None;
        }
        let mut x = usize::MAX;
        loop {
            // how far on the next macroblock is
            let mut on = 1;
            loop {
                match code(&mut self.b, &self.t.increment, 11)? {
                    33 => on += 33,
                    34 => {}
                    v => {
                        on += v as usize;
                        break;
                    }
                }
            }
            let next = x.wrapping_add(on);
            if next >= columns {
                return None;
            }
            if x != usize::MAX {
                for skipped in x + 1..next {
                    self.skipped(skipped, row);
                }
                if next > x + 1 {
                    self.dc = [128 << self.p.dc_precision; 3];
                    if self.p.kind == 1 {
                        self.mv = Default::default();
                    }
                }
            }
            x = next;
            self.macroblock(x, row)?;
            // a slice ends in at least 23 zeros
            if self.b.over() {
                return None;
            }
            if self.b.look() >> 9 == 0 {
                return Some(());
            }
        }
    }

    /// A macroblock with nothing sent: a P picture's stays where it was, a B picture's moves on as the one before.
    fn skipped(&mut self, x: usize, row: usize) {
        let (which, mv) = if self.p.kind == 1 { (FORWARD, Default::default()) } else { (self.last, self.mv[0]) };
        self.whole(x, row, which, mv);
        self.write(x, row, 0, false);
    }

    /// The prediction of a macroblock by one vector each way.
    fn whole(&mut self, x: usize, row: usize, which: u8, mv: [Vector; 2]) {
        let mut second = false;
        for (s, flag) in [(0, FORWARD), (1, BACKWARD)] {
            if which & flag != 0 {
                self.predict(s, self.p.lines, None, (x * 16, row * 16), 16, mv[s], second);
                second = true;
            }
        }
    }

    fn macroblock(&mut self, x: usize, row: usize) -> Option<()> {
        let (len, what) = self.t.types[self.p.kind][(self.b.look() >> 26) as usize];
        if len == 0 {
            return None;
        }
        self.b.skip(len as usize);
        let frame = self.p.lines == Lines::All;
        // the kind of prediction: 1 by fields (or 16 × 8), 2 the usual one, 3 dual prime
        let moves = what & (FORWARD | BACKWARD) != 0;
        let motion = if moves && !(frame && self.p.plain) { self.b.take(2) } else if frame { 2 } else { 1 };
        let by_field = frame && !self.p.plain && what & (INTRA | CODED) != 0 && self.b.flag();
        if what & QUANT != 0 {
            let c = self.b.take(5) as usize;
            self.step = quantiser(self.p, c);
        }
        if what & INTRA != 0 {
            if self.p.concealment {
                self.one_vector(0, 0, frame)?;
                self.b.skip(1);
            } else {
                self.mv = Default::default();
            }
        } else {
            self.dc = [128 << self.p.dc_precision; 3];
            if moves {
                self.motion(x, row, what, motion)?;
            } else {
                // coded without a vector: predicted from the same place
                self.mv = Default::default();
                self.whole(x, row, FORWARD, Default::default());
            }
            self.last = what & (FORWARD | BACKWARD);
        }
        let coded = if what & INTRA != 0 {
            0x3F
        } else if what & CODED != 0 {
            code(&mut self.b, &self.t.pattern, 9)?
        } else {
            0
        };
        for i in 0..6 {
            if coded & 0x20 >> i != 0 {
                self.blocks[i] = Default::default();
                if what & INTRA != 0 { self.intra(i)? } else { self.inter(i)? }
                inverse(&mut self.blocks[i]);
            }
        }
        if what & INTRA != 0 {
            self.pred.fill(0);
        }
        self.write(x, row, coded, by_field);
        Some(())
    }

    // ---------- motion ----------

    /// Reads one vector into the predictions of its kind; `frame` when it moves lines of frames.
    fn one_vector(&mut self, r: usize, s: usize, frame: bool) -> Option<Vector> {
        if !frame || self.p.lines != Lines::All {
            self.b.skip(1);
        }
        let v = [self.component(r, s, 0, false)?, self.component(r, s, 1, false)?];
        self.mv[1][s] = v;
        Some(v)
    }

    /// One component of a vector; `half` when the prediction is of frames' lines and the vector of fields'.
    fn component(&mut self, r: usize, s: usize, t: usize, half: bool) -> Option<i32> {
        let f = self.p.f_code[s][t].clamp(1, 9) as usize - 1;
        let size = code(&mut self.b, &self.t.motion, 10)? as i32;
        let mut delta = 0;
        if size != 0 {
            let minus = self.b.flag();
            delta = ((size - 1) << f) + self.b.take(f) as i32 + 1;
            if minus {
                delta = -delta;
            }
        }
        let p = &mut self.mv[r][s][t];
        let most = 16 << f;
        let mut v = (if half { *p >> 1 } else { *p }) + delta;
        if v < -most {
            v += 2 * most;
        } else if v >= most {
            v -= 2 * most;
        }
        *p = if half { v * 2 } else { v };
        Some(v)
    }

    fn motion(&mut self, x: usize, row: usize, what: u8, motion: u32) -> Option<()> {
        let at = (x * 16, row * 16);
        let lines = self.p.lines;
        let mut second = false;
        for (s, flag) in [(0, FORWARD), (1, BACKWARD)] {
            if what & flag == 0 {
                continue;
            }
            match (lines == Lines::All, motion) {
                (true, 2) => {
                    let v = [self.component(0, s, 0, false)?, self.component(0, s, 1, false)?];
                    self.mv[1][s] = v;
                    self.predict(s, lines, None, at, 16, v, second);
                }
                (true, 1) => {
                    // each field of the macroblock by its own vector, from either field
                    for r in 0..2 {
                        let from = Lines::of(self.b.take(1) as usize);
                        let v = [self.component(r, s, 0, false)?, self.component(r, s, 1, true)?];
                        self.predict(s, from, Some(Lines::of(r)), (at.0, at.1 / 2), 8, v, second);
                    }
                }
                (false, 1) => {
                    let from = Lines::of(self.b.take(1) as usize);
                    let v = [self.component(0, s, 0, false)?, self.component(0, s, 1, false)?];
                    self.mv[1][s] = v;
                    self.predict(s, from, None, at, 16, v, second);
                }
                (false, 2) => {
                    // the upper half by one vector and the lower one by another
                    for r in 0..2 {
                        let from = Lines::of(self.b.take(1) as usize);
                        let v = [self.component(r, s, 0, false)?, self.component(r, s, 1, false)?];
                        self.predict(s, from, None, (at.0, at.1 + 8 * r), 8, v, second);
                    }
                }
                (all, 3) => self.dual(at, all)?,
                _ => return None,
            }
            second = true;
        }
        Some(())
    }

    /// Dual prime: a field from the field like it by the vector, and from the other one by the vector scaled to its
    /// distance and corrected a little.
    fn dual(&mut self, at: (usize, usize), all: bool) -> Option<()> {
        let mut v = [0; 2];
        let mut more = [0; 2];
        for t in 0..2 {
            v[t] = self.component(0, 0, t, all && t == 1)?;
            more[t] = match self.b.look() >> 30 {
                2 => 1,
                3 => -1,
                _ => 0,
            };
            self.b.skip(if more[t] == 0 { 1 } else { 2 });
        }
        self.mv[1][0] = self.mv[0][0];
        let scaled = |times: i32, shift: i32| [(v[0] * times + (v[0] > 0) as i32 >> 1) + more[0], (v[1] * times + (v[1] > 0) as i32 >> 1) + more[1] + shift];
        if all {
            for (r, shift) in [(0, -1), (1, 1)] {
                let times = if (r == 0) == self.p.top_first { 1 } else { 3 };
                let (to, at) = (Lines::of(r), (at.0, at.1 / 2));
                self.predict(0, to, Some(to), at, 8, v, false);
                self.predict(0, to.other(), Some(to), at, 8, scaled(times, shift), true);
            }
        } else {
            let lines = self.p.lines;
            self.predict(0, lines, None, at, 16, v, false);
            self.predict(0, lines.other(), None, at, 16, scaled(1, if lines == Lines::Top { -1 } else { 1 }), true);
        }
        Some(())
    }

    /// Predicts `h` lines of the macroblock at `at` (in the lines of what it is predicted from) from lines `from` of the
    /// reference picture `s`, `v` away, into all of the prediction's lines or those of `to`. `second` averages it with
    /// what is there.
    fn predict(&mut self, s: usize, from: Lines, to: Option<Lines>, at: (usize, usize), h: usize, v: Vector, second: bool) {
        // P pictures look back at the later reference; a second field also at the first one of its own frame
        let own = self.p.kind == 1 && self.p.second && from != self.p.lines;
        let r: &Frame = if own {
            self.cur
        } else {
            match &self.refs[if self.p.kind == 1 { 1 } else { s }] {
                Some(r) => r,
                None => return,
            }
        };
        let w = r.width;
        let (skip, lines) = match from {
            Lines::All => (0, 1),
            Lines::Top => (0, 2),
            Lines::Bottom => (1, 2),
        };
        let row = at.1 % 16 & if to.is_none() { 15 } else { 0 };
        let (first, every) = match to {
            None => (row, 1),
            Some(t) => ((t == Lines::Bottom) as usize, 2),
        };
        let (luma, colour) = self.pred.split_at_mut(256);
        let source = |p: &'_ [u8], w: usize| (w * lines, p.len() / w / lines);
        let (stride, height) = source(&r.y, w);
        block(&mut luma[first * 16..], 16 * every, &r.y[skip * w..], stride, (w, height), at, (16, h), v, second);
        // the colours are half as large either way
        let v = [v[0] / 2, v[1] / 2];
        let (cw, first) = (w / 2, if to.is_none() { first / 2 } else { first });
        for (p, dst) in [&r.u, &r.v].into_iter().zip(colour.chunks_exact_mut(64)) {
            let (stride, height) = source(p, cw);
            block(&mut dst[first * 8..], 8 * every, &p[skip * cw..], stride, (cw, height), (at.0 / 2, at.1 / 2), (8, h / 2), v, second);
        }
    }

    // ---------- blocks ----------

    /// The coefficients of an intra block.
    fn intra(&mut self, i: usize) -> Option<()> {
        let (table, c) = if i < 4 { (0, 0) } else { (1, i - 3) };
        let size = code(&mut self.b, &self.t.dc[table], 9 + table)? as usize;
        if size > 0 {
            let v = self.b.take(size) as i32;
            // the lower half stands for the negative ones
            self.dc[c] += if v >> (size - 1) == 0 { v + 1 - (1 << size) } else { v };
        }
        let x = &mut self.blocks[i];
        x[0][0] = (self.dc[c] << (3 - self.p.dc_precision)).clamp(-2048, 2047);
        let sum = x[0][0];
        run_levels(&mut self.b, self.t, self.p, &self.weights[0], self.step, true, x, sum)
    }

    fn inter(&mut self, i: usize) -> Option<()> {
        run_levels(&mut self.b, self.t, self.p, &self.weights[1], self.step, false, &mut self.blocks[i], 0)
    }

    /// Puts the prediction and the blocks that were `coded` into the picture.
    fn write(&mut self, x: usize, row: usize, coded: u8, by_field: bool) {
        let w = self.cur.width;
        let (skip, lines) = match self.p.lines {
            Lines::All => (0, 1),
            Lines::Top => (0, 2),
            Lines::Bottom => (1, 2),
        };
        for i in 0..4 {
            // blocks of a frame that were transformed by fields lie in every other line
            let (from, every) = if by_field { (i >> 1, 2) } else { (8 * (i >> 1), 1) };
            let start = ((row * 16 + from) * lines + skip) * w + x * 16 + 8 * (i & 1);
            let pred = &self.pred[from * 16 + 8 * (i & 1)..];
            add(&mut self.cur.y[start..], w * lines * every, pred, 16 * every, (coded & 0x20 >> i != 0).then_some(&self.blocks[i]));
        }
        let start = (row * 8 * lines + skip) * w / 2 + x * 8;
        for (i, p) in [(4, &mut self.cur.u), (5, &mut self.cur.v)] {
            add(&mut p[start..], w / 2 * lines, &self.pred[256 + 64 * (i - 4)..], 8, (coded & 0x20 >> i != 0).then_some(&self.blocks[i]));
        }
    }
}

/// The run and level codes of a block to its end, dequantised, into `x`; `sum` is of what is there already.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn run_levels(b: &mut Bits, t: &Tables, p: &Picture, weights: &[u8; 64], step: i32, intra: bool, x: &mut [Row; 8], mut sum: i32) -> Option<()> {
    let scan = if p.alternate { &ALTERNATE } else { &ZIGZAG };
    let (head, tail) = &t.coefficients[(intra && p.intra_table) as usize];
    let mut at = intra as usize;
    if !intra && b.look() >> 31 == 1 {
        // the first code may be shorter, as a block that is coded does not end at once: 1 and the sign
        let level = (3 * weights[0] as i32 * step) >> 5;
        x[0][0] = if b.take(2) & 1 == 1 { -level } else { level };
        sum = x[0][0];
        at = 1;
    }
    loop {
        let v = b.look();
        let c = v >> 16;
        let e = if c >= 1024 { head[(c >> 6) as usize] } else { tail[c as usize] };
        if e.len == 0 {
            return None;
        }
        let (run, level, minus);
        if e.run < ESCAPE {
            minus = v << e.len >> 31 == 1;
            (run, level) = (e.run as usize, e.level as i32);
            b.skip(e.len as usize + 1);
        } else if e.run == END {
            b.skip(e.len as usize);
            break;
        } else {
            let l = (v << 12) as i32 >> 20;
            (run, level, minus) = ((v >> 20 & 63) as usize, l.abs(), l < 0);
            b.skip(24);
        }
        at += run;
        let &place = scan.get(at)?;
        at += 1;
        let (u, line) = ((place & 7) as usize, (place >> 3) as usize);
        let level = ((2 * level + !intra as i32) * weights[place as usize] as i32 * step) >> 5;
        let level = if minus { (-level).max(-2048) } else { level.min(2047) };
        x[u][line] = level;
        sum += level;
    }
    // the last coefficient is changed so that the sum is odd, which keeps encoders and decoders from drifting apart
    if sum & 1 == 0 {
        x[7][7] ^= 1;
    }
    Some(())
}

/// Adds a block to its prediction.
#[inline]
fn add(dst: &mut [u8], stride: usize, pred: &[u8], every: usize, block: Option<&[Row; 8]>) {
    for (y, (d, p)) in dst.chunks_mut(stride).zip(pred.chunks(every)).take(8).enumerate() {
        let (Some(d), Some(p)) = (d.first_chunk_mut::<8>(), p.first_chunk::<8>()) else { return };
        match block {
            Some(b) => (0..8).for_each(|i| d[i] = (p[i] as i32 + b[y][i]).clamp(0, 255) as u8),
            None => *d = *p,
        }
    }
}

/// Copies the block of `size` at `at` from lines `stride` apart of a plane of `room`, `v` half samples away, into `dst`.
#[allow(clippy::too_many_arguments)]
fn block(dst: &mut [u8], every: usize, src: &[u8], stride: usize, room: (usize, usize), at: (usize, usize), size: (usize, usize), v: Vector, second: bool) {
    let most = |room: usize, at: usize, size: usize, v: i32| {
        // vectors stay within the picture; in a broken stream they may not
        let last = 2 * room.saturating_sub(size) as i32;
        (2 * at as i32 + v).clamp(0, last) as usize
    };
    let (x, y) = (most(room.0, at.0, size.0, v[0]), most(room.1, at.1, size.1, v[1]));
    let src = &src[(y >> 1) * stride + (x >> 1)..];
    if size.0 == 16 {
        lines::<16>(dst, every, src, stride, size.1, (x & 1, y & 1), second);
    } else {
        lines::<8>(dst, every, src, stride, size.1, (x & 1, y & 1), second);
    }
}

#[inline]
fn lines<const N: usize>(dst: &mut [u8], every: usize, src: &[u8], stride: usize, h: usize, half: (usize, usize), second: bool) {
    let mut line = [0u8; N];
    for y in 0..h {
        let a = &src[y * stride..][..N];
        match half {
            (0, 0) => line.copy_from_slice(a),
            (0, _) => {
                let b = &src[(y + 1) * stride..][..N];
                (0..N).for_each(|i| line[i] = average(a[i], b[i]));
            }
            (_, 0) => {
                let b = &src[y * stride + 1..][..N];
                (0..N).for_each(|i| line[i] = average(a[i], b[i]));
            }
            _ => {
                let (b, c, d) = (&src[y * stride + 1..][..N], &src[(y + 1) * stride..][..N], &src[(y + 1) * stride + 1..][..N]);
                (0..N).for_each(|i| line[i] = ((a[i] as u16 + b[i] as u16 + c[i] as u16 + d[i] as u16 + 2) >> 2) as u8);
            }
        }
        let dst = &mut dst[y * every..][..N];
        if second {
            (0..N).for_each(|i| dst[i] = average(dst[i], line[i]));
        } else {
            dst.copy_from_slice(&line);
        }
    }
}

#[inline(always)]
pub(crate) fn average(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16 + 1) >> 1) as u8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::yuv::deinterlaced;

    /// Ten interlaced frames of a pattern that moves: ffmpeg's `geq` made 50 pictures a second with the formulas of `sent`,
    /// `tinterlace=interleave_top` put them together by two and `mpeg2video` coded them.
    const CLIP: &[u8] = include_bytes!("../tests/data/tv-mpeg2.bin");
    const SIZE: (usize, usize) = (96, 64);

    /// A sample of the pattern at a moment, in fields.
    fn sent(plane: usize, x: usize, y: usize, t: usize) -> f32 {
        let (x, y, t) = (x as f32, y as f32, t as f32);
        128.0 + match plane {
            0 => 60.0 * ((x + 2.0 * t) / 9.0).sin() * (y / 7.0).cos(),
            1 => 40.0 * ((x + t) / 8.0).sin(),
            _ => 40.0 * (y / 6.0).cos(),
        }
    }

    /// The square root of the mean square by which a frame is off, where `t` gives the moment of a line.
    fn off(f: &Frame, t: impl Fn(usize) -> usize) -> f32 {
        let (mut sum, mut n) = (0.0, 0);
        for (plane, samples) in [&f.y, &f.u, &f.v].into_iter().enumerate() {
            let w = if plane == 0 { f.width } else { f.width / 2 };
            for (i, s) in samples.iter().enumerate() {
                sum += (*s as f32 - sent(plane, i % w, i / w, t(i / w))).powi(2);
                n += 1;
            }
        }
        (sum / n as f32).sqrt()
    }

    fn decoded(piece: usize) -> Vec<Shown> {
        let (mut d, mut out) = (Decoder::new(), Vec::new());
        CLIP.chunks(piece).enumerate().for_each(|(i, c)| d.push(c, (i == 0).then_some(1_000_000), &mut out));
        d.flush(&mut out);
        out
    }

    #[test]
    fn an_interlaced_clip_comes_out_as_it_was() {
        for piece in [CLIP.len(), 100, 7] {
            let shown = decoded(piece);
            assert_eq!(shown.len(), 10);
            for (n, s) in shown.iter().enumerate() {
                assert_eq!((s.width, s.height, s.aspect, s.interlaced, s.top_first), (SIZE.0, SIZE.1, (4, 3), true, true));
                assert_eq!(s.duration_us, 40_000);
                let off = off(&s.frame, |y| 2 * n + y % 2);
                assert!(off < 2.0, "frame {n} is off by {off}");
            }
            // B pictures come after what they lie before
            let times: Vec<i64> = shown.iter().map(|s| s.pts_us.unwrap()).collect();
            assert!(times.windows(2).all(|t| t[1] - t[0] == 40_000), "{times:?}");
        }
    }

    #[test]
    fn deinterlacing_gives_one_moment_and_keeps_what_stands_still() {
        let shown = decoded(CLIP.len());
        let f = |i: usize| Some(&*shown[i].frame);
        for n in 1..9 {
            let cur = &shown[n].frame;
            let one = deinterlaced(f(n - 1), cur, f(n + 1), true);
            assert!(off(&one, |_| 2 * n) < 0.75 * off(cur, |_| 2 * n), "{n}: {} {}", off(&one, |_| 2 * n), off(cur, |_| 2 * n));
        }
        // the same picture before and after: not one sample changes
        let still = &shown[3].frame;
        assert_eq!(deinterlaced(Some(still), still, Some(still), true), **still);
    }

    #[test]
    fn broken_streams_do_no_harm() {
        let mut seed = 5u32;
        let mut random = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as usize
        };
        for _ in 0..200 {
            let mut c = CLIP.to_vec();
            for _ in 0..random() % 40 {
                let at = random() % c.len();
                c[at] ^= 1 << (random() % 8);
            }
            let (mut d, mut out) = (Decoder::new(), Vec::new());
            c.chunks(700).for_each(|c| d.push(c, None, &mut out));
            d.flush(&mut out);
        }
    }
}
