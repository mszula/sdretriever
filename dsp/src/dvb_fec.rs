//! The error correction of DVB-S2 and DVB-T2: LDPC inner codes, the BCH outer code, the CRC-32 of the L1
//! signalling and the base-band scrambling sequence. Tables and procedures from ETSI EN 302 755, clause 6.1 and
//! annex B.

/// One LDPC code of the 16 200-bit (short) FECFRAME.
pub struct Code {
    /// Codeword and LDPC information length (Nldpc, Kldpc), and the BCH information length (Kbch).
    pub n: usize,
    pub k: usize,
    pub kbch: usize,
    /// Qldpc (table 8(b)).
    q: usize,
    /// Addresses of the parity bit accumulators, one row per 360 information bits.
    rows: &'static [&'static [u16]],
}

/// Rate 1/4 (effectively 1/5), used only for the L1-pre signalling (table B.1).
pub const SHORT_1_4: Code = Code { n: 16_200, k: 3_240, kbch: 3_072, q: 36, rows: &[
    &[6295, 9626, 304, 7695, 4839, 4936, 1660, 144, 11203, 5567, 6347, 12557],
    &[10691, 4988, 3859, 3734, 3071, 3494, 7687, 10313, 5964, 8069, 8296, 11090],
    &[10774, 3613, 5208, 11177, 7676, 3549, 8746, 6583, 7239, 12265, 2674, 4292],
    &[11869, 3708, 5981, 8718, 4908, 10650, 6805, 3334, 2627, 10461, 9285, 11120],
    &[7844, 3079, 10773],
    &[3385, 10854, 5747],
    &[1360, 12010, 12202],
    &[6189, 4241, 2343],
    &[9840, 12726, 4977],
] };

/// Rate 1/2 (effectively 4/9), used for the L1-post signalling (table B.2).
pub const SHORT_1_2: Code = Code { n: 16_200, k: 7_200, kbch: 7_032, q: 25, rows: &[
    &[20, 712, 2386, 6354, 4061, 1062, 5045, 5158],
    &[21, 2543, 5748, 4822, 2348, 3089, 6328, 5876],
    &[22, 926, 5701, 269, 3693, 2438, 3190, 3507],
    &[23, 2802, 4520, 3577, 5324, 1091, 4667, 4449],
    &[24, 5140, 2003, 1263, 4742, 6497, 1185, 6202],
    &[0, 4046, 6934],
    &[1, 2855, 66],
    &[2, 6694, 212],
    &[3, 3439, 1158],
    &[4, 3850, 4422],
    &[5, 5924, 290],
    &[6, 1467, 4049],
    &[7, 7820, 2242],
    &[8, 4606, 3080],
    &[9, 4633, 7877],
    &[10, 3884, 6868],
    &[11, 8935, 4996],
    &[12, 3028, 764],
    &[13, 5988, 1057],
    &[14, 7411, 3450],
] };

impl Code {
    /// The parity accumulators information bit `i` adds to.
    fn addresses(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        let m = self.n - self.k;
        let off = (i % 360) * self.q;
        self.rows[i / 360].iter().map(move |&x| (x as usize + off) % m)
    }

    /// Systematic encoding (clause 6.1.2): the `k` information bits followed by the `n - k` parity bits.
    pub fn encode(&self, info: &[u8]) -> Vec<u8> {
        assert_eq!(info.len(), self.k);
        let m = self.n - self.k;
        let mut p = vec![0u8; m];
        for (i, &b) in info.iter().enumerate() {
            if b & 1 == 1 {
                for a in self.addresses(i) {
                    p[a] ^= 1;
                }
            }
        }
        for j in 1..m {
            p[j] ^= p[j - 1];
        }
        let mut out = info.to_vec();
        out.extend(p);
        out
    }

    /// The parity checks: check j holds parity bits j and j - 1 and the information bits accumulated at j.
    pub fn decoder(&self) -> Decoder {
        let m = self.n - self.k;
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); m];
        for i in 0..self.k {
            for a in self.addresses(i) {
                lists[a].push(i as u32);
            }
        }
        let mut start = Vec::with_capacity(m + 1);
        let mut vars = Vec::new();
        start.push(0u32);
        for (j, l) in lists.iter_mut().enumerate() {
            // an information bit added twice to one accumulator cancels out
            l.sort_unstable();
            let mut t = 0;
            while t < l.len() {
                if t + 1 < l.len() && l[t] == l[t + 1] {
                    t += 2;
                } else {
                    vars.push(l[t]);
                    t += 1;
                }
            }
            if j > 0 {
                vars.push((self.k + j - 1) as u32);
            }
            vars.push((self.k + j) as u32);
            start.push(vars.len() as u32);
        }
        Decoder { n: self.n, start, vars }
    }
}

/// A layered min-sum decoder for one code.
pub struct Decoder {
    n: usize,
    start: Vec<u32>,
    vars: Vec<u32>,
}

impl Decoder {
    /// Decodes in place by layered belief propagation: `llr` holds one log-likelihood ratio per codeword bit (positive
    /// for 0, zero for a punctured bit, large for a known one), in true units (2y/σ² for BPSK), and ends as the
    /// a-posteriori values. True when every parity check holds. Gives up early once the checks stop improving.
    pub fn decode(&self, llr: &mut [f32], max_iter: usize) -> bool {
        assert_eq!(llr.len(), self.n);
        let checks = self.start.len() - 1;
        let mut r = vec![0f32; self.vars.len()];
        let (mut q, mut fwd) = (Vec::new(), Vec::new());
        let (mut best, mut since) = (usize::MAX, 0);
        for it in 0..max_iter {
            // alternate the order, so that beliefs run both ways along the chain of punctured parity bits
            for jj in 0..checks {
                let j = if it % 2 == 0 { jj } else { checks - 1 - jj };
                let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
                q.clear();
                q.extend((a..b).map(|e| llr[self.vars[e] as usize] - r[e]));
                // what all the other bits of the check say about each one: forward and backward partial sums
                fwd.clear();
                let mut acc = f32::INFINITY;
                for &v in &q {
                    fwd.push(acc);
                    acc = boxplus(acc, v);
                }
                let mut back = f32::INFINITY;
                for (i, e) in (a..b).enumerate().rev() {
                    let new = boxplus(fwd[i], back);
                    back = boxplus(back, q[i]);
                    r[e] = new;
                    llr[self.vars[e] as usize] = q[i] + new;
                }
            }
            let failing = self.unsatisfied(llr);
            if failing == 0 {
                return true;
            }
            if failing < best {
                (best, since) = (failing, 0);
            } else {
                since += 1;
                if since >= 12 {
                    break;
                }
            }
        }
        false
    }

    /// How many parity checks fail for the hard decisions.
    fn unsatisfied(&self, llr: &[f32]) -> usize {
        (0..self.start.len() - 1)
            .filter(|&j| {
                let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
                self.vars[a..b].iter().filter(|&&v| llr[v as usize] < 0.0).count() % 2 == 1
            })
            .count()
    }

    /// Every parity check holds for the hard decisions.
    pub fn satisfied(&self, llr: &[f32]) -> bool {
        (0..self.start.len() - 1).all(|j| {
            let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
            self.vars[a..b].iter().filter(|&&v| llr[v as usize] < 0.0).count() % 2 == 0
        })
    }
}

/// The log-likelihood ratio of the sum of two bits from theirs (infinity is a bit known to be 0).
fn boxplus(a: f32, b: f32) -> f32 {
    if a.is_infinite() {
        return if a > 0.0 { b } else { -b };
    }
    if b.is_infinite() {
        return if b > 0.0 { a } else { -a };
    }
    let m = a.abs().min(b.abs());
    let m = if (a < 0.0) != (b < 0.0) { -m } else { m };
    m + (-(a + b).abs()).exp().ln_1p() - (-(a - b).abs()).exp().ln_1p()
}

/// The generator polynomial of the t = 12 BCH code of the short FECFRAME (table 7(b)): bit i is the coefficient of
/// x^i, 169 of them.
fn bch_generator_short() -> Vec<u8> {
    const G: [&[u8]; 12] = [
        &[0, 1, 3, 5, 14],
        &[0, 6, 8, 11, 14],
        &[0, 1, 2, 6, 9, 10, 14],
        &[0, 4, 7, 8, 10, 12, 14],
        &[0, 2, 4, 6, 8, 9, 11, 13, 14],
        &[0, 3, 7, 8, 9, 13, 14],
        &[0, 2, 5, 6, 7, 10, 11, 13, 14],
        &[0, 5, 8, 9, 10, 11, 14],
        &[0, 1, 2, 3, 9, 10, 14],
        &[0, 3, 6, 9, 11, 12, 14],
        &[0, 4, 11, 12, 14],
        &[0, 1, 2, 3, 5, 6, 7, 8, 10, 13, 14],
    ];
    let mut g = vec![1u8];
    for f in G {
        let mut out = vec![0u8; g.len() + 14];
        for (i, &a) in g.iter().enumerate() {
            if a == 1 {
                for &e in f {
                    out[i + e as usize] ^= 1;
                }
            }
        }
        g = out;
    }
    g
}

/// The 168 BCH parity bits of the short FECFRAME for `msg` (first bit first), clause 6.1.1.
pub fn bch_parity_short(msg: &[u8]) -> Vec<u8> {
    let g = bch_generator_short();
    let deg = g.len() - 1;
    let mut reg = vec![0u8; deg];
    for &b in msg {
        let fb = (b & 1) ^ reg[deg - 1];
        for i in (1..deg).rev() {
            reg[i] = reg[i - 1] ^ (fb & g[i]);
        }
        reg[0] = fb & g[0];
    }
    reg.iter().rev().copied().collect()
}

/// The CRC-32 of the L1 signalling (annex F): x^32 + x^26 + x^23 + x^22 + x^16 + x^12 + x^11 + x^10 + x^8 + x^7 +
/// x^5 + x^4 + x^2 + x + 1 over `bits`, MSB first, the register starting at all ones.
pub fn crc32_bits(bits: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bits {
        let fb = (crc >> 31) as u8 ^ (b & 1);
        crc <<= 1;
        if fb == 1 {
            crc ^= 0x04C1_1DB7;
        }
    }
    crc
}

/// The base-band scrambling sequence (clause 5.2.4), also used for scrambled L1-post: 1 + X^14 + X^15 started from
/// 100101010000000.
pub fn bb_scrambling(n: usize) -> Vec<u8> {
    let mut r: [u8; 15] = [1, 0, 0, 1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    (0..n)
        .map(|_| {
            let out = r[13] ^ r[14];
            r.rotate_right(1);
            r[0] = out;
            out
        })
        .collect()
}

/// Reads `width` bits MSB first from `bits` at `*at`, moving `*at` on.
pub fn take(bits: &[u8], at: &mut usize, width: usize) -> u64 {
    let mut v = 0u64;
    for _ in 0..width {
        v = v << 1 | bits.get(*at).copied().unwrap_or(0) as u64;
        *at += 1;
    }
    v
}

/// Appends `width` bits of `v`, MSB first.
pub fn put(bits: &mut Vec<u8>, v: u64, width: usize) {
    for i in (0..width).rev() {
        bits.push((v >> i & 1) as u8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits_of(bytes: &[u8]) -> Vec<u8> {
        bytes.iter().flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1)).collect()
    }

    #[test]
    fn crc32_is_the_mpeg2_one() {
        assert_eq!(crc32_bits(&bits_of(b"123456789")), 0x0376_E6E7);
    }

    #[test]
    fn scrambling_starts_as_the_standard_shows() {
        assert_eq!(bb_scrambling(8), [0, 0, 0, 0, 0, 0, 1, 1]);
    }

    #[test]
    fn bch_generator_has_degree_168_and_codewords_divide() {
        let g = bch_generator_short();
        assert_eq!(g.len(), 169);
        assert_eq!((g[0], g[168]), (1, 1));
        // msg · x^168 + parity is a multiple of g: dividing the whole codeword leaves nothing
        let msg: Vec<u8> = (0..500).map(|i| ((i * 7 + i / 3) % 5 == 1) as u8).collect();
        let mut cw = msg.clone();
        cw.extend(bch_parity_short(&msg));
        assert!(bch_parity_short(&cw).iter().all(|&b| b == 0));
    }

    fn noisy(cw: &[u8], sigma: f32, seed: u64) -> Vec<f32> {
        let mut st = seed | 1;
        let mut u = || {
            st ^= st << 13;
            st ^= st >> 7;
            st ^= st << 17;
            (st >> 11) as f32 / (1u64 << 53) as f32
        };
        cw.iter()
            .map(|&b| {
                let g = (-2.0 * u().max(1e-12).ln()).sqrt() * (2.0 * std::f32::consts::PI * u()).cos();
                let y = (1.0 - 2.0 * b as f32) + sigma * g;
                2.0 * y / (sigma * sigma)
            })
            .collect()
    }

    #[test]
    fn both_codes_correct_noise() {
        for (code, sigma) in [(&SHORT_1_4, 1.0f32), (&SHORT_1_2, 0.75)] {
            let info: Vec<u8> = (0..code.k).map(|i| ((i * 31 + i / 7) % 3 == 0) as u8).collect();
            let cw = code.encode(&info);
            let dec = code.decoder();
            let mut llr = vec![0f32; code.n];
            for (j, l) in llr.iter_mut().enumerate() {
                *l = if cw[j] == 0 { 1.0 } else { -1.0 };
            }
            assert!(dec.satisfied(&llr), "the encoder's codeword fails its own checks");
            let mut llr = noisy(&cw, sigma, 3);
            let raw_errors = llr.iter().zip(&cw).filter(|&(l, &b)| (*l < 0.0) != (b == 1)).count();
            assert!(raw_errors > 100, "{raw_errors}");
            assert!(dec.decode(&mut llr, 60));
            assert!(llr.iter().zip(&cw).all(|(l, &b)| (*l < 0.0) == (b == 1)));
        }
    }
}
