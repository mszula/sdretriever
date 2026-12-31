//! C-V2X: cars and roadside units that talk to each other over LTE's sidelink (PC5) on 5.9 GHz, in the mode that needs
//! no network (3GPP Release 14, transmission mode 4). It carries the messages 802.11p carries (v2x.rs), in North
//! America and China instead of it.
//!
//! The channel, 10 or 20 MHz wide, is cut into subframes of 1 ms and across into subchannels, as a rule of 10 resource
//! blocks (1.8 MHz). A station sends one block of data in one subframe on one or more subchannels: two resource blocks
//! of control (PSCCH, TS 36.211 9.4) and right above them the data (PSSCH, 9.3). Both are SC-FDMA, 15 kHz between
//! subcarriers, in 14 symbols: four of reference signals (2, 5, 8, 11), nine of data and a silent one at the end. The
//! control holds an SCI (format 1, TS 36.212 5.4.3): where, how and when again the data is sent, with a CRC of 16 bits.
//! A signal is called C-V2X only when that CRC holds. The same CRC seeds the data's scrambling and reference signals.
//! The data is turbo coded, with a CRC of 24 bits, and may come twice, the second time with other parity bits.
//!
//! Everybody keeps the time of GNSS, which a capture does not know, and the sidelink's own synchronisation signals are
//! rare. So the subframes are found by their shape: thirteen cyclic prefixes at the symbols' distances, with silence
//! before and after them. A base station's downlink has no such silences. Within a subframe the control is looked for
//! from every subcarrier up, by its reference signal, so neither the channel's middle nor the radio's error in whole
//! subcarriers matters.
//!
//! Above the turbo code come MAC (TS 36.321 6.1.6), RLC (36.322, unacknowledged mode) and PDCP (36.323 6.2.10) and then
//! the network header and message, which v2x.rs reads. What is ciphered at PDCP is left alone. The addresses of layer 2
//! only tell stations apart within a capture and stay in this module.

use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::constellation;
use crate::filter::resample_poly;
use crate::lte_cell::gold;
use crate::turbo;
use crate::v2x::{Heard, Report};

const SYMBOLS: usize = 14;
/// Symbols with reference signals, two a slot, and those with data. The last of them is counted by the coding but not
/// sent.
const DMRS: [usize; 4] = [2, 5, 8, 11];
const DATA: [usize; 10] = [0, 1, 3, 4, 6, 7, 9, 10, 12, 13];
/// Subcarriers of the control channel, two resource blocks.
const PSCCH: usize = 24;
/// Its reference signal's phases in eighths of a turn (TS 36.211 Table 5.5.1.2-2, group 8), before the cyclic shift.
const PHI: [i8; PSCCH] = [-3, 1, 3, -3, 1, -1, -3, 3, -3, 3, -1, -1, -1, -1, 1, -3, -3, -3, 1, -3, -3, -3, 1, -3];
/// The least coherence of a control channel's reference signal. Noise gets there once in some fifty subframes, a
/// station whose control is as strong as the noise has 0.5.
const COHERENT: f32 = 0.35;
/// The most control channels looked at in a subframe: 20 MHz has room for ten.
const MOST: usize = 14;

/// After as many packets a capture is left: on a full channel that is a tenth of a second or more, in which everybody
/// has spoken, and the rest would keep the app waiting.
const ENOUGH: u32 = 600;

/// Sizes of the data in resource blocks that a pool with the control next to it leads to, and the bits it holds with
/// each I_TBS from 0 to 26 (TS 36.213 Table 7.1.7.2.1-1).
const PRBS: [usize; 23] = [3, 4, 8, 10, 12, 16, 18, 20, 27, 32, 36, 40, 45, 48, 50, 54, 60, 64, 72, 75, 81, 90, 96];
const TBS: [[u32; 23]; 27] = [
    [56, 88, 208, 256, 328, 424, 488, 536, 744, 872, 1000, 1096, 1256, 1320, 1384, 1480, 1672, 1800, 1992, 2088, 2280, 2536, 2664],
    [88, 144, 256, 344, 424, 568, 632, 712, 968, 1160, 1288, 1416, 1608, 1736, 1800, 1992, 2152, 2344, 2600, 2728, 2984, 3240, 3496],
    [144, 176, 328, 424, 520, 696, 776, 872, 1192, 1416, 1608, 1800, 2024, 2152, 2216, 2408, 2664, 2856, 3240, 3368, 3624, 4008, 4264],
    [176, 208, 440, 568, 680, 904, 1032, 1160, 1544, 1864, 2088, 2344, 2600, 2792, 2856, 3112, 3496, 3752, 4264, 4392, 4776, 5352, 5544],
    [208, 256, 552, 696, 840, 1128, 1288, 1416, 1928, 2280, 2600, 2856, 3240, 3496, 3624, 3880, 4264, 4584, 5160, 5352, 5736, 6456, 6968],
    [224, 328, 680, 872, 1032, 1384, 1544, 1736, 2344, 2792, 3112, 3496, 4008, 4264, 4392, 4776, 5352, 5736, 6200, 6712, 7224, 7992, 8504],
    [256, 392, 808, 1032, 1224, 1672, 1864, 2088, 2792, 3368, 3752, 4136, 4776, 4968, 5160, 5736, 6200, 6712, 7480, 7736, 8504, 9528, 9912],
    [328, 472, 968, 1224, 1480, 1928, 2216, 2472, 3368, 3880, 4392, 4968, 5544, 5992, 6200, 6712, 7224, 7736, 8760, 9144, 9912, 11064, 11832],
    [392, 536, 1096, 1384, 1672, 2216, 2536, 2792, 3752, 4584, 4968, 5544, 6200, 6712, 6968, 7480, 8504, 9144, 9912, 10680, 11448, 12576, 13536],
    [456, 616, 1256, 1544, 1864, 2536, 2856, 3112, 4264, 5160, 5736, 6200, 6968, 7480, 7992, 8504, 9528, 10296, 11448, 11832, 12960, 14112, 15264],
    [504, 680, 1384, 1736, 2088, 2792, 3112, 3496, 4776, 5736, 6200, 6968, 7992, 8504, 8760, 9528, 10680, 11448, 12576, 12960, 14112, 15840, 16992],
    [584, 776, 1608, 2024, 2408, 3240, 3624, 4008, 5544, 6456, 7224, 7992, 9144, 9528, 9912, 11064, 12216, 12960, 14688, 15264, 16416, 18336, 19080],
    [680, 904, 1800, 2280, 2728, 3624, 4136, 4584, 6200, 7224, 8248, 9144, 10296, 11064, 11448, 12216, 13536, 14688, 16416, 16992, 18336, 20616, 22152],
    [744, 1000, 2024, 2536, 3112, 4136, 4584, 5160, 6968, 8248, 9144, 10296, 11448, 12216, 12960, 14112, 15264, 16416, 18336, 19080, 20616, 22920, 24496],
    [840, 1128, 2280, 2856, 3496, 4584, 5160, 5736, 7736, 9144, 10296, 11448, 12960, 13536, 14112, 15264, 16992, 18336, 20616, 21384, 22920, 25456, 27376],
    [904, 1224, 2472, 3112, 3624, 4968, 5544, 6200, 8248, 9912, 11064, 12216, 13536, 14688, 15264, 16416, 18336, 19848, 22152, 22920, 24496, 27376, 29296],
    [968, 1288, 2600, 3240, 3880, 5160, 5992, 6456, 8760, 10296, 11832, 12960, 14688, 15840, 16416, 17568, 19848, 20616, 23688, 24496, 26416, 29296, 31704],
    [1064, 1416, 2856, 3624, 4392, 5736, 6456, 7224, 9912, 11448, 12960, 14688, 16416, 17568, 18336, 19848, 21384, 22920, 26416, 27376, 29296, 32856, 35160],
    [1160, 1544, 3112, 4008, 4776, 6200, 7224, 7992, 10680, 12576, 14112, 15840, 17568, 19080, 19848, 21384, 23688, 25456, 28336, 29296, 31704, 35160, 37888],
    [1288, 1736, 3496, 4264, 5160, 6968, 7736, 8504, 11448, 13536, 15264, 16992, 19080, 20616, 21384, 22920, 25456, 27376, 30576, 32856, 35160, 39232, 40576],
    [1384, 1864, 3752, 4584, 5544, 7480, 8248, 9144, 12576, 14688, 16992, 18336, 20616, 22152, 22920, 25456, 28336, 29296, 34008, 35160, 37888, 42368, 45352],
    [1480, 1992, 4008, 4968, 5992, 7992, 9144, 9912, 13536, 15840, 18336, 19848, 22920, 24496, 25456, 27376, 30576, 31704, 36696, 37888, 40576, 45352, 48936],
    [1608, 2152, 4264, 5352, 6456, 8504, 9528, 10680, 14688, 16992, 19080, 21384, 24496, 25456, 27376, 29296, 32856, 34008, 39232, 40576, 43816, 48936, 51024],
    [1736, 2280, 4584, 5736, 6968, 9144, 10296, 11448, 15264, 18336, 20616, 22920, 25456, 27376, 28336, 30576, 34008, 36696, 40576, 43816, 46888, 51024, 55056],
    [1800, 2408, 4968, 5992, 7224, 9912, 11064, 12216, 16416, 19848, 22152, 24496, 27376, 29296, 30576, 32856, 36696, 39232, 43816, 45352, 48936, 55056, 59256],
    [1864, 2536, 5160, 6200, 7480, 10296, 11448, 12576, 16992, 20616, 22920, 25456, 28336, 30576, 31704, 34008, 37888, 40576, 45352, 46888, 51024, 57336, 61664],
    [2216, 2984, 5992, 7480, 8760, 11832, 13536, 14688, 19848, 23688, 26416, 29296, 32856, 35160, 36696, 40576, 43816, 46888, 52752, 55056, 59256, 66592, 71112],
];

/// Pools with the control next to its data (SL-CommResourcePoolV2X in TS 36.331): resource blocks a subchannel, and how
/// many subchannels. The first two are what is on the air, in 20 and in 10 MHz.
fn pools() -> Vec<(usize, usize)> {
    let mut out = vec![(10, 10), (10, 5)];
    for size in [5, 6, 10, 15, 20, 25, 50, 75, 100] {
        for count in [1, 3, 5, 8, 10, 15, 20] {
            if size * count <= 100 && !out.contains(&(size, count)) {
                out.push((size, count));
            }
        }
    }
    out
}

/// Bits of the SCI's field for the frequency resource.
fn riv_bits(count: usize) -> usize {
    let values = count * (count + 1) / 2;
    (usize::BITS - (values - 1).leading_zeros()) as usize
}

/// How many subchannels a resource indication value stands for in a pool of `count`, and where the block's other
/// transmission starts.
fn riv(value: usize, count: usize) -> Option<(usize, usize)> {
    let (a, b) = (value / count + 1, value % count);
    let (length, start) = if a + b <= count { (a, b) } else { (count + 2 - a, count - 1 - b) };
    (length >= 1 && length + start <= count).then_some((length, start))
}

/// The most resource blocks up to `n` that SC-FDMA takes: products of 2, 3 and 5.
fn smooth(n: usize) -> usize {
    let whole = |mut m: usize| {
        for p in [2, 3, 5] {
            while m % p == 0 {
                m /= p;
            }
        }
        m == 1
    };
    (1..=n).rev().find(|&m| whole(m)).unwrap_or(0)
}

/// One reading of an SCI: what it says depends on the pool, which is agreed on beforehand and not sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Grant {
    pool: (usize, usize),
    prb: usize,
    mcs: usize,
    /// Milliseconds between the block's two transmissions, 0 when there is one.
    gap: usize,
    again: bool,
}

impl Grant {
    /// Bits of the data, and bits a symbol (TS 36.213 Table 8.6.1-1, at most 16QAM).
    fn block(&self) -> Option<(usize, usize)> {
        let (tbs, q) = match self.mcs {
            0..=10 => (self.mcs, 2),
            11..=20 => (self.mcs - 1, 4),
            21..=28 => (self.mcs - 2, 4),
            _ => return None,
        };
        let column = PRBS.iter().position(|&p| p == self.prb)?;
        Some((TBS[tbs][column] as usize, q))
    }
}

/// An SCI whose CRC held.
#[derive(Clone, Copy, Debug)]
struct Sci {
    bits: u32,
    /// The CRC's bits as a number: the seed of everything about the data.
    id: u32,
}

impl Sci {
    /// Every way to read it, the usual pools first. The fields: priority (3), reservation (4), the frequency resource,
    /// gap (4), MCS (5), first or second transmission (1), then zeros up to 32 bits.
    fn grants(&self) -> Vec<Grant> {
        let mut out: Vec<Grant> = Vec::new();
        for pool in pools() {
            let (size, count) = pool;
            let n = riv_bits(count);
            let field = |at: usize, len: usize| (self.bits as u64 >> (32 - at - len)) as usize & ((1 << len) - 1);
            let Some((length, _)) = riv(field(7, n), count) else { continue };
            let (gap, mcs, again) = (field(7 + n, 4), field(11 + n, 5), field(16 + n, 1) == 1);
            let g = Grant { pool, prb: smooth((length * size).saturating_sub(2)), mcs, gap, again };
            let zeros = field(17 + n, 15 - n) == 0 && (gap > 0 || !again);
            let same = |o: &Grant| (o.prb, o.mcs, o.gap, o.again) == (g.prb, g.mcs, g.gap, g.again);
            if zeros && g.block().is_some() && !out.iter().any(same) {
                out.push(g);
            }
        }
        out
    }
}

/// The stream the subframes are read from: 24 samples for 25 of the capture's, 19.2 MS/s from 20 or 9.6 from 10.
struct Reader {
    /// Samples a symbol, without its prefix: 1280 or 640.
    n: usize,
    fft: std::sync::Arc<dyn Fft<f32>>,
    /// For each bin, what takes back the half prefix a window begins early.
    early: Vec<Complex32>,
    /// The control's reference signal, neighbour times neighbour.
    steps: Vec<Complex32>,
    /// The control's scrambling.
    scramble: Vec<u8>,
    inverse: BTreeMap<usize, std::sync::Arc<dyn Fft<f32>>>,
    planner: FftPlanner<f32>,
}

/// A subframe as 14 rows of bins, the lowest frequency first.
type Grid = Vec<Vec<Complex32>>;

/// Where a symbol's body begins, in samples from the start of the subframe.
fn body(l: usize, n: usize) -> usize {
    let (long, short) = (n * 160 / 2048, n * 144 / 2048);
    l / 7 * (n * 15 / 2) + long + l % 7 * (n + short)
}

fn reference() -> Vec<Complex32> {
    PHI.iter().map(|&p| Complex32::from_polar(1.0, p as f32 * PI / 4.0)).collect()
}

impl Reader {
    fn new(n: usize) -> Self {
        let mut planner = FftPlanner::new();
        let r = reference();
        let half = (n * 144 / 2048 / 2) as f32;
        Self {
            n,
            fft: planner.plan_fft_forward(n),
            early: (0..n).map(|b| Complex32::from_polar(1.0 / (n as f32).sqrt(), TAU * (b as f32 - (n / 2) as f32) * half / n as f32)).collect(),
            steps: r.windows(2).map(|w| w[0].conj() * w[1]).collect(),
            scramble: gold(510, 2 * PSCCH * DATA.len()),
            inverse: BTreeMap::new(),
            planner,
        }
    }

    /// The subframe that begins near sample `at` of the capture.
    fn grid(&self, iq: &[Complex32], at: usize) -> Grid {
        let n = self.n;
        // whole steps of the resampling before it, some more behind
        let before = 25 * n / 128;
        let piece: Vec<Complex32> = (0..2 * before + n * 15 * 25 / 24)
            .map(|i| (at + i).checked_sub(before).and_then(|k| iq.get(k)).copied().unwrap_or_default())
            .collect();
        let mut z = resample_poly(&piece, 24, 25);
        let start = before * 24 / 25;
        // the finer place, where the prefixes match best, and by how much the frequencies miss the bins
        let cp = n * 144 / 2048;
        let reach = cp / 6;
        let prefixes = |d: usize| -> Complex32 {
            (0..SYMBOLS - 1)
                .map(|l| {
                    let from = start + body(l, n) - cp + d - reach;
                    z[from..from + cp].iter().zip(&z[from + n..from + n + cp]).map(|(a, b)| a * b.conj()).sum::<Complex32>()
                })
                .sum()
        };
        let (d, c) = (0..=2 * reach).map(|d| (d, prefixes(d))).max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr())).unwrap();
        let turn = Complex32::from_polar(1.0, c.arg() / n as f32);
        let mut w = Complex32::new(1.0, 0.0);
        for (i, v) in z.iter_mut().enumerate() {
            if i % 512 == 0 {
                w = Complex32::from_polar(1.0, (c.arg() as f64 / n as f64 * i as f64) as f32);
            }
            *v *= w;
            w *= turn;
        }
        (0..SYMBOLS)
            .map(|l| {
                let from = start + body(l, n) + d - reach - cp / 2;
                let mut y = z[from..from + n].to_vec();
                self.fft.process(&mut y);
                y.rotate_right(n / 2);
                y.iter_mut().zip(&self.early).for_each(|(v, e)| *v *= e);
                y
            })
            .collect()
    }

    fn inverse(&mut self, m: usize) -> std::sync::Arc<dyn Fft<f32>> {
        let planner = &mut self.planner;
        self.inverse.entry(m).or_insert_with(|| planner.plan_fft_inverse(m)).clone()
    }

    /// Control channels in a subframe by their reference signal: the lowest subcarrier and the cyclic shift, a quarter
    /// turn each, the clearest first.
    fn controls(&self, y: &Grid) -> Vec<(usize, usize)> {
        let n = self.n;
        // what is common to all four symbols: each subcarrier against the next
        let mut p = vec![Complex32::default(); n];
        let mut e = vec![0f32; n];
        for l in DMRS {
            for b in 0..n - 1 {
                p[b] += y[l][b] * y[l][b + 1].conj();
                e[b] += (y[l][b].norm_sqr() + y[l][b + 1].norm_sqr()) / 2.0;
            }
        }
        let last = PSCCH - 1;
        let at = |k: usize| -> (f32, Complex32) {
            let d: Complex32 = p[k..k + last].iter().zip(&self.steps).map(|(a, b)| a * b).sum();
            (d.norm() / e[k..k + last].iter().sum::<f32>().max(1e-20), d)
        };
        let all: Vec<(f32, Complex32)> = (0..n - PSCCH).map(at).collect();
        let mut out: Vec<(f32, usize, usize)> = Vec::new();
        for (k, (c, d)) in all.iter().enumerate() {
            let around = &all[k.saturating_sub(4)..(k + 5).min(all.len())];
            if *c > COHERENT && around.iter().all(|a| a.0 <= *c) {
                let quarter = (-d.arg() / (PI / 2.0)).round().rem_euclid(4.0) as usize % 4;
                out.push((*c, k, quarter));
            }
        }
        out.sort_by(|a, b| b.0.total_cmp(&a.0));
        out.truncate(MOST);
        out.into_iter().map(|(_, k, q)| (k, q)).collect()
    }
}

/// The channel over a transmission's subcarriers.
struct Channel {
    /// For each slot, half of `turn` after its first reference symbol.
    h: [Vec<Complex32>; 2],
    /// The phase's turn over the three symbols between two reference symbols, known up to whole turns.
    turn: f32,
    noise: f32,
}

impl Channel {
    /// The phase's turn from one symbol to the next: between reference symbols it may have made a third of a turn a
    /// symbol more, or two. The likest to `like` first.
    fn turns(&self, like: f32) -> [f32; 3] {
        let mut t = [0, 1, 2].map(|k| (self.turn + TAU * k as f32) / 3.0);
        let off = |v: &f32| ((v - like + PI).rem_euclid(TAU) - PI).abs();
        t.sort_by(|a, b| off(a).total_cmp(&off(b)));
        t
    }
}

/// The channel from the four reference symbols of a transmission from bin `at` up, each compared with what was sent.
fn channel(y: &Grid, at: usize, sent: &[Vec<Complex32>]) -> Channel {
    let m = sent[0].len();
    let raw: Vec<Vec<Complex32>> = DMRS.iter().zip(sent).map(|(&l, r)| y[l][at..at + m].iter().zip(r).map(|(a, b)| a * b.conj()).collect()).collect();
    let across: Complex32 = (0..m).map(|k| raw[1][k] * raw[0][k].conj() + raw[3][k] * raw[2][k].conj()).sum();
    let turn = across.arg();
    let half = Complex32::from_polar(0.5, turn / 2.0);
    let mean: Vec<Vec<Complex32>> = (0..2).map(|s| (0..m).map(|k| raw[2 * s][k] * half + raw[2 * s + 1][k] * half.conj()).collect()).collect();
    // timing makes a slope of phase along the subcarriers: off before they are averaged with their neighbours
    let slope: Complex32 = mean.iter().map(|v| v.windows(2).map(|w| w[1] * w[0].conj()).sum::<Complex32>()).sum();
    let slope = slope.arg();
    let reach = if m <= PSCCH { 5 } else { 7 };
    let mut noise = 0f32;
    let h = [0, 1].map(|s| {
        let flat: Vec<Complex32> = mean[s].iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, -slope * k as f32)).collect();
        (0..m)
            .map(|k| {
                // about as many on both sides, or the ends would lean
                let r = reach.min(k + 2).min(m - k + 1);
                let (lo, hi) = (k.saturating_sub(r), (k + r + 1).min(m));
                let v = flat[lo..hi].iter().sum::<Complex32>() / (hi - lo) as f32;
                // the mean of two symbols has half the noise, and part of it is in the average as well
                noise += (flat[k] - v).norm_sqr() * 2.0 / (1.0 - 1.0 / (hi - lo) as f32);
                v * Complex32::from_polar(1.0, slope * k as f32)
            })
            .collect::<Vec<_>>()
    });
    Channel { h, turn, noise: (noise / (2 * m) as f32).max(1e-20) }
}

impl Reader {
    /// The soft bits of a transmission in the order of its coding, with the points they were read from. `turn` is the
    /// phase's turn from one symbol to the next, `q` the bits a symbol.
    fn soft(&mut self, y: &Grid, at: usize, c: &Channel, turn: f32, q: usize, scramble: &[u8]) -> (Vec<f32>, Vec<Complex32>) {
        let m = c.h[0].len();
        let ifft = self.inverse(m);
        let mut out = vec![0f32; m * DATA.len() * q];
        let mut points = Vec::with_capacity(m * (DATA.len() - 1));
        for (j, &l) in DATA.iter().enumerate().take(DATA.len() - 1) {
            let s = l / 7;
            let phase = Complex32::from_polar(1.0, turn * (l as f32 - DMRS[2 * s] as f32) - c.turn / 2.0);
            let mut gain = 0f32;
            let mut z: Vec<Complex32> = (0..m)
                .map(|k| {
                    let h = c.h[s][k] * phase;
                    let p = h.norm_sqr();
                    gain += p / (p + c.noise);
                    y[l][at + k] * h.conj() / (p + c.noise)
                })
                .collect();
            gain = (gain / m as f32).clamp(1e-3, 0.999);
            ifft.process(&mut z);
            let scale = 1.0 / ((m as f32).sqrt() * gain);
            // what is left around each point
            let sure = gain / (1.0 - gain);
            for (i, v) in z.iter().enumerate() {
                let v = v * scale;
                points.push(v);
                let bits: [f32; 4] = if q == 2 {
                    let a = 2.0 * std::f32::consts::SQRT_2 * sure;
                    [v.re * a, v.im * a, 0.0, 0.0]
                } else {
                    let (a, two) = (4.0 / 10f32.sqrt() * sure, 2.0 / 10f32.sqrt());
                    [v.re * a, v.im * a, (two - v.re.abs()) * a, (two - v.im.abs()) * a]
                };
                for (b, v) in bits.iter().take(q).enumerate() {
                    // the interleaver fills symbol after symbol, the code runs across them
                    let flip = scramble[(j * m + i) * q + b] == 1;
                    out[(i * DATA.len() + j) * q + b] = if flip { -v } else { *v };
                }
            }
        }
        (out, points)
    }

    /// The SCI of a control channel, and the phase's turn from symbol to symbol, which the data shares. The turn comes
    /// from where the channel's middle is, so everybody's is about the same, and `like` is one of theirs.
    fn control(&mut self, y: &Grid, at: usize, quarter: usize, like: f32) -> Option<(Sci, f32)> {
        let r: Vec<Complex32> = reference().iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, (k * quarter % 4) as f32 * PI / 2.0)).collect();
        let c = channel(y, at, &[r.clone(), r.clone(), r.clone(), r]);
        let scramble = std::mem::take(&mut self.scramble);
        let positions = turbo::conv_positions(48, 2 * PSCCH * DATA.len());
        // the CRC knows which of the three it is
        let found = c.turns(like).into_iter().find_map(|turn| {
            let (llr, _) = self.soft(y, at, &c, turn, 2, &scramble);
            let mut streams = [vec![0f32; 48], vec![0f32; 48], vec![0f32; 48]];
            turbo::gather(&llr, &positions, &mut streams);
            let bits = turbo::conv_decode(&streams);
            let (said, crc) = (turbo::value_of(&bits[..32]), turbo::value_of(&bits[32..]));
            // the last six bits are zeros in every pool
            if turbo::crc16(&bits[..32]) != crc || said == 0 || said & 0x3F != 0 {
                return None;
            }
            // and the whole of what was received has to be this SCI, not only its CRC
            let coded = turbo::conv_encode(&bits);
            let (mut agree, mut all) = (0f32, 0f32);
            for (v, &(s, i)) in llr.iter().zip(&positions) {
                agree += if coded[s][i] == 0 { *v } else { -v };
                all += v.abs();
            }
            (agree > 0.45 * all).then_some((Sci { bits: said, id: crc }, turn))
        });
        self.scramble = scramble;
        found.filter(|(s, _)| !s.grants().is_empty())
    }
}

/// The largest prime below `m`: the length of a reference signal's Zadoff-Chu sequence.
fn prime_below(m: usize) -> usize {
    (2..m).rev().find(|&n| (2..).take_while(|d| d * d <= n).all(|d| n % d != 0)).unwrap_or(2)
}

/// The groups of the data's reference signals (TS 36.211 5.5.1 with 9.8), four a subframe: they hop with every one of
/// them, by a sequence the SCI's CRC seeds that begins again after ten subframes.
fn groups(id: u32) -> Vec<[usize; 4]> {
    let c = gold(id / 30, 8 * 40);
    let hop = |slot: usize| (0..8).map(|i| (c[8 * slot + i] as usize) << i).sum::<usize>();
    (0..10).map(|ten| std::array::from_fn(|j| (hop(4 * ten + j) + (id / 16) as usize) % 30)).collect()
}

/// The root of a group's Zadoff-Chu sequence of a length.
fn root(group: usize, length: usize) -> usize {
    ((length * (group + 1)) as f64 / 31.0 + 0.5) as usize
}

/// The data's four reference signals on `m` subcarriers.
fn data_reference(id: u32, ten: usize, m: usize) -> Vec<Vec<Complex32>> {
    let length = prime_below(m);
    let shift = TAU * (id / 2 % 8) as f32 / 12.0;
    let zc = |q: usize, n: usize| -> Complex32 {
        let k = n % length;
        Complex32::from_polar(1.0, -PI * ((q * k * (k + 1)) % (2 * length)) as f32 / length as f32)
    };
    groups(id)[ten]
        .iter()
        .enumerate()
        .map(|(j, &group)| {
            let q = root(group, length);
            let sign = if id % 2 == 1 && j % 2 == 1 { -1.0 } else { 1.0 };
            (0..m).map(|n| zc(q, n) * Complex32::from_polar(sign, shift * n as f32)).collect()
        })
        .collect()
}

/// Which size of data, and which subframe of ten, the reference signals above a control channel fit: neighbouring
/// subcarriers of a Zadoff-Chu sequence differ by a turn that grows evenly, so each is one frequency to look for.
/// All the sizes have to be looked at, because the sequences of one group are alike in every length.
fn data_at(y: &Grid, at: usize, id: u32, prbs: &[usize]) -> Option<(usize, usize)> {
    let mut best = (0f32, 0, 0);
    let groups = groups(id);
    for &prb in prbs {
        let m = 12 * prb;
        let Some(top) = at.checked_add(m).filter(|&t| t <= y[0].len()) else { continue };
        let length = prime_below(m);
        let p: Vec<Vec<Complex32>> = DMRS.iter().map(|&l| y[l][at..top].windows(2).map(|w| w[0] * w[1].conj()).collect()).collect();
        let e: f32 = p.iter().flatten().map(|v| v.norm()).sum::<f32>().max(1e-20);
        for (ten, groups) in groups.iter().enumerate() {
            let mut d = Complex32::default();
            for (p, &group) in p.iter().zip(groups) {
                let q = root(group, length);
                let step = Complex32::from_polar(1.0, -TAU * q as f32 / length as f32);
                let mut w = Complex32::new(1.0, 0.0);
                for (n, v) in p.iter().enumerate() {
                    if n % 128 == 0 {
                        w = Complex32::from_polar(1.0, -TAU * ((q * (n + 1)) % length) as f32 / length as f32);
                    }
                    d += v * w;
                    w *= step;
                }
            }
            // against what noise alone gives with as many subcarriers
            let c = d.norm() / e - 3.5 / (4.0 * m as f32).sqrt();
            if c > best.0 {
                best = (c, prb, ten);
            }
        }
    }
    (best.0 > 0.0).then_some((best.1, best.2))
}

/// A transport block's code blocks (TS 36.212 5.1.2): their sizes, and the filler bits before the first.
struct Blocks {
    sizes: Vec<usize>,
    filler: usize,
}

const LARGEST: usize = 6144;
/// gCRC24B, of a code block when there are several.
const CRC24B: u32 = 0x80_0063;

impl Blocks {
    /// For a transport block of `a` bits.
    fn of(a: usize) -> Option<Self> {
        let b = a + 24;
        if b <= LARGEST {
            let k = turbo::block_size(b)?;
            return Some(Self { sizes: vec![k], filler: k - b });
        }
        let count = b.div_ceil(LARGEST - 24);
        let whole = b + 24 * count;
        let large = turbo::block_size(whole.div_ceil(count))?;
        // the size below it in the table
        let small = (1..=64).map(|d| large - d).find(|&k| turbo::block_size(k) == Some(k))?;
        let fewer = (count * large - whole) / (large - small);
        let sizes: Vec<usize> = (0..count).map(|r| if r < fewer { small } else { large }).collect();
        Some(Self { filler: sizes.iter().sum::<usize>() - whole, sizes })
    }

    /// The bits each block gets of `g` that are sent, `q` a symbol.
    fn shares(&self, g: usize, q: usize) -> Vec<usize> {
        let (count, symbols) = (self.sizes.len(), g / q);
        (0..count).map(|r| q * if r < count - symbols % count { symbols / count } else { symbols.div_ceil(count) }).collect()
    }

    fn filler_of(&self, r: usize) -> usize {
        if r == 0 { self.filler } else { 0 }
    }

    /// Adds a transmission's soft bits to what is known of the coded blocks.
    fn gather(&self, soft: &[f32], q: usize, rv: usize, into: &mut Vec<[Vec<f32>; 3]>) {
        if into.is_empty() {
            *into = self.sizes.iter().map(|&k| std::array::from_fn(|_| vec![0f32; k + 4])).collect();
        }
        let mut at = 0;
        for (r, (&k, e)) in self.sizes.iter().zip(self.shares(soft.len(), q)).enumerate() {
            turbo::gather(&soft[at..at + e], &turbo::turbo_positions(k, self.filler_of(r), e, rv), &mut into[r]);
            at += e;
        }
    }

    /// The transport block's bytes when its CRC holds, and every code block's.
    fn decode(&self, streams: &[[Vec<f32>; 3]]) -> Option<Vec<u8>> {
        let several = self.sizes.len() > 1;
        let mut bits = Vec::new();
        for (r, s) in streams.iter().enumerate() {
            let filler = self.filler_of(r);
            let mut s = s.clone();
            for v in s.iter_mut().take(2) {
                v[..filler].fill(1e3);
            }
            let holds = |b: &[u8]| turbo::crc(&b[filler..], if several { CRC24B } else { 0x86_4CFB }, 24) == 0;
            let (b, ok) = turbo::turbo_decode(&s, 8, holds);
            if !ok {
                return None;
            }
            bits.extend_from_slice(&b[filler..b.len() - if several { 24 } else { 0 }]);
        }
        if turbo::crc24a(&bits) != 0 || bits.iter().all(|&b| b == 0) {
            return None;
        }
        bits.truncate(bits.len() - 24);
        Some(bits.chunks(8).map(|c| turbo::value_of(c) as u8).collect())
    }
}

/// A MAC PDU of the sidelink's shared channel for V2X: who sends it (24 bits) and what its logical channels carry.
fn mac(b: &[u8]) -> Option<(u32, Vec<(u8, &[u8])>)> {
    // the version says how long the destination is: 24 bits for V2X, 16 for the older kinds
    let at = match b.first()? >> 4 {
        3 => 7,
        1 | 2 => 6,
        _ => return None,
    };
    let from = b.get(1..4)?.iter().fold(0, |a, &v| a << 8 | v as u32);
    let mut at = at;
    let mut parts = Vec::new();
    loop {
        let h = *b.get(at)?;
        let (more, channel) = (h & 0x20 != 0, h & 0x1F);
        at += 1;
        if !more {
            // the last one runs to the end
            parts.push((channel, None));
            break;
        }
        // padding of a byte or two stands in front, without a length
        if channel == 31 {
            continue;
        }
        let l = *b.get(at)?;
        let (len, n) = if l & 0x80 == 0 { (l as usize, 1) } else { ((l as usize & 0x7F) << 8 | *b.get(at + 1)? as usize, 2) };
        at += n;
        parts.push((channel, Some(len)));
    }
    let mut out = Vec::new();
    for (channel, len) in parts {
        let end = len.map_or(b.len(), |n| at + n);
        let data = b.get(at..end)?;
        at = end;
        if (1..=10).contains(&channel) {
            out.push((channel, data));
        }
    }
    Some((from, out))
}

/// RLC in unacknowledged mode with 5 bits of sequence number: the packets of one logical channel, put together again
/// where they were cut.
#[derive(Default)]
struct Rlc {
    next: u8,
    /// The beginning of a packet whose end is to come.
    begun: Option<Vec<u8>>,
}

impl Rlc {
    fn add(&mut self, b: &[u8]) -> Option<Vec<Vec<u8>>> {
        let h = *b.first()?;
        let (cut_before, cut_after, number) = (h & 0x80 != 0, h & 0x40 != 0, h & 0x1F);
        // lengths of all parts but the last, 11 bits each behind a bit that says whether another follows
        let mut lengths = Vec::new();
        let mut more = h & 0x20 != 0;
        let mut at = 8;
        while more {
            let field = (0..12).try_fold(0usize, |v, i| Some(v << 1 | (*b.get((at + i) / 8)? >> (7 - (at + i) % 8) & 1) as usize))?;
            at += 12;
            more = field & 0x800 != 0;
            lengths.push(field & 0x7FF);
        }
        let mut from = at.div_ceil(8);
        let mut parts = Vec::new();
        for l in lengths {
            parts.push(b.get(from..from + l)?);
            from += l;
        }
        parts.push(b.get(from..)?);
        if number != self.next {
            self.begun = None;
        }
        self.next = (number + 1) % 32;
        let mut out = Vec::new();
        let last = parts.len() - 1;
        for (i, p) in parts.iter().enumerate() {
            let mut whole = if i == 0 && cut_before {
                // the rest of one that began earlier, or nothing to go by
                match self.begun.take() {
                    Some(v) => v,
                    None => continue,
                }
            } else {
                Vec::new()
            };
            whole.extend_from_slice(p);
            if i == last && cut_after {
                self.begun = Some(whole);
            } else {
                out.push(whole);
            }
        }
        Some(out)
    }
}

/// What PDCP carries for others than IP: its header has the kind of data, the key's index and identity and a number.
/// With a key it is ciphered, and nobody published the keys.
fn pdcp(b: &[u8]) -> Option<&[u8]> {
    (*b.first()? == 3 << 5 && b.get(1..3)? == [0, 0]).then(|| &b[5.min(b.len())..])
}

/// Where subframes begin in a capture, in samples. The thirteen prefixes have to match the ends of their symbols, and
/// the silent symbols before and after them have to be quieter by as much as those say there is signal.
fn subframes(iq: &[Complex32], fs: f64) -> Vec<usize> {
    // half a microsecond a step
    let step = (fs / 2e6).round() as usize;
    let us = |t: f64| (t * 2.0).round() as usize;
    // a symbol is 66.67 us, a third of a sample beside a whole number of them: that only turns the phase a little
    let lag = (fs / 15e3).round() as usize;
    let steps = iq.len().saturating_sub(lag) / step;
    if steps < us(1000.0) {
        return Vec::new();
    }
    let mut match_to = Vec::with_capacity(steps + 1);
    let mut power_to = Vec::with_capacity(steps + 1);
    let (mut c, mut e) = (rustfft::num_complex::Complex64::default(), 0f64);
    match_to.push(c);
    power_to.push(e);
    for k in 0..steps {
        let i = k * step;
        let mut s = Complex32::default();
        let mut p = 0f32;
        for (a, b) in iq[i..i + step].iter().zip(&iq[i + lag..i + lag + step]) {
            s += a * b.conj();
            p += a.norm_sqr();
        }
        c += rustfft::num_complex::Complex64::new(s.re as f64, s.im as f64);
        e += p as f64;
        match_to.push(c);
        power_to.push(e);
    }
    let cp = 9;
    let starts: Vec<usize> = (0..SYMBOLS - 1).map(|l| us((l / 7) as f64 * 500.0 + 0.52 + (l % 7) as f64 * 71.354)).collect();
    let (end, symbol) = (us(928.6), us(71.4));
    let later = us(66.7);
    // chance gives a complex Gaussian of this size: three and a half times as much comes up a few times a capture
    let least = 3.5 / ((SYMBOLS - 1) as f64 * cp as f64 * step as f64).sqrt();
    let power = |a: usize, b: usize| (power_to[b] - power_to[a]) / (b - a) as f64;
    let mut found: Vec<(f64, usize)> = Vec::new();
    for t in 0..=steps - us(1000.0) {
        let mut sum = rustfft::num_complex::Complex64::default();
        let mut p = 0f64;
        for s in &starts {
            sum += match_to[t + s + cp] - match_to[t + s];
            p += power_to[t + s + cp] - power_to[t + s] + power_to[(t + s + cp + later).min(steps)] - power_to[(t + s + later).min(steps)];
        }
        let prefixes = 2.0 * sum.norm() / p.max(1e-20);
        if prefixes < least {
            continue;
        }
        // a few microseconds off the edges: stations are not equally far
        let inside = power(t + 6, t + end - 6);
        let mut quiet = power(t + end + 6, t + end + symbol - 6);
        if t >= symbol {
            quiet = (quiet + power(t + 6 - symbol, t - 6)) / 2.0;
        }
        let silence = 1.0 - quiet / inside.max(1e-20);
        if silence > 0.4 * prefixes {
            found.push((prefixes + silence.min(1.5 * prefixes), t));
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    // subframes don't overlap
    let mut taken: Vec<usize> = Vec::new();
    for (_, t) in found {
        if taken.iter().all(|&o| o.abs_diff(t) >= us(990.0)) {
            taken.push(t);
        }
    }
    taken.sort();
    taken.into_iter().map(|t| t * step).collect()
}

/// How much of a channel is used: the channels of 10 MHz have even numbers, those of 20 MHz odd ones.
pub fn width_hz(channel: u16) -> f64 {
    if channel % 2 == 0 { 9e6 } else { 18e6 }
}

/// The channel the control channels are on, by its number (5 MHz numbering): they start at every tenth resource block
/// of its 50 or 100.
fn channel_number(low_hz: &[f64], high_hz: f64, size: usize) -> u16 {
    let least = low_hz.iter().copied().fold(f64::INFINITY, f64::min);
    let mut best = (f64::INFINITY, crate::v2x::channel_of((least + high_hz) / 2.0));
    for number in 171..=185u16 {
        let bottom = 5000e6 + 5e6 * number as f64 - width_hz(number) / 2.0;
        let top = bottom + width_hz(number);
        if least < bottom - 200e3 || high_hz > top + 200e3 {
            continue;
        }
        let step = size as f64 * 180e3;
        let off = low_hz.iter().map(|f| ((f - bottom) / step - ((f - bottom) / step).round()).abs()).sum::<f64>() / low_hz.len() as f64;
        if off < best.0 {
            best = (off, number);
        }
    }
    best.1
}

/// Cars and roadside units in a capture at 20 or 10 MS/s around `center_hz`, wherever in it their channel is.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let n = match fs.round() as u64 {
        20_000_000 => 1280,
        10_000_000 => 640,
        _ => return None,
    };
    let mut reader = Reader::new(n);
    let mut heard = Heard::default();
    let mut rlc: BTreeMap<(u32, u8), Rlc> = BTreeMap::new();
    // first transmissions that did not decode, for their second; and those that did, not to count them twice
    let mut open: Vec<(usize, Grant, u32, Vec<[Vec<f32>; 3]>)> = Vec::new();
    let mut done: Vec<(usize, Grant, u32)> = Vec::new();
    let mut packets = 0u32;
    let mut lows = Vec::new();
    let mut high = f64::NEG_INFINITY;
    let mut pool = None;
    let mut like = 0f32;
    let mut seconds = iq.len() as f64 / fs;
    // QPSK's points and 16QAM's
    let mut points: [Vec<Complex32>; 2] = Default::default();
    let hz = |bin: usize| center_hz + (bin as f64 - (n / 2) as f64) * 15e3;
    for at in subframes(iq, fs) {
        let y = reader.grid(iq, at);
        let mut above = 0;
        let mut found = reader.controls(&y);
        found.sort();
        for (k, quarter) in found {
            if k < above {
                continue;
            }
            let Some((sci, turn)) = reader.control(&y, k, quarter, like) else { continue };
            like = turn;
            above = k + PSCCH;
            lows.push(hz(k));
            high = high.max(hz(k + PSCCH));
            // the pool that worked before goes first
            let mut grants = sci.grants();
            grants.sort_by_key(|g| Some(g.pool) != pool);
            let ms = |then: usize| ((at - then) as f64 / fs * 1e3).round() as usize;
            let first = grants.iter().find_map(|g| {
                let before = |(t, o, field): &(usize, Grant, u32)| g.again && !o.again && ms(*t) == g.gap && (o.prb, o.mcs, o.gap, *field) == (g.prb, g.mcs, g.gap, sci.bits >> 25);
                done.iter().any(before).then_some(())
            });
            if first.is_some() {
                // heard already, a few milliseconds ago
                continue;
            }
            let sizes = grants.iter().fold(Vec::new(), |mut v: Vec<usize>, g| {
                if !v.contains(&g.prb) {
                    v.push(g.prb);
                }
                v
            });
            let data = data_at(&y, k + PSCCH, sci.id, &sizes);
            let mut second = false;
            if let Some((prb, ten)) = data {
                let m = 12 * prb;
                let c = channel(&y, k + PSCCH, &data_reference(sci.id, ten, m));
                let turn = c.turns(turn)[0];
                for g in grants.iter().filter(|g| g.prb == prb) {
                    let Some((bits, q)) = g.block() else { continue };
                    let Some(blocks) = Blocks::of(bits) else { continue };
                    let scramble = gold(sci.id << 14 | (ten as u32) << 9 | 510, m * DATA.len() * q);
                    let (soft, seen) = reader.soft(&y, k + PSCCH, &c, turn, q, &scramble);
                    let mut streams = Vec::new();
                    blocks.gather(&soft, q, if g.again { 2 } else { 0 }, &mut streams);
                    let mut tb = blocks.decode(&streams);
                    if g.again {
                        // with what the first one left
                        let mate = open.iter().position(|(t, o, field, _)| ms(*t) == g.gap && (o.prb, o.mcs, o.gap, *field) == (g.prb, g.mcs, g.gap, sci.bits >> 25));
                        if let Some(i) = mate {
                            second = true;
                            let (.., mut whole) = open.swap_remove(i);
                            if tb.is_none() {
                                blocks.gather(&soft, q, 2, &mut whole);
                                tb = blocks.decode(&whole);
                            }
                        }
                    }
                    let Some(tb) = tb else {
                        if g.gap > 0 && !g.again {
                            open.push((at, *g, sci.bits >> 25, streams));
                        }
                        continue;
                    };
                    pool = Some(g.pool);
                    above = k + PSCCH + m;
                    high = high.max(hz(above));
                    if g.gap > 0 && !g.again {
                        done.push((at, *g, sci.bits >> 25));
                    }
                    constellation::keep(&mut points[q / 2 - 1], &seen, 20_000);
                    let Some((from, parts)) = mac(&tb) else { break };
                    let mut read = false;
                    for (channel, part) in parts {
                        for packet in rlc.entry((from, channel)).or_default().add(part).unwrap_or_default() {
                            if let Some(p) = pdcp(&packet).and_then(crate::v2x::non_ip) {
                                heard.add(from as u64, Some(p));
                                read = true;
                            }
                        }
                    }
                    if !read {
                        heard.add(from as u64, None);
                    }
                    break;
                }
            }
            packets += !second as u32;
        }
        if packets >= ENOUGH {
            seconds = at as f64 / fs;
            break;
        }
        open.retain(|(t, ..)| at - t < (16e-3 * fs) as usize);
        done.retain(|(t, ..)| at - t < (16e-3 * fs) as usize);
    }
    if packets == 0 {
        return None;
    }
    let (stations, warnings) = heard.said();
    let q = (points[1].len() > points[0].len()) as usize;
    Some(Report {
        standard: "C-V2X",
        packets,
        stations,
        warnings,
        channel: channel_number(&lows, high, pool.map_or(10, |p| p.0)),
        seconds: seconds as f32,
        constellation: constellation::measure(["qpsk", "qam16"][q], 2, &points[q], &constellation::square([4, 16][q])),
    })
}

// ---------- synthetic stations (tests and the demo) ----------

/// A station that sends by the sidelink. Its messages, times and level are `station`'s.
#[derive(Clone, Debug)]
pub struct SynthCar {
    pub station: crate::v2x::SynthStation,
    /// Its address in layer 2, 24 bits.
    pub from: u32,
    /// Its first subchannel, and how many it takes.
    pub subchannels: (usize, usize),
    pub mcs: usize,
    /// Milliseconds after which it repeats a block, 0 for never.
    pub gap: usize,
    /// Its own error in frequency, and its Doppler.
    pub hz: f64,
    /// With a key at PDCP: its data is nonsense to everybody else.
    pub ciphered: bool,
}

/// The channel they share.
#[derive(Clone, Copy, Debug)]
pub struct Air {
    /// Resource blocks a subchannel and subchannels.
    pub pool: (usize, usize),
    /// The rate of the capture, 20 or 10 MS/s.
    pub fs: f64,
    /// Of the channel's middle from the capture's, the radio's error in it.
    pub offset_hz: f64,
    pub seconds: f64,
    /// Noise, a component.
    pub noise: f32,
}

/// The transport block for a message: MAC, RLC and PDCP headers, then padding up to `bits`.
fn transport_block(car: &SynthCar, id: u8, seq: u16, bits: usize) -> Vec<u8> {
    use crate::v2x::Stack;
    // RLC: a whole packet; PDCP: not IP, no key
    let mut sdu = vec![(seq % 32) as u8, 3 << 5];
    sdu.extend(if car.ciphered { [0, 9] } else { [0, 0] });
    sdu.extend(seq.to_be_bytes());
    sdu.push(match car.station.stack {
        Stack::Wave => 1,
        Stack::Etsi => 3,
        Stack::China => 4,
    });
    sdu.extend(crate::v2x::network_packet(&car.station, id, seq));
    let mut b = vec![3 << 4];
    b.extend(&car.from.to_be_bytes()[1..]);
    b.extend([0xFF, 0xFF, 0xFF]);
    // channel 3 with a length, then padding to the end
    b.extend([0x23, 0x80 | (sdu.len() >> 8) as u8, sdu.len() as u8, 0x1F]);
    b.extend(sdu);
    assert!(8 * b.len() <= bits, "a message of {} bits in a block of {bits}", 8 * b.len());
    b.resize(bits / 8, 0);
    b
}

/// The coded bits of a transport block for `g` bits on the air.
fn encode(tb: &[u8], g: usize, q: usize, rv: usize) -> Vec<u8> {
    let mut bits: Vec<u8> = tb.iter().flat_map(|&v| turbo::bits_of(v as u32, 8)).collect();
    let blocks = Blocks::of(bits.len()).unwrap();
    bits.extend(turbo::bits_of(turbo::crc24a(&bits), 24));
    let several = blocks.sizes.len() > 1;
    let mut from = 0;
    let mut out = Vec::with_capacity(g);
    for (r, (&k, e)) in blocks.sizes.iter().zip(blocks.shares(g, q)).enumerate() {
        let filler = blocks.filler_of(r);
        let take = k - filler - if several { 24 } else { 0 };
        let mut c = vec![0u8; filler];
        c.extend(&bits[from..from + take]);
        from += take;
        if several {
            c.extend(turbo::bits_of(turbo::crc(&c, CRC24B, 24), 24));
        }
        out.extend(turbo::turbo_rate_match(&turbo::turbo_encode(&c), filler, e, rv));
    }
    out
}

/// Coded bits as the subcarriers of the ten data symbols: interleaved, scrambled, QPSK or 16QAM, precoded.
fn carriers(coded: &[u8], m: usize, q: usize, c: &[u8]) -> Vec<Vec<Complex32>> {
    let fft = FftPlanner::new().plan_fft_forward(m);
    (0..DATA.len())
        .map(|j| {
            let mut z: Vec<Complex32> = (0..m)
                .map(|i| {
                    let b = |b: usize| coded[(i * DATA.len() + j) * q + b] ^ c[(j * m + i) * q + b];
                    let axis = |sign: u8, far: u8| (1.0 - 2.0 * sign as f32) * if q == 2 { 0.5f32.sqrt() } else { (1.0 + 2.0 * far as f32) / 10f32.sqrt() };
                    let far = |k: usize| if q == 4 { b(k) } else { 0 };
                    Complex32::new(axis(b(0), far(2)), axis(b(1), far(3))) / (m as f32).sqrt()
                })
                .collect();
            fft.process(&mut z);
            z
        })
        .collect()
}

/// One transmission as the 14 symbols of its subframe, from the channel's lowest subcarrier up.
fn transmission(car: &SynthCar, pool: (usize, usize), tb: &[u8], again: bool, ten: usize) -> Vec<Vec<Complex32>> {
    let (size, count) = pool;
    let (first, length) = car.subchannels;
    let value = if length - 1 <= count / 2 { count * (length - 1) + first } else { count * (count - length + 1) + count - 1 - first };
    // priority 2, every 100 ms, where, when again, how, first or second
    let n = riv_bits(count);
    let said = (1u64 << 29 | 1 << 25 | (value as u64) << (25 - n) | (car.gap as u64) << (21 - n) | (car.mcs as u64) << (16 - n) | (again as u64) << (15 - n)) as u32;
    let mut bits = turbo::bits_of(said, 32);
    let id = turbo::crc16(&bits);
    bits.extend(turbo::bits_of(id, 16));
    let d = turbo::conv_encode(&bits);
    let coded: Vec<u8> = turbo::conv_positions(48, 480).iter().map(|&(s, i)| d[s][i]).collect();
    let control = carriers(&coded, PSCCH, 2, &gold(510, 480));
    // each station picks one of four shifts for the control's reference signal
    let quarter = car.from as usize % 4;
    let shifted: Vec<Complex32> = reference().iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, (k * quarter % 4) as f32 * PI / 2.0)).collect();

    let g = Grant { pool, prb: smooth(length * size - 2), mcs: car.mcs, gap: car.gap, again };
    let (m, q) = (12 * g.prb, g.block().unwrap().1);
    let data = carriers(&encode(tb, m * DATA.len() * q, q, if again { 2 } else { 0 }), m, q, &gold(id << 14 | (ten as u32) << 9 | 510, m * DATA.len() * q));
    let refs = data_reference(id, ten, m);

    let mut out = vec![vec![Complex32::default(); 12 * size * count]; SYMBOLS];
    let low = 12 * size * first;
    let mut put = |l: usize, c: &[Complex32], d: &[Complex32]| {
        // the control is sent 3 dB stronger
        c.iter().enumerate().for_each(|(k, v)| out[l][low + k] = v * 2f32.sqrt());
        out[l][low + PSCCH..low + PSCCH + m].copy_from_slice(d);
    };
    for (j, &l) in DATA.iter().enumerate().take(DATA.len() - 1) {
        put(l, &control[j], &data[j]);
    }
    for (j, &l) in DMRS.iter().enumerate() {
        put(l, &shifted, &refs[j]);
    }
    out
}

/// IQ of the stations on one channel, each in subframes of its own choice, in noise.
pub fn synth(cars: &[SynthCar], air: &Air, seed: u64) -> Vec<Complex32> {
    let n = if air.fs > 15e6 { 1280 } else { 640 };
    let rate = n as f64 * 15e3;
    let subframe = n * 15;
    let total = (air.seconds * 1e3) as usize;
    // the first subframe begins somewhere within a millisecond
    let lead = (seed as usize * 7919 + 1234) % subframe;
    let mut x = vec![Complex32::default(); (total + 1) * subframe];
    let ifft = FftPlanner::new().plan_fft_inverse(n);
    for (c, car) in cars.iter().enumerate() {
        let st = &car.station;
        let size = 12 * air.pool.0 * air.pool.1;
        let g = Grant { pool: air.pool, prb: smooth(car.subchannels.1 * air.pool.0 - 2), mcs: car.mcs, gap: 0, again: false };
        let mut k = 0;
        loop {
            let ms = ((st.phase_s + k as f64 * st.period_s) * 1e3).round() as usize;
            if ms >= total {
                break;
            }
            let tb = transport_block(car, st.messages[k % st.messages.len()], k as u16, g.block().unwrap().0);
            for again in [false, true] {
                let ms = ms + if again { car.gap } else { 0 };
                if again && car.gap == 0 || ms >= total {
                    continue;
                }
                let start = lead + ms * subframe;
                // a phase of its own every time
                let phase = (c * 31 + ms * 17 + again as usize) as f32;
                for (l, row) in transmission(car, air.pool, &tb, again, ms % 10).iter().enumerate().take(SYMBOLS - 1) {
                    let mut s = vec![Complex32::default(); n];
                    for (b, v) in row.iter().enumerate() {
                        s[(b + n - size / 2) % n] = *v;
                    }
                    ifft.process(&mut s);
                    let prefix = n * if l % 7 == 0 { 160 } else { 144 } / 2048;
                    for i in 0..prefix + n {
                        let at = start + body(l, n) - prefix + i;
                        // half a subcarrier up, counted from the symbol's own beginning
                        let half = PI * (i as f32 - prefix as f32) / n as f32;
                        let own = (std::f64::consts::TAU * (car.hz / rate * at as f64).fract()) as f32;
                        if let Some(o) = x.get_mut(at) {
                            *o += s[(i + n - prefix) % n] * Complex32::from_polar(st.level / (n as f32).sqrt(), half + own + phase);
                        }
                    }
                }
            }
            k += 1;
        }
    }
    let mut x = resample_poly(&x, 25, 24);
    x.truncate((air.seconds * air.fs) as usize);
    crate::fm::Mixer::new(-air.offset_hz, air.fs).process(&mut x);
    let mut rng = crate::ofdm::synth::Rng(seed);
    for v in &mut x {
        *v += Complex32::new(rng.gauss(), rng.gauss()) * air.noise;
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v2x::{Place, Stack, SynthStation, Warning};

    fn car(last: u8) -> SynthCar {
        SynthCar {
            station: SynthStation {
                kind: 5,
                mac: [0x02, 0x5E, 0x10, 0x20, 0x30, last],
                messages: vec![20],
                period_s: 0.1,
                phase_s: 0.011 * last as f64,
                signed: true,
                stack: Stack::Wave,
                cause: (0, 0),
                place: Place { lat: 10.5 + last as f64 / 100.0, lon: -20.25, speed_kmh: Some(54.0), heading: Some(300.0) },
                level: 1.0,
            },
            from: 0x5E_1000 + last as u32,
            subchannels: (last as usize % 5, 2),
            mcs: 7,
            gap: 0,
            hz: 0.0,
            ciphered: false,
        }
    }

    const WIDE: Air = Air { pool: (10, 10), fs: 20e6, offset_hz: 0.0, seconds: 0.1, noise: 0.0 };

    /// The noise that leaves the data's subcarriers `db` above it, for a station of level 1.
    fn noise(db: f32) -> f32 {
        // 19.2 of the capture's 20 MHz are looked at
        (10f32.powf(-db / 10.0) / 2.0 / 0.96).sqrt()
    }

    fn places(r: &Report) -> Vec<f64> {
        let mut p: Vec<f64> = r.stations.iter().filter_map(|s| s.place).map(|p| (p.lat * 1e4).round() / 1e4).collect();
        p.sort_by(f64::total_cmp);
        p
    }

    #[test]
    fn what_the_fields_say() {
        // every place and length of a block comes back from its value
        for count in [1usize, 3, 5, 8, 10, 15, 20] {
            for length in 1..=count {
                for start in 0..=count - length {
                    let v = if length - 1 <= count / 2 { count * (length - 1) + start } else { count * (count - length + 1) + count - 1 - start };
                    assert_eq!(riv(v, count), Some((length, start)), "{count} {length} {start}");
                    assert!(v < 1 << riv_bits(count));
                }
            }
        }
        assert_eq!([1, 3, 5, 8, 10, 15, 20].map(riv_bits), [0, 3, 4, 6, 6, 7, 8]);
        assert_eq!([18, 28, 38, 48, 98].map(smooth), [18, 27, 36, 48, 96]);
        // every pool's sizes are in the table
        for (size, count) in pools() {
            assert!((1..=count).all(|l| PRBS.contains(&smooth(l * size - 2))), "{size} {count}");
        }
        // and the blocks that are cut in pieces come out whole
        for tbs in [328, 6120, 6200, 12216, 24496, 48936] {
            let tb: Vec<u8> = (0..tbs / 8).map(|i| (i * 37 + 11) as u8).collect();
            let g = (tbs + 24) * 2 / 4 * 4;
            let soft: Vec<f32> = encode(&tb, g, 4, 0).iter().map(|&b| 1.0 - 2.0 * b as f32).collect();
            let (blocks, mut streams) = (Blocks::of(tbs).unwrap(), Vec::new());
            blocks.gather(&soft, 4, 0, &mut streams);
            assert!(blocks.decode(&streams) == Some(tb), "{tbs}");
        }
    }

    #[test]
    fn a_street_in_a_capture_of_20_mhz() {
        // two cars in the same subframe on different subchannels, their crystals and speeds 900 Hz apart; a traffic
        // light with much to say; a car with a key
        let two = SynthCar { subchannels: (6, 2), hz: 700.0, station: SynthStation { phase_s: 0.011, ..car(2).station }, ..car(2) };
        let light = SynthCar {
            subchannels: (3, 5),
            mcs: 11,
            station: SynthStation { kind: 15, messages: vec![19, 18], signed: false, period_s: 0.05, ..car(3).station },
            ..car(3)
        };
        let shut = SynthCar { ciphered: true, ..car(4) };
        let cars = [SynthCar { hz: -200.0, ..car(1) }, two, light, shut];
        // 20 ppm off
        for offset_hz in [118e3, -118e3] {
            let x = synth(&cars, &Air { offset_hz, noise: noise(12.0), ..WIDE }, 1);
            let r = report(&x, 20e6, 5915e6).expect("C-V2X");
            assert_eq!((r.standard, r.channel), ("C-V2X", 183), "{r:?}");
            assert_eq!(r.packets, 5, "{r:?}");
            assert_eq!(r.stations.len(), 4, "{r:?}");
            assert_eq!(places(&r), [10.51, 10.52]);
            let light = r.stations.iter().find(|s| s.kind == 15).expect("the light");
            assert_eq!((light.messages.as_slice(), light.packets, light.signed), (["spat", "map"].as_slice(), 2, false));
            // the one with a key is there, and that is all
            assert!(r.stations.iter().any(|s| s.messages.is_empty() && s.place.is_none()));
            let c = r.constellation.expect("points");
            assert!((9.0..16.0).contains(&c.mer_db), "{}", c.mer_db);
        }
    }

    /// Of ten packets, how many come through at `db`, and what was heard of all.
    fn through(db: f32, gap: usize, mcs: usize) -> (usize, u32) {
        let cars: Vec<SynthCar> = (0..5).map(|k| SynthCar { gap, mcs, from: 0x5E_2000 + k as u32, ..car(k) }).collect();
        let x = synth(&cars, &Air { noise: noise(db), offset_hz: -40e3, seconds: 0.2, ..WIDE }, 7);
        report(&x, 20e6, 5915e6).map_or((0, 0), |r| (r.stations.iter().map(|s| s.packets as usize).sum(), r.packets))
    }

    #[test]
    fn how_weak_a_station_may_be() {
        assert!(through(3.0, 0, 7).0 >= 9);
        assert!(through(1.0, 5, 7).0 >= 9);
        // the control alone says that somebody is there
        assert!(through(-1.0, 0, 7).1 >= 5);
    }

    #[test]
    fn cars_that_pass_and_a_radio_whose_clock_drifts() {
        // one comes and one goes, 200 km/h towards the listener and away, in the same subframe; 20 ppm in the radio
        // is 118 kHz and as much in its samples
        let two = SynthCar { subchannels: (6, 2), hz: -1_090.0, station: SynthStation { phase_s: 0.011, ..car(2).station }, ..car(2) };
        let cars = [SynthCar { hz: 1_090.0, ..car(1) }, two];
        let x = synth(&cars, &Air { offset_hz: 118e3, noise: noise(15.0), ..WIDE }, 3);
        let x = crate::ofdm::synth::drift(&x, 20.0);
        // and every one of them comes by a wall as well: 400 ns later, half as strong, with the Doppler turned round
        let y: Vec<Complex32> = (0..x.len())
            .map(|i| {
                let echo = i.checked_sub(8).map_or(Complex32::default(), |j| x[j]);
                x[i] + echo * Complex32::from_polar(0.4, TAU * (1_200.0 * i as f32 / 20e6).fract())
            })
            .collect();
        for iq in [&x, &y] {
            let r = report(iq, 20e6, 5915e6).expect("C-V2X");
            assert_eq!((r.channel, r.packets), (183, 2), "{r:?}");
            assert_eq!(places(&r), [10.51, 10.52]);
        }
    }

    #[test]
    fn a_channel_of_10_mhz_with_every_kind_of_message() {
        let narrow = Air { pool: (10, 5), fs: 10e6, offset_hz: 60e3, seconds: 0.25, noise: noise(10.0) };
        let etsi = SynthCar {
            subchannels: (0, 2),
            station: SynthStation { stack: Stack::Etsi, messages: vec![2, 1], cause: (94, 1), ..car(1).station },
            ..car(1)
        };
        let china = SynthCar { subchannels: (3, 2), station: SynthStation { stack: Stack::China, messages: vec![0], ..car(2).station }, ..car(2) };
        let unit = SynthCar { subchannels: (1, 2), station: SynthStation { stack: Stack::China, messages: vec![3, 1, 4], signed: false, ..car(3).station }, ..car(3) };
        let cars = [etsi, china, unit];
        let x = synth(&cars, &narrow, 5);
        let r = report(&x, 10e6, 5910e6).expect("C-V2X");
        assert_eq!((r.standard, r.channel), ("C-V2X", 182), "{r:?}");
        assert_eq!(places(&r), [10.51, 10.52]);
        assert_eq!(r.warnings, [Warning { cause: 94, sub: 1 }]);
        assert_eq!(r.stations.iter().map(|s| (s.kind, s.messages.clone())).collect::<Vec<_>>(), [(0, vec!["bsm"]), (5, vec!["cam", "denm"]), (15, vec!["spat", "map", "rsi"])]);
        // the same beside the middle of a wider capture
        let wide = synth(&cars, &Air { fs: 20e6, offset_hz: 5.06e6, ..narrow }, 5);
        let r = report(&wide, 20e6, 5905e6).expect("C-V2X");
        assert_eq!((r.channel, places(&r)), (182, vec![10.51, 10.52]));
        // and in a pool cut finer
        let fine = SynthCar { subchannels: (4, 4), ..cars[1].clone() };
        let r = report(&synth(&[fine], &Air { pool: (5, 10), ..narrow }, 6), 10e6, 5910e6).expect("C-V2X");
        assert_eq!((r.channel, places(&r)), (182, vec![10.52]));
    }

    #[test]
    fn a_message_cut_in_two() {
        // RLC: the first half, then the second with another packet behind it
        let whole: Vec<u8> = (0..40).collect();
        let mut rlc = Rlc::default();
        assert_eq!(rlc.add(&[&[0x40 | 3], &whole[..25]].concat()), Some(vec![]));
        let second = [&[0x80 | 0x20 | 4, 15 >> 4, (15 << 4) as u8], &whole[25..], &[7, 7]].concat();
        assert_eq!(rlc.add(&second), Some(vec![whole.clone(), vec![7, 7]]));
        // a piece lost: what is left of it is nothing
        rlc.add(&[&[0x40 | 5], &whole[..25]].concat());
        assert_eq!(rlc.add(&[&[0x80 | 7], &whole[25..]].concat()), Some(vec![]));
        // MAC with a byte of padding in front, and one cut short
        let pdu = [&[0x30, 0, 0, 9, 1, 2, 3, 0x3F, 0x03][..], &[5, 6]].concat();
        assert_eq!(mac(&pdu), Some((9, vec![(3, &[5u8, 6][..])])));
        assert_eq!(mac(&[0x30, 0, 0, 9, 1, 2, 3, 0x23, 9, 0x1F, 1]), None);
    }

    #[test]
    fn what_is_not_c_v2x() {
        let none = |x: &[Complex32], fs: f64, what: &str| assert!(report(x, fs, 5915e6).is_none(), "{what}");
        none(&synth(&[], &Air { seconds: 0.5, noise: 0.1, ..WIDE }, 11), 20e6, "noise");
        // Wi-Fi, and 802.11p's cars
        let wifi = crate::wifi::synth_capture_ofdm(&crate::wifi::demo_aps(36), 20e6, 0.0, 0.0, 0.25, 3);
        none(&crate::filter::cs8_to_complex(&wifi), 20e6, "Wi-Fi");
        let cars: Vec<SynthStation> = (0..4).map(|k| car(k).station).map(|s| SynthStation { period_s: 0.01, ..s }).collect();
        none(&crate::v2x::synth(&cars, 20e3, 0.3, 0.05, 2), 10e6, "802.11p");
        // LTE's downlink, in both ways of sharing time
        for tdd in [None, Some(2)] {
            use crate::lte_cell::synth::{Cell, downlink, sib1_bits_tdd};
            let sib1 = sib1_bits_tdd(&[("001", "01")], 7, 0x123_4501, 46, tdd.map(|t| (t, 7)));
            let c = Cell { pci: 77, n_rb: 100, ports: 2, sfn0: 5, sib1, use_1c: false, tdd, warnings: Vec::new() };
            let (x, fs) = downlink(&c, 120, 0.02, 9);
            none(&resample_poly(&x, 20_000, (fs / 1e3).round() as usize), 20e6, "LTE");
        }
    }
}
