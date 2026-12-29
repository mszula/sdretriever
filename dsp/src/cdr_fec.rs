//! The error correction of CDR (GY/T 268.1-2013, clause 5.2.2 and annex D): LDPC words of 9216 bits, of which the first
//! 1/4, 1/3, 1/2 or 3/4 are the data as it is and the rest checks.
//!
//! The standard prints every row of the matrices. They fold into blocks of 256 x 256, each a diagonal shifted around, but
//! for 16 rows of rate 1/2 and 16 of rate 3/4, which lack an element that the pattern has. That is no misprint, at least
//! at 3/4: the words of a station on air satisfy those rows as printed, and only half of them with the element added.

/// Bits of a word, and of a block.
pub(crate) const WORD: usize = 9216;
const Z: usize = 256;

/// The matrices a row of blocks at a time: the blocks that are not empty, as (column, shift).
const R1_4: &[&[(u8, u8)]] = &[
    &[(10, 195), (13, 130), (14, 214), (18, 42)], &[(0, 79), (1, 98), (3, 59), (16, 149)],
    &[(0, 157), (2, 72), (3, 125), (20, 189)], &[(2, 150), (6, 252), (8, 7), (10, 227)],
    &[(1, 76), (11, 187), (17, 217), (24, 32)], &[(0, 110), (5, 225), (9, 111), (21, 113)],
    &[(4, 104), (6, 84), (10, 100), (25, 81)], &[(2, 161), (20, 47), (22, 248), (26, 97)],
    &[(2, 135), (27, 96), (31, 51), (35, 158)], &[(1, 242), (2, 147), (16, 54), (19, 178), (22, 145)],
    &[(1, 202), (2, 74), (21, 175), (29, 236)], &[(0, 235), (1, 129), (3, 128), (15, 128)],
    &[(0, 194), (4, 44), (18, 247), (35, 130)], &[(0, 109), (1, 76), (11, 36), (34, 184)],
    &[(9, 129), (17, 155), (19, 248), (33, 222)], &[(0, 10), (1, 161), (5, 6), (14, 81)],
    &[(0, 73), (5, 44), (7, 206), (13, 72)], &[(2, 227), (4, 92), (11, 39), (12, 90)],
    &[(2, 113), (7, 50), (8, 160), (32, 190), (34, 12)], &[(0, 7), (3, 202), (6, 178), (12, 167)],
    &[(4, 228), (13, 2), (32, 83), (33, 7)], &[(1, 115), (7, 119), (29, 180), (30, 171)],
    &[(9, 145), (28, 165), (30, 196), (31, 41)], &[(1, 47), (2, 133), (8, 75), (28, 3)],
    &[(15, 16), (25, 89), (26, 90), (27, 138)], &[(1, 253), (2, 57), (5, 198), (23, 130)],
    &[(0, 182), (12, 166), (23, 172), (24, 180)],
];

const R1_3: &[&[(u8, u8)]] = &[
    &[(1, 64), (8, 14), (11, 11), (29, 157), (32, 147)], &[(2, 167), (3, 61), (9, 158), (28, 108), (32, 147)],
    &[(1, 81), (2, 197), (3, 208), (4, 2), (23, 93)], &[(0, 188), (3, 90), (17, 198), (24, 100), (27, 233)],
    &[(1, 153), (3, 165), (10, 230), (15, 66), (22, 91)], &[(0, 17), (1, 144), (2, 195), (5, 150), (19, 193)],
    &[(2, 220), (6, 57), (9, 145), (19, 223), (21, 91)], &[(0, 111), (3, 133), (10, 57), (11, 145), (14, 108)],
    &[(0, 153), (3, 171), (14, 165), (16, 142), (18, 14)], &[(0, 195), (3, 67), (5, 219), (12, 209), (16, 202)],
    &[(0, 129), (3, 187), (6, 165), (11, 37), (12, 122)], &[(2, 147), (12, 99), (27, 111), (33, 218), (35, 249)],
    &[(2, 71), (15, 232), (24, 15), (26, 7), (29, 134)], &[(7, 113), (9, 166), (21, 211), (25, 210), (28, 26)],
    &[(1, 1), (3, 247), (14, 141), (25, 168), (34, 78)], &[(7, 88), (15, 18), (16, 175), (30, 165), (31, 117)],
    &[(0, 121), (10, 225), (17, 2), (22, 43), (23, 197)], &[(0, 188), (1, 214), (19, 81), (20, 160), (35, 62)],
    &[(2, 126), (3, 195), (6, 123), (18, 80), (34, 65)], &[(1, 212), (2, 186), (8, 93), (13, 184), (17, 179)],
    &[(1, 250), (4, 84), (7, 38), (13, 217), (20, 22)], &[(0, 181), (5, 240), (13, 169), (31, 68), (33, 106)],
    &[(1, 239), (2, 73), (4, 214), (8, 234), (26, 8)], &[(0, 71), (1, 13), (2, 176), (18, 82), (30, 127)],
];

const R1_2: &[&[(u8, u8)]] = &[
    &[(0, 88), (6, 250), (7, 173), (14, 244), (18, 133), (19, 0)],
    &[(1, 22), (7, 168), (10, 206), (15, 63), (19, 0), (20, 0)],
    &[(5, 11), (8, 139), (9, 175), (17, 163), (20, 0), (21, 0)],
    &[(5, 199), (9, 246), (11, 254), (16, 200), (21, 0), (22, 0)],
    &[(1, 107), (5, 225), (9, 203), (18, 58), (22, 0), (23, 0)],
    &[(1, 32), (9, 11), (12, 201), (18, 117), (23, 0), (24, 0)],
    &[(0, 2), (4, 215), (13, 240), (17, 92), (24, 0), (25, 0)],
    &[(2, 78), (6, 198), (8, 209), (15, 158), (25, 0), (26, 0)],
    &[(2, 244), (8, 162), (12, 161), (16, 70), (26, 0), (27, 0)],
    &[(0, 18), (9, 0), (12, 93), (14, 4), (27, 0), (28, 0)],
    &[(4, 37), (6, 255), (10, 194), (13, 119), (28, 0), (29, 0)],
    &[(3, 246), (4, 234), (13, 55), (14, 35), (29, 0), (30, 0)],
    &[(0, 112), (7, 79), (10, 6), (15, 207), (30, 0), (31, 0)],
    &[(3, 232), (6, 227), (12, 50), (17, 207), (31, 0), (32, 0)],
    &[(2, 101), (9, 98), (12, 203), (16, 207), (32, 0), (33, 0)],
    &[(3, 38), (6, 60), (11, 22), (18, 139), (33, 0), (34, 0)],
    &[(1, 249), (5, 179), (9, 70), (16, 136), (34, 0), (35, 0)],
    &[(1, 39), (9, 67), (11, 65), (14, 216), (18, 207), (35, 0)],
];

const R3_4: &[&[(u8, u8)]] = &[
    &[
        (1, 150), (2, 223), (6, 246), (8, 236), (10, 236), (11, 78), (13, 137),
        (17, 48), (18, 23), (20, 195), (23, 87), (25, 194), (27, 60), (28, 0),
    ],
    &[
        (1, 244), (4, 188), (8, 212), (10, 202), (11, 213), (13, 252), (15, 150),
        (18, 205), (20, 146), (21, 234), (23, 207), (25, 15), (28, 0), (29, 0),
    ],
    &[
        (1, 220), (4, 243), (7, 241), (9, 0), (11, 254), (13, 17), (16, 237),
        (17, 254), (18, 18), (21, 111), (23, 235), (25, 25), (29, 0), (30, 0),
    ],
    &[
        (1, 130), (2, 137), (5, 243), (9, 255), (11, 255), (13, 210), (14, 6),
        (18, 162), (19, 243), (21, 119), (23, 4), (26, 5), (30, 0), (31, 0),
    ],
    &[
        (3, 227), (4, 141), (7, 252), (9, 70), (13, 163), (14, 4), (15, 78),
        (17, 242), (19, 106), (23, 12), (24, 212), (26, 20), (31, 0), (32, 0),
    ],
    &[
        (0, 240), (3, 225), (6, 109), (8, 154), (13, 128), (14, 244), (15, 170),
        (19, 148), (20, 3), (23, 85), (24, 183), (27, 211), (32, 0), (33, 0),
    ],
    &[
        (0, 242), (2, 247), (3, 252), (7, 246), (8, 226), (11, 251), (12, 251), (13, 222),
        (15, 182), (17, 186), (19, 3), (22, 199), (23, 199), (26, 199), (33, 0), (34, 0),
    ],
    &[
        (0, 213), (5, 250), (6, 62), (7, 150), (10, 158), (12, 250), (13, 90),
        (16, 3), (19, 111), (22, 207), (23, 39), (25, 199), (34, 0), (35, 0),
    ],
    &[
        (0, 168), (1, 49), (5, 229), (10, 255), (12, 254), (13, 227), (15, 69),
        (16, 98), (20, 70), (22, 197), (23, 208), (24, 199), (27, 199), (35, 0),
    ],
];

/// Elements missing from the pattern: row of blocks, column, and the rows inside the block.
const GAP_1_2: (usize, u8, std::ops::Range<usize>) = (9, 14, 128..144);
const GAP_3_4: (usize, u8, std::ops::Range<usize>) = (6, 13, 80..96);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rate {
    R1_4,
    R1_3,
    R1_2,
    R3_4,
}

impl Rate {
    pub(crate) fn of(code: u8) -> Self {
        [Rate::R1_4, Rate::R1_3, Rate::R1_2, Rate::R3_4][code as usize & 3]
    }

    pub(crate) fn name(self) -> &'static str {
        ["1/4", "1/3", "1/2", "3/4"][self as usize]
    }

    /// Bits of data in a word.
    pub(crate) fn data(self) -> usize {
        [2304, 3072, 4608, 6912][self as usize]
    }

    fn rows(self) -> &'static [&'static [(u8, u8)]] {
        [R1_4, R1_3, R1_2, R3_4][self as usize]
    }

    fn missing(self, row: usize, column: u8, inside: usize) -> bool {
        let gap = match self {
            Rate::R1_2 => GAP_1_2,
            Rate::R3_4 => GAP_3_4,
            _ => return false,
        };
        row == gap.0 && column == gap.1 && gap.2.contains(&inside)
    }

    /// The bits of a word that each check adds up.
    fn checks(self) -> Vec<Vec<u16>> {
        let of = |r: usize, i: usize| {
            let row = self.rows()[r].iter().filter(move |b| !self.missing(r, b.0, i));
            row.map(move |&(c, s)| (c as usize * Z + (s as usize + i) % Z) as u16).collect()
        };
        (0..self.rows().len()).flat_map(|r| (0..Z).map(move |i| (r, i))).map(|(r, i)| of(r, i)).collect()
    }
}

/// A decoder for the words of one rate.
pub(crate) struct Decoder {
    rate: Rate,
    checks: Vec<Vec<u16>>,
}

impl Decoder {
    pub fn new(rate: Rate) -> Self {
        Self { rate, checks: rate.checks() }
    }

    /// The data of a word from its soft bits (> 0 means a 0), when every check comes out: layered min-sum.
    pub fn decode(&self, soft: &[f32], iterations: usize) -> Option<Vec<u8>> {
        let mut l = soft.to_vec();
        let mut msg: Vec<[f32; 16]> = vec![[0.0; 16]; self.checks.len()];
        let mut q = [0f32; 16];
        for _ in 0..iterations {
            for (check, m) in self.checks.iter().zip(&mut msg) {
                let (mut min1, mut min2, mut at, mut neg) = (f32::MAX, f32::MAX, 0, false);
                for (j, &b) in check.iter().enumerate() {
                    let v = l[b as usize] - m[j];
                    q[j] = v;
                    neg ^= v < 0.0;
                    let a = v.abs();
                    if a < min1 {
                        (min2, min1, at) = (min1, a, j);
                    } else if a < min2 {
                        min2 = a;
                    }
                }
                for (j, &b) in check.iter().enumerate() {
                    let a = 0.75 * if j == at { min2 } else { min1 };
                    m[j] = if neg != (q[j] < 0.0) { -a } else { a };
                    l[b as usize] = q[j] + m[j];
                }
            }
            if self.checks.iter().all(|c| !c.iter().fold(false, |a, &b| a ^ (l[b as usize] < 0.0))) {
                return Some(l[..self.rate.data()].iter().map(|v| (*v < 0.0) as u8).collect());
            }
        }
        None
    }
}

/// A word for `data`, at the two rates whose check bits form a staircase after one column of blocks (1/2 and 3/4).
#[cfg(test)]
pub(crate) fn encode(rate: Rate, data: &[u8]) -> Vec<u8> {
    let first = rate.data() / Z;
    let rows = rate.rows();
    let mut word = data[..rate.data()].to_vec();
    // what the data adds to each check
    let mut sums: Vec<Vec<u8>> = rate
        .checks()
        .chunks(Z)
        .map(|block| {
            let sum = |c: &Vec<u16>| c.iter().filter(|&&b| (b as usize) < rate.data()).fold(0, |a, &b| a ^ word[b as usize]);
            block.iter().map(sum).collect()
        })
        .collect();
    // all rows together leave only the first column of checks: an odd number of shifts of it. Such a sum F has
    // F^256 = 1 (a shift by 256 is none), so F^255 undoes it: F, F^2, F^4...
    // one after another, each with the shifts of the last one doubled
    let shifts: Vec<usize> =
        rows.iter().flat_map(|r| r.iter()).filter(|b| b.0 as usize == first).map(|b| b.1 as usize).collect();
    assert!(shifts.len() % 2 == 1 && rate.data() >= 4608);
    let mut p: Vec<u8> = (0..Z).map(|i| sums.iter().fold(0, |a, s| a ^ s[i])).collect();
    for k in 0..8 {
        p = (0..Z).map(|i| shifts.iter().fold(0, |a, s| a ^ p[(i + (s << k)) % Z])).collect();
    }
    for (row, sum) in rows.iter().zip(&mut sums) {
        for &(_, s) in row.iter().filter(|b| b.0 as usize == first) {
            for (i, v) in sum.iter_mut().enumerate() {
                *v ^= p[(i + s as usize) % Z];
            }
        }
    }
    word.extend(&p);
    let mut step = vec![0u8; Z];
    for sum in &sums[..rows.len() - 1] {
        step = sum.iter().zip(&step).map(|(a, b)| a ^ b).collect();
        word.extend(&step);
    }
    word
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;

    #[test]
    fn words_satisfy_every_check() {
        for rate in [Rate::R1_2, Rate::R3_4] {
            let mut rng = Rng(5);
            let data: Vec<u8> = (0..rate.data()).map(|_| (rng.next() < 0.5) as u8).collect();
            let word = encode(rate, &data);
            assert_eq!(word.len(), WORD);
            assert!(rate.checks().iter().all(|c| c.iter().fold(0, |a, &b| a ^ word[b as usize]) == 0), "{rate:?}");
        }
    }

    #[test]
    fn words_are_corrected_at_every_rate() {
        // QPSK in noise, a little over where each code gives up; a word of zeros stands for all of them where there is no
        // encoder
        for (rate, snr_db) in [(Rate::R1_4, 0.0), (Rate::R1_3, 0.7), (Rate::R1_2, 2.0), (Rate::R3_4, 4.6)] {
            let mut rng = Rng(9);
            let known = rate.data() < 4608;
            let data: Vec<u8> = (0..rate.data()).map(|_| (!known && rng.next() < 0.5) as u8).collect();
            let word = if known { vec![0; WORD] } else { encode(rate, &data) };
            let sigma = 10f32.powf(-snr_db / 20.0);
            let d = Decoder::new(rate);
            let read = (0..8).filter(|_| {
                let soft: Vec<f32> = word.iter().map(|&b| 1.0 - 2.0 * b as f32 + sigma * rng.gauss()).collect();
                d.decode(&soft, 30).as_ref() == Some(&data)
            });
            assert!(read.count() >= 7, "{rate:?}");
            // noise alone is no word
            let noise: Vec<f32> = (0..WORD).map(|_| rng.gauss()).collect();
            assert!(d.decode(&noise, 30).is_none());
        }
    }
}
