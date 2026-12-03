//! LTE channel coding for one code block (TS 36.212): the turbo code (§5.1.3.2) with its QPP interleaver,
//! a max-log-MAP decoder, turbo rate matching (§5.1.4.1), the tail-biting convolutional code of the PBCH and
//! PDCCH (§5.1.3.1) with its rate matching (§5.1.4.2), and the CRCs (§5.1.1). System information blocks are
//! short, so code block segmentation (blocks over 6144 bits) is not needed.
//!
//! Soft values are LLRs with a positive value meaning bit 0, the sign the QPSK demapper gives directly.

/// Code block sizes K (Table 5.1.3-3), with the QPP coefficients f1 and f2 for each.
const K_LIST: [u16; 188] = [
    40, 48, 56, 64, 72, 80, 88, 96, 104, 112, 120, 128, 136, 144, 152, 160, 168, 176, 184, 192, 200, 208, 216, 224,
    232, 240, 248, 256, 264, 272, 280, 288, 296, 304, 312, 320, 328, 336, 344, 352, 360, 368, 376, 384, 392, 400, 408,
    416, 424, 432, 440, 448, 456, 464, 472, 480, 488, 496, 504, 512, 528, 544, 560, 576, 592, 608, 624, 640, 656, 672,
    688, 704, 720, 736, 752, 768, 784, 800, 816, 832, 848, 864, 880, 896, 912, 928, 944, 960, 976, 992, 1008, 1024,
    1056, 1088, 1120, 1152, 1184, 1216, 1248, 1280, 1312, 1344, 1376, 1408, 1440, 1472, 1504, 1536, 1568, 1600, 1632,
    1664, 1696, 1728, 1760, 1792, 1824, 1856, 1888, 1920, 1952, 1984, 2016, 2048, 2112, 2176, 2240, 2304, 2368, 2432,
    2496, 2560, 2624, 2688, 2752, 2816, 2880, 2944, 3008, 3072, 3136, 3200, 3264, 3328, 3392, 3456, 3520, 3584, 3648,
    3712, 3776, 3840, 3904, 3968, 4032, 4096, 4160, 4224, 4288, 4352, 4416, 4480, 4544, 4608, 4672, 4736, 4800, 4864,
    4928, 4992, 5056, 5120, 5184, 5248, 5312, 5376, 5440, 5504, 5568, 5632, 5696, 5760, 5824, 5888, 5952, 6016, 6080,
    6144,
];
const F1: [u16; 188] = [
    3, 7, 19, 7, 7, 11, 5, 11, 7, 41, 103, 15, 9, 17, 9, 21, 101, 21, 57, 23, 13, 27, 11, 27, 85, 29, 33, 15, 17, 33,
    103, 19, 19, 37, 19, 21, 21, 115, 193, 21, 133, 81, 45, 23, 243, 151, 155, 25, 51, 47, 91, 29, 29, 247, 29, 89, 91,
    157, 55, 31, 17, 35, 227, 65, 19, 37, 41, 39, 185, 43, 21, 155, 79, 139, 23, 217, 25, 17, 127, 25, 239, 17, 137,
    215, 29, 15, 147, 29, 59, 65, 55, 31, 17, 171, 67, 35, 19, 39, 19, 199, 21, 211, 21, 43, 149, 45, 49, 71, 13, 17,
    25, 183, 55, 127, 27, 29, 29, 57, 45, 31, 59, 185, 113, 31, 17, 171, 209, 253, 367, 265, 181, 39, 27, 127, 143,
    43, 29, 45, 157, 47, 13, 111, 443, 51, 51, 451, 257, 57, 313, 271, 179, 331, 363, 375, 127, 31, 33, 43, 33, 477,
    35, 233, 357, 337, 37, 71, 71, 37, 39, 127, 39, 39, 31, 113, 41, 251, 43, 21, 43, 45, 45, 161, 89, 323, 47, 23,
    47, 263,
];
const F2: [u16; 188] = [
    10, 12, 42, 16, 18, 20, 22, 24, 26, 84, 90, 32, 34, 108, 38, 120, 84, 44, 46, 48, 50, 52, 36, 56, 58, 60, 62, 32,
    198, 68, 210, 36, 74, 76, 78, 120, 82, 84, 86, 44, 90, 46, 94, 48, 98, 40, 102, 52, 106, 72, 110, 168, 114, 58,
    118, 180, 122, 62, 84, 64, 66, 68, 420, 96, 74, 76, 234, 80, 82, 252, 86, 44, 120, 92, 94, 48, 98, 80, 102, 52,
    106, 48, 110, 112, 114, 58, 118, 60, 122, 124, 84, 64, 66, 204, 140, 72, 74, 76, 78, 240, 82, 252, 86, 88, 60, 92,
    846, 48, 28, 80, 102, 104, 954, 96, 110, 112, 114, 116, 354, 120, 610, 124, 420, 64, 66, 136, 420, 216, 444, 456,
    468, 80, 164, 504, 172, 88, 300, 92, 188, 96, 28, 240, 204, 104, 212, 192, 220, 336, 228, 232, 236, 120, 244, 248,
    168, 64, 130, 264, 134, 408, 138, 280, 142, 480, 146, 444, 120, 152, 462, 234, 158, 80, 96, 902, 166, 336, 170,
    86, 174, 176, 178, 120, 182, 184, 186, 94, 190, 480,
];

/// Column permutations of the sub-block interleavers: turbo (Table 5.1.4-1) and convolutional (Table 5.1.4-2).
const PERM_TURBO: [usize; 32] = [0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22, 14, 30, 1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31];
const PERM_CONV: [usize; 32] = [1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31, 0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22, 14, 30];

/// CRC over bits (MSB first, register starting at zero) with the generator's low `len` bits in `poly`.
pub fn crc(bits: &[u8], poly: u32, len: u32) -> u32 {
    let top = 1u32 << (len - 1);
    let mask = if len == 32 { u32::MAX } else { (1u32 << len) - 1 };
    let mut r = 0u32;
    for &b in bits {
        let fb = ((r & top) != 0) as u32 ^ (b as u32 & 1);
        r = (r << 1) & mask;
        if fb != 0 {
            r ^= poly;
        }
    }
    r
}

/// gCRC24A, for transport blocks.
pub fn crc24a(bits: &[u8]) -> u32 {
    crc(bits, 0x86_4CFB, 24)
}

/// gCRC16, for the BCH and DCIs.
pub fn crc16(bits: &[u8]) -> u32 {
    crc(bits, 0x1021, 16)
}

/// `n` bits of `v`, MSB first.
pub fn bits_of(v: u32, n: usize) -> Vec<u8> {
    (0..n).rev().map(|i| ((v >> i) & 1) as u8).collect()
}

/// Bits (MSB first) to a number.
pub fn value_of(bits: &[u8]) -> u32 {
    bits.iter().fold(0, |a, &b| (a << 1) | b as u32)
}

/// Smallest code block size that holds `b` bits.
pub fn block_size(b: usize) -> Option<usize> {
    K_LIST.iter().map(|&k| k as usize).find(|&k| k >= b)
}

/// QPP interleaver Π(i) = (f1·i + f2·i²) mod K for a size from the table.
pub fn qpp(k: usize) -> Vec<usize> {
    let j = K_LIST.iter().position(|&x| x as usize == k).expect("a code block size");
    let (f1, f2) = (F1[j] as u64, F2[j] as u64);
    let k64 = k as u64;
    (0..k64).map(|i| ((f1 * i + f2 * i % k64 * i) % k64) as usize).collect()
}

/// One step of a constituent encoder (g0 = 1 + D² + D³ feedback, g1 = 1 + D + D³ output); state bits s1 s2 s3
/// as 4·s1 + 2·s2 + s3. Returns (parity, next state).
fn rsc_step(s: usize, u: u8) -> (u8, usize) {
    let (s1, s2, s3) = ((s >> 2) & 1, (s >> 1) & 1, s & 1);
    let a = u as usize ^ s2 ^ s3;
    let z = a ^ s1 ^ s3;
    (z as u8, (a << 2) | (s1 << 1) | s2)
}

/// The input that drives the feedback to zero (trellis termination).
fn tail_input(s: usize) -> u8 {
    (((s >> 1) & 1) ^ (s & 1)) as u8
}

/// Turbo encoder: K bits in (filler bits as zeros), the three output streams d0, d1, d2 of K + 4 bits out.
pub fn turbo_encode(c: &[u8]) -> [Vec<u8>; 3] {
    let k = c.len();
    let pi = qpp(k);
    let (mut d0, mut d1, mut d2) = (c.to_vec(), Vec::with_capacity(k + 4), Vec::with_capacity(k + 4));
    let (mut s, mut s2) = (0, 0);
    for i in 0..k {
        let (z, n) = rsc_step(s, c[i]);
        d1.push(z);
        s = n;
        let (z2, n2) = rsc_step(s2, c[pi[i]]);
        d2.push(z2);
        s2 = n2;
    }
    let tail = |mut st: usize| {
        let mut out = Vec::new();
        for _ in 0..3 {
            let x = tail_input(st);
            let (z, n) = rsc_step(st, x);
            out.push((x, z));
            st = n;
        }
        out
    };
    let t1 = tail(s);
    let t2 = tail(s2);
    d0.extend([t1[0].0, t1[1].1, t2[0].0, t2[1].1]);
    d1.extend([t1[0].1, t1[2].0, t2[0].1, t2[2].0]);
    d2.extend([t1[1].0, t1[2].1, t2[1].0, t2[2].1]);
    [d0, d1, d2]
}

/// Max-log-MAP for one constituent code over K steps plus 3 tail steps, from and to state 0. `sys` already holds
/// the a-priori information; returns the a-posteriori LLR of each of the K inputs.
fn map_decode(sys: &[f32], par: &[f32], tail: &[(f32, f32); 3]) -> Vec<f32> {
    const NEG: f32 = -1e30;
    let k = sys.len();
    let steps = k + 3;
    let mut alpha = vec![[NEG; 8]; steps + 1];
    alpha[0][0] = 0.0;
    let branch = |t: usize, s: usize, u: u8| -> (f32, usize) {
        let (z, n) = rsc_step(s, u);
        let (ls, lp) = if t < k { (sys[t], par[t]) } else { tail[t - k] };
        let su = if u == 0 { 0.5 } else { -0.5 };
        let sp = if z == 0 { 0.5 } else { -0.5 };
        (su * ls + sp * lp, n)
    };
    for t in 0..steps {
        let mut next = [NEG; 8];
        for s in 0..8 {
            let a = alpha[t][s];
            if a <= NEG {
                continue;
            }
            let inputs: &[u8] = if t < k { &[0, 1] } else { if tail_input(s) == 0 { &[0] } else { &[1] } };
            for &u in inputs {
                let (g, n) = branch(t, s, u);
                next[n] = next[n].max(a + g);
            }
        }
        // keep the metrics bounded
        let m = next.iter().cloned().fold(NEG, f32::max);
        for v in &mut next {
            if *v > NEG {
                *v -= m;
            }
        }
        alpha[t + 1] = next;
    }
    let mut beta = [NEG; 8];
    beta[0] = 0.0;
    for t in (k..steps).rev() {
        let mut prev = [NEG; 8];
        for s in 0..8 {
            let u = tail_input(s);
            let (g, n) = branch(t, s, u);
            if beta[n] > NEG {
                prev[s] = prev[s].max(beta[n] + g);
            }
        }
        beta = prev;
    }
    let mut out = vec![0f32; k];
    for t in (0..k).rev() {
        let mut prev = [NEG; 8];
        let (mut best0, mut best1) = (NEG, NEG);
        for s in 0..8 {
            for u in 0..2u8 {
                let (g, n) = branch(t, s, u);
                if beta[n] <= NEG {
                    continue;
                }
                prev[s] = prev[s].max(beta[n] + g);
                let total = alpha[t][s] + g + beta[n];
                if u == 0 {
                    best0 = best0.max(total);
                } else {
                    best1 = best1.max(total);
                }
            }
        }
        out[t] = best0 - best1;
        let m = prev.iter().cloned().fold(NEG, f32::max);
        for v in &mut prev {
            if *v > NEG {
                *v -= m;
            }
        }
        beta = prev;
    }
    out
}

/// Turbo decoding of d0, d1, d2 soft values (K + 4 each). `done` sees the hard decisions after every half
/// iteration and stops the decoder when it accepts them (a CRC check); returns the decisions and whether `done`
/// accepted them.
pub fn turbo_decode(d: &[Vec<f32>; 3], iterations: usize, done: impl Fn(&[u8]) -> bool) -> (Vec<u8>, bool) {
    const SCALE: f32 = 0.7;
    let k = d[0].len() - 4;
    let pi = qpp(k);
    let sys = &d[0][..k];
    let tail1 = [(d[0][k], d[1][k]), (d[2][k], d[0][k + 1]), (d[1][k + 1], d[2][k + 1])];
    let tail2 = [(d[0][k + 2], d[1][k + 2]), (d[2][k + 2], d[0][k + 3]), (d[1][k + 3], d[2][k + 3])];
    let mut ext2 = vec![0f32; k];
    let mut bits = vec![0u8; k];
    for _ in 0..iterations {
        let in1: Vec<f32> = (0..k).map(|i| sys[i] + ext2[i]).collect();
        let post1 = map_decode(&in1, &d[1][..k], &tail1);
        let ext1: Vec<f32> = (0..k).map(|i| SCALE * (post1[i] - in1[i])).collect();
        let in2: Vec<f32> = (0..k).map(|i| sys[pi[i]] + ext1[pi[i]]).collect();
        let post2 = map_decode(&in2, &d[2][..k], &tail2);
        for i in 0..k {
            ext2[pi[i]] = SCALE * (post2[i] - in2[i]);
            bits[pi[i]] = (post2[i] < 0.0) as u8;
        }
        if done(&bits) {
            return (bits, true);
        }
    }
    (bits, false)
}

/// Where each bit of the circular buffer comes from: (stream, index), or None for a dummy or filler bit.
fn turbo_buffer(k: usize, filler: usize) -> Vec<Option<(usize, usize)>> {
    let d = k + 4;
    let r = d.div_ceil(32);
    let kp = 32 * r;
    let nd = kp - d;
    let entry = |s: usize, y: usize| -> Option<(usize, usize)> {
        let i = y.checked_sub(nd)?;
        if s < 2 && i < filler {
            return None;
        }
        Some((s, i))
    };
    let v = |s: usize, j: usize| -> Option<(usize, usize)> {
        let y = if s < 2 {
            PERM_TURBO[j / r] + 32 * (j % r)
        } else {
            (PERM_TURBO[j / r] + 32 * (j % r) + 1) % kp
        };
        entry(s, y)
    };
    let mut w = Vec::with_capacity(3 * kp);
    for j in 0..kp {
        w.push(v(0, j));
    }
    for j in 0..kp {
        w.push(v(1, j));
        w.push(v(2, j));
    }
    w
}

/// The `e` bits sent for redundancy version `rv`, as indices into the turbo streams.
pub fn turbo_positions(k: usize, filler: usize, e: usize, rv: usize) -> Vec<(usize, usize)> {
    let w = turbo_buffer(k, filler);
    let ncb = w.len();
    let r = ncb / 96;
    let k0 = r * (2 * ncb.div_ceil(8 * r) * rv + 2);
    let mut out = Vec::with_capacity(e);
    let mut j = 0;
    while out.len() < e {
        if let Some(p) = w[(k0 + j) % ncb] {
            out.push(p);
        }
        j += 1;
    }
    out
}

/// Turbo rate matching (encoder side, for the synthetic cells).
pub fn turbo_rate_match(d: &[Vec<u8>; 3], filler: usize, e: usize, rv: usize) -> Vec<u8> {
    turbo_positions(d[0].len() - 4, filler, e, rv).iter().map(|&(s, i)| d[s][i]).collect()
}

/// Tail-biting convolutional encoder, K = 7, generators 133, 171, 165 (octal): three streams of len(c) bits.
pub fn conv_encode(c: &[u8]) -> [Vec<u8>; 3] {
    const G: [u32; 3] = [0o133, 0o171, 0o165];
    let n = c.len();
    // register: bit 6 is the current input, bits 5…0 the previous six; tail-biting starts with the last six
    // inputs in bits 6…1, which the first shift moves to 5…0
    let mut reg: u32 = 0;
    for i in 0..6 {
        reg |= (c[n - 1 - i] as u32) << (6 - i);
    }
    let mut out = [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)];
    for &b in c {
        reg = (reg >> 1) | ((b as u32) << 6);
        for (o, g) in out.iter_mut().zip(G) {
            o.push(((reg & g).count_ones() & 1) as u8);
        }
    }
    out
}

/// Tail-biting Viterbi for `conv_encode`: three soft streams of n values; decodes three wrapped copies and keeps
/// the middle one.
pub fn conv_decode(d: &[Vec<f32>; 3]) -> Vec<u8> {
    const G: [u32; 3] = [0o133, 0o171, 0o165];
    let n = d[0].len();
    let total = 3 * n;
    // state = the six previous inputs (bit 5 the newest)
    let mut metric = [0f32; 64];
    let mut from = vec![[0u8; 64]; total];
    let mut sym = [[0f32; 2]; 64];
    for t in 0..total {
        let i = t % n;
        let l = [d[0][i], d[1][i], d[2][i]];
        let mut next = [f32::NEG_INFINITY; 64];
        for s in 0..64u32 {
            for u in 0..2u32 {
                let reg = (u << 6) | s;
                let mut g = 0f32;
                for (j, poly) in G.iter().enumerate() {
                    let bit = (reg & poly).count_ones() & 1;
                    g += if bit == 0 { l[j] } else { -l[j] };
                }
                sym[s as usize][u as usize] = g;
                let ns = (reg >> 1) as usize;
                let m = metric[s as usize] + g;
                if m > next[ns] {
                    next[ns] = m;
                    from[t][ns] = s as u8;
                }
            }
        }
        let top = next.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        for v in &mut next {
            *v -= top;
        }
        metric = next;
    }
    let mut s = (0..64).max_by(|&a, &b| metric[a].total_cmp(&metric[b])).unwrap();
    let mut bits = vec![0u8; total];
    for t in (0..total).rev() {
        bits[t] = ((s >> 5) & 1) as u8;
        s = from[t][s] as usize;
    }
    bits[n..2 * n].to_vec()
}

/// Rate matching of the convolutional code: the `e` bits sent, as indices into the three streams of `k` bits.
pub fn conv_positions(k: usize, e: usize) -> Vec<(usize, usize)> {
    let r = k.div_ceil(32);
    let kp = 32 * r;
    let nd = kp - k;
    let mut w = Vec::with_capacity(3 * kp);
    for s in 0..3 {
        for j in 0..kp {
            let y = PERM_CONV[j / r] + 32 * (j % r);
            w.push(y.checked_sub(nd).map(|i| (s, i)));
        }
    }
    let real: Vec<(usize, usize)> = w.into_iter().flatten().collect();
    (0..e).map(|i| real[i % real.len()]).collect()
}

/// Soft de-rate-matching: sums the received values onto the stream positions they were sent from.
pub fn gather(llr: &[f32], positions: &[(usize, usize)], streams: &mut [Vec<f32>; 3]) {
    for (&v, &(s, i)) in llr.iter().zip(positions) {
        streams[s][i] += v;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bits(seed: u64, n: usize) -> Vec<u8> {
        let mut x = seed;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                (x >> 63) as u8
            })
            .collect()
    }

    #[test]
    fn qpp_is_a_permutation() {
        for k in [40, 104, 1056, 6144] {
            let mut p = qpp(k);
            p.sort();
            assert!(p.iter().enumerate().all(|(i, &v)| i == v), "K {k}");
        }
    }

    #[test]
    fn crc_residue_is_zero() {
        let a = bits(1, 100);
        let mut b = a.clone();
        b.extend(bits_of(crc24a(&a), 24));
        assert_eq!(crc24a(&b), 0);
        let mut c = a.clone();
        c.extend(bits_of(crc16(&a), 16));
        assert_eq!(crc16(&c), 0);
    }

    #[test]
    fn turbo_round_trip_through_noise_and_two_redundancy_versions() {
        let tbs = 328;
        let mut a = bits(7, tbs);
        a.extend(bits_of(crc24a(&a), 24));
        let k = block_size(a.len()).unwrap();
        let f = k - a.len();
        let mut c = vec![0u8; f];
        c.extend(&a);
        let d = turbo_encode(&c);
        let e = 600; // about rate 0.6 per transmission
        let mut soft = [vec![0f32; k + 4], vec![0f32; k + 4], vec![0f32; k + 4]];
        let mut x = 99u64;
        let mut noise = || {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let u1 = ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            let u2 = ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
            ((-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()) as f32
        };
        for rv in [0, 2] {
            let tx = turbo_rate_match(&d, f, e, rv);
            let llr: Vec<f32> = tx.iter().map(|&b| 2.0 * ((1.0 - 2.0 * b as f32) + 0.8 * noise())).collect();
            gather(&llr, &turbo_positions(k, f, e, rv), &mut soft);
        }
        let (out, ok) = turbo_decode(&soft, 8, |b| crc24a(&b[f..]) == 0);
        assert!(ok);
        assert_eq!(&out[f..], &a[..]);
    }

    #[test]
    fn convolutional_round_trip() {
        let mut a = bits(3, 24);
        a.extend(bits_of(crc16(&a) ^ 0xFFFF, 16));
        let d = conv_encode(&a);
        let pos = conv_positions(a.len(), 480);
        let mut soft = [vec![0f32; 40], vec![0f32; 40], vec![0f32; 40]];
        let tx: Vec<f32> = pos.iter().enumerate().map(|(j, &(s, i))| (1.0 - 2.0 * d[s][i] as f32) * if j % 7 == 0 { -0.3 } else { 1.0 }).collect();
        gather(&tx, &pos, &mut soft);
        let out = conv_decode(&soft);
        assert_eq!(out, a);
        assert_eq!(crc16(&out[..24]) ^ value_of(&out[24..]), 0xFFFF, "two-port mask");
    }
}
