//! What an LTE cell says about itself: the MIB on the PBCH (bandwidth, antenna ports, PHICH, frame number) and
//! SIB1 on the PDSCH (operators, tracking area, cell identity, band, scheduling of the other SIBs). The PSS and
//! SSS from `lte.rs` give the cell and its 5 ms timing; the frame start, frequency error and MIB come from the
//! central 72 subcarriers at 1.92 MS/s, then the whole carrier is resampled and SIB1 is found the way a phone
//! finds it: PCFICH (size of the control region), the common search space of the PDCCH for a DCI addressed to
//! SI-RNTI, and the turbo-coded transport block it points to, soft-combined over its redundancy versions.
//! TS 36.211 (physical channels), 36.212 (coding), 36.213 (procedures), 36.331 (the RRC messages), FDD and TDD
//! with normal cyclic prefix. TDD moves the PSS into the special subframes 1 and 6, the SSS to the last symbol of
//! subframes 0 and 5, lengthens DCI format 1A, and gives subframe 5 m_i = 0, 1 or 2 times the PHICH groups,
//! depending on an uplink–downlink configuration known only from SIB1: all three are tried, the CRC decides.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::resample_poly;
use crate::fm::Mixer;
use crate::lte::{find_pss, pss, sss, to_lte_rate};
use crate::turbo::{block_size, conv_decode, conv_positions, crc16, crc24a, gather, turbo_decode, turbo_positions, value_of};

const N_RB_MAX: usize = 110;
pub(crate) const SI_RNTI: u32 = 0xFFFF;
const FS_1: f64 = 1.92e6;

/// Length-31 Gold sequence c(n) (§7.2).
pub fn gold(c_init: u32, len: usize) -> Vec<u8> {
    const NC: usize = 1600;
    let total = NC + len;
    let mut x1 = vec![0u8; total + 31];
    let mut x2 = vec![0u8; total + 31];
    x1[0] = 1;
    for (i, v) in x2.iter_mut().take(31).enumerate() {
        *v = ((c_init >> i) & 1) as u8;
    }
    for n in 0..total {
        x1[n + 31] = x1[n + 3] ^ x1[n];
        x2[n + 31] = x2[n + 3] ^ x2[n + 2] ^ x2[n + 1] ^ x2[n];
    }
    (0..len).map(|n| x1[n + NC] ^ x2[n + NC]).collect()
}

/// Sampling of one carrier: `n_rb` resource blocks on an `n`-point FFT (a multiple of 128; 15 kHz per bin).
#[derive(Clone, Copy, Debug)]
pub struct Layout {
    pub n_rb: usize,
    pub n: usize,
}

impl Layout {
    /// The smallest FFT of 128, 256, 512, 1024, 1536 or 2048 points that holds the carrier with some margin.
    pub fn for_rb(n_rb: usize) -> Self {
        let mut n = 128;
        while n < 12 * n_rb + 40 {
            n = if n < 1024 { n * 2 } else { n + 512 };
        }
        Layout { n_rb, n }
    }
    fn m(&self) -> usize {
        self.n / 128
    }
    pub fn fs(&self) -> f64 {
        self.n as f64 * 15e3
    }
    fn sc(&self) -> usize {
        12 * self.n_rb
    }
    /// Start of symbol `l` (0…13, with its cyclic prefix) from the start of the subframe.
    fn sym_start(&self, l: usize) -> usize {
        let m = self.m();
        let (slot, s) = (l / 7, l % 7);
        slot * 960 * m + if s == 0 { 0 } else { 138 * m + (s - 1) * 137 * m }
    }
    fn cp(&self, l: usize) -> usize {
        if l % 7 == 0 { 10 * self.m() } else { 9 * self.m() }
    }
    fn subframe_len(&self) -> usize {
        1920 * self.m()
    }
    /// FFT bin of subcarrier `k` of the grid (k = 0 is the lowest; DC is skipped).
    fn bin(&self, k: usize) -> usize {
        let half = 6 * self.n_rb;
        if k < half { self.n - half + k } else { k - half + 1 }
    }
    /// Where the PSS (without its prefix) starts from the start of subframe 0 (or 5): its last symbol in FDD, the
    /// third symbol of the next subframe in TDD.
    fn pss_offset(&self, tdd: bool) -> usize {
        if tdd { self.subframe_len() + self.sym_start(2) + self.cp(2) } else { self.sym_start(6) + self.cp(6) }
    }
}

type Grid = Vec<Vec<Complex32>>;

/// OFDM demodulation of whole subframes. The FFT window starts a few samples into the cyclic prefix (safer when
/// the timing is a little late) and the phase ramp that causes is taken out.
struct Demod {
    lay: Layout,
    fft: Arc<dyn Fft<f32>>,
    back: usize,
    rot: Vec<Complex32>,
}

impl Demod {
    fn new(lay: Layout) -> Self {
        let back = 4 * lay.m();
        let scale = 1.0 / (lay.n as f32).sqrt();
        let rot = (0..lay.sc())
            .map(|k| Complex32::from_polar(scale, (2.0 * std::f64::consts::PI * lay.bin(k) as f64 * back as f64 / lay.n as f64) as f32))
            .collect();
        Demod { lay, fft: FftPlanner::new().plan_fft_forward(lay.n), back, rot }
    }

    fn subframe(&self, y: &[Complex32], start: usize) -> Option<Grid> {
        if start + self.lay.subframe_len() + self.lay.n > y.len() {
            return None;
        }
        let mut grid = Vec::with_capacity(14);
        let mut buf = vec![Complex32::default(); self.lay.n];
        for l in 0..14 {
            let p = start + self.lay.sym_start(l) + self.lay.cp(l) - self.back;
            buf.copy_from_slice(&y[p..p + self.lay.n]);
            self.fft.process(&mut buf);
            grid.push((0..self.lay.sc()).map(|k| buf[self.lay.bin(k)] * self.rot[k]).collect());
        }
        Some(grid)
    }
}

/// The 2·110 values of the cell-specific reference signal in slot `ns`, symbol `l` (§6.10.1.1).
pub(crate) fn crs_seq(pci: u16, ns: usize, l: usize) -> Vec<Complex32> {
    let id = pci as u32;
    let c_init = (1u32 << 10) * (7 * (ns as u32 + 1) + l as u32 + 1) * (2 * id + 1) + 2 * id + 1;
    let c = gold(c_init, 4 * N_RB_MAX);
    let a = std::f32::consts::FRAC_1_SQRT_2;
    (0..2 * N_RB_MAX).map(|m| Complex32::new(a * (1.0 - 2.0 * c[2 * m] as f32), a * (1.0 - 2.0 * c[2 * m + 1] as f32))).collect()
}

/// Reference signal of `port` in symbol `l` (0…13) of subframe `sf`: (subcarrier, value), empty if none there.
fn crs(lay: Layout, pci: u16, port: usize, sf: usize, l: usize) -> Vec<(usize, Complex32)> {
    let ns = 2 * sf + l / 7;
    let ls = l % 7;
    let v = match (port, ls) {
        (0, 0) | (1, 4) => 0,
        (0, 4) | (1, 0) => 3,
        (2, 1) => 3 * (ns % 2),
        (3, 1) => 3 + 3 * (ns % 2),
        _ => return Vec::new(),
    };
    let vs = pci as usize % 6;
    let r = crs_seq(pci, ns, ls);
    (0..2 * lay.n_rb).map(|m| (6 * m + (v + vs) % 6, r[m + N_RB_MAX - lay.n_rb])).collect()
}

/// Is (l, k) a reference signal of one of the first `ports` ports?
fn is_crs(pci: u16, ports: usize, l: usize, k: usize) -> bool {
    let ls = l % 7;
    let on = (ls == 0 || ls == 4) || (ls == 1 && ports == 4);
    if !on {
        return false;
    }
    if ports == 1 {
        let v = if ls == 0 { 0 } else { 3 };
        return k % 6 == (v + pci as usize % 6) % 6;
    }
    k % 3 == pci as usize % 3
}

/// Linear interpolation over the grid from pilots (k, h) sorted by k; flat beyond the outermost ones.
fn interp_freq(pts: &[(usize, Complex32)], sc: usize) -> Vec<Complex32> {
    let mut out = vec![Complex32::default(); sc];
    if pts.is_empty() {
        return out;
    }
    let mut j = 0;
    for (k, o) in out.iter_mut().enumerate() {
        while j + 1 < pts.len() && pts[j + 1].0 <= k {
            j += 1;
        }
        *o = if k <= pts[0].0 {
            pts[0].1
        } else if j + 1 >= pts.len() {
            pts[pts.len() - 1].1
        } else {
            let (k0, h0) = pts[j];
            let (k1, h1) = pts[j + 1];
            let t = (k - k0) as f32 / (k1 - k0) as f32;
            h0 * (1.0 - t) + h1 * t
        };
    }
    out
}

/// Channel of each of the first `ports` ports over the subframe: least squares on the reference signals,
/// lightly smoothed and interpolated in frequency, then interpolated in time between the reference symbols.
fn estimate(grid: &Grid, lay: Layout, pci: u16, sf: usize, ports: usize) -> Vec<Grid> {
    let sc = lay.sc();
    let mut out = Vec::with_capacity(ports);
    for p in 0..ports {
        let mut pilots: Vec<(usize, Vec<Complex32>)> = Vec::new();
        for l in 0..14 {
            let ps = crs(lay, pci, p, sf, l);
            if ps.is_empty() {
                continue;
            }
            let raw: Vec<(usize, Complex32)> = ps.iter().map(|&(k, r)| (k, grid[l][k] * r.conj())).collect();
            let smooth: Vec<(usize, Complex32)> = (0..raw.len())
                .map(|i| {
                    let a = raw[i.saturating_sub(1)].1;
                    let c = raw[(i + 1).min(raw.len() - 1)].1;
                    (raw[i].0, raw[i].1 * 0.5 + (a + c) * 0.25)
                })
                .collect();
            pilots.push((l, interp_freq(&smooth, sc)));
        }
        let mut g: Grid = Vec::with_capacity(14);
        for l in 0..14 {
            let before = pilots.iter().rev().find(|(lp, _)| *lp <= l);
            let after = pilots.iter().find(|(lp, _)| *lp >= l);
            let row = match (before, after) {
                (Some((a, ha)), Some((b, hb))) if a != b => {
                    let t = (l - a) as f32 / (b - a) as f32;
                    ha.iter().zip(hb).map(|(x, y)| x * (1.0 - t) + y * t).collect()
                }
                (Some((_, h)), _) | (None, Some((_, h))) => h.clone(),
                (None, None) => vec![Complex32::default(); sc],
            };
            g.push(row);
        }
        out.push(g);
    }
    out
}

/// Single-port or transmit-diversity (SFBC) combining of REs in their mapping order; `h` holds each RE's
/// channel per port. The output is scaled by the channel power (maximum-ratio weighting), which is what the
/// soft decoders want.
pub(crate) fn combine(y: &[Complex32], h: &[[Complex32; 4]], ports: usize) -> Vec<Complex32> {
    let mut out = Vec::with_capacity(y.len());
    match ports {
        1 => out.extend(y.iter().zip(h).map(|(r, h)| h[0].conj() * r)),
        2 | 4 => {
            let pairs: &[(usize, usize)] = if ports == 2 { &[(0, 1)] } else { &[(0, 2), (1, 3)] };
            let group = 2 * pairs.len();
            for (ys, hs) in y.chunks(group).zip(h.chunks(group)) {
                for (j, &(pa, pb)) in pairs.iter().enumerate() {
                    if ys.len() < 2 * j + 2 {
                        out.extend(std::iter::repeat_n(Complex32::default(), ys.len() - 2 * j));
                        break;
                    }
                    let (r0, r1) = (ys[2 * j], ys[2 * j + 1]);
                    let ha = (hs[2 * j][pa] + hs[2 * j + 1][pa]) * 0.5;
                    let hb = (hs[2 * j][pb] + hs[2 * j + 1][pb]) * 0.5;
                    out.push(ha.conj() * r0 + hb * r1.conj());
                    out.push(ha.conj() * r1 - hb * r0.conj());
                }
            }
        }
        _ => {}
    }
    out
}

/// The combined symbols divided by what the channel gave each one: points on the constellation that was sent.
pub(crate) fn equalised(y: &[Complex32], h: &[[Complex32; 4]], ports: usize) -> Vec<Complex32> {
    let pairs: &[(usize, usize)] = if ports == 2 { &[(0, 1)] } else { &[(0, 2), (1, 3)] };
    let group = 2 * pairs.len();
    // as `combine` weighs them: one port's channel, or the two of a pair averaged over its two elements
    let gain = |i: usize| -> f32 {
        if ports == 1 {
            return h[i][0].norm_sqr();
        }
        let (at, j) = (i / group * group, i % group / 2);
        let (pa, pb) = pairs[j];
        match (h.get(at + 2 * j), h.get(at + 2 * j + 1)) {
            (Some(h0), Some(h1)) => ((h0[pa] + h1[pa]) * 0.5).norm_sqr() + ((h0[pb] + h1[pb]) * 0.5).norm_sqr(),
            _ => 0.0,
        }
    };
    let z = combine(y, h, ports);
    z.iter().enumerate().filter(|&(i, _)| gain(i) > 1e-12).map(|(i, v)| v / gain(i)).collect()
}

pub(crate) fn qpsk_llr(z: &[Complex32]) -> Vec<f32> {
    z.iter().flat_map(|v| [v.re, v.im]).collect()
}

pub(crate) fn descramble(llr: &mut [f32], c: &[u8]) {
    for (v, &b) in llr.iter_mut().zip(c) {
        if b == 1 {
            *v = -*v;
        }
    }
}

fn channels_at(est: &[Grid], res: &[(usize, usize)]) -> Vec<[Complex32; 4]> {
    res.iter()
        .map(|&(l, k)| {
            let mut h = [Complex32::default(); 4];
            for (p, g) in est.iter().enumerate() {
                h[p] = g[l][k];
            }
            h
        })
        .collect()
}

/// Master information block.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Mib {
    pub n_rb: u16,
    pub ports: u8,
    /// PHICH resource N_g in sixths (1, 3, 6, 12 for 1/6, 1/2, 1, 2).
    pub phich_ng6: u8,
    pub phich_extended: bool,
    pub sfn: u16,
}

const BANDWIDTHS: [usize; 6] = [6, 15, 25, 50, 75, 100];

/// The 240 PBCH resource elements in subframe 0 (slot 1, symbols 0…3, the central 72 subcarriers; the
/// reference signal positions of four ports are left out whatever the cell really uses).
fn pbch_res(lay: Layout, pci: u16) -> Vec<(usize, usize)> {
    let k0 = 6 * lay.n_rb - 36;
    let mut out = Vec::with_capacity(240);
    for l in 7..11 {
        for k in k0..k0 + 72 {
            if l < 9 && k % 3 == pci as usize % 3 {
                continue;
            }
            out.push((l, k));
        }
    }
    out
}

/// PBCH of one frame: tries 1, 2 and 4 ports (the CRC mask tells them apart) and the four quarters of the
/// 40 ms scrambling (which give the two low bits of the frame number).
fn decode_pbch(grid: &Grid, est: &[Grid], lay: Layout, pci: u16) -> Option<Mib> {
    let res = pbch_res(lay, pci);
    let y: Vec<Complex32> = res.iter().map(|&(l, k)| grid[l][k]).collect();
    let h = channels_at(est, &res);
    let c = gold(pci as u32, 1920);
    let pos = conv_positions(40, 1920);
    for (ports, mask) in [(1usize, 0u32), (2, 0xFFFF), (4, 0x5555)] {
        if est.len() < ports {
            continue;
        }
        let llr = qpsk_llr(&combine(&y, &h, ports));
        for q in 0..4 {
            let mut l2 = llr.clone();
            descramble(&mut l2, &c[480 * q..480 * q + 480]);
            let mut streams = [vec![0f32; 40], vec![0f32; 40], vec![0f32; 40]];
            gather(&l2, &pos[480 * q..480 * q + 480], &mut streams);
            let bits = conv_decode(&streams);
            if crc16(&bits[..24]) ^ value_of(&bits[24..]) != mask {
                continue;
            }
            let bw = value_of(&bits[0..3]) as usize;
            if bw >= BANDWIDTHS.len() {
                continue;
            }
            return Some(Mib {
                n_rb: BANDWIDTHS[bw] as u16,
                ports: ports as u8,
                phich_extended: bits[3] == 1,
                phich_ng6: [1, 3, 6, 12][value_of(&bits[4..6]) as usize],
                sfn: ((value_of(&bits[6..14]) << 2) | q as u32) as u16,
            });
        }
    }
    None
}

/// A resource-element group: its symbol, the subcarrier that names it, and its four REs.
#[derive(Clone, Debug)]
struct Reg {
    l: usize,
    k0: usize,
    res: [usize; 4],
}

/// The REGs of control symbol `l` in order of frequency (§6.2.4).
fn regs_in(lay: Layout, pci: u16, ports: usize, l: usize) -> Vec<Reg> {
    let mut out = Vec::new();
    let wide = l == 0 || (l == 1 && ports == 4);
    if wide {
        for k0 in (0..lay.sc()).step_by(6) {
            let ks: Vec<usize> = (k0..k0 + 6).filter(|k| k % 3 != pci as usize % 3).collect();
            out.push(Reg { l, k0, res: [ks[0], ks[1], ks[2], ks[3]] });
        }
    } else {
        for k0 in (0..lay.sc()).step_by(4) {
            out.push(Reg { l, k0, res: [k0, k0 + 1, k0 + 2, k0 + 3] });
        }
    }
    out
}

/// PCFICH REGs (§6.7.4): four in symbol 0, a quarter of the band apart.
fn pcfich_k0(lay: Layout, pci: u16) -> [usize; 4] {
    let kbar = 6 * (pci as usize % (2 * lay.n_rb));
    let sc = lay.sc();
    let mut out = [0; 4];
    for (i, o) in out.iter_mut().enumerate() {
        *o = (kbar + (i * lay.n_rb / 2) * 6) % sc;
    }
    out
}

const CFI_CODES: [[u8; 3]; 3] = [[0, 1, 1], [1, 0, 1], [1, 1, 0]];

/// Control format indicator from the PCFICH: how many symbols the control region takes.
fn decode_pcfich(grid: &Grid, est: &[Grid], lay: Layout, pci: u16, sf: usize, ports: usize) -> (u8, f32) {
    let sym0 = regs_in(lay, pci, ports, 0);
    let mut res = Vec::new();
    for k0 in pcfich_k0(lay, pci) {
        let r = sym0.iter().find(|r| r.k0 == k0).expect("a REG");
        res.extend(r.res.iter().map(|&k| (0usize, k)));
    }
    let y: Vec<Complex32> = res.iter().map(|&(l, k)| grid[l][k]).collect();
    let mut llr = qpsk_llr(&combine(&y, &channels_at(est, &res), ports));
    let id = pci as u32;
    descramble(&mut llr, &gold((sf as u32 + 1) * (2 * id + 1) * (1 << 9) + id, 32));
    let score = |cfi: usize| -> f32 { llr.iter().enumerate().map(|(i, &v)| if CFI_CODES[cfi][i % 3] == 0 { v } else { -v }).sum() };
    let scores = [score(0), score(1), score(2)];
    let best = (0..3).max_by(|&a, &b| scores[a].total_cmp(&scores[b])).unwrap();
    let total: f32 = llr.iter().map(|v| v.abs()).sum::<f32>().max(1e-12);
    (best as u8 + 1, scores[best] / total)
}

/// k0 of the REGs the PHICH groups take (§6.9.3), as (symbol, k0). `mi` multiplies the groups: 1 in FDD, the
/// subframe's m_i in TDD (Table 6.9-1).
fn phich_regs(lay: Layout, pci: u16, ports: usize, mib: &Mib, mi: usize) -> Vec<(usize, usize)> {
    let groups = mi * (mib.phich_ng6 as usize * lay.n_rb).div_ceil(48);
    let pc = pcfich_k0(lay, pci);
    let free: Vec<Vec<usize>> = (0..3)
        .map(|l| regs_in(lay, pci, ports, l).iter().map(|r| r.k0).filter(|k| l != 0 || !pc.contains(k)).collect())
        .collect();
    let n0 = free[0].len();
    let mut out = Vec::new();
    for m in 0..groups {
        for i in 0..3 {
            let l = if mib.phich_extended { i } else { 0 };
            let nl = free[l].len();
            let idx = (pci as usize * nl / n0 + m + i * nl / 3) % nl;
            out.push((l, free[l][idx]));
        }
    }
    out
}

/// The control region as quadruplets in PDCCH order: undoing the cyclic shift and the sub-block interleaver
/// (§6.8.5) gives, for each quadruplet of the multiplexed PDCCHs, the four REs it went to.
fn pdcch_quads(lay: Layout, pci: u16, ports: usize, cfi: usize, mib: &Mib, mi: usize) -> Vec<[(usize, usize); 4]> {
    let pc = pcfich_k0(lay, pci);
    let ph = phich_regs(lay, pci, ports, mib, mi);
    let symbols = if lay.n_rb <= 10 { cfi + 1 } else { cfi };
    let per_l: Vec<Vec<Reg>> = (0..symbols).map(|l| regs_in(lay, pci, ports, l)).collect();
    let mut by_k: Vec<&Reg> = per_l.iter().flatten().collect();
    // frequency first, then symbol (a stable sort keeps symbol order within one k0)
    by_k.sort_by_key(|r| r.k0);
    let regs: Vec<&Reg> = by_k
        .into_iter()
        .filter(|r| !(r.l == 0 && pc.contains(&r.k0)) && !ph.contains(&(r.l, r.k0)))
        .collect();
    let m = regs.len();
    if m == 0 {
        return Vec::new();
    }
    // sub-block interleaver over quadruplets (convolutional column permutation)
    const PERM: [usize; 32] = [1, 17, 9, 25, 5, 21, 13, 29, 3, 19, 11, 27, 7, 23, 15, 31, 0, 16, 8, 24, 4, 20, 12, 28, 2, 18, 10, 26, 6, 22, 14, 30];
    let r = m.div_ceil(32);
    let nd = 32 * r - m;
    let mut w = Vec::with_capacity(m);
    for j in 0..32 * r {
        let y = PERM[j / r] + 32 * (j % r);
        if y >= nd {
            w.push(y - nd);
        }
    }
    let mut out = vec![[(0usize, 0usize); 4]; m];
    for (i, reg) in regs.iter().enumerate() {
        let z = w[(i + pci as usize) % m];
        out[z] = [(reg.l, reg.res[0]), (reg.l, reg.res[1]), (reg.l, reg.res[2]), (reg.l, reg.res[3])];
    }
    out
}

/// A downlink assignment found for SI-RNTI.
#[derive(Clone, Debug, PartialEq)]
struct Dci {
    format: &'static str,
    /// Physical resource blocks in slot 0 and slot 1 (they differ for distributed allocations).
    prbs: [Vec<usize>; 2],
    tbs: usize,
    rv: Option<usize>,
}

fn ceil_log2(x: usize) -> usize {
    let mut b = 0;
    while (1usize << b) < x {
        b += 1;
    }
    b
}

/// DCI format 1A size (§5.3.3.1.3), padded to format 0 and away from the ambiguous sizes. TDD adds a bit to the
/// HARQ process number and the downlink assignment index (2 bits) to 1A, the UL index or DAI (2 bits) to 0.
fn size_1a(n_rb: usize, tdd: bool) -> usize {
    let rb = ceil_log2(n_rb * (n_rb + 1) / 2);
    let f1a = 1 + 1 + rb + 5 + 3 + 1 + 2 + 2 + 3 * tdd as usize;
    let f0 = 1 + 1 + rb + 5 + 1 + 2 + 3 + 1 + 2 * tdd as usize;
    let s = f1a.max(f0);
    if [12, 14, 16, 20, 24, 26, 32, 40, 44, 56].contains(&s) { s + 1 } else { s }
}

/// N_gap (Table 6.2.3.2-1), first and second gap.
fn n_gap(n_rb: usize) -> (usize, usize) {
    match n_rb {
        0..=10 => (n_rb.div_ceil(2), 0),
        11 => (4, 0),
        12..=19 => (8, 0),
        20..=26 => (12, 0),
        27..=44 => (18, 0),
        45..=49 => (27, 0),
        50..=63 => (27, 9),
        64..=79 => (32, 16),
        _ => (48, 16),
    }
}

fn n_vrb_gap1(n_rb: usize) -> usize {
    let g = n_gap(n_rb).0;
    2 * g.min(n_rb - g)
}

fn n_step_1c(n_rb: usize) -> usize {
    if n_rb < 50 { 2 } else { 4 }
}

fn size_1c(n_rb: usize) -> usize {
    let nv = n_vrb_gap1(n_rb) / n_step_1c(n_rb);
    (n_rb >= 50) as usize + ceil_log2(nv * (nv + 1) / 2) + 5
}

/// (start, length) from a resource indication value over `n` blocks (§7.1.6.3).
fn riv(v: usize, n: usize) -> (usize, usize) {
    let (l1, s) = (v / n + 1, v % n);
    if l1 + s > n { (n - 1 - s, n - l1 + 2) } else { (s, l1) }
}

/// Distributed VRB → PRB for slot 0 and 1 (§6.2.3.2), done with the interleaver matrix itself.
fn distributed(n_rb: usize, start: usize, len: usize, gap2: bool) -> [Vec<usize>; 2] {
    let (g1, g2) = n_gap(n_rb);
    let (n_gap_v, n_tilde) = if gap2 && g2 > 0 { (g2, 2 * g2) } else { (g1, n_vrb_gap1(n_rb)) };
    let p = match n_rb {
        0..=10 => 1,
        11..=26 => 2,
        27..=63 => 3,
        _ => 4,
    };
    let n_row = n_tilde.div_ceil(4 * p) * p;
    let n_null = 4 * n_row - n_tilde;
    // fill row by row, nulls in the last n_null/2 rows of columns 1 and 3, read column by column
    let mut cell = vec![None; 4 * n_row];
    let mut v = 0;
    for r in 0..n_row {
        for c in 0..4 {
            let null = n_null > 0 && (c == 1 || c == 3) && r >= n_row - n_null / 2;
            if !null {
                cell[r * 4 + c] = Some(v);
                v += 1;
            }
        }
    }
    let mut position = vec![0usize; n_tilde];
    let mut p_out = 0;
    for c in 0..4 {
        for r in 0..n_row {
            if let Some(v) = cell[r * 4 + c] {
                position[v] = p_out;
                p_out += 1;
            }
        }
    }
    let to_prb = |t: usize| if t < n_tilde / 2 { t } else { t + n_gap_v - n_tilde / 2 };
    let mut out = [Vec::new(), Vec::new()];
    for vrb in start..start + len {
        let unit = vrb / n_tilde * n_tilde;
        let even = position[vrb % n_tilde];
        let odd = (even + n_tilde / 2) % n_tilde;
        out[0].push(to_prb(even + unit));
        out[1].push(to_prb(odd + unit));
    }
    out[0].sort();
    out[1].sort();
    out
}

/// TBS for I_TBS 0…26 with 2 and 3 PRBs (Table 7.1.7.2.1-1), as format 1A uses for system information.
const TBS_2: [u16; 27] = [32, 56, 72, 104, 120, 144, 176, 224, 256, 296, 328, 376, 440, 488, 552, 600, 632, 696, 776, 840, 904, 1000, 1064, 1128, 1192, 1256, 1480];
const TBS_3: [u16; 27] = [56, 88, 144, 176, 208, 224, 256, 328, 392, 456, 504, 584, 680, 744, 840, 904, 968, 1064, 1160, 1288, 1384, 1480, 1608, 1736, 1800, 1864, 2216];
/// TBS of DCI format 1C (Table 7.1.7.2.3-1).
const TBS_1C: [u16; 32] = [40, 56, 72, 120, 136, 144, 176, 208, 224, 256, 280, 296, 328, 336, 392, 488, 552, 600, 632, 696, 776, 840, 904, 1000, 1064, 1128, 1224, 1288, 1384, 1480, 1608, 1736];

fn parse_1a(b: &[u8], n_rb: usize, tdd: bool) -> Option<Dci> {
    if b[0] != 1 {
        return None; // format 0
    }
    let dist = b[1] == 1;
    let nb = ceil_log2(n_rb * (n_rb + 1) / 2);
    let mut i = 2;
    let v = value_of(&b[i..i + nb]) as usize;
    i += nb;
    let mcs = value_of(&b[i..i + 5]) as usize;
    i += 5 + if tdd { 4 } else { 3 }; // HARQ process number
    let ndi = b[i];
    i += 1;
    let rv = value_of(&b[i..i + 2]) as usize;
    i += 2;
    let tpc_lsb = b[i + 1];
    let (start, len) = riv(v, n_rb);
    if mcs > 26 {
        return None;
    }
    let tbs = if tpc_lsb == 1 { TBS_3[mcs] } else { TBS_2[mcs] } as usize;
    let prbs = if dist {
        if start + len > n_vrb_gap1(n_rb) && !(n_rb >= 50 && ndi == 1) {
            return None;
        }
        distributed(n_rb, start, len, n_rb >= 50 && ndi == 1)
    } else {
        if start + len > n_rb {
            return None;
        }
        let v: Vec<usize> = (start..start + len).collect();
        [v.clone(), v]
    };
    Some(Dci { format: "1A", prbs, tbs, rv: Some(rv) })
}

fn parse_1c(b: &[u8], n_rb: usize) -> Option<Dci> {
    let mut i = 0;
    let gap2 = if n_rb >= 50 {
        i = 1;
        b[0] == 1
    } else {
        false
    };
    let step = n_step_1c(n_rb);
    let nv = n_vrb_gap1(n_rb) / step;
    let nb = ceil_log2(nv * (nv + 1) / 2);
    let v = value_of(&b[i..i + nb]) as usize;
    i += nb;
    let tbs = TBS_1C[value_of(&b[i..i + 5]) as usize] as usize;
    let (s, l) = riv(v, nv);
    let (start, len) = (s * step, l * step);
    let g2 = n_gap(n_rb).1;
    let limit = if gap2 && g2 > 0 { n_rb / (2 * g2) * 2 * g2 } else { n_vrb_gap1(n_rb) };
    if start + len > limit {
        return None;
    }
    Some(Dci { format: "1C", prbs: distributed(n_rb, start, len, gap2), tbs, rv: None })
}

/// Blind decoding of the common search space (CCEs 0…15, aggregation 4 and 8) for SI-RNTI.
fn find_si_dci(llr: &[f32], n_rb: usize, tdd: bool) -> Option<Dci> {
    let n_cce = llr.len() / 72;
    let sizes = [(size_1a(n_rb, tdd), true), (size_1c(n_rb), false)];
    for (l, cands) in [(4usize, 4usize), (8, 2)] {
        for c in 0..cands.min(n_cce / l) {
            let bits = &llr[72 * l * c..72 * l * (c + 1)];
            for &(size, is_1a) in &sizes {
                let k = size + 16;
                let mut streams = [vec![0f32; k], vec![0f32; k], vec![0f32; k]];
                gather(bits, &conv_positions(k, bits.len()), &mut streams);
                let out = conv_decode(&streams);
                if crc16(&out[..size]) ^ value_of(&out[size..]) != SI_RNTI {
                    continue;
                }
                let dci = if is_1a { parse_1a(&out[..size], n_rb, tdd) } else { parse_1c(&out[..size], n_rb) };
                if dci.is_some() {
                    return dci;
                }
            }
        }
    }
    None
}

/// PDSCH resource elements of an allocation in subframe `sf`, in mapping order (§6.4): frequency first, from
/// the first symbol after the control region, around the reference signals, the synchronisation signals (symbols
/// 5 and 6 of subframes 0 and 5 in FDD; symbol 13 of subframes 0 and 5 and symbol 2 of 1 and 6 in TDD) and the
/// PBCH in subframe 0.
fn pdsch_res(lay: Layout, pci: u16, ports: usize, sf: usize, cfi: usize, prbs: &[Vec<usize>; 2], tdd: bool) -> Vec<(usize, usize)> {
    let centre = 6 * lay.n_rb - 36..6 * lay.n_rb + 36;
    let mut out = Vec::new();
    for l in cfi..14 {
        let sync = if tdd {
            ((sf == 0 || sf == 5) && l == 13) || ((sf == 1 || sf == 6) && l == 2)
        } else {
            (sf == 0 || sf == 5) && (l == 5 || l == 6)
        };
        let pbch = sf == 0 && (7..11).contains(&l);
        for &prb in &prbs[l / 7] {
            for k in 12 * prb..12 * prb + 12 {
                if is_crs(pci, ports, l, k) || ((sync || pbch) && centre.contains(&k)) {
                    continue;
                }
                out.push((l, k));
            }
        }
    }
    out
}

/// Soft bits of a SIB1 transmission, ready to be combined with the other redundancy versions.
struct Transmission {
    dci: Dci,
    rv: usize,
    llr: Vec<f32>,
}

/// Decodes the control region and, if there is an SI-RNTI assignment, picks up the PDSCH soft bits. In TDD the
/// PHICH may take none, one or two times its groups (m_i), which moves every PDCCH quadruplet: each is tried.
/// `k` counts the transmissions of the block: DCI format 1C leaves the redundancy version to it (TS 36.321, 5.3.1).
fn read_si(grid: &Grid, lay: Layout, pci: u16, sf: usize, mib: &Mib, k: usize, tdd: bool) -> (Option<u8>, Option<Transmission>) {
    let ports = mib.ports as usize;
    let est = estimate(grid, lay, pci, sf, ports);
    let (cfi, conf) = decode_pcfich(grid, &est, lay, pci, sf, ports);
    if conf < 0.3 {
        return (None, None);
    }
    let found = (if tdd { 0..3 } else { 1..2 }).find_map(|mi| {
        let quads = pdcch_quads(lay, pci, ports, cfi as usize, mib, mi);
        let res: Vec<(usize, usize)> = quads.iter().flatten().copied().collect();
        let y: Vec<Complex32> = res.iter().map(|&(l, k)| grid[l][k]).collect();
        let h = channels_at(&est, &res);
        // combining works quadruplet by quadruplet (the pairs never cross one)
        let mut z = Vec::with_capacity(y.len());
        for (yq, hq) in y.chunks(4).zip(h.chunks(4)) {
            z.extend(combine(yq, hq, ports));
        }
        let mut llr = qpsk_llr(&z);
        let n = llr.len();
        descramble(&mut llr, &gold(((2 * sf as u32) / 2) * (1 << 9) + pci as u32, n));
        find_si_dci(&llr, lay.n_rb, tdd)
    });
    let Some(dci) = found else {
        return (Some(cfi), None);
    };
    let symbols = if lay.n_rb <= 10 { cfi as usize + 1 } else { cfi as usize };
    let pres = pdsch_res(lay, pci, ports, sf, symbols, &dci.prbs, tdd);
    let y: Vec<Complex32> = pres.iter().map(|&(l, k)| grid[l][k]).collect();
    let mut llr = qpsk_llr(&combine(&y, &channels_at(&est, &pres), ports));
    let ns = 2 * sf as u32;
    let n = llr.len();
    descramble(&mut llr, &gold(SI_RNTI * (1 << 14) + (ns / 2) * (1 << 9) + pci as u32, n));
    let rv = dci.rv.unwrap_or((3 * (k % 4)).div_ceil(2) % 4);
    (Some(cfi), Some(Transmission { dci, rv, llr }))
}

/// Turbo decoding of one or more transmissions of the same transport block.
fn decode_tb(tx: &[&Transmission]) -> Option<Vec<u8>> {
    let tbs = tx.first()?.dci.tbs;
    let b = tbs + 24;
    let k = block_size(b)?;
    let f = k - b;
    let mut soft = [vec![0f32; k + 4], vec![0f32; k + 4], vec![0f32; k + 4]];
    for t in tx {
        let pos = turbo_positions(k, f, t.llr.len(), t.rv);
        // normalise each transmission so a strong one does not drown the others' scale
        let mean = t.llr.iter().map(|v| v.abs()).sum::<f32>() / t.llr.len().max(1) as f32;
        let scaled: Vec<f32> = t.llr.iter().map(|v| v / mean.max(1e-12) * 2.0).collect();
        gather(&scaled, &pos, &mut soft);
    }
    let (bits, ok) = turbo_decode(&soft, 10, |bits| crc24a(&bits[f..]) == 0);
    if !ok {
        return None;
    }
    Some(bits[f..f + tbs].to_vec())
}

/// The transmissions of one block so far.
#[derive(Default)]
struct Repeats(Vec<Transmission>);

impl Repeats {
    /// With another one: alone first, then combined with the earlier ones of the same size.
    fn add(&mut self, t: Transmission) -> Option<Vec<u8>> {
        let tbs = t.dci.tbs;
        self.0.push(t);
        decode_tb(&[self.0.last()?]).or_else(|| {
            let same: Vec<&Transmission> = self.0.iter().filter(|x| x.dci.tbs == tbs).collect();
            (same.len() > 1).then(|| decode_tb(&same)).flatten()
        })
    }
}

/// One PLMN of SIB1.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Plmn {
    pub mcc: String,
    pub mnc: String,
}

/// System information block type 1.
#[derive(Clone, Debug, Serialize, PartialEq, Default)]
pub struct Sib1 {
    pub plmns: Vec<Plmn>,
    pub tac: u16,
    /// 28 bits: eNodeB ID (20 bits) and local cell (8 bits).
    pub cell_id: u32,
    pub enb_id: u32,
    pub local_cell: u8,
    pub barred: bool,
    pub q_rx_lev_min_dbm: Option<i16>,
    pub p_max_dbm: Option<i8>,
    /// Downlink band, 1…256; None when only an extension that did not read says it.
    pub band: Option<u16>,
    /// SIB numbers announced in the scheduling list.
    pub sibs: Vec<u8>,
    /// The messages they come in, in the order of their windows.
    #[serde(skip)]
    pub si: Vec<SiMessage>,
    /// How often the message with warnings to everybody comes (SIB10, 11 or 12), when there are any.
    pub warnings_ms: Option<u16>,
    pub si_window_ms: Option<u16>,
    pub value_tag: Option<u8>,
    /// TDD only: uplink–downlink configuration (0…6) and special subframe pattern (0…8).
    pub tdd: Option<TddConfig>,
}

/// A system information message: every how many frames it comes, and the SIBs in it (SIB2, always in the first one, is
/// not listed).
#[derive(Clone, Debug, PartialEq)]
pub struct SiMessage {
    pub period: u16,
    pub sibs: Vec<u8>,
}

/// How a TDD cell splits its frame (TS 36.211 Tables 4.2-1 and 4.2-2).
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct TddConfig {
    pub subframe_assignment: u8,
    pub special_subframe_pattern: u8,
    /// The configuration's frame, one letter a subframe: D downlink, S special, U uplink.
    pub frame: &'static str,
}

/// Subframes of each uplink–downlink configuration (Table 4.2-2).
pub const TDD_FRAMES: [&str; 7] = ["DSUUUDSUUU", "DSUUDDSUUD", "DSUDDDSUDD", "DSUUUDDDDD", "DSUUDDDDDD", "DSUDDDDDDD", "DSUUUDSUUD"];
/// m_i of Table 6.9-1 per configuration and subframe (0 where the subframe is uplink).
const TDD_MI: [[u8; 10]; 7] = [
    [2, 1, 0, 0, 0, 2, 1, 0, 0, 0],
    [0, 1, 0, 0, 1, 0, 1, 0, 0, 1],
    [0, 0, 0, 1, 0, 0, 0, 0, 1, 0],
    [1, 0, 0, 0, 0, 0, 0, 0, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1],
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 0],
    [1, 1, 0, 0, 0, 1, 1, 0, 0, 1],
];

impl SiMessage {
    /// Earthquakes and tsunamis (SIB10, 11), and every other warning (SIB12).
    pub fn warns(&self) -> bool {
        self.sibs.iter().any(|s| (10..=12).contains(s))
    }
}

pub(crate) struct Bits<'a> {
    pub(crate) b: &'a [u8],
    pub(crate) i: usize,
}

impl Bits<'_> {
    pub(crate) fn take(&mut self, n: usize) -> Option<u32> {
        if self.i + n > self.b.len() {
            return None;
        }
        let v = value_of(&self.b[self.i..self.i + n]);
        self.i += n;
        Some(v)
    }
}

/// SIB1 from a BCCH-DL-SCH message (unaligned PER): the cell access part always, the rest as far as it reads.
pub fn parse_sib1(bits: &[u8]) -> Option<Sib1> {
    let mut r = Bits { b: bits, i: 0 };
    if r.take(1)? != 0 || r.take(1)? != 1 {
        return None; // not c1, or a SystemInformation message
    }
    let opt = r.take(3)?; // p-Max, tdd-Config, nonCriticalExtension
    let csg_id = r.take(1)?;
    let n = r.take(3)? as usize + 1;
    let mut s = Sib1::default();
    let mut last_mcc = String::new();
    for _ in 0..n {
        let has_mcc = r.take(1)?;
        if has_mcc == 1 {
            last_mcc = (0..3).map(|_| r.take(4).map(|d| char::from(b'0' + d as u8))).collect::<Option<String>>()?;
        }
        let digits = 2 + r.take(1)? as usize;
        let mnc = (0..digits).map(|_| r.take(4).map(|d| char::from(b'0' + d as u8))).collect::<Option<String>>()?;
        r.take(1)?; // cellReservedForOperatorUse
        s.plmns.push(Plmn { mcc: last_mcc.clone(), mnc });
    }
    s.tac = r.take(16)? as u16;
    s.cell_id = r.take(28)?;
    s.enb_id = s.cell_id >> 8;
    s.local_cell = (s.cell_id & 0xFF) as u8;
    s.barred = r.take(1)? == 0;
    r.take(1)?; // intraFreqReselection
    r.take(1)?; // csg-Indication
    if csg_id == 1 {
        r.take(27)?;
    }
    let _ = sib1_rest(&mut r, &mut s, opt);
    s.sibs.sort();
    s.sibs.dedup();
    Some(s)
}

/// The band in SIB1 that means "above 64": which one, an extension says (freqBandIndicator-v9e0).
const BAND_ABOVE: u16 = 64;

/// SIB1 after the cell access part: selection, power, band, scheduling, SI window and value tag.
fn sib1_rest(r: &mut Bits, s: &mut Sib1, opt: u32) -> Option<()> {
    let offset = r.take(1)?;
    s.q_rx_lev_min_dbm = Some((r.take(6)? as i16 - 70) * 2);
    if offset == 1 {
        r.take(3)?;
    }
    if opt & 0b100 != 0 {
        s.p_max_dbm = Some(r.take(6)? as i8 - 30);
    }
    let band = r.take(6)? as u16 + 1;
    s.band = (band != BAND_ABOVE).then_some(band);
    let n_si = r.take(5)? as usize + 1;
    for _ in 0..n_si {
        let period = 8 << r.take(3)?;
        let n_sib = r.take(5)? as usize;
        let mut sibs = Vec::new();
        for _ in 0..n_sib {
            let ext = r.take(1)?;
            let t = if ext == 1 {
                r.take(1)?;
                r.take(6)? + 16
            } else {
                r.take(4)?
            };
            sibs.push(t as u8 + 3);
        }
        s.sibs.extend(&sibs);
        s.si.push(SiMessage { period, sibs });
    }
    s.warnings_ms = s.si.iter().filter(|m| m.warns()).map(|m| 10 * m.period).min();
    if opt & 0b010 != 0 {
        let sa = r.take(3)? as u8;
        let ssp = r.take(4)? as u8;
        if (sa as usize) < TDD_FRAMES.len() && ssp <= 8 {
            s.tdd = Some(TddConfig { subframe_assignment: sa, special_subframe_pattern: ssp, frame: TDD_FRAMES[sa as usize] });
        }
    }
    s.si_window_ms = Some([1, 2, 5, 10, 15, 20, 40][(r.take(3)? as usize).min(6)]);
    s.value_tag = Some(r.take(5)? as u8);
    if band == BAND_ABOVE && opt & 0b001 != 0 {
        s.band = band_above(r);
    }
    Some(())
}

/// The band above 64 from SIB1's extensions: v890, in its lateNonCriticalExtension (an octet string) v8h0, and in that
/// v9e0, which begins with it.
fn band_above(r: &mut Bits) -> Option<u16> {
    let late = r.take(1)?;
    r.take(1)?; // nonCriticalExtension: v920, after the string
    if late == 0 {
        return None;
    }
    // the string's length in octets: 7 bits, or 14 behind the bits 10
    if r.take(1)? == 0 {
        r.take(7)?;
    } else if r.take(1)? == 0 {
        r.take(14)?;
    } else {
        return None;
    }
    let (others, v9e0) = (r.take(1)?, r.take(1)?);
    if others == 1 {
        let n = r.take(3)? as usize + 1;
        r.take(6 * n)?; // multiBandInfoList
    }
    if v9e0 == 0 {
        return None;
    }
    let named = r.take(1)?;
    r.take(2)?; // multiBandInfoList-v9e0, nonCriticalExtension
    (named == 1).then(|| r.take(8))?.map(|v| v as u16 + BAND_ABOVE + 1)
}

/// What was read from one cell.
#[derive(Clone, Debug, Serialize)]
pub struct CellInfo {
    pub pci: u16,
    pub tdd: bool,
    /// Frequency error of the receiver against the cell, Hz.
    pub cfo_hz: f32,
    pub frames: u32,
    pub mib_ok: u32,
    pub mib: Option<Mib>,
    /// Subframes searched for SIB1 and those with an SI-RNTI assignment.
    pub si_tries: u32,
    pub si_found: u32,
    pub sib1: Option<Sib1>,
    /// Where a frame begins, s into the capture, and its number.
    #[serde(skip)]
    pub frame: Option<(f64, u16)>,
    /// The broadcast channel of the frames whose MIB agreed.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// Time-domain PSS of `n2` for a layout (no cyclic prefix).
fn pss_time(lay: Layout, n2: u8) -> Vec<Complex32> {
    let mut x = vec![Complex32::default(); lay.n];
    let k0 = 6 * lay.n_rb - 31;
    for (i, v) in pss(n2).iter().enumerate() {
        x[lay.bin(k0 + i)] = *v;
    }
    FftPlanner::<f32>::new().plan_fft_inverse(lay.n).process(&mut x);
    let k = 1.0 / (lay.n as f32).sqrt();
    x.iter().map(|v| v * k).collect()
}

/// Best PSS position within ±`span` of `around`.
fn best_pss(y: &[Complex32], t: &[Complex32], around: usize, span: usize) -> Option<usize> {
    let lo = around.saturating_sub(span);
    let hi = (around + span).min(y.len().saturating_sub(t.len()));
    (lo..=hi)
        .map(|p| (p, y[p..p + t.len()].iter().zip(t).map(|(a, b)| a * b.conj()).sum::<Complex32>().norm_sqr()))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|x| x.0)
}

/// Frequency error from the cyclic prefixes of whole subframes from `start` on, every `stride`-th (5 in TDD:
/// subframes 0 and 5 are downlink in every configuration, the others may be silent or a phone's).
fn cfo_cp(y: &[Complex32], lay: Layout, start: usize, stride: usize) -> f64 {
    let mut acc = Complex32::default();
    let mut s = start;
    while s + lay.subframe_len() + lay.n <= y.len() {
        for l in 0..14 {
            let p = s + lay.sym_start(l);
            let cp = lay.cp(l);
            for i in cp / 4..cp {
                acc += y[p + i] * y[p + i + lay.n].conj();
            }
        }
        s += lay.subframe_len() * stride;
    }
    -(acc.arg() as f64) * lay.fs() / (2.0 * std::f64::consts::PI * lay.n as f64)
}

/// Shifts the carrier at `offset_hz` to zero and resamples to `fs_out`.
fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64, fs_out: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    resample_poly(&x, fs_out.round() as usize, fs.round() as usize)
}

/// The 62 subcarriers of the SSS and of the PSS of the half-frame whose subframe 0 (or 5) starts at `start`
/// (1.92 MS/s).
fn sync_pair(demod: &Demod, y: &[Complex32], start: usize, tdd: bool) -> Option<(Vec<Complex32>, Vec<Complex32>)> {
    let g = demod.subframe(y, start)?;
    let (ss, ps) = if tdd { (g[13].clone(), demod.subframe(y, start + 1920)?[2].clone()) } else { (g[5].clone(), g[6].clone()) };
    Some((ss[5..67].to_vec(), ps[5..67].to_vec()))
}

/// Absolute position of the PSS of a first half-frame (in subframe 0 in FDD, 1 in TDD), from a PSS position
/// folded into 5 ms (1.92 MS/s, frequency corrected): the SSS of every half-frame votes on which periods those are.
fn subframe0_parity(y: &[Complex32], pos: usize, pci: u16, tdd: bool) -> Option<usize> {
    let lay = Layout { n_rb: 6, n: 128 };
    let demod = Demod::new(lay);
    let (n1, n2) = (pci / 3, (pci % 3) as u8);
    let (a, b) = (sss(n1, n2, true), sss(n1, n2, false));
    let p = pss(n2);
    let off = lay.pss_offset(tdd);
    let first = if pos >= off { pos } else { pos + 9600 };
    let mut score = 0f32;
    let mut r = 0;
    while let Some((ss, ps)) = sync_pair(&demod, y, first + 9600 * r - off, tdd) {
        let (mut ca, mut cb) = (0f32, 0f32);
        for i in 0..62 {
            let z = (ss[i] * (ps[i] / p[i]).conj()).re;
            ca += z * a[i];
            cb += z * b[i];
        }
        score += if r % 2 == 0 { ca - cb } else { cb - ca };
        r += 1;
    }
    if r == 0 {
        return None;
    }
    Some(if score >= 0.0 { first } else { first + 9600 })
}

/// Measures each cell on its port-0 reference signals in the central six resource blocks (TS 36.214, 5.1.1 and
/// 5.1.3), at the timing of its own PSS, in the subframes that can never be MBSFN ones (0, 4, 5 and 9 in FDD; 0 and 5,
/// downlink whatever the configuration, in TDD). A cell's power comes from the correlation of neighbouring reference
/// signals: noise and the other cells correlate with neither, so they add nothing to it, and what they add to each
/// signal's own power is the SINR's denominator. RSRQ divides it by the power of the whole symbols that carry them
/// (RSSI). RSRP is given against the strongest cell measured. A cell too weak for the correlation to stand out of
/// what the others leave in it gets no values.
pub fn measure(y: &[Complex32], cells: &mut [crate::lte::Cell]) {
    let Some(first) = cells.first() else { return };
    let lay = Layout { n_rb: 6, n: 128 };
    let stride = if first.tdd { 5 } else { 1 };
    let mut y = y.to_vec();
    let cfo = cfo_cp(&y, lay, (first.pos + 9600 - lay.pss_offset(first.tdd)) % (1920 * stride), stride);
    Mixer::new(cfo, FS_1).process(&mut y);
    let demod = Demod::new(lay);
    let powers: Vec<Option<f32>> = cells
        .iter_mut()
        .map(|c| {
            let p0 = subframe0_parity(&y, c.pos, c.pci, c.tdd)?;
            let (s, e, rssi) = reference_power(&demod, &y, p0 - lay.pss_offset(c.tdd), c.pci, c.tdd)?;
            c.rsrq_db = Some(10.0 * (s / (12.0 * rssi)).log10());
            c.sinr_db = Some(10.0 * (s / (e - s).max(s * 1e-4)).log10());
            Some(s)
        })
        .collect();
    let top = powers.iter().flatten().fold(0f32, |m, &s| m.max(s));
    for (c, s) in cells.iter_mut().zip(powers) {
        c.rsrp_db = s.map(|s| 10.0 * (s / top).log10());
    }
}

/// A cell's reference signal power (the correlation of neighbouring port-0 reference signals), their own power and
/// that of the symbols carrying them, each per resource element, from its subframe 0 at `start` on.
fn reference_power(demod: &Demod, y: &[Complex32], start: usize, pci: u16, tdd: bool) -> Option<(f32, f32, f32)> {
    let (mut s, mut pairs) = (Complex32::default(), 0usize);
    let (mut e, mut refs) = (0f32, 0usize);
    let (mut p, mut res) = (0f32, 0usize);
    let mut j = 0;
    while let Some(g) = demod.subframe(y, start + 1920 * j) {
        let sf = j % 10;
        j += 1;
        if !(sf % 5 == 0 || !tdd && sf % 5 == 4) {
            continue;
        }
        for l in 0..14 {
            let ps = crs(demod.lay, pci, 0, sf, l);
            if ps.is_empty() {
                continue;
            }
            let h: Vec<Complex32> = ps.iter().map(|&(k, v)| g[l][k] * v.conj()).collect();
            for w in h.windows(2) {
                s += w[0] * w[1].conj();
            }
            pairs += h.len() - 1;
            e += h.iter().map(|v| v.norm_sqr()).sum::<f32>();
            refs += h.len();
            p += g[l].iter().map(|v| v.norm_sqr()).sum::<f32>();
            res += g[l].len();
        }
    }
    let (s, e) = (s.norm() / pairs.max(1) as f32, e / refs.max(1) as f32);
    // what the other cells and the noise leave in the correlation is about e/√pairs
    (pairs >= 40 && s > 3.0 * e / (pairs as f32).sqrt()).then(|| (s, e, p / res as f32))
}

/// Reads the MIB and SIB1 of cell `pci` (or of the strongest cell) on the carrier at `offset_hz`, in FDD or TDD
/// (as `tdd` says, or as the cell's SSS does).
pub fn read(iq: &[Complex32], fs: f64, offset_hz: f64, pci: Option<u16>, tdd: Option<bool>) -> Option<CellInfo> {
    let mut y1 = to_lte_rate(iq, fs, offset_hz);
    let (pci, tdd) = match (pci, tdd) {
        (Some(p), Some(t)) => (p, t),
        _ => {
            let mut cs = crate::lte::cells(&y1);
            cs.retain(|c| c.sss_votes * 5 >= c.sss_total * 2);
            cs.sort_by(|a, b| b.above_db.total_cmp(&a.above_db));
            match pci {
                Some(p) => (p, tdd.or(cs.iter().find(|c| c.pci == p).map(|c| c.tdd)).unwrap_or(false)),
                None => {
                    let c = cs.first()?;
                    (c.pci, tdd.unwrap_or(c.tdd))
                }
            }
        }
    };
    let n2 = (pci % 3) as u8;
    let peaks = find_pss(&y1);
    let lay1 = Layout { n_rb: 6, n: 128 };
    // the PSS peak of this cell: of the peaks with its N2, the one whose SSS matches N1 best
    let cands: Vec<usize> = peaks.iter().find(|(n, _)| *n == n2).map(|(_, p)| p.iter().map(|x| x.0).collect()).unwrap_or_default();
    let demod1 = Demod::new(lay1);
    let p_t = pss(n2);
    let n1 = pci / 3;
    let off1 = lay1.pss_offset(tdd);
    let pos = cands.into_iter().max_by(|&a, &b| {
        let fit = |pos: usize| -> f32 {
            let start = (pos + 9600 - off1) % 9600;
            let Some((ss, ps)) = sync_pair(&demod1, &y1, start, tdd) else { return 0.0 };
            // complex, as in `lte::cells`: the frequency error is not taken out yet
            let z: Vec<Complex32> = (0..62).map(|i| ss[i] * (ps[i] / p_t[i]).conj()).collect();
            [true, false].iter().map(|&f| sss(n1, n2, f).iter().zip(&z).map(|(a, b)| b * *a).sum::<Complex32>().norm()).fold(0.0, f32::max)
        };
        fit(a).total_cmp(&fit(b))
    })?;
    // subframes 0 and 5 only in TDD: they are downlink whatever the configuration
    let stride = if tdd { 5 } else { 1 };
    let sf_start = (pos + 9600 - off1) % (1920 * stride);
    let cfo1 = cfo_cp(&y1, lay1, sf_start, stride);
    Mixer::new(cfo1, FS_1).process(&mut y1);
    let p0 = subframe0_parity(&y1, pos, pci, tdd)?;
    let t1 = pss_time(lay1, n2);
    let mut info =
        CellInfo { pci, tdd, cfo_hz: cfo1 as f32, frames: 0, mib_ok: 0, mib: None, si_tries: 0, si_found: 0, sib1: None, frame: None, constellation: None };
    // MIB of every whole frame, and where its broadcast channel's symbols lay
    let mut mibs: Vec<(usize, Mib)> = Vec::new();
    let mut points: Vec<(usize, Vec<Complex32>)> = Vec::new();
    let mut frame = 0;
    loop {
        let expect = p0 + frame * 19200;
        if expect + 2000 > y1.len() {
            break;
        }
        let at = best_pss(&y1, &t1, expect, 3).unwrap_or(expect).max(off1);
        let start = at - off1;
        if let Some(g) = demod1.subframe(&y1, start) {
            info.frames += 1;
            let est = estimate(&g, lay1, pci, 0, 4);
            if let Some(m) = decode_pbch(&g, &est, lay1, pci) {
                info.mib_ok += 1;
                let res = pbch_res(lay1, pci);
                let y: Vec<Complex32> = res.iter().map(|&(l, k)| g[l][k]).collect();
                points.push((frame, equalised(&y, &channels_at(&est, &res), m.ports as usize)));
                mibs.push((frame, m));
            }
        }
        frame += 1;
    }
    // a MIB counts when another frame agrees with it (same bandwidth and ports, frame numbers in step)
    let agreed = mibs.iter().find(|(f, m)| {
        mibs.iter().any(|(g, o)| g != f && o.n_rb == m.n_rb && o.ports == m.ports && (o.sfn as i64 - m.sfn as i64).rem_euclid(1024) == (*g as i64 - *f as i64).rem_euclid(1024))
    });
    let (f_ref, mib) = match agreed {
        Some((f, m)) => (*f, m.clone()),
        None if mibs.len() == 1 && info.frames == 1 => (mibs[0].0, mibs[0].1.clone()),
        None => return Some(info),
    };
    info.mib = Some(mib.clone());
    let agreeing: Vec<Complex32> = points
        .into_iter()
        .filter(|(f, _)| mibs.iter().any(|(g, o)| g == f && o.n_rb == mib.n_rb && o.ports == mib.ports))
        .flat_map(|(_, p)| p)
        .collect();
    info.constellation = crate::constellation::measure("qpsk", 2, &agreeing, &crate::constellation::square(4));
    // the whole carrier
    let lay = Layout::for_rb(mib.n_rb as usize);
    let m = lay.m();
    let mut y = to_rate(iq, fs, offset_hz + cfo1, lay.fs());
    let t = pss_time(lay, n2);
    // where the first subframe-0 PSS landed (the 1.92 MS/s path has its own filter delay)
    let first = best_pss(&y, &t, p0 * m, 40 * m)?;
    let off = lay.pss_offset(tdd);
    let sf_start_n = (first + 10 * lay.subframe_len() - off) % (lay.subframe_len() * stride);
    let cfo2 = cfo_cp(&y, lay, sf_start_n, stride);
    Mixer::new(cfo2, lay.fs()).process(&mut y);
    info.cfo_hz += cfo2 as f32;
    // the first one that is whole
    let cut = (first < off) as usize;
    let start = first + cut * 19200 * m - off;
    info.frame = Some((start as f64 / lay.fs(), (mib.sfn as i64 + cut as i64 - f_ref as i64).rem_euclid(1024) as u16));
    let demod = Demod::new(lay);
    let mut tx = Repeats::default();
    for frame in 0.. {
        let sfn = ((mib.sfn as i64 + frame as i64 - f_ref as i64).rem_euclid(1024)) as u16;
        let expect5 = first + frame * 19200 * m + 9600 * m;
        if expect5 + lay.subframe_len() > y.len() {
            break;
        }
        if sfn % 2 != 0 {
            continue;
        }
        let at = best_pss(&y, &t, expect5, 3 * m).unwrap_or(expect5);
        let Some(g) = demod.subframe(&y, at - off) else { break };
        info.si_tries += 1;
        let (_, found) = read_si(&g, lay, pci, 5, &mib, sfn as usize / 2, tdd);
        let Some(found) = found else { continue };
        info.si_found += 1;
        info.sib1 = tx.add(found).and_then(|bits| parse_sib1(&bits));
        if info.sib1.is_some() {
            return Some(info);
        }
    }
    Some(info)
}

/// A capture without the receiver's own line in the middle.
pub(crate) fn centred(cs8: &[u8]) -> Vec<Complex32> {
    let mut iq = crate::filter::cs8_to_complex(cs8);
    let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
    iq.iter_mut().for_each(|v| *v -= mean);
    iq
}

/// The `n`-th system information message (counted from 0) of the cell `read` found in the beginning of this capture,
/// each time it comes: TS 36.331, 5.2.3 has the frames and the subframes of its windows. Only the windows are worked
/// through, so the capture may be seconds long. The receiver's clock runs at its own pace, so each window is found by
/// the synchronisation signal before it.
pub fn si_messages(cs8: &[u8], fs: f64, offset_hz: f64, cell: &CellInfo, n: usize) -> Vec<Vec<u8>> {
    /// How far off a radio's clock may be.
    const CLOCK: f64 = 30e-6;
    let (Some(mib), Some(sib1), Some((at_s, sfn0))) = (&cell.mib, &cell.sib1, cell.frame) else { return Vec::new() };
    let (Some(message), Some(window)) = (sib1.si.get(n), sib1.si_window_ms) else { return Vec::new() };
    let lay = Layout::for_rb(mib.n_rb as usize);
    let (m, off, pss) = (lay.m(), lay.pss_offset(cell.tdd), pss_time(lay, (cell.pci % 3) as u8));
    let demod = Demod::new(lay);
    let kinds = sib1.tdd.map_or("DDDDDDDDDD", |t| t.frame).as_bytes();
    let x = n * window as usize;
    let seconds = cs8.len() as f64 / 2.0 / fs;
    // when a subframe counted from that frame begins, as last corrected
    let (mut origin, mut seen_ms) = (at_s, 0usize);
    let mut out = Vec::new();
    for frame in 0..((seconds - at_s) * 100.0).max(0.0) as usize {
        let sfn = (sfn0 as usize + frame) % 1024;
        if sfn % message.period as usize != x / 10 {
            continue;
        }
        let begins = 10 * frame + x % 10;
        let mut blocks = Repeats::default();
        // by half-frames, each with its synchronisation signal
        for half in begins / 5..(begins + window as usize).div_ceil(5) {
            let slack = (CLOCK * (5 * half).saturating_sub(seen_ms) as f64 * 1e-3 * lay.fs()) as usize + 8 * m;
            let from = origin + half as f64 * 5e-3 - (slack + lay.subframe_len() / 4) as f64 / lay.fs();
            if from < 0.0 {
                continue;
            }
            let from = (from * fs).round() as usize;
            let Some(piece) = cs8.get(2 * from..2 * (from + (8e-3 * fs) as usize)) else { return out };
            let expect = (origin + half as f64 * 5e-3 - from as f64 / fs) * lay.fs();
            let y = to_rate(&centred(piece), fs, offset_hz + cell.cfo_hz as f64, lay.fs());
            let Some(at) = best_pss(&y, &pss, expect.round() as usize + off, slack) else { continue };
            origin += ((at - off) as f64 - expect) / lay.fs();
            seen_ms = 5 * half;
            for ms in (5 * half).max(begins)..(5 * half + 5).min(begins + window as usize) {
                let sf = ms % 10;
                // SIB1 has its own places, and the uplink is not for reading
                if sf == 5 && (sfn0 as usize + ms / 10) % 2 == 0 || kinds[sf] != b'D' {
                    continue;
                }
                let Some(g) = demod.subframe(&y, at - off + (ms - 5 * half) * lay.subframe_len()) else { continue };
                if let (_, Some(t)) = read_si(&g, lay, cell.pci, sf, mib, ms - begins, cell.tdd) {
                    out.extend(blocks.add(t).filter(|b| !out.contains(b)));
                }
            }
        }
    }
    out
}

/// Grouping of what's needed to make a synthetic cell (tests and the demo).
pub mod synth {
    use super::*;
    use crate::turbo::{bits_of, conv_encode, turbo_encode, turbo_rate_match};

    pub struct Cell {
        pub pci: u16,
        pub n_rb: usize,
        pub ports: usize,
        pub sfn0: u16,
        pub sib1: Vec<u8>,
        /// SIB1 sent with DCI format 1A (I_TBS from the table with 3 PRBs) or 1C.
        pub use_1c: bool,
        /// TDD with this uplink–downlink configuration (and special subframe pattern 7: 10 symbols of DwPTS).
        pub tdd: Option<u8>,
        /// System information messages with warnings (lte_warnings.rs), one after another every 80 ms, if SIB1 has them
        /// (`sib1_bits_warning`).
        pub warnings: Vec<Vec<u8>>,
    }

    struct W<'a>(&'a mut Vec<u8>);
    impl W<'_> {
        fn put(&mut self, v: u32, n: usize) {
            self.0.extend(bits_of(v, n));
        }
    }

    /// A SIB1 message as unaligned PER bits.
    pub fn sib1_bits(plmns: &[(&str, &str)], tac: u16, cell_id: u32, band: u16) -> Vec<u8> {
        sib1_bits_tdd(plmns, tac, cell_id, band, None)
    }

    /// The same, of a TDD cell when `tdd` holds its (subframe assignment, special subframe pattern).
    pub fn sib1_bits_tdd(plmns: &[(&str, &str)], tac: u16, cell_id: u32, band: u16, tdd: Option<(u8, u8)>) -> Vec<u8> {
        sib1_bits_warning(plmns, tac, cell_id, band, tdd, None)
    }

    /// The same, of a cell that has SIB `warning` in its third message, every 80 ms.
    pub fn sib1_bits_warning(plmns: &[(&str, &str)], tac: u16, cell_id: u32, band: u16, tdd: Option<(u8, u8)>, warning: Option<u8>) -> Vec<u8> {
        let mut b = Vec::new();
        let mut w = W(&mut b);
        w.put(0, 1); // c1
        w.put(1, 1); // systemInformationBlockType1
        w.put(0b100 | (tdd.is_some() as u32) << 1 | (band > 64) as u32, 3); // p-Max present, tdd-Config if TDD, v890 if needed
        w.put(0, 1); // no csg-Identity
        w.put(plmns.len() as u32 - 1, 3);
        for (mcc, mnc) in plmns {
            w.put(1, 1);
            for d in mcc.bytes() {
                w.put((d - b'0') as u32, 4);
            }
            w.put((mnc.len() == 3) as u32, 1);
            for d in mnc.bytes() {
                w.put((d - b'0') as u32, 4);
            }
            w.put(1, 1); // notReserved
        }
        w.put(tac as u32, 16);
        w.put(cell_id, 28);
        w.put(1, 1); // notBarred
        w.put(1, 1); // intraFreqReselection notAllowed
        w.put(0, 1); // csg-Indication
        w.put(0, 1); // no q-RxLevMinOffset
        w.put((-64i32 + 70) as u32, 6); // -128 dBm
        w.put((23 + 30) as u32, 6); // p-Max 23 dBm
        w.put(band.min(64) as u32 - 1, 6);
        w.put(1 + warning.is_some() as u32, 5); // two SI messages, or three
        w.put(0, 3);
        w.put(1, 5);
        w.put(0, 1);
        w.put(0, 4); // SIB3
        w.put(1, 3);
        w.put(2, 5);
        w.put(0, 1);
        w.put(1, 4); // SIB4
        w.put(0, 1);
        w.put(2, 4); // SIB5
        if let Some(sib) = warning {
            w.put(0, 3);
            w.put(1, 5);
            w.put(0, 1);
            w.put(sib as u32 - 3, 4);
        }
        if let Some((sa, ssp)) = tdd {
            w.put(sa as u32, 3);
            w.put(ssp as u32, 4);
        }
        w.put(4, 3); // si-WindowLength 15 ms
        w.put(7, 5); // value tag
        if band > 64 {
            w.put(0b10, 2); // v890: a late extension, no v920
            w.put(2, 8); // of two octets
            w.put(0b01, 2); // v8h0: no list of other bands, v9e0
            w.put(0b100, 3); // which has the band only
            w.put(band as u32 - 65, 8);
            w.put(0, 3); // the rest of the second octet
        }
        w.put(0, 1); // padding
        while b.len() % 8 != 0 {
            b.push(0);
        }
        b
    }

    pub(crate) fn qpsk(bits: &[u8]) -> Vec<Complex32> {
        let a = std::f32::consts::FRAC_1_SQRT_2;
        bits.chunks(2).map(|p| Complex32::new(a * (1.0 - 2.0 * p[0] as f32), a * (1.0 - 2.0 * p[1] as f32))).collect()
    }

    /// Transmit-diversity precoding: per-port symbols for the same RE order.
    pub(crate) fn precode(d: &[Complex32], ports: usize) -> Vec<Vec<Complex32>> {
        let a = std::f32::consts::FRAC_1_SQRT_2;
        let mut y = vec![vec![Complex32::default(); d.len()]; ports];
        match ports {
            1 => y[0].copy_from_slice(d),
            2 => {
                for i in 0..d.len() / 2 {
                    let (x0, x1) = (d[2 * i], d[2 * i + 1]);
                    y[0][2 * i] = x0 * a;
                    y[1][2 * i] = -x1.conj() * a;
                    y[0][2 * i + 1] = x1 * a;
                    y[1][2 * i + 1] = x0.conj() * a;
                }
            }
            _ => {
                for i in 0..d.len() / 4 {
                    let x: Vec<Complex32> = d[4 * i..4 * i + 4].to_vec();
                    y[0][4 * i] = x[0] * a;
                    y[2][4 * i] = -x[1].conj() * a;
                    y[0][4 * i + 1] = x[1] * a;
                    y[2][4 * i + 1] = x[0].conj() * a;
                    y[1][4 * i + 2] = x[2] * a;
                    y[3][4 * i + 2] = -x[3].conj() * a;
                    y[1][4 * i + 3] = x[3] * a;
                    y[3][4 * i + 3] = x[2].conj() * a;
                }
            }
        }
        y
    }

    fn place(grids: &mut [Grid], res: &[(usize, usize)], sym: &[Complex32], ports: usize) {
        let y = precode(sym, ports);
        for (p, yp) in y.iter().enumerate() {
            for (&(l, k), v) in res.iter().zip(yp) {
                grids[p][l][k] = *v;
            }
        }
    }

    pub(crate) struct Rng(pub(crate) u64);
    impl Rng {
        pub(crate) fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        pub(crate) fn bit(&mut self) -> u8 {
            (self.next() < 0.5) as u8
        }
        pub(crate) fn gauss(&mut self) -> f32 {
            ((-2.0 * self.next().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.next()).cos()) as f32
        }
    }

    /// PSS or SSS on the central subcarriers of symbol `l`, port 0, the other ports silent there.
    fn put_sync(g: &mut [Grid], n_rb: usize, l: usize, v: &[Complex32]) {
        for p_ in g.iter_mut() {
            for k in 6 * n_rb - 36..6 * n_rb + 36 {
                p_[l][k] = Complex32::default();
            }
        }
        let k0 = 6 * n_rb - 31;
        g[0][l][k0..k0 + 62].copy_from_slice(v);
    }

    /// Per-port grids of one subframe (silent in an uplink subframe of TDD).
    fn subframe(c: &Cell, lay: Layout, sfn: u16, sf: usize, rng: &mut Rng) -> Vec<Grid> {
        let sc = lay.sc();
        let mut g = vec![vec![vec![Complex32::default(); sc]; 14]; c.ports];
        let kind = c.tdd.map_or(b'D', |cfg| TDD_FRAMES[cfg as usize].as_bytes()[sf]);
        if kind == b'U' {
            return g;
        }
        let tdd = c.tdd.is_some();
        let mi = c.tdd.map_or(1, |cfg| TDD_MI[cfg as usize][sf] as usize);
        let mib = Mib { n_rb: c.n_rb as u16, ports: c.ports as u8, phich_ng6: 6, phich_extended: false, sfn };
        // data-like filler on every RE of port 0 at the reference signals' power, as a loaded cell sends it
        // (overwritten below where something real goes)
        for l in 0..14 {
            for k in 0..sc {
                let b = [rng.bit(), rng.bit()];
                g[0][l][k] = qpsk(&b)[0];
            }
        }
        let (n1, n2) = (c.pci / 3, (c.pci % 3) as u8);
        let p: Vec<Complex32> = pss(n2);
        let half = sf % 5;
        let s: Vec<Complex32> = sss(n1, n2, sf < 5).iter().map(|&v| Complex32::new(v, 0.0)).collect();
        match (tdd, half) {
            (false, 0) => {
                put_sync(&mut g, c.n_rb, 5, &s);
                put_sync(&mut g, c.n_rb, 6, &p);
            }
            (true, 0) => put_sync(&mut g, c.n_rb, 13, &s),
            (true, 1) => put_sync(&mut g, c.n_rb, 2, &p),
            _ => {}
        }
        if sf == 0 {
            let mut a = bits_of(c.n_rb_index() as u32, 3);
            a.extend([0u8]); // normal PHICH duration
            a.extend(bits_of(2, 2)); // N_g = 1
            a.extend(bits_of((sfn >> 2) as u32, 8));
            a.extend([0u8; 10]);
            let mask = [0u32, 0xFFFF, 0, 0x5555][c.ports - 1];
            let parity = crc16(&a) ^ mask;
            a.extend(bits_of(parity, 16));
            let d = conv_encode(&a);
            let pos = conv_positions(40, 1920);
            let e: Vec<u8> = pos.iter().map(|&(s, i)| d[s][i]).collect();
            let cseq = gold(c.pci as u32, 1920);
            let q = (sfn % 4) as usize;
            let bits: Vec<u8> = (0..480).map(|i| e[480 * q + i] ^ cseq[480 * q + i]).collect();
            for p_ in g.iter_mut() {
                for &(l, k) in &pbch_res(lay, c.pci) {
                    p_[l][k] = Complex32::default();
                }
            }
            place(&mut g, &pbch_res(lay, c.pci), &qpsk(&bits), c.ports);
        }
        // control region: two symbols, or three in the narrowest cells, which have one more than the CFI says
        let cfi = 2usize;
        let control = if c.n_rb <= 10 { cfi + 1 } else { cfi };
        for p_ in g.iter_mut() {
            for l in 0..control {
                for v in p_[l].iter_mut() {
                    *v = Complex32::default();
                }
            }
        }
        let sym0 = regs_in(lay, c.pci, c.ports, 0);
        let mut res = Vec::new();
        for k0 in pcfich_k0(lay, c.pci) {
            let r = sym0.iter().find(|r| r.k0 == k0).unwrap();
            res.extend(r.res.iter().map(|&k| (0usize, k)));
        }
        let id = c.pci as u32;
        let cw: Vec<u8> = (0..32).map(|i| CFI_CODES[cfi - 1][i % 3]).collect();
        let sc_bits = gold((sf as u32 + 1) * (2 * id + 1) * (1 << 9) + id, 32);
        let b: Vec<u8> = cw.iter().zip(&sc_bits).map(|(a, b)| a ^ b).collect();
        place(&mut g, &res, &qpsk(&b), c.ports);
        // PDCCH: an SI-RNTI assignment in CCEs 0…3 of subframe 5 in even frames, filler elsewhere
        let quads = pdcch_quads(lay, c.pci, c.ports, cfi, &mib, mi);
        let mut bits: Vec<u8> = (0..8 * quads.len()).map(|_| rng.bit()).collect();
        let sent = c.on_air(sfn, sf).filter(|_| kind == b'D');
        let si = sent.is_some();
        let (block, times) = sent.unwrap_or((&c.sib1, 0));
        let tbs;
        let prbs: [Vec<usize>; 2];
        let rv = (3 * (times % 4)).div_ceil(2) % 4;
        if c.use_1c {
            let step = n_step_1c(c.n_rb);
            let nv = n_vrb_gap1(c.n_rb) / step;
            let (start, len) = (2usize, (block.len() / 300).max(2)); // in steps
            let riv_v = nv * (len - 1) + start;
            let size = size_1c(c.n_rb);
            let i_tbs = TBS_1C.iter().position(|&t| t as usize >= block.len()).unwrap();
            tbs = TBS_1C[i_tbs] as usize;
            let mut a = Vec::new();
            if c.n_rb >= 50 {
                a.push(0);
            }
            a.extend(bits_of(riv_v as u32, ceil_log2(nv * (nv + 1) / 2)));
            a.extend(bits_of(i_tbs as u32, 5));
            assert_eq!(a.len(), size);
            prbs = distributed(c.n_rb, start * step, len * step, false);
            if si {
                encode_dci(&a, &mut bits);
            }
        } else {
            let i_tbs = TBS_3.iter().position(|&t| t as usize >= block.len()).unwrap();
            tbs = TBS_3[i_tbs] as usize;
            let (start, len) = (c.n_rb / 2 - 3, (block.len() / 150).max(4));
            let riv_v = c.n_rb * (len - 1) + start;
            let size = size_1a(c.n_rb, tdd);
            let mut a = vec![1u8, 0];
            a.extend(bits_of(riv_v as u32, ceil_log2(c.n_rb * (c.n_rb + 1) / 2)));
            a.extend(bits_of(i_tbs as u32, 5));
            a.extend(vec![0; if tdd { 5 } else { 4 }]); // HARQ process number, NDI
            a.extend(bits_of(rv as u32, 2));
            a.extend([0, 1]);
            a.resize(size, 0);
            prbs = [(start..start + len).collect(), (start..start + len).collect()];
            if si {
                encode_dci(&a, &mut bits);
            }
        }
        let scr = gold(((2 * sf as u32) / 2) * (1 << 9) + c.pci as u32, bits.len());
        let bits: Vec<u8> = bits.iter().zip(&scr).map(|(a, b)| a ^ b).collect();
        let sym = qpsk(&bits);
        for (q, quad) in quads.iter().enumerate() {
            let y = precode(&sym[4 * q..4 * q + 4], c.ports);
            for (p, yp) in y.iter().enumerate() {
                for (&(l, k), v) in quad.iter().zip(yp) {
                    g[p][l][k] = *v;
                }
            }
        }
        if si {
            let mut a = block.to_vec();
            a.resize(tbs, 0);
            a.extend(bits_of(crc24a(&a), 24));
            let k = block_size(a.len()).unwrap();
            let f = k - a.len();
            let mut cb = vec![0u8; f];
            cb.extend(&a);
            let d = turbo_encode(&cb);
            let pres = pdsch_res(lay, c.pci, c.ports, sf, control, &prbs, tdd);
            let e = turbo_rate_match(&d, f, 2 * pres.len(), rv);
            let scr = gold(SI_RNTI * (1 << 14) + ((2 * sf as u32) / 2) * (1 << 9) + c.pci as u32, e.len());
            let b: Vec<u8> = e.iter().zip(&scr).map(|(a, b)| a ^ b).collect();
            place(&mut g, &pres, &qpsk(&b), c.ports);
        }
        // reference signals last
        for p in 0..c.ports {
            for l in 0..14 {
                for (k, v) in crs(lay, c.pci, p, sf, l) {
                    for q in g.iter_mut() {
                        q[l][k] = Complex32::default();
                    }
                    g[p][l][k] = v;
                }
            }
        }
        // a special subframe sends its DwPTS only, then guard period and UpPTS
        if kind == b'S' {
            for p_ in g.iter_mut() {
                for l in 10..14 {
                    p_[l].iter_mut().for_each(|v| *v = Complex32::default());
                }
            }
        }
        g
    }

    fn encode_dci(a: &[u8], bits: &mut [u8]) {
        let mut x = a.to_vec();
        x.extend(bits_of(crc16(a) ^ SI_RNTI, 16));
        let d = conv_encode(&x);
        let e = conv_positions(x.len(), 72 * 4);
        for (i, &(s, j)) in e.iter().enumerate() {
            bits[i] = d[s][j];
        }
    }

    impl Cell {
        fn n_rb_index(&self) -> usize {
            BANDWIDTHS.iter().position(|&b| b == self.n_rb).unwrap()
        }

        /// What a subframe has of the system information, and which transmission of it that is.
        fn on_air(&self, sfn: u16, sf: usize) -> Option<(&[u8], usize)> {
            if sf == 5 && sfn % 2 == 0 {
                return Some((&self.sib1, sfn as usize / 2));
            }
            // the third message's window: 15 ms from the fourth frame of eight on
            let i = (10 * (sfn as usize % 8) + sf).checked_sub(30).filter(|i| i % 3 == 1 && *i < 15)?;
            self.warnings.get(sfn as usize / 8 % self.warnings.len().max(1)).map(|w| (w.as_slice(), i))
        }
    }

    /// `ms` milliseconds of the cell at its own sample rate (`Layout::for_rb`), each port through its own flat
    /// channel, plus noise.
    pub fn downlink(c: &Cell, ms: usize, noise: f32, seed: u64) -> (Vec<Complex32>, f64) {
        let lay = Layout::for_rb(c.n_rb);
        let mut rng = Rng(seed);
        let gains = [Complex32::from_polar(1.0, 0.3), Complex32::from_polar(0.7, 2.1), Complex32::from_polar(0.5, -1.0), Complex32::from_polar(0.6, 1.4)];
        let ifft = FftPlanner::<f32>::new().plan_fft_inverse(lay.n);
        let mut out = Vec::with_capacity(ms * lay.subframe_len());
        let scale = 1.0 / (lay.n as f32).sqrt();
        for t in 0..ms {
            let sfn = ((c.sfn0 as usize + t / 10) % 1024) as u16;
            let g = subframe(c, lay, sfn, t % 10, &mut rng);
            for l in 0..14 {
                let mut x = vec![Complex32::default(); lay.n];
                for (p, gp) in g.iter().enumerate() {
                    for k in 0..lay.sc() {
                        x[lay.bin(k)] += gp[l][k] * gains[p];
                    }
                }
                ifft.process(&mut x);
                let cp = lay.cp(l);
                let s: Vec<Complex32> = x.iter().map(|v| v * scale).collect();
                out.extend_from_slice(&s[lay.n - cp..]);
                out.extend_from_slice(&s);
            }
        }
        for v in out.iter_mut() {
            *v += Complex32::new(noise * rng.gauss(), noise * rng.gauss());
        }
        (out, lay.fs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dci_sizes_match_the_usual_values() {
        assert_eq!(size_1a(50, false), 27);
        assert_eq!(size_1a(25, false), 25);
        assert_eq!(size_1a(100, false), 28);
        assert_eq!(size_1a(100, true), 31);
        assert_eq!(size_1a(50, true), 29);
        assert_eq!(size_1c(50), 13);
        assert_eq!(size_1c(25), 12);
        assert_eq!(size_1c(100), 15);
    }

    #[test]
    fn riv_round_trip() {
        for n in [6, 25, 50] {
            for start in 0..n {
                for len in 1..=n - start {
                    let v = if len - 1 <= n / 2 { n * (len - 1) + start } else { n * (n - len + 1) + (n - 1 - start) };
                    assert_eq!(riv(v, n), (start, len), "n {n}");
                }
            }
        }
    }

    #[test]
    fn distributed_mapping_is_a_permutation() {
        for n_rb in [25usize, 50] {
            let nv = n_vrb_gap1(n_rb);
            let [a, b] = distributed(n_rb, 0, nv, false);
            let mut a2 = a.clone();
            a2.dedup();
            assert_eq!(a2.len(), nv);
            assert!(a.iter().all(|&p| p < n_rb) && b.iter().all(|&p| p < n_rb));
        }
    }

    #[test]
    fn sib1_parses_what_was_written() {
        let b = synth::sib1_bits(&[("260", "03"), ("260", "06")], 0x1234, 0x0AB_CDE1, 20);
        let s = parse_sib1(&b).unwrap();
        assert_eq!(s.plmns, vec![Plmn { mcc: "260".into(), mnc: "03".into() }, Plmn { mcc: "260".into(), mnc: "06".into() }]);
        assert_eq!(s.tac, 0x1234);
        assert_eq!(s.cell_id, 0x0AB_CDE1);
        assert_eq!(s.enb_id, 0x0AB_CDE1 >> 8);
        assert_eq!(s.band, Some(20));
        assert_eq!(s.q_rx_lev_min_dbm, Some(-128));
        assert_eq!(s.p_max_dbm, Some(23));
        assert_eq!(s.sibs, vec![3, 4, 5]);
        assert_eq!(s.si_window_ms, Some(15));
        assert_eq!(s.value_tag, Some(7));
    }

    #[test]
    fn sib1_names_a_band_above_64_in_an_extension() {
        for band in [1, 63, 65, 87, 256] {
            for tdd in [None, Some((2, 7))] {
                let s = parse_sib1(&synth::sib1_bits_tdd(&[("001", "01")], 7, 9, band, tdd)).unwrap();
                assert_eq!((s.band, s.value_tag), (Some(band), Some(7)));
            }
        }
        // cut off before the extension: the band is above 64, and that is all there is to say
        let b = synth::sib1_bits(&[("001", "01")], 7, 9, 87);
        let s = parse_sib1(&b[..b.len() - 24]).unwrap();
        assert_eq!((s.band, s.value_tag), (None, Some(7)));
        // with a list of other bands before it
        let mut b = synth::sib1_bits(&[("001", "01")], 7, 9, 87);
        let at = b.windows(23).rposition(|w| w[..10] == [1, 0, 0, 0, 0, 0, 0, 0, 1, 0]).unwrap() + 10;
        b[at] = 1;
        b.splice(at + 2..at + 2, [0, 0, 1].into_iter().chain([0; 12]));
        assert_eq!(parse_sib1(&b).unwrap().band, Some(87));
    }

    fn cell(ports: usize, n_rb: usize, use_1c: bool) -> synth::Cell {
        synth::Cell {
            pci: 405,
            n_rb,
            ports,
            sfn0: 509,
            sib1: synth::sib1_bits(&[("260", "02")], 0x2B4D, 0x01E_2A33, 20),
            use_1c,
            tdd: None,
            warnings: Vec::new(),
        }
    }

    fn tdd_cell(config: u8, ports: usize, n_rb: usize, use_1c: bool) -> synth::Cell {
        synth::Cell {
            pci: 77,
            n_rb,
            ports,
            sfn0: 311,
            sib1: synth::sib1_bits_tdd(&[("001", "01")], 0x0C1A, 0x09B_3F02, 38, Some((config, 7))),
            use_1c,
            tdd: Some(config),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn sib1_carries_the_tdd_configuration() {
        let b = synth::sib1_bits_tdd(&[("001", "01")], 7, 9, 38, Some((2, 7)));
        let s = parse_sib1(&b).unwrap();
        assert_eq!(s.tdd, Some(TddConfig { subframe_assignment: 2, special_subframe_pattern: 7, frame: "DSUDDDSUDD" }));
        assert_eq!((s.band, s.si_window_ms, s.value_tag), (Some(38), Some(15), Some(7)));
        assert_eq!(parse_sib1(&synth::sib1_bits(&[("001", "01")], 7, 9, 3)).unwrap().tdd, None);
    }

    #[test]
    fn mib_and_sib1_of_tdd_cells() {
        // m_i of subframe 5 is 0 in configuration 2, 2 in 0 and 1 in 6
        for (config, ports, n_rb, use_1c) in [(2u8, 2usize, 50usize, false), (0, 1, 25, false), (6, 2, 25, true), (1, 4, 50, false)] {
            let c = tdd_cell(config, ports, n_rb, use_1c);
            let (x, fs) = synth::downlink(&c, 60, 0.05, 7 + config as u64);
            let info = read(&x, fs, 0.0, None, None).expect("a cell");
            assert!(info.tdd, "configuration {config}: {info:?}");
            let mib = info.mib.clone().unwrap_or_else(|| panic!("no MIB (configuration {config}): {info:?}"));
            assert_eq!((mib.n_rb, mib.ports), (n_rb as u16, ports as u8));
            let sib1 = info.sib1.clone().unwrap_or_else(|| panic!("no SIB1 (configuration {config}): {info:?}"));
            assert_eq!((sib1.tac, sib1.cell_id, sib1.band), (0x0C1A, 0x09B_3F02, Some(38)));
            assert_eq!(sib1.tdd.map(|t| t.subframe_assignment), Some(config));
        }
    }

    #[test]
    fn a_tdd_cell_through_20_msps_with_an_offset_and_frequency_error() {
        let c = tdd_cell(2, 2, 50, false);
        let (x, _) = synth::downlink(&c, 60, 0.05, 21);
        let mut up = resample_poly(&x, 125, 96);
        Mixer::new(3.1e6 + 2370.0, 20e6).process(&mut up);
        let info = read(&up, 20e6, -3.1e6, None, None).expect("a cell");
        assert_eq!((info.pci, info.tdd), (77, true));
        assert!((info.cfo_hz + 2370.0).abs() < 100.0, "{}", info.cfo_hz);
        assert_eq!(info.sib1.and_then(|s| s.tdd).map(|t| t.frame), Some("DSUDDDSUDD"));
    }

    #[test]
    fn mib_and_sib1_of_synthetic_cells() {
        for (ports, n_rb, use_1c) in [(1, 25, false), (2, 50, false), (4, 25, true), (2, 50, true)] {
            let c = cell(ports, n_rb, use_1c);
            let (x, fs) = synth::downlink(&c, 50, 0.05, 3);
            let info = read(&x, fs, 0.0, Some(c.pci), None).expect("a cell");
            let mib = info.mib.clone().unwrap_or_else(|| panic!("no MIB ({ports} ports, {n_rb} RB): {info:?}"));
            assert_eq!((mib.n_rb, mib.ports), (n_rb as u16, ports as u8));
            let sib1 = info.sib1.clone().unwrap_or_else(|| panic!("no SIB1 ({ports} ports, {n_rb} RB, 1C {use_1c}): {info:?}"));
            assert_eq!(sib1.tac, 0x2B4D);
            assert_eq!(sib1.cell_id, 0x01E_2A33);
            assert_eq!(sib1.plmns[0].mnc, "02");
        }
    }

    #[test]
    fn the_broadcast_channels_constellation() {
        // one, two and four ports: transmit diversity combined, each point against what its channel gave it
        let mer = |ports: usize, noise: f32| {
            let c = cell(ports, 25, false);
            let (x, fs) = synth::downlink(&c, 50, noise, 3);
            let info = read(&x, fs, 0.0, Some(c.pci), None).expect("a cell");
            let k = info.constellation.unwrap_or_else(|| panic!("no constellation ({ports} ports, noise {noise})"));
            assert_eq!((k.modulation, k.ideal.len()), ("qpsk", 8));
            k.mer_db
        };
        for ports in [1, 2, 4] {
            let (clean, noisy) = (mer(ports, 0.02), mer(ports, 0.1));
            assert!(clean > 20.0 && noisy < clean - 6.0 && noisy > 4.0, "{ports} ports: {clean} {noisy}");
        }
    }

    #[test]
    fn reference_signal_measurements() {
        // port 0's reference signals have unit power through a channel of gain 1: SINR 1/(2σ²) at any sample rate
        for (noise, want) in [(0.1f32, 17.0f32), (0.2, 11.0)] {
            for c in [cell(2, 25, false), tdd_cell(2, 2, 25, false)] {
                let (x, fs) = synth::downlink(&c, 80, noise, 9);
                let k = crate::lte::decode_near(&x, fs, 800e6, 0.0, 0.0).expect("a carrier");
                let m = k.cells.iter().find(|m| m.pci == c.pci).expect("the cell");
                let sinr = m.sinr_db.expect("SINR");
                assert!((sinr - want).abs() < 1.5, "noise {noise}, TDD {}: SINR {sinr} dB, not {want}", c.tdd.is_some());
                let rsrq = m.rsrq_db.expect("RSRQ");
                assert!((-12.0..-3.0).contains(&rsrq), "noise {noise}: RSRQ {rsrq} dB");
                assert_eq!(m.rsrp_db, Some(0.0));
            }
        }
        // a second cell 6 dB weaker, from another site (its frames start 130 µs later), on other subcarriers and with
        // the other PSS
        let (a, fs) = synth::downlink(&cell(2, 25, false), 80, 0.05, 4);
        let (b, _) = synth::downlink(&synth::Cell { pci: 211, ..cell(1, 25, false) }, 80, 0.0, 5);
        let x: Vec<Complex32> = a.iter().enumerate().map(|(i, a)| a + i.checked_sub(1000).map_or(Complex32::default(), |j| b[j] * 0.5)).collect();
        let y = to_lte_rate(&x, fs, 0.0);
        let mut cells = crate::lte::cells(&y);
        cells.sort_by(|a, b| b.above_db.total_cmp(&a.above_db));
        // under a cell 6 dB stronger the weak one's SSS hardly votes: its identity is given here, its timing is found
        let weak = cells.iter_mut().find(|c| c.n2 == 1).expect("the weak cell's PSS");
        assert_eq!(weak.pos, 835 + 250);
        weak.pci = 211;
        measure(&y, &mut cells);
        let rsrp = |pci: u16| cells.iter().find(|m| m.pci == pci).and_then(|m| m.rsrp_db).unwrap_or_else(|| panic!("{pci}: {cells:?}"));
        assert_eq!(rsrp(405), 0.0);
        assert!((rsrp(211) + 6.0).abs() < 1.0, "{}", rsrp(211));
        let rsrq: Vec<f32> = [405, 211].iter().map(|p| cells.iter().find(|m| m.pci == *p).unwrap().rsrq_db.unwrap()).collect();
        // each against the power in its own symbols, which hold other parts of the strong cell's subframes
        assert!((rsrq[0] - rsrq[1] - 6.0).abs() < 1.5, "{rsrq:?}");
    }

    #[test]
    fn a_20_mhz_carrier_through_20_msps() {
        let c = cell(2, 100, true);
        let (x, fs) = synth::downlink(&c, 40, 0.05, 11);
        assert_eq!(fs, 23.04e6);
        let down = resample_poly(&x, 125, 144);
        let info = read(&down, 20e6, 0.0, None, None).expect("a cell");
        assert_eq!(info.mib.map(|m| m.n_rb), Some(100));
        assert_eq!(info.sib1.map(|s| s.tac), Some(0x2B4D));
    }

    #[test]
    fn sib1_through_20_msps_with_an_offset_and_frequency_error() {
        let c = cell(2, 50, false);
        let (x, fs) = synth::downlink(&c, 60, 0.05, 5);
        let mut up = resample_poly(&x, 125, 96);
        Mixer::new(-2.5e6 - 1830.0, 20e6).process(&mut up);
        let info = read(&up, 20e6, 2.5e6, None, None).expect("a cell");
        assert_eq!(info.pci, 405);
        assert!((info.cfo_hz - 1830.0).abs() < 100.0, "{}", info.cfo_hz);
        let sib1 = info.sib1.expect("SIB1");
        assert_eq!(sib1.tac, 0x2B4D);
        let _ = fs;
    }

    #[test]
    fn a_busy_carrier_is_found_wherever_the_capture_starts() {
        // every resource block sends data as strong as the PSS: how far that stands out depends on the data it meets
        let c = synth::Cell { pci: 123, ..cell(2, 50, true) };
        let (x, fs) = synth::downlink(&c, 280, 0.2, 9);
        let n = (0.08 * fs) as usize;
        let mut weakest = f32::MAX;
        for k in 0..15 {
            let at = (k as f64 * 0.01337 * fs) as usize;
            let w = &x[at..at + n];
            weakest = weakest.min(crate::lte::pss_strength(w, fs, 0.0, 0.06));
            let found = crate::lte::decode_near(w, fs, 806e6, 0.0, 0.0).unwrap_or_else(|| panic!("no carrier in window {k}"));
            assert_eq!(found.cells.first().map(|c| c.pci), Some(123), "window {k}: {:?}", found.cells);
        }
        assert!(weakest < 63.0, "{weakest}: not busy enough to test anything");
        // and noise is no carrier
        let mut rng = synth::Rng(5);
        let noise: Vec<Complex32> = (0..n).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert!(crate::lte::decode_near(&noise, fs, 806e6, 0.0, 200e3).is_none());
    }

    #[test]
    fn cells_of_the_450_mhz_bands() {
        // the three bands lie over each other: the frequency gives a guess, SIB1 the band, and that the EARFCN
        for (band, n_rb, down, mhz, guess, earfcn) in [
            (31u16, 6usize, 12usize, 463.2, ("B31", 9877u32), 9877u32),
            (31, 15, 24, 464.0, ("B31", 9885), 9885),
            (31, 25, 48, 465.0, ("B31", 9895), 9895),
            (72, 15, 24, 463.5, ("B31", 9880), 68961),
            (73, 25, 48, 463.5, ("B31", 9880), 69021),
        ] {
            let c = synth::Cell { pci: 123, sib1: synth::sib1_bits(&[("001", "01")], 0x2B4D, 0x01E_2A33, band), ..cell(1, n_rb, false) };
            let (x, _) = synth::downlink(&c, 80, 0.1, 13);
            let mut up = resample_poly(&x, 125, down);
            // the capture is centred 1.3 MHz above the carrier, and the radio's clock is off by 400 Hz
            Mixer::new(1.3e6 + 400.0, 20e6).process(&mut up);
            let half = n_rb as f64 * 90e3;
            let mut found = crate::lte::carriers_in(&up, 20e6, mhz * 1e6 + 1.3e6, -1.3e6 - half, -1.3e6 + half);
            let k = found.first_mut().unwrap_or_else(|| panic!("no carrier (B{band}, {n_rb} RB)"));
            assert_eq!((k.band.as_deref(), k.earfcn, k.cells[0].pci), (Some(guess.0), Some(guess.1), 123));
            k.cell = read(&up, 20e6, -1.3e6, Some(123), None);
            let info = k.cell.as_ref().expect("a cell");
            assert_eq!(info.mib.as_ref().map(|m| m.n_rb), Some(n_rb as u16));
            assert_eq!(info.sib1.as_ref().map(|s| (s.tac, s.band)), Some((0x2B4D, Some(band))), "{n_rb} RB: {info:?}");
            k.settle_band();
            assert_eq!((k.band.clone(), k.earfcn), (Some(format!("B{band}")), Some(earfcn)));
        }
    }
}
