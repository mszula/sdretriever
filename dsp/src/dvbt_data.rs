//! DVB-T's data down to the transport stream: ETSI EN 300 744 V1.6.2 clause 4.3 read backwards. The TPS give the
//! mode, the constellation and the code rate, and where each symbol stands in its frame; the continual pilots give
//! the whole carriers of the frequency error. Each symbol is equalised from its own scattered pilots, every 12th
//! carrier as in DVB-T2's PP1, the way `dvbt2_data` equalises T2's. Its 1 512 or 6 048 data cells are taken out of
//! the symbol interleaver and demapped to log-likelihood ratios, and the bit interleavers and the demultiplexer are
//! undone. The punctured rate 1/2 code goes through Viterbi. The bytes are found by their sync bytes, every 204th,
//! the convolutional interleaver is undone, RS (204,188) corrects each packet and the energy dispersal comes off.
//! `mpeg_ts` reads the packets. Hierarchical modulation and the 4K mode are not read past the TPS.

use std::collections::VecDeque;
use std::sync::OnceLock;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::dvbt::{BCH_LOW, CP_2K, SYNC, TPS_2K, prbs};
use crate::dvbt2 as t2;
use crate::dvbt2_data::{SymbolMap, equalise};
use crate::mpeg_ts::{self, Demux};
use crate::ofdm::{find_word, remainder};
use crate::rs::ReedSolomon;

/// What a look at a multiplex's data gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Data {
    /// OFDM symbols decoded.
    pub symbols: u32,
    /// Transport stream packets that RS found right or corrected, and those it could not.
    pub packets: u32,
    pub bad_packets: u32,
    pub ts: mpeg_ts::Summary,
}

/// The outputs of the mother code, G1 = 171 (X) and G2 = 133 (Y) octal, bit i the input i bits ago.
const GX: u32 = 0x4F;
const GY: u32 = 0x6D;

/// Each code rate's puncturing (table 2): the outputs in the order they are sent, as (bit of the period, Y rather
/// than X), and the bits in a period.
const PUNCTURE: [(&[(usize, bool)], usize); 5] = [
    (&[(0, false), (0, true)], 1),
    (&[(0, false), (0, true), (1, true)], 2),
    (&[(0, false), (0, true), (1, true), (2, false)], 3),
    (&[(0, false), (0, true), (1, true), (2, false), (3, true), (4, false)], 5),
    (&[(0, false), (0, true), (1, true), (2, true), (3, true), (4, false), (5, true), (6, false)], 7),
];

/// H_e(w) = (w + offset) mod 126 of the bit interleavers I0 to I5 (clause 4.3.4.1).
const BIT_OFFSETS: [usize; 6] = [0, 63, 105, 42, 21, 84];
const BLOCK: usize = 126;

/// Bytes of a packet with its RS parity, and the branches of the convolutional interleaver.
const N: usize = 204;
const BRANCHES: usize = 12;

/// Viterbi decisions kept back from each release: the paths have not yet merged there.
const TRACEBACK: usize = 128;

/// The sub-stream that bit `i` of each group of `v` goes to: non-hierarchical demultiplexing (clause 4.3.4.1).
fn demux(i: usize, v: usize) -> usize {
    (i % v) / (v / 2) + 2 * (i % (v / 2))
}

/// The 1 503 bytes of energy dispersal that follow a group's inverted sync byte (clause 4.3.1): 1 + X^14 + X^15
/// from 100101010000000, its output left off the next seven sync bytes.
pub(crate) fn dispersal() -> &'static [u8] {
    static SEQ: OnceLock<Vec<u8>> = OnceLock::new();
    SEQ.get_or_init(|| {
        // stage i of the register is bit i − 1
        let mut st = 0xA9u16;
        (0..1503)
            .map(|_| {
                (0..8).fold(0u8, |byte, _| {
                    let out = (st >> 13 ^ st >> 14) & 1;
                    st = (st << 1 | out) & 0x7FFF;
                    byte << 1 | out as u8
                })
            })
            .collect()
    })
}

/// RS (204,188): roots λ^0 to λ^15, x^8 + x^4 + x^3 + x^2 + 1 (clause 4.3.2).
fn reed_solomon() -> &'static ReedSolomon {
    static RS: OnceLock<ReedSolomon> = OnceLock::new();
    RS.get_or_init(|| ReedSolomon::new(0x11D, 1, 0, 16))
}

/// Where the cells of a mode's symbols are.
pub(crate) struct Layout {
    pub n: usize,
    pub kmax: usize,
    pub ndata: usize,
    /// 1 on TPS carriers, 2 on continual pilots, 0 elsewhere.
    kind: Vec<u8>,
    /// The reference sequence as the pilots' sign, 1 − 2 w_k.
    sign: Vec<f32>,
    /// The symbol interleaver's H(q) (clause 4.3.4.2), the one T2's frequency interleaver keeps for even symbols.
    h: Vec<usize>,
}

impl Layout {
    /// `mode` as the TPS give it, 0: 2K, 1: 8K. 4K's interleavers are another annex's.
    pub(crate) fn new(mode: u8) -> Option<Layout> {
        let (n, kmax, ndata) = match mode {
            0 => (2048, 1704, 1512),
            1 => (8192, 6816, 6048),
            _ => return None,
        };
        let mut kind = vec![0u8; kmax + 1];
        for r in 0..kmax / 1704 {
            CP_2K.iter().for_each(|k| kind[k + 1704 * r] = 2);
            TPS_2K.iter().for_each(|k| kind[k + 1704 * r] = 1);
        }
        let sign = prbs(kmax + 1).iter().map(|&w| 1.0 - 2.0 * w as f32).collect();
        Some(Layout { n, kmax, ndata, kind, sign, h: t2::freq_permutation(n, ndata, false) })
    }

    pub(crate) fn is_tps(&self, k: usize) -> bool {
        self.kind[k] == 1
    }

    pub(crate) fn is_continual(&self, k: usize) -> bool {
        self.kind[k] == 2
    }

    /// Scattered pilots of symbol `l` (clause 4.5.3).
    pub(crate) fn is_scattered(k: usize, l: usize) -> bool {
        k % 12 == 3 * (l % 4)
    }

    /// The data carriers of symbol `l`, in increasing order.
    pub(crate) fn data(&self, l: usize) -> Vec<usize> {
        (0..=self.kmax).filter(|&k| self.kind[k] == 0 && !Self::is_scattered(k, l)).collect()
    }

    /// A pilot's value: boosted to 4/3, its sign from the reference sequence.
    pub(crate) fn pilot(&self, k: usize) -> f32 {
        4.0 / 3.0 * self.sign[k]
    }

    fn map(&self, l: usize) -> SymbolMap {
        let grid = (3 * (l % 4)..=self.kmax).step_by(12).map(|k| (k, self.pilot(k))).collect();
        SymbolMap { data: self.data(l), grid, step: 12, pilots: Vec::new() }
    }
}

/// Where each coded bit of a symbol goes, in the order the inner coder sent them: (word, bit of the word) after the
/// demultiplexer and the bit interleavers. The interleaved bit a_{e,w} is b_{e,H_e(w)}.
fn bit_order(ndata: usize, v: usize) -> Vec<(u32, u8)> {
    (0..ndata * v)
        .map(|x| {
            let (d, e) = (x / v, demux(x % v, v));
            let (block, p) = (d / BLOCK, d % BLOCK);
            ((block * BLOCK + (p + BLOCK - BIT_OFFSETS[e]) % BLOCK) as u32, e as u8)
        })
        .collect()
}

// ---------- the inner code ----------

/// The punctured code (clause 4.3.3): `bits` through the encoder whose register is `reg`, the outputs appended.
fn encode(reg: &mut u32, bits: &[u8], rate: usize, out: &mut Vec<u8>) {
    let (pattern, period) = PUNCTURE[rate];
    let mut xy = [[0u8; 2]; 7];
    for chunk in bits.chunks_exact(period) {
        for (j, &b) in chunk.iter().enumerate() {
            *reg = (*reg << 1 | b as u32) & 0x7F;
            xy[j] = [GX, GY].map(|g| ((*reg & g).count_ones() & 1) as u8);
        }
        out.extend(pattern.iter().map(|&(i, y)| xy[i][y as usize]));
    }
}

/// A Viterbi decoder for the mother code that runs on: it starts from no known state and hands over its bits as the
/// paths merge. Both polynomials have the newest bit and the oldest, so the four branches between a pair of states and the
/// pair that follows it differ in sign alone, and all 32 such pairs go through the same steps side by side.
struct Viterbi {
    metric: [i16; 64],
    /// For each step not yet handed over and each state: whether it came from the predecessor whose oldest bit was 1.
    decisions: Vec<[u8; 64]>,
    /// ±1 for the X and Y bits of the even register values below 64.
    signs: [[i16; 32]; 2],
}

/// Steps of a soft bit in a log-likelihood ratio of one, and the most of them.
const SOFT: f32 = 4.0;
const MOST: f32 = 100.0;

impl Viterbi {
    fn new() -> Viterbi {
        let signs = [GX, GY].map(|g| std::array::from_fn(|i| 1 - 2 * ((2 * i as u32 & g).count_ones() & 1) as i16));
        Viterbi { metric: [0; 64], decisions: Vec::new(), signs }
    }

    /// One bit in: the LLRs (positive for 0) of its X and Y, zero where they were punctured.
    #[inline(always)]
    fn step(&mut self, lx: f32, ly: f32) {
        let soft = |l: f32| (l * SOFT).clamp(-MOST, MOST) as i16;
        let (lx, ly) = (soft(lx), soft(ly));
        // the register is the state's six bits and the new one: from states i and i + 32 to 2i and 2i + 1
        let (old, new) = self.metric.split_at(32);
        let (mut even, mut odd, mut from_even, mut from_odd) = ([0i16; 32], [0i16; 32], [0u8; 32], [0u8; 32]);
        for i in 0..32 {
            let b = lx * self.signs[0][i] + ly * self.signs[1][i];
            let (a, c) = (old[i] + b, new[i] - b);
            even[i] = a.max(c);
            from_even[i] = (c > a) as u8;
            let (a, c) = (old[i] - b, new[i] + b);
            odd[i] = a.max(c);
            from_odd[i] = (c > a) as u8;
        }
        let mut d = [0u8; 64];
        for i in 0..32 {
            (self.metric[2 * i], self.metric[2 * i + 1]) = (even[i], odd[i]);
            (d[2 * i], d[2 * i + 1]) = (from_even[i], from_odd[i]);
        }
        // the metrics lie within a dozen steps of each other: only the climb has to be kept in range
        if self.decisions.len() % 32 == 31 {
            let top = self.metric.iter().copied().fold(i16::MIN, i16::max);
            self.metric.iter_mut().for_each(|m| *m -= top);
        }
        self.decisions.push(d);
    }

    /// The bits of every step but the last `keep`, traced back from the best state.
    fn release(&mut self, keep: usize, out: &mut Vec<u8>) {
        let len = self.decisions.len();
        if len <= keep {
            return;
        }
        let mut t = (0..64).max_by_key(|&t| self.metric[t]).unwrap_or(0);
        let first = out.len();
        out.resize(first + len, 0);
        for (bit, d) in out[first..].iter_mut().zip(&self.decisions).rev() {
            *bit = (t & 1) as u8;
            t = t >> 1 | (d[t] as usize) << 5;
        }
        out.truncate(first + len - keep);
        self.decisions.drain(..len - keep);
    }
}

/// The bits of one axis of a constellation as a table: by how much a level that means 0 is nearer than one that means 1
/// (squared), for places along the axis [`FINE`] to a unit from -[`REACH`] on.
struct Demap(Vec<[f32; 3]>);

const FINE: f32 = 256.0;
const REACH: f32 = 2.0;

impl Demap {
    /// For cells of `v` bits.
    fn new(v: usize) -> Demap {
        let half = v / 2;
        let levels: Vec<(usize, f32)> = (0..1usize << half)
            .map(|p| (p, t2::map_cell(&(0..v).map(|i| if i % 2 == 0 { (p >> (half - 1 - i / 2) & 1) as u8 } else { 0 }).collect::<Vec<_>>()).re))
            .collect();
        let near = |x: f32, j: usize, bit: usize| {
            levels.iter().filter(|l| l.0 >> (half - 1 - j) & 1 == bit).map(|l| (x - l.1).powi(2)).fold(f32::INFINITY, f32::min)
        };
        let table = (0..=(2.0 * REACH * FINE) as usize).map(|i| {
            let x = i as f32 / FINE - REACH;
            std::array::from_fn(|j| if j < half { near(x, j, 1) - near(x, j, 0) } else { 0.0 })
        });
        Demap(table.collect())
    }

    /// The log-likelihood ratios (positive for 0) of a cell's bits, the even ones from its real part, `w` being the signal
    /// over the noise where it lies.
    #[inline]
    fn cell(&self, z: Complex32, w: f32, out: &mut [f32]) {
        for (axis, x) in [z.re, z.im].into_iter().enumerate() {
            let at = ((x + REACH) * FINE + 0.5).clamp(0.0, 2.0 * REACH * FINE) as usize;
            for (o, d) in out[axis..].iter_mut().step_by(2).zip(&self.0[at]) {
                *o = d * w;
            }
        }
    }
}

/// A symbol's coded LLRs into the decoder, the punctured outputs as erasures. Every symbol starts with X1.
fn depuncture(llr: &[f32], rate: usize, vit: &mut Viterbi) {
    let (pattern, period) = PUNCTURE[rate];
    for chunk in llr.chunks_exact(pattern.len()) {
        let mut pairs = [[0f32; 2]; 7];
        for (&(i, y), &v) in pattern.iter().zip(chunk) {
            pairs[i][y as usize] = v;
        }
        for p in &pairs[..period] {
            vit.step(p[0], p[1]);
        }
    }
}

// ---------- from bits to packets ----------

/// A packet out of the codes.
pub(crate) struct Packet {
    /// The decoded bit it began at.
    pub at: usize,
    /// Whether RS found it right or corrected it.
    pub good: bool,
    pub data: [u8; mpeg_ts::PACKET],
}

/// The decoded bits on their way to the transport stream.
#[derive(Default)]
struct Stream {
    /// Bits not yet made into bytes; before the sync bytes are found, all of them.
    bits: Vec<u8>,
    aligned: bool,
    /// Bits left out before the first sync byte.
    start: usize,
    /// The interleaved bytes, from a sync byte on.
    inter: Vec<u8>,
    /// The next packet to take out of the interleaver.
    next: usize,
    /// A packet whose sync byte was inverted: the start of a group of eight.
    group: Option<usize>,
    /// Packets ready, still with the energy dispersal while no group is known.
    out: Vec<Packet>,
}

impl Stream {
    fn push(&mut self, bits: &[u8]) {
        self.bits.extend_from_slice(bits);
        if !self.aligned {
            self.align();
        }
        if self.aligned {
            let whole = self.bits.len() / 8 * 8;
            self.inter.extend(self.bits[..whole].chunks_exact(8).map(|b| b.iter().fold(0u8, |v, &x| v << 1 | x)));
            self.bits.drain(..whole);
            self.packets();
        }
    }

    /// The packets since the last call, once their energy dispersal is known.
    fn take(&mut self) -> Vec<Packet> {
        if self.group.is_some() { std::mem::take(&mut self.out) } else { Vec::new() }
    }

    /// Finds the sync bytes: they stay every 204th through the interleaver, which sends them with no delay.
    fn align(&mut self) {
        const PERIOD: usize = N * 8;
        const LOOKS: usize = 6;
        if self.bits.len() < PERIOD * LOOKS + 8 {
            return;
        }
        let byte = |p: usize| self.bits[p..p + 8].iter().fold(0u8, |v, &x| v << 1 | x);
        if let Some(p) = (0..PERIOD).find(|&p| (0..LOOKS).filter(|&i| matches!(byte(p + PERIOD * i), 0x47 | 0xB8)).count() >= LOOKS - 1) {
            self.bits.drain(..p);
            self.start += p;
            self.aligned = true;
        } else {
            self.bits.drain(..PERIOD);
            self.start += PERIOD;
        }
    }

    /// Every packet the interleaved bytes hold whole: byte n of the stream was sent (n mod 12) × 204 bytes late.
    fn packets(&mut self) {
        let clear = |w: &mut [u8], k: usize| {
            w[1..].iter_mut().zip(&dispersal()[mpeg_ts::PACKET * k..]).for_each(|(b, s)| *b ^= s);
            w[0] = 0x47;
        };
        while N * self.next + N - 1 + (BRANCHES - 1) * N < self.inter.len() {
            let base = N * self.next;
            let mut w: [u8; N] = std::array::from_fn(|m| self.inter[base + m + (m % BRANCHES) * N]);
            let good = reed_solomon().correct(&mut w).is_some();
            let mut p = Packet { at: self.start + 8 * base, good, data: [0; mpeg_ts::PACKET] };
            p.data.copy_from_slice(&w[..mpeg_ts::PACKET]);
            if good && w[0] == 0xB8 {
                if self.group.is_none() {
                    // the ones before the first group end the group before it
                    let n = self.out.len();
                    self.out.iter_mut().enumerate().for_each(|(i, p)| clear(&mut p.data, (8 * n + i - n) % 8));
                }
                self.group = Some(self.next);
            }
            if let Some(g) = self.group {
                clear(&mut p.data, (self.next - g) % 8);
            }
            self.out.push(p);
            self.next += 1;
        }
    }
}

// ---------- synchronisation ----------

/// The whole carriers of frequency error: where the continual pilots keep their phase from symbol to symbol. The
/// guard bands allow less than 1 704, the period of their pattern.
fn whole_offset(sym: &[Vec<Complex32>], lay: &Layout) -> Option<i64> {
    let n = lay.n;
    let r = sym.len().min(40);
    let steady: Vec<f32> = (0..n).map(|b| (1..r).map(|i| sym[i][b] * sym[i - 1][b].conj()).sum::<Complex32>().norm()).collect();
    let cps: Vec<usize> = (0..=lay.kmax).filter(|&k| lay.is_continual(k)).collect();
    let kc = (lay.kmax / 2) as i64;
    let span = ((n - lay.kmax - 1) / 2) as i64;
    let scores: Vec<(i64, f32)> = (-span..=span)
        .map(|w| (w, cps.iter().map(|&k| steady[(k as i64 - kc + w).rem_euclid(n as i64) as usize]).sum::<f32>()))
        .collect();
    let mean = scores.iter().map(|s| s.1).sum::<f32>() / scores.len() as f32;
    let best = scores.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
    (best.1 > 3.0 * mean).then_some(best.0)
}

/// Which symbol of its frame (0 to 67) the first symbol is: from the TPS, whose bit s_l is the change of phase from
/// symbol l − 1 to l on every TPS carrier, and whose sync word is inverted in every other frame. The phase of all
/// carriers turns from one symbol to the next as well, by 2π × the whole carriers of frequency error × the guard
/// interval over the symbol: the continual pilots, which never change, show by how much.
fn frame_position(sym: &[Vec<Complex32>], lay: &Layout, bin: &dyn Fn(usize) -> usize) -> Option<usize> {
    let tps: Vec<usize> = (0..=lay.kmax).filter(|&k| lay.is_tps(k)).collect();
    let cps: Vec<usize> = (0..=lay.kmax).filter(|&k| lay.is_continual(k)).collect();
    let turn = |r: usize, k: usize| sym[r][bin(k)] * sym[r - 1][bin(k)].conj();
    // bits[i]: from symbol i to i + 1
    let bits: Vec<u8> = (1..sym.len())
        .map(|r| {
            let common: Complex32 = cps.iter().map(|&k| turn(r, k)).sum();
            (tps.iter().map(|&k| (turn(r, k) * common.conj()).re).sum::<f32>() < 0.0) as u8
        })
        .collect();
    let mut found: Vec<(usize, bool)> = Vec::new();
    for flip in [0u8, 1] {
        let b: Vec<u8> = bits.iter().map(|v| v ^ flip).collect();
        for (i, _) in find_word(&b, &SYNC, 1) {
            let checked = i + 67 <= b.len() && remainder(&b[i..i + 67], BCH_LOW, 14) == 0;
            found.push((i, checked));
        }
    }
    // a frame whose BCH holds, else a sync word
    let (i, _) = found.iter().copied().max_by_key(|&(i, checked)| (checked, usize::MAX - i))?;
    // s1 is the change into symbol i + 1
    Some((68 - i % 68) % 68)
}

/// The equalised data cells of the first `most` symbols in carrier order, each with its carrier (0 the lowest), for
/// the constellation (`constellation.rs`): as `read` takes them, before the symbol interleaver, which only reorders
/// them. Empty when the continual pilots or the TPS do not say where the scattered ones are.
pub(crate) fn cells(sym: &[Vec<Complex32>], mode: u8, most: usize) -> Vec<(Complex32, u32)> {
    let Some(lay) = Layout::new(mode) else { return Vec::new() };
    if sym.len() < 8 || sym[0].len() != lay.n {
        return Vec::new();
    }
    let Some(whole) = whole_offset(sym, &lay) else { return Vec::new() };
    let (n, kc) = (lay.n as i64, (lay.kmax / 2) as i64);
    let bin = |k: usize| (k as i64 - kc + whole).rem_euclid(n) as usize;
    let Some(l0) = frame_position(sym, &lay, &bin) else { return Vec::new() };
    let maps: Vec<SymbolMap> = (0..4).map(|l| lay.map(l)).collect();
    let mut out = Vec::new();
    for (r, y) in sym.iter().enumerate().take(most) {
        let map = &maps[(l0 + r) % 4];
        out.extend(equalise(map, 1.0, &|k| y[bin(k)]).into_iter().zip(&map.data).map(|((z, _), &k)| (z, k as u32)));
    }
    out
}

/// DVB-T's data from the demodulated symbols of a capture (as `ofdm::demodulate` gives them, the fractional
/// frequency error taken out), its TPS fields as their numbers. It decodes about `max_bits` bits at most, and stops
/// when every service has its name.
pub(crate) fn read(sym: &[Vec<Complex32>], mode: u8, constellation: u8, rate: u8, max_bits: usize) -> Option<Data> {
    let mut demux = Demux::new();
    let (mut good, mut bad, mut symbols) = (0u32, 0u32, 0u32);
    packets(sym, mode, constellation, rate, &mut |_, per_symbol, packets| {
        for mut p in packets {
            if p.good {
                good += 1;
            } else {
                // the transport error indicator: the demultiplexer counts the packet and leaves it
                p.data[1] |= 0x80;
                bad += 1;
            }
            demux.push(&p.data);
        }
        symbols += 1;
        symbols as usize * per_symbol < max_bits && !demux.complete()
    })?;
    (good + bad > 0).then(|| Data { symbols, packets: good, bad_packets: bad, ts: demux.summary() })
}

/// The packets of the demodulated symbols: `sink` gets those that each symbol completed, with the symbol's number and the
/// decoded bits in one, and says whether to go on. How far the cells lay from their points comes back, dB.
pub(crate) fn packets(sym: &[Vec<Complex32>], mode: u8, constellation: u8, rate: u8, sink: &mut dyn FnMut(usize, usize, Vec<Packet>) -> bool) -> Option<f32> {
    let lay = Layout::new(mode)?;
    let v = [2usize, 4, 6].get(constellation as usize).copied()?;
    let rate = rate as usize;
    if rate >= PUNCTURE.len() || sym.len() < 8 || sym[0].len() != lay.n {
        return None;
    }
    let whole = whole_offset(sym, &lay)?;
    let (n, kc) = (lay.n as i64, (lay.kmax / 2) as i64);
    let bin = |k: usize| (k as i64 - kc + whole).rem_euclid(n) as usize;
    let l0 = frame_position(sym, &lay, &bin)?;
    let maps: Vec<SymbolMap> = (0..4).map(|l| lay.map(l)).collect();
    if maps.iter().any(|m| m.data.len() != lay.ndata) {
        return None;
    }
    let order = bit_order(lay.ndata, v);
    let (pattern, period) = PUNCTURE[rate];
    let per_symbol = lay.ndata * v / pattern.len() * period;
    // the cells' levels are the odd numbers up to `side`, over `unit`
    let (side, unit) = [(1f32, 2f32.sqrt()), (3.0, 10f32.sqrt()), (7.0, 42f32.sqrt())][constellation as usize];
    let level = |v: f32| (((v * unit + side) / 2.0).round() * 2.0 - side).clamp(-side, side) / unit;
    let (mut error, mut counted) = (0f32, 0u32);
    let mut vit = Viterbi::new();
    let mut stream = Stream::default();
    let mut bits = Vec::new();
    let mut words = vec![(Complex32::default(), 0f32); lay.ndata];
    let demap = Demap::new(v);
    let mut word_llr = vec![0f32; lay.ndata * v];
    let mut llr = vec![0f32; lay.ndata * v];
    for (r, y) in sym.iter().enumerate() {
        let l = (l0 + r) % 68;
        let cells = equalise(&maps[l % 4], 1.0, &|k| y[bin(k)]);
        for (z, _) in cells.iter().step_by(41) {
            error += (z - Complex32::new(level(z.re), level(z.im))).norm_sqr();
            counted += 1;
        }
        // out of the symbol interleaver: y_H(q) = y'_q in even symbols, y_q = y'_H(q) in odd ones
        for (q, &h) in lay.h.iter().enumerate() {
            if l % 2 == 0 {
                words[q] = cells[h];
            } else {
                words[h] = cells[q];
            }
        }
        for (&(z, w), llr) in words.iter().zip(word_llr.chunks_exact_mut(v)) {
            demap.cell(z, w, llr);
        }
        for (x, &(w, e)) in order.iter().enumerate() {
            llr[x] = word_llr[w as usize * v + e as usize];
        }
        depuncture(&llr, rate, &mut vit);
        vit.release(TRACEBACK, &mut bits);
        stream.push(&bits);
        bits.clear();
        if !sink(r, per_symbol, stream.take()) {
            break;
        }
    }
    Some(-10.0 * (error / counted.max(1) as f32).max(1e-6).log10())
}

// ---------- the transmitter (the synthesis) ----------

/// A made-up transport stream through every step of clause 4.3, as the data cells of each symbol in carrier order.
pub struct Source {
    mux: mpeg_ts::synth::Mux,
    lay: Layout,
    v: usize,
    rate: usize,
    /// Packets since the start of the group of eight, whose first sync byte is inverted.
    group: usize,
    fifos: Vec<VecDeque<u8>>,
    branch: usize,
    bits: VecDeque<u8>,
    reg: u32,
    order: Vec<(u32, u8)>,
    points: Vec<Complex32>,
}

impl Source {
    /// `mode`, `constellation` and `rate` as the TPS number them; none for 4K. It starts at a super-frame.
    pub fn new(mux: mpeg_ts::synth::Mux, mode: u8, constellation: u8, rate: u8) -> Option<Source> {
        let lay = Layout::new(mode)?;
        let v = [2usize, 4, 6].get(constellation as usize).copied()?;
        let rate = rate as usize;
        if rate >= PUNCTURE.len() {
            return None;
        }
        let points = (0..1usize << v).map(|p| t2::map_cell(&(0..v).map(|i| (p >> (v - 1 - i) & 1) as u8).collect::<Vec<_>>())).collect();
        Some(Source {
            mux,
            order: bit_order(lay.ndata, v),
            lay,
            v,
            rate,
            group: 0,
            fifos: (0..BRANCHES).map(|j| VecDeque::from(vec![0u8; j * N / BRANCHES])).collect(),
            branch: 0,
            bits: VecDeque::new(),
            reg: 0,
            points,
        })
    }

    /// The next packet: dispersed, protected by RS and through the interleaver, as bits.
    fn packet(&mut self) {
        let mut p = self.mux.packet();
        if self.group == 0 {
            p[0] = 0xB8;
        }
        for (b, s) in p[1..].iter_mut().zip(&dispersal()[188 * self.group..]) {
            *b ^= s;
        }
        self.group = (self.group + 1) % 8;
        let parity = reed_solomon().parity(&p);
        for byte in p.into_iter().chain(parity) {
            let fifo = &mut self.fifos[self.branch];
            fifo.push_back(byte);
            let out = fifo.pop_front().unwrap_or(0);
            self.branch = (self.branch + 1) % BRANCHES;
            self.bits.extend((0..8).rev().map(|i| out >> i & 1));
        }
    }

    /// The data cells of symbol `l` of its frame, in the order of the data carriers.
    pub fn symbol(&mut self, l: usize) -> Vec<Complex32> {
        let (pattern, period) = PUNCTURE[self.rate];
        let ndata = self.lay.ndata;
        let info = ndata * self.v / pattern.len() * period;
        while self.bits.len() < info {
            self.packet();
        }
        let input: Vec<u8> = self.bits.drain(..info).collect();
        let mut x = Vec::with_capacity(ndata * self.v);
        encode(&mut self.reg, &input, self.rate, &mut x);
        let mut words = vec![0usize; ndata];
        for (&b, &(w, e)) in x.iter().zip(&self.order) {
            words[w as usize] |= (b as usize) << (self.v - 1 - e as usize);
        }
        let mut y = vec![0usize; ndata];
        for (q, &h) in self.lay.h.iter().enumerate() {
            if l % 2 == 0 {
                y[h] = words[q];
            } else {
                y[q] = words[h];
            }
        }
        y.iter().map(|&p| self.points[p]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbt::synth::{Params, received, signal};

    #[test]
    fn energy_dispersal_starts_as_the_standard_says() {
        assert_eq!(&dispersal()[..2], &[0x03, 0xF6]);
        assert_eq!(dispersal().len(), 1503);
    }

    #[test]
    fn every_symbol_has_its_data_carriers_and_the_interleavers_permute() {
        for mode in [0u8, 1] {
            let lay = Layout::new(mode).unwrap();
            for l in 0..4 {
                assert_eq!(lay.data(l).len(), lay.ndata, "mode {mode} symbol {l}");
            }
            let mut h = lay.h.clone();
            h.sort_unstable();
            assert!(h.iter().enumerate().all(|(i, &v)| i == v));
            for v in [2usize, 4, 6] {
                let mut o: Vec<u32> = bit_order(lay.ndata, v).iter().map(|&(w, e)| w * v as u32 + e as u32).collect();
                o.sort_unstable();
                assert!(o.iter().enumerate().all(|(i, &x)| i as u32 == x));
            }
        }
        assert_eq!((0..6).map(|i| demux(i, 6)).collect::<Vec<_>>(), [0, 2, 4, 1, 3, 5]);
        assert_eq!((0..4).map(|i| demux(i, 4)).collect::<Vec<_>>(), [0, 2, 1, 3]);
    }

    #[test]
    fn viterbi_undoes_every_rate_through_noise() {
        let mut rng = crate::ofdm::synth::Rng(5);
        for rate in 0..5 {
            let period = PUNCTURE[rate].1;
            let bits: Vec<u8> = (0..period * 3000).map(|_| (rng.next() < 0.5) as u8).collect();
            let mut coded = Vec::new();
            encode(&mut 0, &bits, rate, &mut coded);
            // BPSK at about 6 dB Eb/N0 for 1/2, more for the punctured rates
            let sigma = [0.7f32, 0.6, 0.48, 0.42, 0.38][rate];
            let llr: Vec<f32> = coded.iter().map(|&b| 2.0 * (1.0 - 2.0 * b as f32 + sigma * rng.gauss()) / (sigma * sigma)).collect();
            let mut vit = Viterbi::new();
            let mut out = Vec::new();
            depuncture(&llr, rate, &mut vit);
            vit.release(0, &mut out);
            let errors = out.iter().zip(&bits).filter(|(a, b)| a != b).count();
            assert_eq!(out.len(), bits.len());
            assert!(errors * 2000 < bits.len(), "rate {rate}: {errors} errors in {}", bits.len());
        }
    }

    /// A capture of `seconds` from `from` into the signal, through `received` with an echo `echo_us` late.
    fn capture(p: &Params, bw: f64, from: f64, seconds: f64, cfo: f64, ppm: f64, noise: f32, echo_us: f64) -> Vec<Complex32> {
        let fs = bw * 8e6 / 7.0;
        let mut x = signal(p, bw, from + seconds, 7);
        let d = (echo_us * 1e-6 * fs) as usize;
        for i in (d..x.len()).rev() {
            let e = x[i - d] * Complex32::new(0.3, -0.2);
            x[i] += e;
        }
        let y = received(&x, fs, cfo, ppm, noise, 8);
        y[(from * fs) as usize..].to_vec()
    }

    #[test]
    fn decodes_services_through_noise_offset_drift_and_echo() {
        let names = ["Demo One", "Demo Kids", "Demo FM"];
        // (params, channel MHz, carriers of frequency error, noise)
        let cases = [
            (Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 3, cell_id: Some(0x0E21) }, 8.0, 3.4, 0.06),
            (Params { mode: 0, constellation: 0, hierarchy: 0, cr_hp: 0, cr_lp: 0, guard: 0, cell_id: None }, 7.0, -2.3, 0.2),
            (Params { mode: 0, constellation: 1, hierarchy: 0, cr_hp: 2, cr_lp: 0, guard: 2, cell_id: None }, 8.0, 11.6, 0.1),
            (Params { mode: 1, constellation: 1, hierarchy: 0, cr_hp: 4, cr_lp: 0, guard: 1, cell_id: None }, 6.0, -0.8, 0.05),
        ];
        for (p, bw, carriers, noise) in cases {
            let fs = bw * 8e6 / 7.0;
            let n = [2048.0, 8192.0][p.mode as usize];
            let y = capture(&p, bw, 0.137, 0.5, carriers * fs / n, 12.0, noise, 3.0);
            let r = crate::dvbt::report_with_data(&y, fs, None, 10_000_000).expect("TPS");
            let d = r.data.expect("data");
            let got: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
            assert_eq!(got, names, "{} {} {}: {d:?}", r.mode, r.constellation, r.code_rate);
            assert_eq!(d.ts.network_name.as_deref(), Some("Demo T"));
            assert!(d.packets > 50 && d.bad_packets == 0 && d.ts.errors == 0, "{} {} {}: {d:?}", r.mode, r.constellation, r.code_rate);
        }
    }
}
