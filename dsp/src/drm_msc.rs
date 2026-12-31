//! The coding of DRM's main service channel (ETSI ES 201 980, clauses 6.2, 7.2, 7.3 and 7.6): the cells of a multiplex
//! frame out of their interleaving over one frame or five, and the frame's bits out of its cells. Each axis of a QAM
//! cell carries two or three bits, and each of them comes from a convolutional code of its own, the weaker bits from a
//! stronger one. So they are decoded one after another, each with those before it known, and then once more with all the
//! others known.
//!
//! The hierarchical modes (HMsym and HMmix) that editions of the standard before 4 had are not here: nobody is known to
//! send them, and the current edition has dropped them.

use std::collections::VecDeque;

use rustfft::num_complex::Complex32;

use crate::dab::{encode_step, prbs, viterbi};
use crate::drm::{permutation, tail};

/// A cell after the equaliser, and how much it is worth.
pub type Soft = (Complex32, f32);

/// A code rate RX/RY, and which of the mother code's outputs b0 to b3 are sent, step by step through a period (table
/// 27), as bit masks.
struct Rate {
    x: usize,
    y: usize,
    pattern: &'static [u8],
}

const R1_4: Rate = Rate { x: 1, y: 4, pattern: &[0b1111] };
const R1_3: Rate = Rate { x: 1, y: 3, pattern: &[0b0111] };
const R1_2: Rate = Rate { x: 1, y: 2, pattern: &[0b0011] };
const R2_3: Rate = Rate { x: 2, y: 3, pattern: &[0b0011, 1] };
const R3_4: Rate = Rate { x: 3, y: 4, pattern: &[0b0011, 1, 1] };
const R4_5: Rate = Rate { x: 4, y: 5, pattern: &[0b0011, 1, 1, 1] };
const R7_8: Rate = Rate { x: 7, y: 8, pattern: &[0b0011, 1, 1, 1, 1, 1, 1] };
const R8_9: Rate = Rate { x: 8, y: 9, pattern: &[0b0011, 1, 1, 1, 1, 1, 1, 1] };

/// The rates of the levels at each protection level, and the least common multiple of their denominators (tables 30
/// and 32).
static QAM16: [(&[Rate], usize); 2] = [(&[R1_3, R2_3], 3), (&[R1_2, R3_4], 4)];
static QAM64: [(&[Rate], usize); 4] =
    [(&[R1_4, R1_2, R3_4], 4), (&[R1_3, R2_3, R4_5], 15), (&[R1_2, R3_4, R7_8], 8), (&[R2_3, R4_5, R8_9], 45)];

/// Times through the levels at most; a third one changes next to nothing.
const PASSES: usize = 3;

struct Level {
    /// Bits in the part with the higher protection and in the other.
    info: [usize; 2],
    /// Which outputs are sent at every step, the tail's six included.
    masks: Vec<u8>,
    /// The bit interleaver: sent bit i is the code's bit `order[i]`.
    order: Vec<usize>,
}

/// How the bits of a multiplex frame are spread over its cells.
pub struct Msc {
    pub cells: usize,
    levels: Vec<Level>,
    scramble: Vec<u8>,
    /// The size of an axis's unit: points sit on odd multiples of it.
    unit: f32,
}

impl Msc {
    /// `protection` and `bytes_a` as the SDC's multiplex description gives them: the protection levels of parts A and
    /// B, and how many bytes part A has over all streams.
    pub fn new(cells: usize, sixteen: bool, protection: (u8, u8), bytes_a: usize) -> Option<Msc> {
        let table: &[(&[Rate], usize)] = if sixteen { &QAM16 } else { &QAM64 };
        let (a, lcm) = table.get(if bytes_a > 0 { protection.0 as usize } else { 0 })?;
        let (b, _) = table.get(protection.1 as usize)?;
        // cells of part A: whole periods of every level's puncturing (7.2.1.1)
        let per_period: usize = a.iter().map(|r| 2 * lcm * r.x / r.y).sum();
        let n1 = (8 * bytes_a).div_ceil(per_period) * lcm;
        let n2 = cells.checked_sub(n1).filter(|&n| n >= 20)?;
        let mut t = [13, 21].into_iter();
        let levels: Vec<Level> = a
            .iter()
            .zip(b.iter())
            .enumerate()
            .map(|(p, (ra, rb))| {
                let periods = (2 * n2 - 12) / rb.y;
                let info = [2 * n1 * ra.x / ra.y, rb.x * periods];
                let end = tail(2 * n2 - 12 - rb.y * periods);
                let steps = |r: &'static Rate, n: usize| (0..n).map(|t| r.pattern[t % r.pattern.len()]);
                let masks = steps(ra, info[0]).chain(steps(rb, info[1])).chain(end).collect();
                // the first of 64-QAM's three levels is not interleaved
                let order = if a.len() == 3 && p == 0 {
                    (0..2 * cells).collect()
                } else {
                    let t = t.next().unwrap_or(21);
                    let first = if n1 > 0 { permutation(2 * n1, t) } else { Vec::new() };
                    first.into_iter().chain(permutation(2 * n2, t).into_iter().map(|i| 2 * n1 + i)).collect()
                };
                Level { info, masks, order }
            })
            .collect();
        let total = levels.iter().map(|l| l.info[0] + l.info[1]).sum();
        let unit = if sixteen { 10f32.sqrt() } else { 42f32.sqrt() };
        Some(Msc { cells, levels, scramble: prbs(total), unit })
    }

    /// Bits in a multiplex frame.
    pub fn bits(&self) -> usize {
        self.scramble.len()
    }

    /// The point an axis's bits stand for (figures 26 and 29), in units.
    fn point(&self, bits: usize) -> f32 {
        let top = (1 << self.levels.len()) - 1;
        (0..self.levels.len()).fold(top as f32, |v, p| v - (2 << p) as f32 * (bits >> p & 1) as f32)
    }

    /// The bits of a multiplex frame, without the energy dispersal. Whether they are right only the CRCs inside can say.
    pub fn decode(&self, cells: &[Soft]) -> Vec<u8> {
        let n = self.levels.len();
        let axes: Vec<(f32, f32)> = cells.iter().flat_map(|&(z, w)| [(z.re * self.unit, w), (z.im * self.unit, w)]).collect();
        let points: Vec<f32> = (0..1 << n).map(|b| self.point(b)).collect();
        // what the other levels sent on each axis, as far as it is known
        let mut sent = vec![0usize; axes.len()];
        let mut known = 0usize;
        let mut info: Vec<Vec<u8>> = vec![Vec::new(); n];
        for _ in 0..PASSES {
            let mut changed = false;
            for (p, level) in self.levels.iter().enumerate() {
                let others = known & !(1 << p);
                let soft: Vec<f32> = axes
                    .iter()
                    .zip(&sent)
                    .map(|(&(u, w), &s)| {
                        let mut d = [f32::MAX; 2];
                        for (b, v) in points.iter().enumerate() {
                            if (b ^ s) & others == 0 {
                                let e = &mut d[b >> p & 1];
                                *e = e.min((u - v) * (u - v));
                            }
                        }
                        w * (d[1] - d[0])
                    })
                    .collect();
                let bits = level.decode(&soft);
                if bits == info[p] {
                    continue;
                }
                changed = true;
                for (s, b) in sent.iter_mut().zip(level.encode(&bits)) {
                    *s = *s & !(1 << p) | (b as usize) << p;
                }
                known |= 1 << p;
                info[p] = bits;
            }
            if !changed {
                break;
            }
        }
        // part A of every level, then part B of every level
        let mut out = Vec::with_capacity(self.bits());
        out.extend(self.levels.iter().zip(&info).flat_map(|(l, b)| &b[..l.info[0]]));
        out.extend(self.levels.iter().zip(&info).flat_map(|(l, b)| &b[l.info[0]..]));
        for (b, s) in out.iter_mut().zip(&self.scramble) {
            *b ^= s;
        }
        out
    }

    /// The cells of a multiplex frame of `bits`; those that are missing are zeros.
    pub fn encode(&self, bits: &[u8]) -> Vec<Complex32> {
        let mut u: Vec<u8> = self.scramble.iter().enumerate().map(|(i, s)| s ^ bits.get(i).unwrap_or(&0)).collect();
        let mut b = u.split_off(self.levels.iter().map(|l| l.info[0]).sum());
        let mut sent = vec![0usize; 2 * self.cells];
        for (p, l) in self.levels.iter().enumerate() {
            let rest_a = u.split_off(l.info[0]);
            let rest_b = b.split_off(l.info[1]);
            u.extend(&b);
            for (s, v) in sent.iter_mut().zip(l.encode(&u)) {
                *s |= (v as usize) << p;
            }
            (u, b) = (rest_a, rest_b);
        }
        sent.chunks(2).map(|c| Complex32::new(self.point(c[0]), self.point(c[1])) / self.unit).collect()
    }
}

impl Level {
    fn decode(&self, soft: &[f32]) -> Vec<u8> {
        let mut coded = vec![0f32; soft.len()];
        for (&from, &s) in self.order.iter().zip(soft) {
            coded[from] = s;
        }
        let mut mother = vec![0f32; 4 * self.masks.len()];
        let mut next = coded.into_iter();
        for (step, m) in mother.chunks_mut(4).zip(&self.masks) {
            for (b, v) in step.iter_mut().enumerate() {
                if m >> b & 1 == 1 {
                    *v = next.next().unwrap_or(0.0);
                }
            }
        }
        viterbi(&mother, self.info[0] + self.info[1])
    }

    fn encode(&self, bits: &[u8]) -> Vec<u8> {
        let mut s = 0usize;
        let mut coded = Vec::with_capacity(self.order.len());
        for (&a, m) in bits.iter().chain(&[0u8; 6]).zip(&self.masks) {
            let o = encode_step(s, a as usize);
            coded.extend((0..4).filter(|b| m >> b & 1 == 1).map(|b| o[b]));
            s = ((s << 1) | a as usize) & 63;
        }
        self.order.iter().map(|&i| coded[i]).collect()
    }
}

/// The depth of the long interleaving, multiplex frames.
const LONG: usize = 5;

/// The cell interleaving, undone (7.6): each cell of a multiplex frame went out in the frame itself or in one of the
/// next four.
pub struct Deinterleaver {
    order: Vec<usize>,
    depth: usize,
    held: VecDeque<Vec<Soft>>,
}

impl Deinterleaver {
    pub fn new(cells: usize, long: bool) -> Deinterleaver {
        Deinterleaver { order: permutation(cells, 5), depth: if long { LONG } else { 1 }, held: VecDeque::new() }
    }

    /// Forgets the frames it holds: the next one doesn't follow on them.
    pub fn clear(&mut self) {
        self.held.clear();
    }

    /// The cells of the next frame as they came in; those of the frame that is complete with them, once there is one.
    pub fn push(&mut self, cells: Vec<Soft>) -> Option<Vec<Soft>> {
        self.held.push_back(cells);
        if self.held.len() < self.depth {
            return None;
        }
        let mut out = vec![(Complex32::default(), 0.0); self.order.len()];
        for (i, &to) in self.order.iter().enumerate() {
            if let Some(&c) = self.held[i % self.depth].get(i) {
                out[to] = c;
            }
        }
        self.held.pop_front();
        Some(out)
    }
}

/// The interleaving itself, for the transmitter.
pub struct Interleaver {
    order: Vec<usize>,
    depth: usize,
    held: VecDeque<Vec<Complex32>>,
}

impl Interleaver {
    pub fn new(cells: usize, long: bool) -> Interleaver {
        Interleaver { order: permutation(cells, 5), depth: if long { LONG } else { 1 }, held: VecDeque::new() }
    }

    pub fn push(&mut self, cells: Vec<Complex32>) -> Vec<Complex32> {
        self.held.push_front(cells);
        self.held.truncate(self.depth);
        // before the first frame there is nothing, so the first one stands in for those before it
        self.order.iter().enumerate().map(|(i, &from)| self.held[(i % self.depth).min(self.held.len() - 1)][from]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(st: &mut u64) -> f32 {
        let mut u = || {
            *st ^= *st << 13;
            *st ^= *st >> 7;
            *st ^= *st << 17;
            (*st >> 11) as f32 / (1u64 << 53) as f32
        };
        ((-2.0 * (u() + 1e-9).ln()).sqrt() * (std::f32::consts::TAU * u()).cos()) as f32
    }

    /// Cells of a multiplex frame for each spectrum occupancy that a mode has.
    const CELLS: [&[usize]; 4] =
        [&[1259, 1422, 2632, 2959, 5464, 6118], &[966, 1110, 2051, 2337, 4249, 4774], &[1844, 3867], &[1226, 2606]];

    #[test]
    fn a_multiplex_frame_has_the_bits_of_annex_j() {
        // for equal protection, by mode: 64-QAM at its four levels, then 16-QAM at its two
        let bits: [&[[usize; 6]]; 4] = [
            &[
                [3757, 4248, 7878, 8857, 16374, 18336],
                [4509, 5096, 9450, 10628, 19646, 21998],
                [5322, 6018, 11157, 12547, 23193, 25976],
                [5898, 6664, 12364, 13908, 25704, 28788],
                [2505, 2832, 5250, 5904, 10914, 12222],
                [3131, 3540, 6565, 7381, 13645, 15280],
            ],
            &[
                [2880, 3312, 6133, 6991, 12727, 14304],
                [3456, 3972, 7361, 8390, 15272, 17162],
                [4080, 4692, 8688, 9900, 18026, 20264],
                [4520, 5196, 9630, 10980, 19980, 22456],
                [1920, 2208, 4089, 4662, 8484, 9534],
                [2400, 2760, 5111, 5826, 10606, 11920],
            ],
            &[
                [5514, 11581, 0, 0, 0, 0],
                [6615, 13898, 0, 0, 0, 0],
                [7808, 16406, 0, 0, 0, 0],
                [8654, 18188, 0, 0, 0, 0],
                [3675, 7722, 0, 0, 0, 0],
                [4595, 9651, 0, 0, 0, 0],
            ],
            &[
                [3660, 7800, 0, 0, 0, 0],
                [4391, 9359, 0, 0, 0, 0],
                [5185, 11050, 0, 0, 0, 0],
                [5746, 12242, 0, 0, 0, 0],
                [2439, 5199, 0, 0, 0, 0],
                [3050, 6500, 0, 0, 0, 0],
            ],
        ];
        for (cells, table) in CELLS.iter().zip(bits) {
            for (level, row) in table.iter().enumerate() {
                for (&n, &want) in cells.iter().zip(row) {
                    let (sixteen, level) = (level >= 4, (level % 4) as u8);
                    assert_eq!(Msc::new(n, sixteen, (0, level), 0).unwrap().bits(), want, "{n} cells, 16-QAM {sixteen}, level {level}");
                }
            }
        }
    }

    #[test]
    fn a_frame_comes_back_at_every_protection_through_noise() {
        let mut st = 0x1234_5678_9ABC_DEFu64;
        // the noise each combination stands on its worst part (dB below the cells), a decibel or two over the limit
        let cases: [(bool, (u8, u8), usize, f32); 8] = [
            (true, (0, 0), 0, 9.5),
            (true, (0, 1), 100, 11.5),
            (true, (1, 1), 37, 11.5),
            (false, (0, 0), 0, 15.0),
            (false, (0, 1), 64, 17.0),
            (false, (1, 2), 200, 19.5),
            (false, (0, 3), 80, 22.0),
            (false, (3, 3), 5, 22.0),
        ];
        for (n, &(sixteen, protection, bytes_a, snr_db)) in cases.iter().enumerate() {
            let m = Msc::new(2337, sixteen, protection, bytes_a).unwrap();
            let bits: Vec<u8> = (0..m.bits()).map(|_| (noise(&mut st) > 0.0) as u8).collect();
            let cells = m.encode(&bits);
            let power = cells.iter().map(|c| c.norm_sqr()).sum::<f32>() / cells.len() as f32;
            assert!((power - 1.0).abs() < 0.05, "case {n}: {power}");
            let s = (0.5 * 10f32.powf(-snr_db / 10.0)).sqrt();
            let soft: Vec<Soft> = cells.iter().map(|c| (c + Complex32::new(noise(&mut st), noise(&mut st)) * s, 1.0)).collect();
            let wrong = m.decode(&soft).iter().zip(&bits).filter(|(a, b)| a != b).count();
            assert_eq!(wrong, 0, "case {n}");
        }
    }

    #[test]
    fn cells_come_back_in_place_after_five_frames() {
        for (long, late) in [(true, 4), (false, 0)] {
            let frames: Vec<Vec<Complex32>> = (0..9).map(|f| (0..1110).map(|i| Complex32::new(f as f32, i as f32)).collect()).collect();
            let (mut a, mut b) = (Interleaver::new(1110, long), Deinterleaver::new(1110, long));
            let out: Vec<Option<Vec<Soft>>> = frames.iter().map(|f| b.push(a.push(f.clone()).into_iter().map(|c| (c, 1.0)).collect())).collect();
            assert_eq!(out.iter().filter(|o| o.is_none()).count(), late);
            for (o, f) in out[late..].iter().zip(&frames) {
                let cells: Vec<Complex32> = o.as_ref().unwrap().iter().map(|c| c.0).collect();
                assert_eq!(&cells, f, "long: {long}");
            }
        }
    }
}
