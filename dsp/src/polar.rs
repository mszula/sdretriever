//! Polar codes as 5G NR's downlink uses them: the broadcast channel's MIB and the control channel's DCI
//! (3GPP TS 38.212 §5.3.1 and §5.4.1). Up to 512 coded bits, the information bits interleaved so that the CRC is
//! spread among them, no parity-check bits. Decoding is successive cancellation with a list: several paths are
//! kept and the CRC picks the right one.

/// The 512 bit channels from the least to the most reliable (Table 5.3.1.2-1 without the indices above 511).
const SEQUENCE: [u16; 512] = [
    0, 1, 2, 4, 8, 16, 32, 3, 5, 64, 9, 6, 17, 10, 18, 128, 12, 33, 65, 20, 256, 34, 24, 36, 7, 129, 66, 11, 40, 68,
    130, 19, 13, 48, 14, 72, 257, 21, 132, 35, 258, 26, 80, 37, 25, 22, 136, 260, 264, 38, 96, 67, 41, 144, 28, 69, 42,
    49, 74, 272, 160, 288, 192, 70, 44, 131, 81, 50, 73, 15, 320, 133, 52, 23, 134, 384, 76, 137, 82, 56, 27, 97, 39,
    259, 84, 138, 145, 261, 29, 43, 98, 88, 140, 30, 146, 71, 262, 265, 161, 45, 100, 51, 148, 46, 75, 266, 273, 104,
    162, 53, 193, 152, 77, 164, 268, 274, 54, 83, 57, 112, 135, 78, 289, 194, 85, 276, 58, 168, 139, 99, 86, 60, 280,
    89, 290, 196, 141, 101, 147, 176, 142, 321, 31, 200, 90, 292, 322, 263, 149, 102, 105, 304, 296, 163, 92, 47, 267,
    385, 324, 208, 386, 150, 153, 165, 106, 55, 328, 113, 154, 79, 269, 108, 224, 166, 195, 270, 275, 291, 59, 169, 114,
    277, 156, 87, 197, 116, 170, 61, 281, 278, 177, 293, 388, 91, 198, 172, 120, 201, 336, 62, 282, 143, 103, 178, 294,
    93, 202, 323, 392, 297, 107, 180, 151, 209, 284, 94, 204, 298, 400, 352, 325, 155, 210, 305, 300, 109, 184, 115,
    167, 225, 326, 306, 157, 329, 110, 117, 212, 171, 330, 226, 387, 308, 216, 416, 271, 279, 158, 337, 118, 332, 389,
    173, 121, 199, 179, 228, 338, 312, 390, 174, 393, 283, 122, 448, 353, 203, 63, 340, 394, 181, 295, 285, 232, 124,
    205, 182, 286, 299, 354, 211, 401, 185, 396, 344, 240, 206, 95, 327, 402, 356, 307, 301, 417, 213, 186, 404, 227,
    418, 302, 360, 111, 331, 214, 309, 188, 449, 217, 408, 229, 159, 420, 310, 333, 119, 339, 218, 368, 230, 391, 313,
    450, 334, 233, 175, 123, 341, 220, 314, 424, 395, 355, 287, 183, 234, 125, 342, 316, 241, 345, 452, 397, 403, 207,
    432, 357, 187, 236, 126, 242, 398, 346, 456, 358, 405, 303, 244, 189, 361, 215, 348, 419, 406, 464, 362, 409, 219,
    311, 421, 410, 231, 248, 369, 190, 364, 335, 480, 315, 221, 370, 422, 425, 451, 235, 412, 343, 372, 317, 222, 426,
    453, 237, 433, 347, 243, 454, 318, 376, 428, 238, 359, 457, 399, 434, 349, 245, 458, 363, 127, 191, 407, 436, 465,
    246, 350, 460, 249, 411, 365, 440, 374, 423, 466, 250, 371, 481, 413, 366, 468, 429, 252, 373, 482, 427, 414, 223,
    472, 455, 377, 435, 319, 484, 430, 488, 239, 378, 459, 437, 380, 461, 496, 351, 467, 438, 251, 462, 442, 441, 469,
    247, 367, 253, 375, 444, 470, 483, 415, 485, 473, 474, 254, 379, 431, 489, 486, 476, 439, 490, 463, 381, 497, 492,
    443, 382, 498, 445, 471, 500, 446, 475, 487, 504, 255, 477, 491, 478, 383, 493, 499, 502, 494, 501, 447, 505, 506,
    479, 508, 495, 503, 507, 509, 510, 511,
];

/// The interleaving pattern that distributes the CRC (Table 5.3.1.1-1, K up to 164).
const INTERLEAVER: [u8; 164] = [
    0, 2, 4, 7, 9, 14, 19, 20, 24, 25, 26, 28, 31, 34, 42, 45, 49, 50, 51, 53, 54, 56, 58, 59, 61, 62, 65, 66, 67, 69,
    70, 71, 72, 76, 77, 81, 82, 83, 87, 88, 89, 91, 93, 95, 98, 101, 104, 106, 108, 110, 111, 113, 115, 118, 119, 120,
    122, 123, 126, 127, 129, 132, 134, 138, 139, 140, 1, 3, 5, 8, 10, 15, 21, 27, 29, 32, 35, 43, 46, 52, 55, 57, 60,
    63, 68, 73, 78, 84, 90, 92, 94, 96, 99, 102, 105, 107, 109, 112, 114, 116, 121, 124, 128, 130, 133, 135, 141, 6, 11,
    16, 22, 30, 33, 36, 44, 47, 64, 74, 79, 85, 97, 100, 103, 117, 125, 131, 136, 142, 12, 17, 23, 37, 48, 75, 80, 86,
    137, 143, 13, 18, 38, 144, 39, 145, 40, 146, 41, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159,
    160, 161, 162, 163,
];

/// Sub-block interleaver of the rate matching (Table 5.4.1.1-1).
const SUB_BLOCK: [usize; 32] = [0, 1, 2, 4, 3, 5, 6, 7, 8, 16, 9, 17, 10, 18, 11, 19, 12, 20, 13, 21, 14, 22, 15, 23, 24, 25, 26, 28, 27, 29, 30, 31];

/// A code of `k` bits (CRC included) sent as `e`.
pub struct Polar {
    n: usize,
    k: usize,
    e: usize,
    /// Positions of the information bits, in increasing order.
    info: Vec<usize>,
    is_info: Vec<bool>,
    /// Input bit that goes to each information position.
    order: Vec<usize>,
    /// Coded bit at each place of the circular buffer.
    buffer: Vec<usize>,
}

impl Polar {
    pub fn new(k: usize, e: usize) -> Self {
        let log2 = |x: usize| x.next_power_of_two().trailing_zeros() as usize; // rounded up
        let l = log2(e);
        let n1 = if 8 * e <= 9 * (1 << (l - 1)) && 16 * k < 9 * e { l - 1 } else { l };
        let n = 1usize << n1.min(log2(8 * k)).clamp(5, 9);
        let buffer: Vec<usize> = (0..n).map(|i| SUB_BLOCK[32 * i / n] * (n / 32) + i % (n / 32)).collect();
        // bits that will not be sent, or are known, can't carry information
        let mut frozen = vec![false; n];
        if e < n {
            if 16 * k <= 7 * e {
                for &j in &buffer[..n - e] {
                    frozen[j] = true;
                }
                let upto = if 4 * e >= 3 * n { (3 * n).div_ceil(4) - e / 2 } else { (9 * n).div_ceil(16) - e / 4 };
                frozen[..upto].fill(true);
            } else {
                for &j in &buffer[e..] {
                    frozen[j] = true;
                }
            }
        }
        let mut info: Vec<usize> = SEQUENCE.iter().rev().map(|&q| q as usize).filter(|&q| q < n && !frozen[q]).take(k).collect();
        info.sort_unstable();
        let mut is_info = vec![false; n];
        for &i in &info {
            is_info[i] = true;
        }
        let skip = INTERLEAVER.len() - k;
        let order = INTERLEAVER.iter().map(|&p| p as usize).filter(|&p| p >= skip).map(|p| p - skip).collect();
        Self { n, k, e, info, is_info, order, buffer }
    }

    /// Which coded bit is sent at place `i`: repeated, punctured from the front or shortened from the back.
    fn sent(&self, i: usize) -> usize {
        let at = if self.e >= self.n {
            i % self.n
        } else if 16 * self.k <= 7 * self.e {
            i + self.n - self.e
        } else {
            i
        };
        self.buffer[at]
    }

    pub fn encode(&self, c: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; self.n];
        for (&at, &from) in self.info.iter().zip(&self.order) {
            d[at] = c[from];
        }
        let mut half = 1;
        while half < self.n {
            for block in d.chunks_exact_mut(2 * half) {
                let (a, b) = block.split_at_mut(half);
                for (x, y) in a.iter_mut().zip(b) {
                    *x ^= *y;
                }
            }
            half *= 2;
        }
        (0..self.e).map(|i| d[self.sent(i)]).collect()
    }

    /// The bits `ok` accepts (its CRC), from the likeliest path down; `llr` > 0 means a 0.
    pub fn decode(&self, llr: &[f32], list: usize, ok: impl Fn(&[u8]) -> bool) -> Option<Vec<u8>> {
        let n = self.n;
        // shortened bits are known to be 0, punctured ones not known at all
        let mut root = vec![0f32; n];
        if self.e < n && 16 * self.k > 7 * self.e {
            for &j in &self.buffer[self.e..] {
                root[j] = 1e6;
            }
        }
        for (i, v) in llr.iter().enumerate().take(self.e) {
            root[self.sent(i)] += v;
        }
        let mut paths = vec![Path { llr: vec![0.0; 2 * n], left: vec![0; 2 * n], u: Vec::with_capacity(self.k), metric: 0.0 }];
        paths[0].llr[n..].copy_from_slice(&root);
        for i in 0..n {
            for p in paths.iter_mut() {
                p.descend(i, n);
            }
            if !self.is_info[i] {
                for p in paths.iter_mut() {
                    let l = p.llr[1];
                    if l < 0.0 {
                        p.metric -= l;
                    }
                    p.decide(i, 0);
                }
                continue;
            }
            // each path goes on with 0 and with 1; the best `list` survive
            let mut next: Vec<(f32, usize, u8)> = Vec::with_capacity(2 * paths.len());
            for (q, p) in paths.iter().enumerate() {
                let l = p.llr[1];
                next.push((p.metric + (-l).max(0.0), q, 0));
                next.push((p.metric + l.max(0.0), q, 1));
            }
            next.sort_by(|a, b| a.0.total_cmp(&b.0));
            next.truncate(list);
            let mut uses = vec![0; paths.len()];
            for &(_, q, _) in &next {
                uses[q] += 1;
            }
            let mut out = Vec::with_capacity(next.len());
            for &(metric, q, bit) in &next {
                uses[q] -= 1;
                let mut p = if uses[q] == 0 { std::mem::take(&mut paths[q]) } else { paths[q].clone() };
                p.metric = metric;
                p.decide(i, bit);
                p.u.push(bit);
                out.push(p);
            }
            paths = out;
        }
        paths.sort_by(|a, b| a.metric.total_cmp(&b.metric));
        paths.iter().find_map(|p| {
            let mut c = vec![0u8; self.k];
            for (&b, &to) in p.u.iter().zip(&self.order) {
                c[to] = b;
            }
            ok(&c).then_some(c)
        })
    }
}

/// One path of the list decoder. The tree's node on the way to the current leaf at height s has 2^s values, kept at
/// 2^s‥2^(s+1).
#[derive(Clone, Default)]
struct Path {
    llr: Vec<f32>,
    /// Bits of the finished left child at each height.
    left: Vec<u8>,
    u: Vec<u8>,
    metric: f32,
}

impl Path {
    /// The LLR of leaf `i` (at index 1), from the nodes above it that changed since the last leaf.
    fn descend(&mut self, i: usize, n: usize) {
        let top = n.trailing_zeros();
        let turn = if i == 0 { top } else { i.trailing_zeros() };
        for s in (0..=turn.min(top - 1)).rev() {
            let w = 1usize << s;
            let (low, high) = self.llr.split_at_mut(2 * w);
            let (a, b) = high[..2 * w].split_at(w);
            for j in 0..w {
                low[w + j] = if s == turn {
                    // the right child knows the left one's bits
                    if self.left[w + j] == 0 { b[j] + a[j] } else { b[j] - a[j] }
                } else {
                    let m = a[j].abs().min(b[j].abs());
                    if (a[j] < 0.0) != (b[j] < 0.0) { -m } else { m }
                };
            }
        }
    }

    /// Passes leaf `i`'s bit up: finished right children join their left ones.
    fn decide(&mut self, i: usize, bit: u8) {
        let mut cur = vec![bit];
        let mut s = 0;
        while i >> s & 1 == 1 && 2usize << s < self.left.len() {
            let w = 1usize << s;
            let mut up: Vec<u8> = (0..w).map(|j| self.left[w + j] ^ cur[j]).collect();
            up.extend_from_slice(&cur);
            cur = up;
            s += 1;
        }
        let w = 1usize << s;
        if 2 * w <= self.left.len() {
            self.left[w..2 * w].copy_from_slice(&cur);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turbo::{bits_of, crc};

    const CRC24C: u32 = 0xB2B117;

    fn noisy(bits: &[u8], sigma: f64, seed: u64) -> Vec<f32> {
        let mut s = seed;
        let mut next = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((s >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        };
        bits.iter()
            .map(|&b| {
                let g = (-2.0 * next().ln()).sqrt() * (2.0 * std::f64::consts::PI * next()).cos();
                (1.0 - 2.0 * b as f64 + sigma * g) as f32
            })
            .collect()
    }

    #[test]
    fn tables_are_permutations() {
        let mut s = SEQUENCE.to_vec();
        s.sort_unstable();
        assert!(s.iter().enumerate().all(|(i, &v)| i == v as usize));
        let mut p = INTERLEAVER.to_vec();
        p.sort_unstable();
        assert!(p.iter().enumerate().all(|(i, &v)| i == v as usize));
    }

    #[test]
    fn round_trips_repeated_punctured_and_shortened() {
        // the PBCH; DCI at aggregation levels 1 to 16; a high rate that shortens
        for (k, e) in [(56, 864), (63, 432), (63, 864), (61, 1728), (65, 216), (63, 108), (100, 200), (40, 72)] {
            let code = Polar::new(k, e);
            assert_eq!(code.info.len(), k, "K={k} E={e}");
            let mut c: Vec<u8> = (0..k - 24).map(|i| ((i * i + i / 3) & 1) as u8).collect();
            c.extend(bits_of(crc(&c, CRC24C, 24), 24));
            let sent = code.encode(&c);
            assert_eq!(sent.len(), e);
            let got = code.decode(&noisy(&sent, 0.2, 3), 8, |b| crc(b, CRC24C, 24) == 0);
            assert_eq!(got.as_deref(), Some(&c[..]), "K={k} E={e}");
        }
    }

    #[test]
    fn the_list_helps_where_noise_is_strong() {
        let code = Polar::new(56, 864);
        let mut c: Vec<u8> = (0..32).map(|i| (i % 3 == 0) as u8).collect();
        c.extend(bits_of(crc(&c, CRC24C, 24), 24));
        let sent = code.encode(&c);
        let count = |list| (0..40).filter(|&s| code.decode(&noisy(&sent, 2.4, 100 + s), list, |b| crc(b, CRC24C, 24) == 0).as_deref() == Some(&c[..])).count();
        let (one, eight) = (count(1), count(8));
        assert!(eight >= one && eight >= 36, "{one} {eight}");
    }
}
