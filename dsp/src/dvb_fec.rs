//! The error correction of DVB-S2 and DVB-T2: LDPC inner codes, the BCH outer code, the CRC-32 of the L1
//! signalling, the CRC-8 of base-band headers and packets, and the base-band scrambling sequence. Tables and
//! procedures from ETSI EN 302 755, clause 6.1 and annexes A, B and F.

/// One LDPC code, of the 16 200-bit (short) or the 64 800-bit (normal) FECFRAME, with its BCH outer code.
pub struct Code {
    /// Codeword and LDPC information length (Nldpc, Kldpc), and the BCH information length (Kbch).
    pub n: usize,
    pub k: usize,
    pub kbch: usize,
    /// Qldpc (tables 8(a) and 8(b)).
    pub(crate) q: usize,
    /// Errors the BCH code corrects.
    pub(crate) t: usize,
    /// Addresses of the parity bit accumulators, one row per 360 information bits.
    pub(crate) rows: &'static [&'static [u16]],
}

/// Rate 1/4 (effectively 1/5), used only for the L1-pre signalling (table B.1).
pub const SHORT_1_4: Code = Code { n: 16_200, k: 3_240, kbch: 3_072, q: 36, t: 12, rows: &[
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
pub const SHORT_1_2: Code = Code { n: 16_200, k: 7_200, kbch: 7_032, q: 25, t: 12, rows: &[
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

/// The codes of the normal FECFRAME, by PLP_COD (tables 6(a) and 8(a), annex A): 1/2, 3/5, 2/3, 3/4, 4/5, 5/6.
pub const NORMAL: [Code; 6] = [
    Code { n: 64_800, k: 32_400, kbch: 32_208, q: 90, t: 12, rows: NORMAL_1_2 },
    Code { n: 64_800, k: 38_880, kbch: 38_688, q: 72, t: 12, rows: NORMAL_3_5 },
    Code { n: 64_800, k: 43_200, kbch: 43_040, q: 60, t: 10, rows: NORMAL_2_3 },
    Code { n: 64_800, k: 48_600, kbch: 48_408, q: 45, t: 12, rows: NORMAL_3_4 },
    Code { n: 64_800, k: 51_840, kbch: 51_648, q: 36, t: 12, rows: NORMAL_4_5 },
    Code { n: 64_800, k: 54_000, kbch: 53_840, q: 30, t: 10, rows: NORMAL_5_6 },
];

impl Code {
    /// Qldpc: the parity interleaver (clause 6.1.3) needs it.
    pub fn qldpc(&self) -> usize {
        self.q
    }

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
        Decoder { n: self.n, start, vars, lut: box_plus() }
    }
}

/// ln(1 + e^-x) in steps of 1/16, for the box-plus of belief propagation.
fn box_plus() -> Vec<f32> {
    (0..=LUT_LEN).map(|i| (-(i as f32) / 16.0).exp().ln_1p()).collect()
}

/// Past 7 the correction of the box-plus is below a thousandth.
const LUT_LEN: usize = 112;

/// A layered belief propagation decoder for one code.
/// Normalised min-sum overstates what the other bits of a check say; this scales it back.
const MIN_SUM_SCALE: f32 = 0.9;

pub struct Decoder {
    n: usize,
    start: Vec<u32>,
    vars: Vec<u32>,
    lut: Vec<f32>,
}

impl Decoder {
    /// A decoder for any LDPC code of `n` bits, from the bits that each of its parity checks holds (DTMB's).
    pub fn from_checks(n: usize, checks: Vec<Vec<u32>>) -> Decoder {
        let mut start = vec![0u32];
        for c in &checks {
            start.push(start[start.len() - 1] + c.len() as u32);
        }
        Decoder { n, start, vars: checks.concat(), lut: box_plus() }
    }

    /// Decodes in place by layered belief propagation: `llr` holds one log-likelihood ratio per codeword bit (positive
    /// for 0, zero for a punctured bit, large for a known one), in true units (2y/σ² for BPSK), and ends as the
    /// a-posteriori values. True when every parity check holds. Gives up early once the checks stop improving.
    pub fn decode(&self, llr: &mut [f32], max_iter: usize) -> bool {
        self.belief(llr, &mut vec![0f32; self.vars.len()], max_iter)
    }

    /// Layered belief propagation from the check-to-bit messages `r` (one per edge) that `llr` already includes.
    fn belief(&self, llr: &mut [f32], r: &mut [f32], max_iter: usize) -> bool {
        assert_eq!(llr.len(), self.n);
        let checks = self.start.len() - 1;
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
                    acc = self.boxplus(acc, v);
                }
                let mut back = f32::INFINITY;
                for (i, e) in (a..b).enumerate().rev() {
                    let new = self.boxplus(fwd[i], back);
                    back = self.boxplus(back, q[i]);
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

    /// [`Decoder::decode`], first by layered normalised min-sum, which costs a fraction of belief propagation, then,
    /// where min-sum stalls on a few checks, by belief propagation from where it stopped. A block min-sum left far
    /// from a codeword is given up: belief propagation would not save it either.
    pub fn decode_fast(&self, llr: &mut [f32], max_iter: usize) -> bool {
        let mut r = vec![0f32; self.vars.len()];
        match self.min_sum(llr, &mut r, max_iter) {
            Ok(()) => true,
            Err(left) if left * 20 < self.start.len() => self.belief(llr, &mut r, max_iter),
            Err(_) => false,
        }
    }

    /// Ok when every check holds, else the fewest checks that failed after an iteration.
    fn min_sum(&self, llr: &mut [f32], r: &mut [f32], max_iter: usize) -> Result<(), usize> {
        assert_eq!(llr.len(), self.n);
        let checks = self.start.len() - 1;
        let mut q = Vec::new();
        let (mut best, mut since) = (usize::MAX, 0);
        for _ in 0..max_iter {
            let mut failing = 0;
            for j in 0..checks {
                let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
                q.clear();
                q.extend((a..b).map(|e| llr[self.vars[e] as usize] - r[e]));
                let mut odd = false;
                // the two smallest magnitudes and the parity of the signs say what the others tell each bit
                let (mut m1, mut m2, mut at, mut neg) = (f32::INFINITY, f32::INFINITY, 0, false);
                for (i, &v) in q.iter().enumerate() {
                    let m = v.abs();
                    if m < m1 {
                        (m2, m1, at) = (m1, m, i);
                    } else if m < m2 {
                        m2 = m;
                    }
                    neg ^= v < 0.0;
                }
                for (i, e) in (a..b).enumerate() {
                    let m = MIN_SUM_SCALE * if i == at { m2 } else { m1 };
                    let new = if neg != (q[i] < 0.0) { -m } else { m };
                    r[e] = new;
                    let v = q[i] + new;
                    llr[self.vars[e] as usize] = v;
                    odd ^= v < 0.0;
                }
                failing += odd as usize;
            }
            // the checks as each was left; when all held, whether they still do after the later ones
            if failing == 0 && self.unsatisfied(llr) == 0 {
                return Ok(());
            }
            if failing < best {
                (best, since) = (failing, 0);
            } else {
                since += 1;
                if since >= 3 {
                    break;
                }
            }
        }
        Err(best)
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

    /// ln(1 + e^-x) for x ≥ 0, interpolated in the table.
    fn corr(&self, x: f32) -> f32 {
        let f = x * 16.0;
        let i = f as usize;
        if i >= LUT_LEN {
            return 0.0;
        }
        let t = f - i as f32;
        self.lut[i] + t * (self.lut[i + 1] - self.lut[i])
    }

    /// The log-likelihood ratio of the sum of two bits from theirs (infinity is a bit known to be 0).
    fn boxplus(&self, a: f32, b: f32) -> f32 {
        if a.is_infinite() {
            return if a > 0.0 { b } else { -b };
        }
        if b.is_infinite() {
            return if b > 0.0 { a } else { -a };
        }
        let m = a.abs().min(b.abs());
        let m = if (a < 0.0) != (b < 0.0) { -m } else { m };
        m + self.corr((a + b).abs()) - self.corr((a - b).abs())
    }

    /// Every parity check holds for the hard decisions.
    pub fn satisfied(&self, llr: &[f32]) -> bool {
        (0..self.start.len() - 1).all(|j| {
            let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
            self.vars[a..b].iter().filter(|&&v| llr[v as usize] < 0.0).count() % 2 == 0
        })
    }
}

// ---------- many codewords at once ----------

/// Codewords [`Decoder::decode_lanes`] decodes side by side, one in each 16-bit lane of two 128-bit vectors.
pub const LANES: usize = 16;

/// The LLR the 16-bit decoder's step stands for.
const LANE_SCALE: f32 = 16.0;

/// Offset min-sum: what each check-to-bit message loses, in steps (3/8 of an LLR unit). On the blocks of a real DVB-T2
/// multiplex with 12 % of its bits wrong before decoding, 3/16 to 1/2 decoded every block where float normalised
/// min-sum lost one in twenty; and 8-bit values, saturating as the beliefs grew, lost half of them.
const LANE_OFFSET: i16 = 6;

/// The most bits one parity check of any code holds.
const MAX_DEGREE: usize = 64;

/// Eight 16-bit lanes, in the vector instructions of the target: NEON, WebAssembly's SIMD128, or plain arrays.
mod w {
    #[cfg(target_arch = "aarch64")]
    mod imp {
        use core::arch::aarch64::*;

        #[derive(Clone, Copy)]
        pub struct W(int16x8_t);

        #[allow(unused_unsafe)]
        impl W {
            #[inline(always)]
            pub fn new(a: [i16; 8]) -> W {
                W(unsafe { core::mem::transmute::<[i16; 8], int16x8_t>(a) })
            }
            #[inline(always)]
            pub fn lanes(self) -> [i16; 8] {
                unsafe { core::mem::transmute::<int16x8_t, [i16; 8]>(self.0) }
            }
            #[inline(always)]
            pub fn splat(x: i16) -> W {
                W(unsafe { vdupq_n_s16(x) })
            }
            #[inline(always)]
            pub fn adds(self, b: W) -> W {
                W(unsafe { vqaddq_s16(self.0, b.0) })
            }
            #[inline(always)]
            pub fn subs(self, b: W) -> W {
                W(unsafe { vqsubq_s16(self.0, b.0) })
            }
            #[inline(always)]
            pub fn sub(self, b: W) -> W {
                W(unsafe { vsubq_s16(self.0, b.0) })
            }
            /// |x|, saturating.
            #[inline(always)]
            pub fn abs(self) -> W {
                W(unsafe { vqabsq_s16(self.0) })
            }
            #[inline(always)]
            pub fn min(self, b: W) -> W {
                W(unsafe { vminq_s16(self.0, b.0) })
            }
            #[inline(always)]
            pub fn max(self, b: W) -> W {
                W(unsafe { vmaxq_s16(self.0, b.0) })
            }
            /// All ones where self < b.
            #[inline(always)]
            pub fn lt(self, b: W) -> W {
                W(unsafe { vreinterpretq_s16_u16(vcltq_s16(self.0, b.0)) })
            }
            #[inline(always)]
            pub fn eq(self, b: W) -> W {
                W(unsafe { vreinterpretq_s16_u16(vceqq_s16(self.0, b.0)) })
            }
            /// `a` where the mask is set, else `b`.
            #[inline(always)]
            pub fn select(mask: W, a: W, b: W) -> W {
                W(unsafe { vbslq_s16(vreinterpretq_u16_s16(mask.0), a.0, b.0) })
            }
            #[inline(always)]
            pub fn xor(self, b: W) -> W {
                W(unsafe { veorq_s16(self.0, b.0) })
            }
            #[inline(always)]
            pub fn or(self, b: W) -> W {
                W(unsafe { vorrq_s16(self.0, b.0) })
            }
            /// All ones in a negative lane, else zero.
            #[inline(always)]
            pub fn sign(self) -> W {
                W(unsafe { vshrq_n_s16::<15>(self.0) })
            }
        }
    }

    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    mod imp {
        use core::arch::wasm32::*;

        #[derive(Clone, Copy)]
        pub struct W(v128);

        impl W {
            #[inline(always)]
            pub fn new(a: [i16; 8]) -> W {
                W(i16x8(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]))
            }
            #[inline(always)]
            pub fn lanes(self) -> [i16; 8] {
                // SAFETY: a v128 is 16 bytes of any bit pattern
                unsafe { core::mem::transmute::<v128, [i16; 8]>(self.0) }
            }
            #[inline(always)]
            pub fn splat(x: i16) -> W {
                W(i16x8_splat(x))
            }
            #[inline(always)]
            pub fn adds(self, b: W) -> W {
                W(i16x8_add_sat(self.0, b.0))
            }
            #[inline(always)]
            pub fn subs(self, b: W) -> W {
                W(i16x8_sub_sat(self.0, b.0))
            }
            #[inline(always)]
            pub fn sub(self, b: W) -> W {
                W(i16x8_sub(self.0, b.0))
            }
            /// |x|, saturating: the abs of -32768 would stay negative.
            #[inline(always)]
            pub fn abs(self) -> W {
                W(i16x8_abs(i16x8_max(self.0, i16x8_splat(-i16::MAX))))
            }
            #[inline(always)]
            pub fn min(self, b: W) -> W {
                W(i16x8_min(self.0, b.0))
            }
            #[inline(always)]
            pub fn max(self, b: W) -> W {
                W(i16x8_max(self.0, b.0))
            }
            #[inline(always)]
            pub fn lt(self, b: W) -> W {
                W(i16x8_lt(self.0, b.0))
            }
            #[inline(always)]
            pub fn eq(self, b: W) -> W {
                W(i16x8_eq(self.0, b.0))
            }
            #[inline(always)]
            pub fn select(mask: W, a: W, b: W) -> W {
                W(v128_bitselect(a.0, b.0, mask.0))
            }
            #[inline(always)]
            pub fn xor(self, b: W) -> W {
                W(v128_xor(self.0, b.0))
            }
            #[inline(always)]
            pub fn or(self, b: W) -> W {
                W(v128_or(self.0, b.0))
            }
            #[inline(always)]
            pub fn sign(self) -> W {
                W(i16x8_shr(self.0, 15))
            }
        }
    }

    #[cfg(not(any(target_arch = "aarch64", all(target_arch = "wasm32", target_feature = "simd128"))))]
    mod imp {
        #[derive(Clone, Copy)]
        pub struct W([i16; 8]);

        #[inline(always)]
        fn map(a: W, b: W, f: impl Fn(i16, i16) -> i16) -> W {
            W(core::array::from_fn(|i| f(a.0[i], b.0[i])))
        }

        impl W {
            pub fn new(a: [i16; 8]) -> W {
                W(a)
            }
            pub fn lanes(self) -> [i16; 8] {
                self.0
            }
            pub fn splat(x: i16) -> W {
                W([x; 8])
            }
            pub fn adds(self, b: W) -> W {
                map(self, b, i16::saturating_add)
            }
            pub fn subs(self, b: W) -> W {
                map(self, b, i16::saturating_sub)
            }
            pub fn sub(self, b: W) -> W {
                map(self, b, i16::wrapping_sub)
            }
            pub fn abs(self) -> W {
                map(self, self, |a, _| a.saturating_abs())
            }
            pub fn min(self, b: W) -> W {
                map(self, b, i16::min)
            }
            pub fn max(self, b: W) -> W {
                map(self, b, i16::max)
            }
            pub fn lt(self, b: W) -> W {
                map(self, b, |a, b| -((a < b) as i16))
            }
            pub fn eq(self, b: W) -> W {
                map(self, b, |a, b| -((a == b) as i16))
            }
            pub fn select(mask: W, a: W, b: W) -> W {
                W(core::array::from_fn(|i| (mask.0[i] & a.0[i]) | (!mask.0[i] & b.0[i])))
            }
            pub fn xor(self, b: W) -> W {
                map(self, b, |a, b| a ^ b)
            }
            pub fn or(self, b: W) -> W {
                map(self, b, |a, b| a | b)
            }
            pub fn sign(self) -> W {
                map(self, self, |a, _| a >> 15)
            }
        }
    }

    pub use imp::W;
}

use w::W;

/// One bit, or one edge, of [`LANES`] codewords.
#[derive(Clone, Copy)]
struct V([W; 2]);

impl V {
    fn zero() -> V {
        V([W::splat(0); 2])
    }

    fn lanes(&self) -> [i16; LANES] {
        let (a, b) = (self.0[0].lanes(), self.0[1].lanes());
        core::array::from_fn(|i| if i < 8 { a[i] } else { b[i - 8] })
    }
}

/// Every one of the first `lanes` lanes has its sign bit clear.
fn lanes_clear(v: &V, lanes: usize) -> bool {
    v.lanes()[..lanes].iter().all(|&x| x >= 0)
}

impl Decoder {
    /// Layered offset min-sum on up to [`LANES`] codewords at once, in saturating 16-bit arithmetic on SIMD vectors:
    /// each step does the same to every codeword, so one pass over the checks serves them all. `blocks` hold LLRs as
    /// [`Decoder::decode`] takes them (no wider than ±2 000). A block whose checks all hold gets its a-posteriori values
    /// back (their signs are the bits); the others are left as they were. Says which.
    pub fn decode_lanes(&self, blocks: &mut [&mut [f32]], max_iter: usize) -> Vec<bool> {
        let (n, lanes) = (self.n, blocks.len());
        assert!(lanes <= LANES);
        let mut llr = vec![V::zero(); n];
        let mut q = [0i16; LANES];
        for (k, v) in llr.iter_mut().enumerate() {
            for (l, b) in blocks.iter().enumerate() {
                q[l] = (b[k] * LANE_SCALE).round().clamp(-32_000.0, 32_000.0) as i16;
            }
            *v = V([W::new(q[..8].try_into().unwrap()), W::new(q[8..].try_into().unwrap())]);
        }
        let mut r = vec![V::zero(); self.vars.len()];
        let mut q = [V::zero(); MAX_DEGREE];
        let (zero, off, top) = (W::splat(0), W::splat(LANE_OFFSET), W::splat(i16::MAX));
        for _ in 0..max_iter {
            // the sign bit of each lane: some check failed in it as the check was left
            let mut fail = V::zero();
            for j in 0..self.start.len() - 1 {
                let (a, b) = (self.start[j] as usize, self.start[j + 1] as usize);
                let (bits, msgs) = (&self.vars[a..b], &mut r[a..b]);
                let q = &mut q[..bits.len()];
                // the two smallest magnitudes, where the smallest is, and the parity of the signs
                let (mut min1, mut min2, mut at, mut sign) = ([top; 2], [top; 2], [zero; 2], [zero; 2]);
                for (t, ((&v, m), x)) in bits.iter().zip(msgs.iter()).zip(q.iter_mut()).enumerate() {
                    let tt = W::splat(t as i16);
                    let p = &llr[v as usize];
                    for h in 0..2 {
                        let xh = p.0[h].subs(m.0[h]);
                        x.0[h] = xh;
                        let mag = xh.abs();
                        let lt1 = mag.lt(min1[h]);
                        min2[h] = W::select(lt1, min1[h], mag.min(min2[h]));
                        min1[h] = mag.min(min1[h]);
                        at[h] = W::select(lt1, tt, at[h]);
                        sign[h] = sign[h].xor(xh);
                    }
                }
                let mut odd = [zero; 2];
                for (t, ((&v, m), x)) in bits.iter().zip(msgs.iter_mut()).zip(q.iter()).enumerate() {
                    let tt = W::splat(t as i16);
                    let mut post = V::zero();
                    for h in 0..2 {
                        let mag = W::select(at[h].eq(tt), min2[h], min1[h]).subs(off).max(zero);
                        // negated where the other bits' signs multiply to minus
                        let neg = sign[h].xor(x.0[h]).sign();
                        let new = mag.xor(neg).sub(neg);
                        m.0[h] = new;
                        post.0[h] = x.0[h].adds(new);
                        odd[h] = odd[h].xor(post.0[h]);
                    }
                    llr[v as usize] = post;
                }
                for h in 0..2 {
                    fail.0[h] = fail.0[h].or(odd[h]);
                }
            }
            // each check held as it was left; whether all still do after the later ones changed their bits
            if lanes_clear(&fail, lanes) && lanes_clear(&self.lanes_failing(&llr), lanes) {
                break;
            }
        }
        let bad = self.lanes_failing(&llr).lanes();
        let mut ok = vec![false; lanes];
        for (l, b) in blocks.iter_mut().enumerate() {
            if bad[l] >= 0 {
                ok[l] = true;
                for (x, v) in b.iter_mut().zip(&llr) {
                    *x = v.lanes()[l] as f32 / LANE_SCALE;
                }
            }
        }
        ok
    }

    /// The sign bit of each lane: some check fails in it.
    fn lanes_failing(&self, llr: &[V]) -> V {
        let mut bad = V::zero();
        for j in 0..self.start.len() - 1 {
            let mut odd = V::zero();
            for &v in &self.vars[self.start[j] as usize..self.start[j + 1] as usize] {
                for h in 0..2 {
                    odd.0[h] = odd.0[h].xor(llr[v as usize].0[h]);
                }
            }
            for h in 0..2 {
                bad.0[h] = bad.0[h].or(odd.0[h]);
            }
        }
        bad
    }
}

/// The polynomials g1..g12 of the short FECFRAME's BCH codes (table 7(b)), as their exponents with coefficient 1.
const BCH_SHORT: [&[u8]; 12] = [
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

/// The same for the normal FECFRAME (table 7(a)).
const BCH_NORMAL: [&[u8]; 12] = [
    &[0, 2, 3, 5, 16],
    &[0, 1, 4, 5, 6, 8, 16],
    &[0, 2, 3, 4, 5, 7, 8, 9, 10, 11, 16],
    &[0, 2, 4, 6, 9, 11, 12, 14, 16],
    &[0, 1, 2, 3, 5, 8, 9, 10, 11, 12, 16],
    &[0, 2, 4, 5, 7, 8, 9, 10, 12, 13, 14, 15, 16],
    &[0, 2, 5, 6, 8, 9, 10, 11, 13, 15, 16],
    &[0, 1, 2, 5, 6, 8, 9, 12, 13, 14, 16],
    &[0, 5, 7, 9, 10, 11, 16],
    &[0, 1, 2, 5, 7, 8, 10, 12, 13, 14, 16],
    &[0, 2, 3, 5, 9, 11, 12, 13, 16],
    &[0, 1, 5, 6, 7, 9, 11, 12, 16],
];

/// The generator of a t-error-correcting BCH code, the product of the first t polynomials: bit i is the coefficient
/// of x^i.
fn bch_generator(polys: &[&[u8]], t: usize) -> Vec<u8> {
    let mut g = vec![1u8];
    for f in &polys[..t] {
        let d = *f.last().unwrap() as usize;
        let mut out = vec![0u8; g.len() + d];
        for (i, &a) in g.iter().enumerate() {
            if a == 1 {
                for &e in *f {
                    out[i + e as usize] ^= 1;
                }
            }
        }
        g = out;
    }
    g
}

/// The BCH parity bits (clause 6.1.1) of `msg`, first bit first: the remainder of x^(Nbch - Kbch)·m(x) divided by
/// the generator.
fn bch_parity_with(g: &[u8], msg: &[u8]) -> Vec<u8> {
    let deg = g.len() - 1;
    let words = deg.div_ceil(64);
    // the register as words, coefficient of x^(deg-1) in the top bit of the last word in use
    let mut gm = vec![0u64; words];
    for (i, &c) in g[..deg].iter().enumerate() {
        gm[i / 64] |= (c as u64) << (i % 64);
    }
    let top = (deg - 1) % 64;
    let mut reg = vec![0u64; words];
    for &b in msg {
        let fb = (reg[words - 1] >> top & 1) as u8 ^ (b & 1);
        for w in (0..words).rev() {
            reg[w] = reg[w] << 1 | if w > 0 { reg[w - 1] >> 63 } else { 0 };
        }
        if top < 63 {
            reg[words - 1] &= (1u64 << (top + 1)) - 1;
        }
        if fb == 1 {
            for w in 0..words {
                reg[w] ^= gm[w];
            }
        }
    }
    (0..deg).rev().map(|i| (reg[i / 64] >> (i % 64) & 1) as u8).collect()
}

/// The 168 BCH parity bits of the short FECFRAME for `msg` (first bit first), clause 6.1.1.
pub fn bch_parity_short(msg: &[u8]) -> Vec<u8> {
    bch_parity_with(&bch_generator(&BCH_SHORT, 12), msg)
}

impl Code {
    /// The BCH parity bits of `msg` (Kbch bits, first bit first) for this code.
    pub fn bch_parity(&self, msg: &[u8]) -> Vec<u8> {
        // the four generators in use, each built once
        static GENERATORS: [std::sync::OnceLock<Vec<u8>>; 4] = [const { std::sync::OnceLock::new() }; 4];
        let (polys, slot): (&[&[u8]], usize) = match (self.n, self.t) {
            (64_800, 10) => (&BCH_NORMAL, 0),
            (64_800, 8) => (&BCH_NORMAL, 1),
            (64_800, _) => (&BCH_NORMAL, 2),
            _ => (&BCH_SHORT, 3),
        };
        bch_parity_with(GENERATORS[slot].get_or_init(|| bch_generator(polys, self.t)), msg)
    }
}

/// The CRC-8 of base-band headers and user packets (annex F): x^8 + x^7 + x^6 + x^4 + x^2 + 1, MSB first, from zero.
pub fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { crc << 1 ^ 0xD5 } else { crc << 1 };
        }
    }
    crc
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
/// [`bb_scrambling`] for the longest base-band frame, worked out once: take as much as a frame needs.
pub fn bb_scrambler() -> &'static [u8] {
    static SEQ: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    SEQ.get_or_init(|| bb_scrambling(64_800))
}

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

/// Annex A: addresses of the parity bit accumulators of the normal FECFRAME, one row per 360 information bits.
const NORMAL_1_2: &[&[u16]] = &[
    &[54, 9318, 14392, 27561, 26909, 10219, 2534, 8597],
    &[55, 7263, 4635, 2530, 28130, 3033, 23830, 3651],
    &[56, 24731, 23583, 26036, 17299, 5750, 792, 9169],
    &[57, 5811, 26154, 18653, 11551, 15447, 13685, 16264],
    &[58, 12610, 11347, 28768, 2792, 3174, 29371, 12997],
    &[59, 16789, 16018, 21449, 6165, 21202, 15850, 3186],
    &[60, 31016, 21449, 17618, 6213, 12166, 8334, 18212],
    &[61, 22836, 14213, 11327, 5896, 718, 11727, 9308],
    &[62, 2091, 24941, 29966, 23634, 9013, 15587, 5444],
    &[63, 22207, 3983, 16904, 28534, 21415, 27524, 25912],
    &[64, 25687, 4501, 22193, 14665, 14798, 16158, 5491],
    &[65, 4520, 17094, 23397, 4264, 22370, 16941, 21526],
    &[66, 10490, 6182, 32370, 9597, 30841, 25954, 2762],
    &[67, 22120, 22865, 29870, 15147, 13668, 14955, 19235],
    &[68, 6689, 18408, 18346, 9918, 25746, 5443, 20645],
    &[69, 29982, 12529, 13858, 4746, 30370, 10023, 24828],
    &[70, 1262, 28032, 29888, 13063, 24033, 21951, 7863],
    &[71, 6594, 29642, 31451, 14831, 9509, 9335, 31552],
    &[72, 1358, 6454, 16633, 20354, 24598, 624, 5265],
    &[73, 19529, 295, 18011, 3080, 13364, 8032, 15323],
    &[74, 11981, 1510, 7960, 21462, 9129, 11370, 25741],
    &[75, 9276, 29656, 4543, 30699, 20646, 21921, 28050],
    &[76, 15975, 25634, 5520, 31119, 13715, 21949, 19605],
    &[77, 18688, 4608, 31755, 30165, 13103, 10706, 29224],
    &[78, 21514, 23117, 12245, 26035, 31656, 25631, 30699],
    &[79, 9674, 24966, 31285, 29908, 17042, 24588, 31857],
    &[80, 21856, 27777, 29919, 27000, 14897, 11409, 7122],
    &[81, 29773, 23310, 263, 4877, 28622, 20545, 22092],
    &[82, 15605, 5651, 21864, 3967, 14419, 22757, 15896],
    &[83, 30145, 1759, 10139, 29223, 26086, 10556, 5098],
    &[84, 18815, 16575, 2936, 24457, 26738, 6030, 505],
    &[85, 30326, 22298, 27562, 20131, 26390, 6247, 24791],
    &[86, 928, 29246, 21246, 12400, 15311, 32309, 18608],
    &[87, 20314, 6025, 26689, 16302, 2296, 3244, 19613],
    &[88, 6237, 11943, 22851, 15642, 23857, 15112, 20947],
    &[89, 26403, 25168, 19038, 18384, 8882, 12719, 7093],
    &[0, 14567, 24965],
    &[1, 3908, 100],
    &[2, 10279, 240],
    &[3, 24102, 764],
    &[4, 12383, 4173],
    &[5, 13861, 15918],
    &[6, 21327, 1046],
    &[7, 5288, 14579],
    &[8, 28158, 8069],
    &[9, 16583, 11098],
    &[10, 16681, 28363],
    &[11, 13980, 24725],
    &[12, 32169, 17989],
    &[13, 10907, 2767],
    &[14, 21557, 3818],
    &[15, 26676, 12422],
    &[16, 7676, 8754],
    &[17, 14905, 20232],
    &[18, 15719, 24646],
    &[19, 31942, 8589],
    &[20, 19978, 27197],
    &[21, 27060, 15071],
    &[22, 6071, 26649],
    &[23, 10393, 11176],
    &[24, 9597, 13370],
    &[25, 7081, 17677],
    &[26, 1433, 19513],
    &[27, 26925, 9014],
    &[28, 19202, 8900],
    &[29, 18152, 30647],
    &[30, 20803, 1737],
    &[31, 11804, 25221],
    &[32, 31683, 17783],
    &[33, 29694, 9345],
    &[34, 12280, 26611],
    &[35, 6526, 26122],
    &[36, 26165, 11241],
    &[37, 7666, 26962],
    &[38, 16290, 8480],
    &[39, 11774, 10120],
    &[40, 30051, 30426],
    &[41, 1335, 15424],
    &[42, 6865, 17742],
    &[43, 31779, 12489],
    &[44, 32120, 21001],
    &[45, 14508, 6996],
    &[46, 979, 25024],
    &[47, 4554, 21896],
    &[48, 7989, 21777],
    &[49, 4972, 20661],
    &[50, 6612, 2730],
    &[51, 12742, 4418],
    &[52, 29194, 595],
    &[53, 19267, 20113],
];

/// Table A.2, rate 3/5: 36 rows of 12, 72 rows of 3.
const NORMAL_3_5: &[&[u16]] = &[
    &[22422, 10282, 11626, 19997, 11161, 2922, 3122, 99, 5625, 17064, 8270, 179],
    &[25087, 16218, 17015, 828, 20041, 25656, 4186, 11629, 22599, 17305, 22515, 6463],
    &[11049, 22853, 25706, 14388, 5500, 19245, 8732, 2177, 13555, 11346, 17265, 3069],
    &[16581, 22225, 12563, 19717, 23577, 11555, 25496, 6853, 25403, 5218, 15925, 21766],
    &[16529, 14487, 7643, 10715, 17442, 11119, 5679, 14155, 24213, 21000, 1116, 15620],
    &[5340, 8636, 16693, 1434, 5635, 6516, 9482, 20189, 1066, 15013, 25361, 14243],
    &[18506, 22236, 20912, 8952, 5421, 15691, 6126, 21595, 500, 6904, 13059, 6802],
    &[8433, 4694, 5524, 14216, 3685, 19721, 25420, 9937, 23813, 9047, 25651, 16826],
    &[21500, 24814, 6344, 17382, 7064, 13929, 4004, 16552, 12818, 8720, 5286, 2206],
    &[22517, 2429, 19065, 2921, 21611, 1873, 7507, 5661, 23006, 23128, 20543, 19777],
    &[1770, 4636, 20900, 14931, 9247, 12340, 11008, 12966, 4471, 2731, 16445, 791],
    &[6635, 14556, 18865, 22421, 22124, 12697, 9803, 25485, 7744, 18254, 11313, 9004],
    &[19982, 23963, 18912, 7206, 12500, 4382, 20067, 6177, 21007, 1195, 23547, 24837],
    &[756, 11158, 14646, 20534, 3647, 17728, 11676, 11843, 12937, 4402, 8261, 22944],
    &[9306, 24009, 10012, 11081, 3746, 24325, 8060, 19826, 842, 8836, 2898, 5019],
    &[7575, 7455, 25244, 4736, 14400, 22981, 5543, 8006, 24203, 13053, 1120, 5128],
    &[3482, 9270, 13059, 15825, 7453, 23747, 3656, 24585, 16542, 17507, 22462, 14670],
    &[15627, 15290, 4198, 22748, 5842, 13395, 23918, 16985, 14929, 3726, 25350, 24157],
    &[24896, 16365, 16423, 13461, 16615, 8107, 24741, 3604, 25904, 8716, 9604, 20365],
    &[3729, 17245, 18448, 9862, 20831, 25326, 20517, 24618, 13282, 5099, 14183, 8804],
    &[16455, 17646, 15376, 18194, 25528, 1777, 6066, 21855, 14372, 12517, 4488, 17490],
    &[1400, 8135, 23375, 20879, 8476, 4084, 12936, 25536, 22309, 16582, 6402, 24360],
    &[25119, 23586, 128, 4761, 10443, 22536, 8607, 9752, 25446, 15053, 1856, 4040],
    &[377, 21160, 13474, 5451, 17170, 5938, 10256, 11972, 24210, 17833, 22047, 16108],
    &[13075, 9648, 24546, 13150, 23867, 7309, 19798, 2988, 16858, 4825, 23950, 15125],
    &[20526, 3553, 11525, 23366, 2452, 17626, 19265, 20172, 18060, 24593, 13255, 1552],
    &[18839, 21132, 20119, 15214, 14705, 7096, 10174, 5663, 18651, 19700, 12524, 14033],
    &[4127, 2971, 17499, 16287, 22368, 21463, 7943, 18880, 5567, 8047, 23363, 6797],
    &[10651, 24471, 14325, 4081, 7258, 4949, 7044, 1078, 797, 22910, 20474, 4318],
    &[21374, 13231, 22985, 5056, 3821, 23718, 14178, 9978, 19030, 23594, 8895, 25358],
    &[6199, 22056, 7749, 13310, 3999, 23697, 16445, 22636, 5225, 22437, 24153, 9442],
    &[7978, 12177, 2893, 20778, 3175, 8645, 11863, 24623, 10311, 25767, 17057, 3691],
    &[20473, 11294, 9914, 22815, 2574, 8439, 3699, 5431, 24840, 21908, 16088, 18244],
    &[8208, 5755, 19059, 8541, 24924, 6454, 11234, 10492, 16406, 10831, 11436, 9649],
    &[16264, 11275, 24953, 2347, 12667, 19190, 7257, 7174, 24819, 2938, 2522, 11749],
    &[3627, 5969, 13862, 1538, 23176, 6353, 2855, 17720, 2472, 7428, 573, 15036],
    &[0, 18539, 18661],
    &[1, 10502, 3002],
    &[2, 9368, 10761],
    &[3, 12299, 7828],
    &[4, 15048, 13362],
    &[5, 18444, 24640],
    &[6, 20775, 19175],
    &[7, 18970, 10971],
    &[8, 5329, 19982],
    &[9, 11296, 18655],
    &[10, 15046, 20659],
    &[11, 7300, 22140],
    &[12, 22029, 14477],
    &[13, 11129, 742],
    &[14, 13254, 13813],
    &[15, 19234, 13273],
    &[16, 6079, 21122],
    &[17, 22782, 5828],
    &[18, 19775, 4247],
    &[19, 1660, 19413],
    &[20, 4403, 3649],
    &[21, 13371, 25851],
    &[22, 22770, 21784],
    &[23, 10757, 14131],
    &[24, 16071, 21617],
    &[25, 6393, 3725],
    &[26, 597, 19968],
    &[27, 5743, 8084],
    &[28, 6770, 9548],
    &[29, 4285, 17542],
    &[30, 13568, 22599],
    &[31, 1786, 4617],
    &[32, 23238, 11648],
    &[33, 19627, 2030],
    &[34, 13601, 13458],
    &[35, 13740, 17328],
    &[36, 25012, 13944],
    &[37, 22513, 6687],
    &[38, 4934, 12587],
    &[39, 21197, 5133],
    &[40, 22705, 6938],
    &[41, 7534, 24633],
    &[42, 24400, 12797],
    &[43, 21911, 25712],
    &[44, 12039, 1140],
    &[45, 24306, 1021],
    &[46, 14012, 20747],
    &[47, 11265, 15219],
    &[48, 4670, 15531],
    &[49, 9417, 14359],
    &[50, 2415, 6504],
    &[51, 24964, 24690],
    &[52, 14443, 8816],
    &[53, 6926, 1291],
    &[54, 6209, 20806],
    &[55, 13915, 4079],
    &[56, 24410, 13196],
    &[57, 13505, 6117],
    &[58, 9869, 8220],
    &[59, 1570, 6044],
    &[60, 25780, 17387],
    &[61, 20671, 24913],
    &[62, 24558, 20591],
    &[63, 12402, 3702],
    &[64, 8314, 1357],
    &[65, 20071, 14616],
    &[66, 17014, 3688],
    &[67, 19837, 946],
    &[68, 15195, 12136],
    &[69, 7758, 22808],
    &[70, 3564, 2925],
    &[71, 3434, 7769],
];

/// Table A.3, rate 2/3: 12 rows of 13, 108 rows of 3.
const NORMAL_2_3: &[&[u16]] = &[
    &[317, 2255, 2324, 2723, 3538, 3576, 6194, 6700, 9101, 10057, 12739, 17407, 21039],
    &[1958, 2007, 3294, 4394, 12762, 14505, 14593, 14692, 16522, 17737, 19245, 21272, 21379],
    &[127, 860, 5001, 5633, 8644, 9282, 12690, 14644, 17553, 19511, 19681, 20954, 21002],
    &[2514, 2822, 5781, 6297, 8063, 9469, 9551, 11407, 11837, 12985, 15710, 20236, 20393],
    &[1565, 3106, 4659, 4926, 6495, 6872, 7343, 8720, 15785, 16434, 16727, 19884, 21325],
    &[706, 3220, 8568, 10896, 12486, 13663, 16398, 16599, 19475, 19781, 20625, 20961, 21335],
    &[4257, 10449, 12406, 14561, 16049, 16522, 17214, 18029, 18033, 18802, 19062, 19526, 20748],
    &[412, 433, 558, 2614, 2978, 4157, 6584, 9320, 11683, 11819, 13024, 14486, 16860],
    &[777, 5906, 7403, 8550, 8717, 8770, 11436, 12846, 13629, 14755, 15688, 16392, 16419],
    &[4093, 5045, 6037, 7248, 8633, 9771, 10260, 10809, 11326, 12072, 17516, 19344, 19938],
    &[2120, 2648, 3155, 3852, 6888, 12258, 14821, 15359, 16378, 16437, 17791, 20614, 21025],
    &[1085, 2434, 5816, 7151, 8050, 9422, 10884, 12728, 15353, 17733, 18140, 18729, 20920],
    &[856, 1690, 12787],
    &[6532, 7357, 9151],
    &[4210, 16615, 18152],
    &[11494, 14036, 17470],
    &[2474, 10291, 10323],
    &[1778, 6973, 10739],
    &[4347, 9570, 18748],
    &[2189, 11942, 20666],
    &[3868, 7526, 17706],
    &[8780, 14796, 18268],
    &[160, 16232, 17399],
    &[1285, 2003, 18922],
    &[4658, 17331, 20361],
    &[2765, 4862, 5875],
    &[4565, 5521, 8759],
    &[3484, 7305, 15829],
    &[5024, 17730, 17879],
    &[7031, 12346, 15024],
    &[179, 6365, 11352],
    &[2490, 3143, 5098],
    &[2643, 3101, 21259],
    &[4315, 4724, 13130],
    &[594, 17365, 18322],
    &[5983, 8597, 9627],
    &[10837, 15102, 20876],
    &[10448, 20418, 21478],
    &[3848, 12029, 15228],
    &[708, 5652, 13146],
    &[5998, 7534, 16117],
    &[2098, 13201, 18317],
    &[9186, 14548, 17776],
    &[5246, 10398, 18597],
    &[3083, 4944, 21021],
    &[13726, 18495, 19921],
    &[6736, 10811, 17545],
    &[10084, 12411, 14432],
    &[1064, 13555, 17033],
    &[679, 9878, 13547],
    &[3422, 9910, 20194],
    &[3640, 3701, 10046],
    &[5862, 10134, 11498],
    &[5923, 9580, 15060],
    &[1073, 3012, 16427],
    &[5527, 20113, 20883],
    &[7058, 12924, 15151],
    &[9764, 12230, 17375],
    &[772, 7711, 12723],
    &[555, 13816, 15376],
    &[10574, 11268, 17932],
    &[15442, 17266, 20482],
    &[390, 3371, 8781],
    &[10512, 12216, 17180],
    &[4309, 14068, 15783],
    &[3971, 11673, 20009],
    &[9259, 14270, 17199],
    &[2947, 5852, 20101],
    &[3965, 9722, 15363],
    &[1429, 5689, 16771],
    &[6101, 6849, 12781],
    &[3676, 9347, 18761],
    &[350, 11659, 18342],
    &[5961, 14803, 16123],
    &[2113, 9163, 13443],
    &[2155, 9808, 12885],
    &[2861, 7988, 11031],
    &[7309, 9220, 20745],
    &[6834, 8742, 11977],
    &[2133, 12908, 14704],
    &[10170, 13809, 18153],
    &[13464, 14787, 14975],
    &[799, 1107, 3789],
    &[3571, 8176, 10165],
    &[5433, 13446, 15481],
    &[3351, 6767, 12840],
    &[8950, 8974, 11650],
    &[1430, 4250, 21332],
    &[6283, 10628, 15050],
    &[8632, 14404, 16916],
    &[6509, 10702, 16278],
    &[15900, 16395, 17995],
    &[8031, 18420, 19733],
    &[3747, 4634, 17087],
    &[4453, 6297, 16262],
    &[2792, 3513, 17031],
    &[14846, 20893, 21563],
    &[17220, 20436, 21337],
    &[275, 4107, 10497],
    &[3536, 7520, 10027],
    &[14089, 14943, 19455],
    &[1965, 3931, 21104],
    &[2439, 11565, 17932],
    &[154, 15279, 21414],
    &[10017, 11269, 16546],
    &[7169, 10161, 16928],
    &[10284, 16791, 20655],
    &[36, 3175, 8475],
    &[2605, 16269, 19290],
    &[8947, 9178, 15420],
    &[5687, 9156, 12408],
    &[8096, 9738, 14711],
    &[4935, 8093, 19266],
    &[2667, 10062, 15972],
    &[6389, 11318, 14417],
    &[8800, 18137, 18434],
    &[5824, 5927, 15314],
    &[6056, 13168, 15179],
    &[3284, 13138, 18919],
    &[13115, 17259, 17332],
];

/// Table A.4, rate 3/4: 15 rows of 12, 120 rows of 3.
const NORMAL_3_4: &[&[u16]] = &[
    &[0, 6385, 7901, 14611, 13389, 11200, 3252, 5243, 2504, 2722, 821, 7374],
    &[1, 11359, 2698, 357, 13824, 12772, 7244, 6752, 15310, 852, 2001, 11417],
    &[2, 7862, 7977, 6321, 13612, 12197, 14449, 15137, 13860, 1708, 6399, 13444],
    &[3, 1560, 11804, 6975, 13292, 3646, 3812, 8772, 7306, 5795, 14327, 7866],
    &[4, 7626, 11407, 14599, 9689, 1628, 2113, 10809, 9283, 1230, 15241, 4870],
    &[5, 1610, 5699, 15876, 9446, 12515, 1400, 6303, 5411, 14181, 13925, 7358],
    &[6, 4059, 8836, 3405, 7853, 7992, 15336, 5970, 10368, 10278, 9675, 4651],
    &[7, 4441, 3963, 9153, 2109, 12683, 7459, 12030, 12221, 629, 15212, 406],
    &[8, 6007, 8411, 5771, 3497, 543, 14202, 875, 9186, 6235, 13908, 3563],
    &[9, 3232, 6625, 4795, 546, 9781, 2071, 7312, 3399, 7250, 4932, 12652],
    &[10, 8820, 10088, 11090, 7069, 6585, 13134, 10158, 7183, 488, 7455, 9238],
    &[11, 1903, 10818, 119, 215, 7558, 11046, 10615, 11545, 14784, 7961, 15619],
    &[12, 3655, 8736, 4917, 15874, 5129, 2134, 15944, 14768, 7150, 2692, 1469],
    &[13, 8316, 3820, 505, 8923, 6757, 806, 7957, 4216, 15589, 13244, 2622],
    &[14, 14463, 4852, 15733, 3041, 11193, 12860, 13673, 8152, 6551, 15108, 8758],
    &[15, 3149, 11981],
    &[16, 13416, 6906],
    &[17, 13098, 13352],
    &[18, 2009, 14460],
    &[19, 7207, 4314],
    &[20, 3312, 3945],
    &[21, 4418, 6248],
    &[22, 2669, 13975],
    &[23, 7571, 9023],
    &[24, 14172, 2967],
    &[25, 7271, 7138],
    &[26, 6135, 13670],
    &[27, 7490, 14559],
    &[28, 8657, 2466],
    &[29, 8599, 12834],
    &[30, 3470, 3152],
    &[31, 13917, 4365],
    &[32, 6024, 13730],
    &[33, 10973, 14182],
    &[34, 2464, 13167],
    &[35, 5281, 15049],
    &[36, 1103, 1849],
    &[37, 2058, 1069],
    &[38, 9654, 6095],
    &[39, 14311, 7667],
    &[40, 15617, 8146],
    &[41, 4588, 11218],
    &[42, 13660, 6243],
    &[43, 8578, 7874],
    &[44, 11741, 2686],
    &[0, 1022, 1264],
    &[1, 12604, 9965],
    &[2, 8217, 2707],
    &[3, 3156, 11793],
    &[4, 354, 1514],
    &[5, 6978, 14058],
    &[6, 7922, 16079],
    &[7, 15087, 12138],
    &[8, 5053, 6470],
    &[9, 12687, 14932],
    &[10, 15458, 1763],
    &[11, 8121, 1721],
    &[12, 12431, 549],
    &[13, 4129, 7091],
    &[14, 1426, 8415],
    &[15, 9783, 7604],
    &[16, 6295, 11329],
    &[17, 1409, 12061],
    &[18, 8065, 9087],
    &[19, 2918, 8438],
    &[20, 1293, 14115],
    &[21, 3922, 13851],
    &[22, 3851, 4000],
    &[23, 5865, 1768],
    &[24, 2655, 14957],
    &[25, 5565, 6332],
    &[26, 4303, 12631],
    &[27, 11653, 12236],
    &[28, 16025, 7632],
    &[29, 4655, 14128],
    &[30, 9584, 13123],
    &[31, 13987, 9597],
    &[32, 15409, 12110],
    &[33, 8754, 15490],
    &[34, 7416, 15325],
    &[35, 2909, 15549],
    &[36, 2995, 8257],
    &[37, 9406, 4791],
    &[38, 11111, 4854],
    &[39, 2812, 8521],
    &[40, 8476, 14717],
    &[41, 7820, 15360],
    &[42, 1179, 7939],
    &[43, 2357, 8678],
    &[44, 7703, 6216],
    &[0, 3477, 7067],
    &[1, 3931, 13845],
    &[2, 7675, 12899],
    &[3, 1754, 8187],
    &[4, 7785, 1400],
    &[5, 9213, 5891],
    &[6, 2494, 7703],
    &[7, 2576, 7902],
    &[8, 4821, 15682],
    &[9, 10426, 11935],
    &[10, 1810, 904],
    &[11, 11332, 9264],
    &[12, 11312, 3570],
    &[13, 14916, 2650],
    &[14, 7679, 7842],
    &[15, 6089, 13084],
    &[16, 3938, 2751],
    &[17, 8509, 4648],
    &[18, 12204, 8917],
    &[19, 5749, 12443],
    &[20, 12613, 4431],
    &[21, 1344, 4014],
    &[22, 8488, 13850],
    &[23, 1730, 14896],
    &[24, 14942, 7126],
    &[25, 14983, 8863],
    &[26, 6578, 8564],
    &[27, 4947, 396],
    &[28, 297, 12805],
    &[29, 13878, 6692],
    &[30, 11857, 11186],
    &[31, 14395, 11493],
    &[32, 16145, 12251],
    &[33, 13462, 7428],
    &[34, 14526, 13119],
    &[35, 2535, 11243],
    &[36, 6465, 12690],
    &[37, 6872, 9334],
    &[38, 15371, 14023],
    &[39, 8101, 10187],
    &[40, 11963, 4848],
    &[41, 15125, 6119],
    &[42, 8051, 14465],
    &[43, 11139, 5167],
    &[44, 2883, 14521],
];

/// Table A.5, rate 4/5: 18 rows of 11, 126 rows of 3.
const NORMAL_4_5: &[&[u16]] = &[
    &[0, 149, 11212, 5575, 6360, 12559, 8108, 8505, 408, 10026, 12828],
    &[1, 5237, 490, 10677, 4998, 3869, 3734, 3092, 3509, 7703, 10305],
    &[2, 8742, 5553, 2820, 7085, 12116, 10485, 564, 7795, 2972, 2157],
    &[3, 2699, 4304, 8350, 712, 2841, 3250, 4731, 10105, 517, 7516],
    &[4, 12067, 1351, 11992, 12191, 11267, 5161, 537, 6166, 4246, 2363],
    &[5, 6828, 7107, 2127, 3724, 5743, 11040, 10756, 4073, 1011, 3422],
    &[6, 11259, 1216, 9526, 1466, 10816, 940, 3744, 2815, 11506, 11573],
    &[7, 4549, 11507, 1118, 1274, 11751, 5207, 7854, 12803, 4047, 6484],
    &[8, 8430, 4115, 9440, 413, 4455, 2262, 7915, 12402, 8579, 7052],
    &[9, 3885, 9126, 5665, 4505, 2343, 253, 4707, 3742, 4166, 1556],
    &[10, 1704, 8936, 6775, 8639, 8179, 7954, 8234, 7850, 8883, 8713],
    &[11, 11716, 4344, 9087, 11264, 2274, 8832, 9147, 11930, 6054, 5455],
    &[12, 7323, 3970, 10329, 2170, 8262, 3854, 2087, 12899, 9497, 11700],
    &[13, 4418, 1467, 2490, 5841, 817, 11453, 533, 11217, 11962, 5251],
    &[14, 1541, 4525, 7976, 3457, 9536, 7725, 3788, 2982, 6307, 5997],
    &[15, 11484, 2739, 4023, 12107, 6516, 551, 2572, 6628, 8150, 9852],
    &[16, 6070, 1761, 4627, 6534, 7913, 3730, 11866, 1813, 12306, 8249],
    &[17, 12441, 5489, 8748, 7837, 7660, 2102, 11341, 2936, 6712, 11977],
    &[18, 10155, 4210],
    &[19, 1010, 10483],
    &[20, 8900, 10250],
    &[21, 10243, 12278],
    &[22, 7070, 4397],
    &[23, 12271, 3887],
    &[24, 11980, 6836],
    &[25, 9514, 4356],
    &[26, 7137, 10281],
    &[27, 11881, 2526],
    &[28, 1969, 11477],
    &[29, 3044, 10921],
    &[30, 2236, 8724],
    &[31, 9104, 6340],
    &[32, 7342, 8582],
    &[33, 11675, 10405],
    &[34, 6467, 12775],
    &[35, 3186, 12198],
    &[0, 9621, 11445],
    &[1, 7486, 5611],
    &[2, 4319, 4879],
    &[3, 2196, 344],
    &[4, 7527, 6650],
    &[5, 10693, 2440],
    &[6, 6755, 2706],
    &[7, 5144, 5998],
    &[8, 11043, 8033],
    &[9, 4846, 4435],
    &[10, 4157, 9228],
    &[11, 12270, 6562],
    &[12, 11954, 7592],
    &[13, 7420, 2592],
    &[14, 8810, 9636],
    &[15, 689, 5430],
    &[16, 920, 1304],
    &[17, 1253, 11934],
    &[18, 9559, 6016],
    &[19, 312, 7589],
    &[20, 4439, 4197],
    &[21, 4002, 9555],
    &[22, 12232, 7779],
    &[23, 1494, 8782],
    &[24, 10749, 3969],
    &[25, 4368, 3479],
    &[26, 6316, 5342],
    &[27, 2455, 3493],
    &[28, 12157, 7405],
    &[29, 6598, 11495],
    &[30, 11805, 4455],
    &[31, 9625, 2090],
    &[32, 4731, 2321],
    &[33, 3578, 2608],
    &[34, 8504, 1849],
    &[35, 4027, 1151],
    &[0, 5647, 4935],
    &[1, 4219, 1870],
    &[2, 10968, 8054],
    &[3, 6970, 5447],
    &[4, 3217, 5638],
    &[5, 8972, 669],
    &[6, 5618, 12472],
    &[7, 1457, 1280],
    &[8, 8868, 3883],
    &[9, 8866, 1224],
    &[10, 8371, 5972],
    &[11, 266, 4405],
    &[12, 3706, 3244],
    &[13, 6039, 5844],
    &[14, 7200, 3283],
    &[15, 1502, 11282],
    &[16, 12318, 2202],
    &[17, 4523, 965],
    &[18, 9587, 7011],
    &[19, 2552, 2051],
    &[20, 12045, 10306],
    &[21, 11070, 5104],
    &[22, 6627, 6906],
    &[23, 9889, 2121],
    &[24, 829, 9701],
    &[25, 2201, 1819],
    &[26, 6689, 12925],
    &[27, 2139, 8757],
    &[28, 12004, 5948],
    &[29, 8704, 3191],
    &[30, 8171, 10933],
    &[31, 6297, 7116],
    &[32, 616, 7146],
    &[33, 5142, 9761],
    &[34, 10377, 8138],
    &[35, 7616, 5811],
    &[0, 7285, 9863],
    &[1, 7764, 10867],
    &[2, 12343, 9019],
    &[3, 4414, 8331],
    &[4, 3464, 642],
    &[5, 6960, 2039],
    &[6, 786, 3021],
    &[7, 710, 2086],
    &[8, 7423, 5601],
    &[9, 8120, 4885],
    &[10, 12385, 11990],
    &[11, 9739, 10034],
    &[12, 424, 10162],
    &[13, 1347, 7597],
    &[14, 1450, 112],
    &[15, 7965, 8478],
    &[16, 8945, 7397],
    &[17, 6590, 8316],
    &[18, 6838, 9011],
    &[19, 6174, 9410],
    &[20, 255, 113],
    &[21, 6197, 5835],
    &[22, 12902, 3844],
    &[23, 4377, 3505],
    &[24, 5478, 8672],
    &[25, 4453, 2132],
    &[26, 9724, 1380],
    &[27, 12131, 11526],
    &[28, 12323, 9511],
    &[29, 8231, 1752],
    &[30, 497, 9022],
    &[31, 9288, 3080],
    &[32, 2481, 7515],
    &[33, 2696, 268],
    &[34, 4023, 12341],
    &[35, 7108, 5553],
];

/// Table A.6, rate 5/6: 15 rows of 13, 135 rows of 3.
const NORMAL_5_6: &[&[u16]] = &[
    &[0, 4362, 416, 8909, 4156, 3216, 3112, 2560, 2912, 6405, 8593, 4969, 6723],
    &[1, 2479, 1786, 8978, 3011, 4339, 9313, 6397, 2957, 7288, 5484, 6031, 10217],
    &[2, 10175, 9009, 9889, 3091, 4985, 7267, 4092, 8874, 5671, 2777, 2189, 8716],
    &[3, 9052, 4795, 3924, 3370, 10058, 1128, 9996, 10165, 9360, 4297, 434, 5138],
    &[4, 2379, 7834, 4835, 2327, 9843, 804, 329, 8353, 7167, 3070, 1528, 7311],
    &[5, 3435, 7871, 348, 3693, 1876, 6585, 10340, 7144, 5870, 2084, 4052, 2780],
    &[6, 3917, 3111, 3476, 1304, 10331, 5939, 5199, 1611, 1991, 699, 8316, 9960],
    &[7, 6883, 3237, 1717, 10752, 7891, 9764, 4745, 3888, 10009, 4176, 4614, 1567],
    &[8, 10587, 2195, 1689, 2968, 5420, 2580, 2883, 6496, 111, 6023, 1024, 4449],
    &[9, 3786, 8593, 2074, 3321, 5057, 1450, 3840, 5444, 6572, 3094, 9892, 1512],
    &[10, 8548, 1848, 10372, 4585, 7313, 6536, 6379, 1766, 9462, 2456, 5606, 9975],
    &[11, 8204, 10593, 7935, 3636, 3882, 394, 5968, 8561, 2395, 7289, 9267, 9978],
    &[12, 7795, 74, 1633, 9542, 6867, 7352, 6417, 7568, 10623, 725, 2531, 9115],
    &[13, 7151, 2482, 4260, 5003, 10105, 7419, 9203, 6691, 8798, 2092, 8263, 3755],
    &[14, 3600, 570, 4527, 200, 9718, 6771, 1995, 8902, 5446, 768, 1103, 6520],
    &[15, 6304, 7621],
    &[16, 6498, 9209],
    &[17, 7293, 6786],
    &[18, 5950, 1708],
    &[19, 8521, 1793],
    &[20, 6174, 7854],
    &[21, 9773, 1190],
    &[22, 9517, 10268],
    &[23, 2181, 9349],
    &[24, 1949, 5560],
    &[25, 1556, 555],
    &[26, 8600, 3827],
    &[27, 5072, 1057],
    &[28, 7928, 3542],
    &[29, 3226, 3762],
    &[0, 7045, 2420],
    &[1, 9645, 2641],
    &[2, 2774, 2452],
    &[3, 5331, 2031],
    &[4, 9400, 7503],
    &[5, 1850, 2338],
    &[6, 10456, 9774],
    &[7, 1692, 9276],
    &[8, 10037, 4038],
    &[9, 3964, 338],
    &[10, 2640, 5087],
    &[11, 858, 3473],
    &[12, 5582, 5683],
    &[13, 9523, 916],
    &[14, 4107, 1559],
    &[15, 4506, 3491],
    &[16, 8191, 4182],
    &[17, 10192, 6157],
    &[18, 5668, 3305],
    &[19, 3449, 1540],
    &[20, 4766, 2697],
    &[21, 4069, 6675],
    &[22, 1117, 1016],
    &[23, 5619, 3085],
    &[24, 8483, 8400],
    &[25, 8255, 394],
    &[26, 6338, 5042],
    &[27, 6174, 5119],
    &[28, 7203, 1989],
    &[29, 1781, 5174],
    &[0, 1464, 3559],
    &[1, 3376, 4214],
    &[2, 7238, 67],
    &[3, 10595, 8831],
    &[4, 1221, 6513],
    &[5, 5300, 4652],
    &[6, 1429, 9749],
    &[7, 7878, 5131],
    &[8, 4435, 10284],
    &[9, 6331, 5507],
    &[10, 6662, 4941],
    &[11, 9614, 10238],
    &[12, 8400, 8025],
    &[13, 9156, 5630],
    &[14, 7067, 8878],
    &[15, 9027, 3415],
    &[16, 1690, 3866],
    &[17, 2854, 8469],
    &[18, 6206, 630],
    &[19, 363, 5453],
    &[20, 4125, 7008],
    &[21, 1612, 6702],
    &[22, 9069, 9226],
    &[23, 5767, 4060],
    &[24, 3743, 9237],
    &[25, 7018, 5572],
    &[26, 8892, 4536],
    &[27, 853, 6064],
    &[28, 8069, 5893],
    &[29, 2051, 2885],
    &[0, 10691, 3153],
    &[1, 3602, 4055],
    &[2, 328, 1717],
    &[3, 2219, 9299],
    &[4, 1939, 7898],
    &[5, 617, 206],
    &[6, 8544, 1374],
    &[7, 10676, 3240],
    &[8, 6672, 9489],
    &[9, 3170, 7457],
    &[10, 7868, 5731],
    &[11, 6121, 10732],
    &[12, 4843, 9132],
    &[13, 580, 9591],
    &[14, 6267, 9290],
    &[15, 3009, 2268],
    &[16, 195, 2419],
    &[17, 8016, 1557],
    &[18, 1516, 9195],
    &[19, 8062, 9064],
    &[20, 2095, 8968],
    &[21, 753, 7326],
    &[22, 6291, 3833],
    &[23, 2614, 7844],
    &[24, 2303, 646],
    &[25, 2075, 611],
    &[26, 4687, 362],
    &[27, 8684, 9940],
    &[28, 4830, 2065],
    &[29, 7038, 1363],
    &[0, 1769, 7837],
    &[1, 3801, 1689],
    &[2, 10070, 2359],
    &[3, 3667, 9918],
    &[4, 1914, 6920],
    &[5, 4244, 5669],
    &[6, 10245, 7821],
    &[7, 7648, 3944],
    &[8, 3310, 5488],
    &[9, 6346, 9666],
    &[10, 7088, 6122],
    &[11, 1291, 7827],
    &[12, 10592, 8945],
    &[13, 3609, 7120],
    &[14, 9168, 9112],
    &[15, 6203, 8052],
    &[16, 3330, 2895],
    &[17, 4264, 10563],
    &[18, 10556, 6496],
    &[19, 8807, 7645],
    &[20, 1999, 4530],
    &[21, 9202, 6818],
    &[22, 3403, 1734],
    &[23, 2106, 9023],
    &[24, 6881, 3883],
    &[25, 3895, 2171],
    &[26, 4062, 6424],
    &[27, 3755, 9536],
    &[28, 4683, 2131],
    &[29, 7347, 8027],
];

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
    fn bch_generators_have_their_degree_and_codewords_divide() {
        for (polys, t, deg) in [(&BCH_SHORT, 12, 168), (&BCH_NORMAL, 12, 192), (&BCH_NORMAL, 10, 160)] {
            let g = bch_generator(polys, t);
            assert_eq!(g.len(), deg + 1);
            assert_eq!((g[0], g[deg]), (1, 1));
            // msg · x^deg + parity is a multiple of g: dividing the whole codeword leaves nothing
            let msg: Vec<u8> = (0..500).map(|i| ((i * 7 + i / 3) % 5 == 1) as u8).collect();
            let mut cw = msg.clone();
            cw.extend(bch_parity_with(&g, &msg));
            assert_eq!(cw.len(), 500 + deg);
            assert!(bch_parity_with(&g, &cw).iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn normal_codes_decode_through_noise() {
        for (code, sigma) in [(&NORMAL[0], 0.8), (&NORMAL[3], 0.6), (&NORMAL[5], 0.5)] {
            let mut st = 99u64;
            let info: Vec<u8> = (0..code.k)
                .map(|_| {
                    st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (st >> 33) as u8 & 1
                })
                .collect();
            let cw = code.encode(&info);
            let dec = code.decoder();
            let clean: Vec<f32> = cw.iter().map(|&b| if b == 0 { 10.0 } else { -10.0 }).collect();
            assert!(dec.satisfied(&clean));
            let mut llr = noisy(&cw, sigma, 5);
            let mut fast = llr.clone();
            assert!(dec.decode(&mut llr, 50));
            assert!(llr.iter().zip(&cw).all(|(&l, &b)| (l < 0.0) == (b == 1)));
            // min-sum alone, a little above the threshold
            assert!(dec.min_sum(&mut noisy(&cw, sigma * 0.9, 6), &mut vec![0.0; dec.vars.len()], 50).is_ok());
            // far below the threshold it gives up quickly
            assert!(!dec.decode_fast(&mut noisy(&cw, sigma * 2.0, 7), 50));
            assert!(dec.decode_fast(&mut fast, 50));
            assert!(fast.iter().zip(&cw).all(|(&l, &b)| (l < 0.0) == (b == 1)));
        }
    }

    #[test]
    fn lanes_decode_side_by_side_and_leave_what_they_cannot() {
        let code = &NORMAL[1];
        let dec = code.decoder();
        let words: Vec<Vec<u8>> = (0..5u64)
            .map(|w| {
                let mut st = w * 7 + 3;
                let info: Vec<u8> = (0..code.k)
                    .map(|_| {
                        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        (st >> 33) as u8 & 1
                    })
                    .collect();
                code.encode(&info)
            })
            .collect();
        // four a little above the threshold, the third far below it
        let sent: Vec<Vec<f32>> =
            words.iter().enumerate().map(|(w, cw)| noisy(cw, if w == 2 { 1.4 } else { 0.68 }, 20 + w as u64)).collect();
        let mut got = sent.clone();
        let mut lanes: Vec<&mut [f32]> = got.iter_mut().map(Vec::as_mut_slice).collect();
        let ok = dec.decode_lanes(&mut lanes, 50);
        assert_eq!(ok, [true, true, false, true, true]);
        for w in [0, 1, 3, 4] {
            assert!(got[w].iter().zip(&words[w]).all(|(&l, &b)| (l < 0.0) == (b == 1)), "{w}");
        }
        assert_eq!(got[2], sent[2]);
        // a full set of lanes
        let mut many: Vec<Vec<f32>> = (0..LANES).map(|w| noisy(&words[w % 5], 0.6, 40 + w as u64)).collect();
        let mut lanes: Vec<&mut [f32]> = many.iter_mut().map(Vec::as_mut_slice).collect();
        assert!(dec.decode_lanes(&mut lanes, 50).iter().all(|&ok| ok));
        assert!(many.iter().enumerate().all(|(w, l)| l.iter().zip(&words[w % 5]).all(|(&l, &b)| (l < 0.0) == (b == 1))));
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
