//! The data of a DVB-T2 multiplex (ETSI EN 302 755): the symbols after P2, the PLPs in them and the transport
//! stream they carry.
//!
//! Each frame is located again from its own P1 and L1, so the dynamic signalling (where each PLP starts, how many
//! FEC blocks it has) is always that frame's. A data symbol is equalised from its own scattered pilots through the
//! channel's impulse response, as the P2 symbols are, so neither a drifting clock nor phase noise carries over from
//! one symbol to the next. The cells of a PLP then go back through the time interleaver, the cell interleaver, the
//! rotation of the constellation, the demultiplexer and the bit interleaver to LDPC and BCH decoding, and from the
//! base-band frames to transport stream packets for [`mpeg_ts::Demux`].
//!
//! Decoded: data and common PLPs of type 1 with 64 800-bit FEC blocks, an interleaving frame of one T2-frame, any
//! number of TI-blocks, normal and high efficiency mode. Not decoded: type 2 PLPs (sub-slicing), 16 200-bit blocks,
//! interleaving frames over several T2-frames, MISO.

use crate::dvb_fec::{self, Code, Decoder};
use crate::dvbt2::{self as t2, L1Post, L1Pre, Lock, PlpConfig, P1};
use crate::mpeg_ts::{self, Demux};
use rustfft::num_complex::Complex32;
use serde::Serialize;
use rustfft::Fft;
use std::sync::Arc;

/// What the PLPs of a multiplex gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Data {
    pub plps: Vec<PlpRead>,
    /// The tables of the transport streams, all PLPs together (each PLP carries a stream of its own).
    pub ts: mpeg_ts::Summary,
    /// T2-frames whose data symbols were demodulated.
    pub frames: u32,
    /// The cells of the richest PLP that a block of held in, for the card (`wasm.rs`): a rotated constellation
    /// turned back, its imaginary part taken from the cell that carried it.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// Cells of each PLP kept for its constellation.
const SEEN_CELLS: usize = 20_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PlpRead {
    pub id: u8,
    /// FEC blocks tried and those whose LDPC and BCH codewords held.
    pub blocks: u32,
    pub good: u32,
    /// Transport stream packets out, and those whose CRC-8 failed.
    pub packets: u32,
    pub bad_packets: u32,
}

// ---------- where the cells are ----------

/// The cells of one kind of data symbol.
pub(crate) struct SymbolMap {
    /// The data carriers in increasing order.
    pub data: Vec<usize>,
    /// The scattered (or frame closing) pilots on a regular grid, every `step` carriers, with their value before the
    /// PN chip.
    pub grid: Vec<(usize, f32)>,
    pub step: usize,
    /// Every pilot with its value before the PN chip (the transmitter).
    pub pilots: Vec<(usize, f32)>,
}

/// The carriers of the data symbols of one frame layout.
struct DataLayout {
    kmax: usize,
    kc: usize,
    np2: usize,
    /// Indexed by l mod Dy.
    normal: Vec<SymbolMap>,
    /// The frame closing symbol and how many of its cells carry data (CFC).
    closing: Option<(SymbolMap, usize)>,
}

fn pattern(pp: u8) -> Option<(usize, usize, f32)> {
    let &(_, dx, dy, a) = PILOT_PATTERNS.get((pp as usize).checked_sub(1)?)?;
    Some((dx as usize, dy as usize, a as f32))
}

/// The frame closing symbol is there for the combinations of table 64 (SISO).
fn has_closing(fft: usize, guard: u8, pp: u8) -> bool {
    let Some(&(gn, gd, _)) = t2::GUARDS.get(guard as usize) else { return false };
    FC_SISO.iter().any(|&(k, g, p)| {
        let (a, b) = g.split_once('/').unwrap();
        k as usize * 1024 == fft && p == pp && a.parse::<usize>() == Ok(gn) && b.parse::<usize>() == Ok(gd)
    })
}

/// The continual pilots (clause 9.2.4, annex G): the same carrier numbers in both carrier modes, with the carriers
/// of table G.2 added in extended mode.
fn continual(fft: usize, pp: u8, extended: bool) -> Vec<usize> {
    let p = pp as usize - 1;
    let &(_, groups, kmod) = CP_GROUPS_USED.iter().find(|g| g.0 as usize * 1024 == fft).unwrap();
    let mut cp: Vec<usize> = CP_GROUPS[..groups]
        .iter()
        .flat_map(|g| g[p].iter().map(|&k| if kmod > 0 { k as usize % kmod as usize } else { k as usize }))
        .collect();
    if extended {
        let ext: &[u16] = match fft {
            8192 => CP_EXT_8K[p],
            16384 => CP_EXT_16K[p],
            32768 => CP_EXT_32K[p],
            _ => &[],
        };
        cp.extend(ext.iter().map(|&k| k as usize));
    }
    cp.sort_unstable();
    cp.dedup();
    cp
}

fn tr_data(fft: usize) -> &'static [u16] {
    match fft {
        1024 => TR_DATA_1K,
        2048 => TR_DATA_2K,
        4096 => TR_DATA_4K,
        8192 => TR_DATA_8K,
        16384 => TR_DATA_16K,
        _ => TR_DATA_32K,
    }
}

fn a_cp(fft: usize) -> f32 {
    A_CP.iter().find(|a| a.0 as usize * 1024 == fft).map_or(1.0, |a| a.1 as f32)
}

impl DataLayout {
    /// The layout of a SISO frame; `tr` when tone reservation is on in the data symbols.
    fn new(fft: usize, extended: bool, pp: u8, tr: bool, closing: bool) -> Option<DataLayout> {
        let (dx, dy, a_sp) = pattern(pp)?;
        let (kmax0, kext) = t2::carriers(fft)?;
        if extended && kext == 0 {
            return None;
        }
        let (kmax, shift) = if extended { (kmax0 + 2 * kext, kext) } else { (kmax0, 0) };
        // the PRBS of the pilots: w_(k + Kext) in normal mode, w_k in extended mode (clause 9.2.2)
        let w = t2::pilot_prbs(kmax0 + 2 * kext + 1);
        let value = |k: usize, a: f32| if w[k + kext - shift] == 0 { a } else { -a };
        let cp = continual(fft, pp, extended);
        let (a_cp, tr_set) = (a_cp(fft), tr_data(fft));
        let normal = (0..dy)
            .map(|j| {
                let is_sp = |k: usize| (k + dx * dy - shift % (dx * dy)) % (dx * dy) == dx * j;
                let mut kind = vec![0u8; kmax + 1];
                for &k in &cp {
                    if k <= kmax {
                        kind[k] = 2;
                    }
                }
                for (k, v) in kind.iter_mut().enumerate() {
                    if is_sp(k) || k == 0 || k == kmax {
                        *v = 1;
                    }
                }
                if tr {
                    let sh = dx * ((j + if extended { kext / dx } else { 0 }) % dy);
                    for &t in tr_set {
                        kind[t as usize + sh] = 3;
                    }
                }
                let data = (0..=kmax).filter(|&k| kind[k] == 0).collect();
                let first = (dx * j + shift) % (dx * dy);
                let grid = (first..=kmax).step_by(dx * dy).map(|k| (k, value(k, a_sp))).collect();
                let pilots = (0..=kmax)
                    .filter_map(|k| match kind[k] {
                        1 => Some((k, value(k, a_sp))),
                        2 => Some((k, value(k, a_cp))),
                        _ => None,
                    })
                    .collect();
                SymbolMap { data, grid, step: dx * dy, pilots }
            })
            .collect();
        let closing = if closing {
            let cfc = FRAME_CLOSING
                .iter()
                .find(|f| f.0 as usize * 1024 == fft && f.1 == pp && f.2 == extended && f.3 == tr)
                .map(|f| f.5 as usize)?;
            let mut kind = vec![0u8; kmax + 1];
            for (k, v) in kind.iter_mut().enumerate() {
                if k % dx == 0 || k == kmax {
                    *v = 1;
                }
            }
            if (fft == 1024 && matches!(pp, 4 | 5)) || (fft == 2048 && pp == 7) {
                kind[kmax - 1] = 1;
            }
            if tr {
                for &t in t2::tr_p2(fft) {
                    kind[t as usize + shift] = 3;
                }
            }
            let data = (0..=kmax).filter(|&k| kind[k] == 0).collect();
            let grid = (0..=kmax).step_by(dx).map(|k| (k, value(k, a_sp))).collect();
            let pilots = (0..=kmax).filter(|&k| kind[k] == 1).map(|k| (k, value(k, a_sp))).collect();
            Some((SymbolMap { data, grid, step: dx, pilots }, cfc))
        } else {
            None
        };
        Some(DataLayout { kmax, kc: kmax / 2, np2: t2::np2_of(fft), normal, closing })
    }
}

impl DataLayout {
    /// The layout of a SISO frame as its L1-pre describes it. None for MISO: its scattered pilots give the two
    /// groups' channels only across symbols, which this receiver does not combine.
    fn of(pre: &L1Pre) -> Option<DataLayout> {
        if t2::is_miso(pre.s1) {
            return None;
        }
        let n = t2::fft_size(pre.s1, pre.s2)?;
        let pp = pre.pilot_pattern + 1;
        DataLayout::new(n, pre.bwt_ext, pp, pre.papr & 2 != 0, has_closing(n, pre.guard, pp))
    }

    /// The cells each data symbol of a frame of `symbols` gives the PLPs.
    fn cells(&self, symbols: usize) -> impl Iterator<Item = usize> + '_ {
        (0..symbols).map(move |i| match &self.closing {
            Some((_, cfc)) if i == symbols - 1 => *cfc,
            _ => self.normal[(self.np2 + i) % self.normal.len()].data.len(),
        })
    }
}

/// Chip l of the frame-level PN sequence (table 56).
fn pn_chip(l: usize) -> bool {
    let d = PN_HEX.as_bytes().get(l / 4).and_then(|&c| (c as char).to_digit(16)).unwrap_or(0);
    d >> (3 - l % 4) & 1 == 1
}

// ---------- demodulating the symbols ----------

/// The equalised cells of one symbol, with their signal-to-noise ratios, in carrier order. `y` is the FFT of the
/// symbol, `at` turns a carrier number into its corrected value.
pub(crate) fn equalise(map: &SymbolMap, sign: f32, at: &dyn Fn(usize) -> Complex32) -> Vec<(Complex32, f32)> {
    let hp: Vec<Complex32> = map.grid.iter().map(|&(k, v)| at(k) / (v * sign)).collect();
    if hp.len() < 2 {
        return vec![(Complex32::default(), 0.0); map.data.len()];
    }
    let step = map.step;
    let turn: Complex32 = hp.windows(2).map(|w| w[1] * w[0].conj()).sum();
    let slope = turn.arg() / step as f32;
    let flat: Vec<Complex32> =
        map.grid.iter().zip(&hp).map(|(&(k, _), &h)| h * Complex32::from_polar(1.0, -slope * k as f32)).collect();
    let smooth = t2::smooth_channel(&flat, step);
    let residual = flat.iter().enumerate().map(|(j, &v)| (v - smooth[j * step]).norm_sqr()).sum::<f32>() / flat.len() as f32;
    let a = map.grid[0].1;
    let noise = (residual * a * a).max(1e-12);
    let first = map.grid[0].0;
    let last = smooth.len() - 1;
    // the turn put back, carrier by carrier: the data carriers come in order
    let (mut turn, mut kt) = (Complex32::new(1.0, 0.0), 0usize);
    let step_turn = Complex32::from_polar(1.0, slope);
    map.data
        .iter()
        .map(|&k| {
            if k < kt || k - kt > 64 {
                (turn, kt) = (Complex32::from_polar(1.0, slope * k as f32), k);
            }
            while kt < k {
                (turn, kt) = (turn * step_turn, kt + 1);
            }
            let i = k.saturating_sub(first).min(last);
            let h = smooth[i] * turn;
            let w = h.norm_sqr();
            (if w > 0.0 { at(k) / h } else { Complex32::default() }, w / noise)
        })
        .collect()
}

/// The frequency interleaver's permutation, kept: every symbol of a frame needs one of two.
pub(crate) fn permutation(fft: usize, ndata: usize, odd: bool) -> std::rc::Rc<Vec<usize>> {
    thread_local! {
        static KEPT: std::cell::RefCell<Vec<((usize, usize, bool), std::rc::Rc<Vec<usize>>)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        if let Some((_, h)) = k.iter().find(|(key, _)| *key == (fft, ndata, odd)) {
            return h.clone();
        }
        let h = std::rc::Rc::new(t2::freq_permutation(fft, ndata, odd));
        if k.len() >= 8 {
            k.remove(0);
        }
        k.push(((fft, ndata, odd), h.clone()));
        h
    })
}

/// Where a frame's cells lay: the carrier of each (0 the lowest of `count`, `spacing_hz` apart), or `u32::MAX` for one
/// of the P2 symbols, which `frame_cells` does not follow to its carrier.
#[derive(Default)]
struct CellCarriers {
    k: Vec<u32>,
    count: u32,
    spacing_hz: f64,
}

/// The cells of a frame that PLPs may use, in the order of their addresses (clause 8.3.6.2): what is left of the P2
/// symbols after the L1 signalling, then every data symbol, and the carrier of each into `ks`. None when the frame
/// runs past the capture.
fn frame_cells(x: &[Complex32], fs: f64, lock: &Lock, lay: &DataLayout, fft: &Arc<dyn Fft<f32>>, ks: &mut CellCarriers) -> Option<Vec<(Complex32, f32)>> {
    let (n, tg) = (lock.fft, lock.tg);
    let back = tg / 4;
    let np2 = lay.np2;
    let lf = np2 + lock.pre.num_data_symbols as usize;
    if lock.start + lf * (n + tg) > x.len() {
        return None;
    }
    let dl1 = t2::D_PRE + lock.pre.post_size as usize;
    let mut out = Vec::new();
    for l in 0..np2 {
        out.extend_from_slice(lock.p2[l].get(dl1 / np2..)?);
    }
    *ks = CellCarriers { k: vec![u32::MAX; out.len()], count: lay.kmax as u32 + 1, spacing_hz: fs / n as f64 };
    let tau = 2.0 * std::f64::consts::PI;
    let mut y = vec![Complex32::default(); n];
    // the window starts a quarter of the guard early: each carrier turns by as much
    let early: Vec<Complex32> =
        (0..n).map(|k| Complex32::from_polar(1.0, (tau * back as f64 * (k as f64 - lay.kc as f64) / n as f64) as f32)).collect();
    let dw = rustfft::num_complex::Complex64::from_polar(1.0, -tau * lock.freq_hz / fs);
    for l in np2..lf {
        let s = lock.start + l * (n + tg) + tg - back;
        let mut w = rustfft::num_complex::Complex64::from_polar(1.0, -tau * lock.freq_hz * s as f64 / fs);
        for (v, &xi) in y.iter_mut().zip(&x[s..s + n]) {
            *v = xi * Complex32::new(w.re as f32, w.im as f32);
            w *= dw;
        }
        fft.process(&mut y);
        let bin = |k: usize| (k as i64 - lay.kc as i64 + lock.whole).rem_euclid(n as i64) as usize;
        let at = |k: usize| y[bin(k)] * early[k.min(n - 1)];
        let sign = if pn_chip(l) { -1.0 } else { 1.0 };
        let (map, used) = match &lay.closing {
            Some((m, cfc)) if l == lf - 1 => (m, *cfc),
            _ => {
                let m = &lay.normal[l % lay.normal.len()];
                (m, m.data.len())
            }
        };
        let cells = equalise(map, sign, &at);
        let h = permutation(n, cells.len(), l % 2 == 1);
        let mut c = t2::deinterleave(&cells, &h, n, l);
        c.truncate(used);
        out.extend(c);
        let k: Vec<u32> = map.data.iter().map(|&k| k as u32).collect();
        let mut k = t2::deinterleave(&k, &h, n, l);
        k.truncate(used);
        ks.k.extend(k);
    }
    Some(out)
}

// ---------- from cells to bits ----------

/// The cell interleaver's basic permutation L0 (clause 6.4).
fn cell_permutation(ncells: usize) -> Vec<usize> {
    let nd = usize::BITS as usize - (ncells - 1).leading_zeros() as usize;
    let taps: &[usize] = match nd {
        11 => &[0, 3],
        12 => &[0, 2],
        13 => &[0, 1, 4, 6],
        14 => &[0, 1, 4, 5, 9, 11],
        _ => &[0, 1, 2, 12],
    };
    let mut out = Vec::with_capacity(ncells);
    let mut r = 0usize;
    for i in 0..1usize << nd {
        r = match i {
            0 | 1 => 0,
            2 => 1,
            _ => r >> 1 | taps.iter().fold(0, |a, &t| a ^ (r >> t & 1)) << (nd - 2),
        };
        let v = (i % 2) << (nd - 1) | r;
        if v < ncells {
            out.push(v);
        }
    }
    out
}

/// The shift P(r) of the cell interleaver for each FEC block of a TI-block: bit-reversed counter values below Ncells.
fn cell_shifts(ncells: usize, blocks: usize) -> Vec<usize> {
    let nd = usize::BITS as usize - (ncells - 1).leading_zeros() as usize;
    let mut k = 0usize;
    (0..blocks)
        .map(|_| loop {
            let p = k.reverse_bits() >> (usize::BITS as usize - nd);
            k += 1;
            if p < ncells {
                break p;
            }
        })
        .collect()
}

/// The bit-to-cell demultiplexer of the normal FECFRAME (tables 13(a) to 13(c)).
fn demux(eta: usize, cod: u8) -> &'static [usize] {
    match (eta, cod) {
        (2, _) => &[0, 1],
        (4, 1) => &[0, 5, 1, 2, 4, 7, 3, 6],
        (4, _) => &[7, 1, 4, 2, 5, 3, 6, 0],
        (6, 1) => &[2, 7, 6, 9, 0, 3, 1, 8, 4, 11, 5, 10],
        (6, _) => &[11, 7, 3, 10, 6, 2, 9, 5, 1, 8, 4, 0],
        (8, 1) => &[2, 11, 3, 4, 0, 9, 1, 8, 10, 13, 7, 14, 6, 15, 5, 12],
        (8, 2) => &[7, 2, 9, 0, 4, 6, 13, 3, 14, 10, 15, 5, 8, 12, 11, 1],
        _ => &[15, 1, 13, 3, 8, 11, 9, 5, 10, 6, 4, 7, 12, 2, 14, 0],
    }
}

/// For cell q and its bit i of a normal FEC block, the codeword bit it carries: `order[q * eta + i]`. Undoes the
/// demultiplexer (clause 6.2.1), the column twist and the parity interleaver (clause 6.1.3).
fn bit_order(code: &Code, eta: usize, cod: u8) -> Vec<u32> {
    let n = code.n;
    let dm = demux(eta, cod);
    let nsub = dm.len();
    let twist: Option<&[u16]> = match eta {
        4 => Some(&TWIST_16QAM),
        6 => Some(&TWIST_64QAM),
        8 => Some(&TWIST_256QAM),
        _ => None,
    };
    // v_j comes from u at row j / Nc, column j % Nc; u_i went to column i / Nr, row (i + t_c) mod Nr
    let mut u_of_v: Vec<u32> = (0..n as u32).collect();
    if let Some(t) = twist {
        let nc = t.len();
        let nr = n / nc;
        for i in 0..n {
            let c = i / nr;
            let r = (i + t[c] as usize) % nr;
            u_of_v[r * nc + c] = i as u32;
        }
    }
    let (k, q) = (code.k, code.qldpc());
    let lambda = |u: usize| -> u32 {
        if twist.is_none() || u < k {
            return u as u32;
        }
        let (t, s) = ((u - k) / 360, (u - k) % 360);
        (k + q * s + t) as u32
    };
    let mut order = vec![0u32; n];
    for di in 0..n {
        let (d, e) = (di / nsub, dm[di % nsub]);
        let (cell, bit) = if nsub == 2 * eta { (2 * d + e / eta, e % eta) } else { (d, e) };
        order[cell * eta + bit] = lambda(u_of_v[di] as usize);
    }
    order
}

/// The rotation angle of the constellations (table 16).
fn rotation(eta: usize) -> Complex32 {
    let deg = match eta {
        2 => 29.0,
        4 => 16.8,
        6 => 8.6,
        _ => (1f64 / 16.0).atan().to_degrees(),
    };
    Complex32::from_polar(1.0, deg.to_radians() as f32)
}

/// LLRs of a rotated cell whose real and imaginary parts came through different carriers: each axis has its own
/// signal-to-noise ratio. Max-log over every point of the constellation: the nearest point with the bit 1 against the
/// nearest with 0, which decodes as well as the exact sum and costs no logarithms.
fn demap_rotated(re: (f32, f32), im: (f32, f32), points: &[Complex32], eta: usize, out: &mut [f32], m: &mut [f32]) {
    for (d, p) in m.iter_mut().zip(points) {
        *d = re.1 * (re.0 - p.re) * (re.0 - p.re) + im.1 * (im.0 - p.im) * (im.0 - p.im);
    }
    // bit i of the point's index is 0 in runs of 2^(eta-1-i) points, 1 in the next run
    for (i, o) in out.iter_mut().enumerate().take(eta) {
        let run = 1 << (eta - 1 - i);
        let (mut d0, mut d1) = (f32::INFINITY, f32::INFINITY);
        for pair in m.chunks_exact(2 * run) {
            d0 = pair[..run].iter().fold(d0, |a, &b| a.min(b));
            d1 = pair[run..].iter().fold(d1, |a, &b| a.min(b));
        }
        *o = d1 - d0;
    }
}

// ---------- base-band frames to packets ----------

/// Joins the data fields of base-band frames into transport stream packets (clause 5.1.8). DVB-S2 has the same frames.
#[derive(Default)]
pub(crate) struct Packets {
    carry: Vec<u8>,
    synced: bool,
    /// The last packet's unit after its sync byte, kept until the next one brings its CRC-8.
    pending: Option<Vec<u8>>,
    pub out: u32,
    pub bad: u32,
}

impl Packets {
    pub fn lost(&mut self, sink: &mut dyn FnMut(&[u8])) {
        if let Some(u) = self.pending.take() {
            self.packet(&u, false, sink);
        }
        self.carry.clear();
        self.synced = false;
    }

    /// One base-band frame, descrambled; false when its header fails its CRC.
    pub fn frame(&mut self, bb: &[u8], sink: &mut dyn FnMut(&[u8])) -> bool {
        if bb.len() < 10 {
            return false;
        }
        let h = &bb[..10];
        let mode = dvb_fec::crc8(&h[..9]) ^ h[9];
        if mode > 1 || h[0] >> 6 != 3 {
            self.lost(sink);
            return mode <= 1;
        }
        let npd = (h[0] >> 2 & 1) as usize;
        let upl = u16::from_be_bytes([h[2], h[3]]) as usize;
        let dfl = u16::from_be_bytes([h[4], h[5]]) as usize;
        let syncd = u16::from_be_bytes([h[7], h[8]]) as usize;
        let unit = if mode == 0 { upl / 8 } else { 187 + npd };
        if unit < 187 + (mode == 0) as usize || 80 + dfl > 8 * bb.len() {
            self.lost(sink);
            return true;
        }
        let data = &bb[10..10 + dfl / 8];
        if syncd == 0xFFFF {
            if self.synced {
                self.carry.extend_from_slice(data);
            }
            return true;
        }
        let off = syncd / 8;
        if off > data.len() {
            self.lost(sink);
            return true;
        }
        if self.synced && self.carry.len() + off == unit {
            let mut u = std::mem::take(&mut self.carry);
            u.extend_from_slice(&data[..off]);
            self.unit(&u, mode, sink);
        } else if self.synced && self.carry.len() + off != unit && !(self.carry.is_empty() && off == 0) {
            self.lost(sink);
        }
        let mut pos = off;
        while pos + unit <= data.len() {
            self.unit(&data[pos..pos + unit], mode, sink);
            pos += unit;
        }
        self.carry = data[pos..].to_vec();
        self.synced = true;
        true
    }

    fn unit(&mut self, u: &[u8], mode: u8, sink: &mut dyn FnMut(&[u8])) {
        if mode == 1 {
            self.packet(u, false, sink);
            return;
        }
        // in normal mode the sync byte of each packet carries the CRC-8 of the one before
        if let Some(prev) = self.pending.take() {
            let bad = dvb_fec::crc8(&prev) != u[0];
            self.bad += bad as u32;
            self.packet(&prev, bad, sink);
        }
        self.pending = Some(u[1..].to_vec());
    }

    /// One transport packet out: its 187 bytes after the sync byte, and what the unit adds behind them left out.
    fn packet(&mut self, body: &[u8], bad: bool, sink: &mut dyn FnMut(&[u8])) {
        let mut p = Vec::with_capacity(mpeg_ts::PACKET);
        p.push(0x47);
        p.extend_from_slice(&body[..187]);
        if bad {
            p[1] |= 0x80;
        }
        sink(&p);
        self.out += 1;
    }
}

// ---------- PLPs ----------

/// Decoding one PLP's cells into base-band frames, kept from frame to frame.
struct PlpFec {
    id: u8,
    code: &'static Code,
    dec: Decoder,
    eta: usize,
    rotated: bool,
    ncells: usize,
    order: Vec<u32>,
    l0: Vec<usize>,
    points: Vec<Complex32>,
    /// LLRs of blocks waiting to be decoded together.
    pending: Vec<Vec<f32>>,
    /// Its first cells as the points they stand for, each with its carrier.
    seen: Vec<(Complex32, u32)>,
    /// The carriers there are and their spacing.
    carriers: (u32, f64),
}

fn eta_of(modulation: u8) -> Option<usize> {
    Some(match modulation {
        0 => 2,
        1 => 4,
        2 => 6,
        3 => 8,
        _ => return None,
    })
}

/// Where a base-band frame goes, in order: None for a block that failed. It answers whether to go on.
type Sink<'a> = dyn FnMut(Option<Vec<u8>>) -> bool + 'a;

impl PlpFec {
    fn new(c: &PlpConfig) -> Option<PlpFec> {
        // type 1 data PLPs and common PLPs; 64 800-bit blocks; interleaving frames of one T2-frame
        if c.kind > 1 || c.fec != 1 || (c.til_type && c.til_length > 1) {
            return None;
        }
        let code = dvb_fec::NORMAL.get(c.cod as usize)?;
        let eta = eta_of(c.modulation)?;
        let ncells = code.n / eta;
        let r = rotation(eta);
        let points = (0..1usize << eta)
            .map(|s| {
                let y: Vec<u8> = (0..eta).map(|i| (s >> (eta - 1 - i) & 1) as u8).collect();
                t2::map_cell(&y) * if c.rotation { r } else { Complex32::new(1.0, 0.0) }
            })
            .collect();
        Some(PlpFec {
            id: c.id,
            code,
            dec: code.decoder(),
            eta,
            rotated: c.rotation,
            ncells,
            order: bit_order(code, eta, c.cod),
            l0: cell_permutation(ncells),
            points,
            pending: Vec::new(),
            seen: Vec::new(),
            carriers: (0, 0.0),
        })
    }

    /// Whether this decoder still fits the PLP's configuration, which a multiplex may change.
    fn fits(&self, c: &PlpConfig) -> bool {
        let code = dvb_fec::NORMAL.get(c.cod as usize);
        self.id == c.id && code.is_some_and(|k| std::ptr::eq(k, self.code)) && eta_of(c.modulation) == Some(self.eta) && self.rotated == c.rotation
    }

    /// The decoder for PLP `c` in `fecs`, made or remade when its configuration changed; None for a PLP it cannot
    /// decode.
    fn of<'a>(fecs: &'a mut Vec<PlpFec>, c: &PlpConfig) -> Option<&'a mut PlpFec> {
        match fecs.iter().position(|p| p.id == c.id) {
            Some(i) if fecs[i].fits(c) => Some(&mut fecs[i]),
            i => {
                if let Some(i) = i {
                    fecs.remove(i);
                }
                fecs.push(PlpFec::new(c)?);
                fecs.last_mut()
            }
        }
    }

    /// The PLP's cells of one frame (its interleaving frame) through to base-band frames, descrambled and in bytes,
    /// handed to `sink` in order until it says to stop.
    fn frame(&mut self, cells: &[(Complex32, f32)], ks: &CellCarriers, c: &PlpConfig, sink: &mut Sink) {
        let nblocks = c.blocks as usize;
        let total = nblocks * self.ncells;
        let start = c.start as usize;
        let Some(cells) = cells.get(start..start + total) else { return };
        let ks_all = ks.k.get(start..start + total);
        self.carriers = (ks.count, ks.spacing_hz);
        let nti = if c.til_type { 1 } else { (c.til_length as usize).max(1) };
        let mut at = 0;
        for s in 0..nti {
            let nf = nblocks / nti + usize::from(s >= nti - nblocks % nti);
            let (from, len) = (at, nf * self.ncells);
            let block = &cells[from..from + len];
            at += len;
            // the time interleaver wrote column-wise into Ncells/5 rows and read row-wise (clause 6.5.3)
            let (nr, nc) = (self.ncells / 5, 5 * nf);
            let ti_at = |i: usize| if c.til_length == 0 { i } else { (i % nr) * nc + i / nr };
            let ti: Vec<(Complex32, f32)> = (0..len).map(|i| block[ti_at(i)]).collect();
            for (r, &p) in cell_shifts(self.ncells, nf).iter().enumerate() {
                let d = &ti[r * self.ncells..(r + 1) * self.ncells];
                let g: Vec<(Complex32, f32)> = self.l0.iter().map(|&l| d[(l + p) % self.ncells]).collect();
                if self.seen.len() < SEEN_CELLS {
                    // the carriers through the same steps
                    let at_k = |l: usize| ks_all.map_or(u32::MAX, |k| k[from + ti_at(r * self.ncells + (l + p) % self.ncells)]);
                    let gk: Vec<u32> = self.l0.iter().map(|&l| at_k(l)).collect();
                    self.see(&g, &gk);
                }
                self.block(&g);
                if self.pending.len() == dvb_fec::LANES && !self.decode(sink) {
                    return;
                }
            }
        }
        self.decode(sink);
    }

    /// The cells of one FEC block and their carriers, for the constellation, until there are enough. A rotated point
    /// takes its Q from the next cell, on another carrier: it counts for the carrier of its I.
    fn see(&mut self, g: &[(Complex32, f32)], k: &[u32]) {
        let n = g.len();
        let back = rotation(self.eta).conj();
        for q in 0..n.min(SEEN_CELLS.saturating_sub(self.seen.len())) {
            let v = if self.rotated { Complex32::new(g[q].0.re, g[(q + 1) % n].0.im) * back } else { g[q].0 };
            self.seen.push((v, k.get(q).copied().unwrap_or(u32::MAX)));
        }
    }

    /// The constellation of the cells seen, against the PLP's points unrotated.
    fn constellation(&self) -> Option<crate::constellation::Constellation> {
        let name = ["qpsk", "qam16", "qam64", "qam256"].get(self.eta / 2 - 1)?;
        let back = if self.rotated { rotation(self.eta).conj() } else { Complex32::new(1.0, 0.0) };
        let ideal: Vec<Complex32> = self.points.iter().map(|p| p * back).collect();
        crate::constellation::measure_carriers(name, &self.seen, self.carriers.0, self.carriers.1, &ideal)
    }

    /// One FEC block's cells to LLRs, waiting to be decoded with the next ones.
    fn block(&mut self, g: &[(Complex32, f32)]) {
        let (eta, n) = (self.eta, self.ncells);
        let mut llr = vec![0f32; self.code.n];
        let mut soft = vec![0f32; eta];
        let mut m = vec![0f32; 1 << eta];
        for q in 0..n {
            if self.rotated {
                // the imaginary part of cell q travelled in cell q + 1 (clause 6.3)
                let (a, b) = (g[q], g[(q + 1) % n]);
                demap_rotated((a.0.re, a.1), (b.0.im, b.1), &self.points, eta, &mut soft, &mut m);
            } else {
                t2::demap_cell(g[q].0, g[q].1, eta, &mut soft);
            }
            for (i, &v) in soft.iter().enumerate() {
                llr[self.order[q * eta + i] as usize] = v.clamp(-50.0, 50.0);
            }
        }
        self.pending.push(llr);
    }

    /// The waiting blocks, all at once, to `sink` in their order; false once it said to stop.
    fn decode(&mut self, sink: &mut Sink) -> bool {
        let mut blocks = std::mem::take(&mut self.pending);
        let mut lanes: Vec<&mut [f32]> = blocks.iter_mut().map(Vec::as_mut_slice).collect();
        let ok = self.dec.decode_lanes(&mut lanes, 50);
        let kbch = self.code.kbch;
        let scrambler = dvb_fec::bb_scrambler();
        for (llr, ok) in blocks.iter().zip(ok) {
            let bits: Vec<u8> = llr[..self.code.k].iter().map(|&v| (v < 0.0) as u8).collect();
            let bb = (ok && self.code.bch_parity(&bits[..kbch]) == bits[kbch..]).then(|| {
                bits[..kbch].chunks_exact(8).zip(scrambler.chunks_exact(8)).map(|(b, s)| b.iter().zip(s).fold(0u8, |a, (&b, &s)| a << 1 | (b ^ s))).collect()
            });
            if !sink(bb) {
                return false;
            }
        }
        true
    }
}

/// One PLP's base-band frames, taken in order, joined into its transport stream and read.
struct PlpStream {
    packets: Packets,
    demux: Demux,
    read: PlpRead,
}

impl PlpStream {
    fn new(id: u8) -> PlpStream {
        PlpStream { packets: Packets::default(), demux: Demux::new(), read: PlpRead { id, ..Default::default() } }
    }

    /// The base-band frame of the next FEC block, None when the block failed.
    fn push(&mut self, bb: Option<&[u8]>) {
        self.read.blocks += 1;
        match bb {
            Some(bb) => {
                self.read.good += 1;
                self.packets.frame(bb, &mut |p| self.demux.push(p));
            }
            None => self.packets.lost(&mut |p| self.demux.push(p)),
        }
    }

    /// Nothing more to learn from this PLP: every service has its name, or its first blocks all failed, too weak here
    /// for its constellation and code rate.
    fn done(&self) -> bool {
        self.demux.complete() || (self.read.good == 0 && self.read.blocks >= 4)
    }
}

/// The streams of all PLPs as one list of services.
fn data(streams: &[PlpStream], frames: u32) -> Data {
    let mut ts = mpeg_ts::Summary::default();
    for p in streams {
        let s = p.demux.summary();
        ts.ts_id = ts.ts_id.or(s.ts_id);
        ts.original_network_id = ts.original_network_id.or(s.original_network_id);
        ts.network_id = ts.network_id.or(s.network_id);
        ts.network_name = ts.network_name.or(s.network_name);
        ts.utc = ts.utc.or(s.utc);
        (ts.packets, ts.errors) = (ts.packets + s.packets, ts.errors + s.errors);
        for v in s.services {
            if !ts.services.iter().any(|w| w.id == v.id) {
                ts.services.push(v);
            }
        }
    }
    let plps = streams.iter().map(|p| PlpRead { packets: p.packets.out, bad_packets: p.packets.bad, ..p.read.clone() }).collect();
    Data { plps, ts, frames, constellation: None }
}

/// Demodulates T2-frames to their cells, keeping the layout and the FFT plans from one frame to the next.
struct Demodulator {
    layout: Option<((usize, bool, u8, u8, u8), DataLayout)>,
    planner: rustfft::FftPlanner<f32>,
    /// Where the cells of the last frame lay.
    carriers: CellCarriers,
}

impl Demodulator {
    fn new() -> Demodulator {
        Demodulator { layout: None, planner: rustfft::FftPlanner::new(), carriers: CellCarriers::default() }
    }

    /// The cells of the frame whose L1 signalling `lock` read; None when the frame runs past `x`.
    fn cells(&mut self, x: &[Complex32], fs: f64, lock: &Lock) -> Option<Vec<(Complex32, f32)>> {
        let pre = &lock.pre;
        let key = (lock.fft, pre.bwt_ext, pre.pilot_pattern, pre.papr, pre.guard);
        if self.layout.as_ref().is_none_or(|(k, _)| *k != key) {
            self.layout = DataLayout::of(pre).map(|l| (key, l));
        }
        let (_, lay) = self.layout.as_ref()?;
        let fft = self.planner.plan_fft_forward(lock.fft);
        frame_cells(x, fs, lock, lay, &fft, &mut self.carriers)
    }
}

/// Decodes the PLPs of the T2-frames whose P1s start at `p1s` (sample, P1), until every service has its name or
/// `max_blocks` FEC blocks have been tried (a frame once begun is finished).
pub(crate) fn read(x: &[Complex32], fs: f64, p1s: &[(usize, &P1)], max_blocks: usize) -> Option<Data> {
    let mut fecs: Vec<PlpFec> = Vec::new();
    let mut streams: Vec<PlpStream> = Vec::new();
    let mut demod = Demodulator::new();
    let mut frames = 0u32;
    for &(at, p1) in p1s {
        let tried = streams.iter().map(|p| p.read.blocks as usize).sum::<usize>();
        if tried >= max_blocks || (!streams.is_empty() && streams.iter().all(PlpStream::done)) {
            break;
        }
        let Some(lock) = t2::lock_l1(x, fs, p1, at) else { continue };
        let Some(post) = &lock.post else { continue };
        if t2::is_miso(lock.pre.s1) {
            return None;
        }
        let Some(cells) = demod.cells(x, fs, &lock) else { continue };
        frames += 1;
        for c in &post.plps {
            let Some(fec) = PlpFec::of(&mut fecs, c) else { continue };
            let i = match streams.iter().position(|s| s.read.id == c.id) {
                Some(i) => i,
                None => {
                    streams.push(PlpStream::new(c.id));
                    streams.len() - 1
                }
            };
            let st = &mut streams[i];
            if !st.done() {
                fec.frame(&cells, &demod.carriers, c, &mut |bb| {
                    st.push(bb.as_deref());
                    !st.done()
                });
            }
        }
    }
    let held = |f: &&PlpFec| streams.iter().any(|s| s.read.id == f.id && s.read.good > 0);
    let constellation = fecs.iter().filter(held).max_by_key(|f| f.eta).and_then(PlpFec::constellation);
    (frames > 0).then(|| Data { constellation, ..data(&streams, frames) })
}

// ---------- live: frames decoded apart, streams joined in order ----------

/// What one T2-frame carried.
pub struct Frame {
    /// The modulation error ratio of its P2 symbols, dB.
    pub mer_db: f32,
    /// For each PLP, the base-band frames of its FEC blocks in order (descrambled, in bytes), None for one that failed.
    pub plps: Vec<(u8, Vec<Option<Vec<u8>>>)>,
}

/// Decodes T2-frames each on its own, as the workers of live reception do. What runs from frame to frame (packets cut
/// across base-band frames, the tables) is for `Streams`, which takes the frames in order.
pub struct FrameDecoder {
    demod: Demodulator,
    fecs: Vec<PlpFec>,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        FrameDecoder { demod: Demodulator::new(), fecs: Vec::new() }
    }
}

impl FrameDecoder {
    /// The T2-frame whose P1 starts `at` samples into `x` (at the elementary rate `fs`, mixed to the channel centre),
    /// which holds it whole. None when its signalling did not decode, or it is MISO (whose data is not demodulated
    /// yet).
    pub fn frame(&mut self, x: &[Complex32], fs: f64, p1: &P1, at: usize) -> Option<Frame> {
        let lock = t2::lock_l1(x, fs, p1, at)?;
        let post = lock.post.as_ref()?;
        if t2::is_miso(lock.pre.s1) {
            return None;
        }
        let cells = self.demod.cells(x, fs, &lock)?;
        let mut plps = Vec::new();
        for c in &post.plps {
            let Some(fec) = PlpFec::of(&mut self.fecs, c) else { continue };
            let mut out = Vec::new();
            fec.frame(&cells, &self.demod.carriers, c, &mut |bb| {
                out.push(bb);
                true
            });
            plps.push((c.id, out));
        }
        Some(Frame { mer_db: lock.mer_db, plps })
    }
}

/// The transport streams of a multiplex's PLPs, from T2-frames decoded apart and taken in order.
#[derive(Default)]
pub struct Streams {
    plps: Vec<PlpStream>,
    frames: u32,
}

impl Streams {
    /// The next T2-frame. A frame that was lost on the way breaks the streams' packets as a failed block does.
    pub fn push(&mut self, f: Option<&Frame>) {
        let Some(f) = f else {
            for s in &mut self.plps {
                s.packets.lost(&mut |p| s.demux.push(p));
            }
            return;
        };
        self.frames += 1;
        for (id, blocks) in &f.plps {
            let i = match self.plps.iter().position(|s| s.read.id == *id) {
                Some(i) => i,
                None => {
                    self.plps.push(PlpStream::new(*id));
                    self.plps.len() - 1
                }
            };
            for bb in blocks {
                self.plps[i].push(bb.as_deref());
            }
        }
    }

    /// What the streams gave so far.
    pub fn data(&self) -> Data {
        data(&self.plps, self.frames)
    }

    /// The elementary streams of programme `service` with their PIDs, and whether it is scrambled, once a PMT listed
    /// them.
    pub fn streams_of(&self, service: u16) -> Option<(Vec<(&'static str, u16)>, bool)> {
        self.plps.iter().find_map(|p| p.demux.streams_of(service))
    }

    pub fn texts_of(&self, service: u16) -> Vec<crate::tv_text::Text> {
        self.plps.iter().map(|p| p.demux.texts_of(service)).find(|t| !t.is_empty()).unwrap_or_default()
    }

    /// Hands the packets of `pids` on whole from now on (see `take_passed`).
    pub fn pass(&mut self, pids: &[u16]) {
        for p in &mut self.plps {
            p.demux.pass(pids);
        }
    }

    /// Each PLP is a transport stream of its own.
    pub fn demuxes(&mut self) -> impl Iterator<Item = &mut Demux> {
        self.plps.iter_mut().map(|p| &mut p.demux)
    }

    /// The packets of the PIDs passed, since the last call.
    pub fn take_passed(&mut self) -> Vec<u8> {
        self.plps.iter_mut().flat_map(|p| p.demux.take_passed()).collect()
    }
}

impl Frame {
    /// The frame as bytes, to go from a worker to whoever joins the streams: the MER, then for each PLP its id, its
    /// number of blocks and each block's base-band frame with its length (0 for a block that failed).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = self.mer_db.to_le_bytes().to_vec();
        b.push(self.plps.len() as u8);
        for (id, blocks) in &self.plps {
            b.push(*id);
            b.extend((blocks.len() as u16).to_le_bytes());
            for bb in blocks {
                let bb = bb.as_deref().unwrap_or_default();
                b.extend((bb.len() as u16).to_le_bytes());
                b.extend_from_slice(bb);
            }
        }
        b
    }

    pub fn from_bytes(b: &[u8]) -> Option<Frame> {
        let mer_db = f32::from_le_bytes(b.get(..4)?.try_into().ok()?);
        let mut at = 5;
        let mut plps = Vec::new();
        for _ in 0..*b.get(4)? {
            let id = *b.get(at)?;
            let n = u16::from_le_bytes(b.get(at + 1..at + 3)?.try_into().ok()?);
            at += 3;
            let mut blocks = Vec::new();
            for _ in 0..n {
                let len = u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize;
                blocks.push((len > 0).then(|| b.get(at + 2..at + 2 + len).map(<[u8]>::to_vec)).flatten());
                if len > 0 && blocks.last()?.is_none() {
                    return None;
                }
                at += 2 + len;
            }
            plps.push((id, blocks));
        }
        Some(Frame { mer_db, plps })
    }
}

/// Samples as signed 8-bit pairs to complex values, their mean (the radio's DC offset) taken out.
pub fn cs8_iq(cs8: &[u8]) -> Vec<Complex32> {
    let mut iq = crate::filter::cs8_to_complex(cs8);
    let mean = iq.iter().sum::<Complex32>() / iq.len().max(1) as f32;
    for v in &mut iq {
        *v -= mean;
    }
    iq
}

/// A T2-frame cut out of the stream for a worker: its samples from a little before its P1 to a little past the next
/// one, and its P1.
pub struct Cut {
    pub cs8: Vec<u8>,
    /// Where the P1 starts in `cs8`, in samples.
    pub at: usize,
    pub p1: P1,
    /// Where it starts in the whole stream, in samples.
    pub sample: u64,
}

/// Cuts a stream of samples at a channel's elementary rate, centred on the channel, into its T2-frames. It looks for
/// P1 symbols everywhere until it has found two, then only where the gaps between the last ones say the next will be;
/// a missed one sends it back to looking everywhere.
pub struct Cutter {
    fs: f64,
    /// cs8 samples from `base` on.
    buf: Vec<u8>,
    base: u64,
    /// The last P1 found, whose frame is not cut yet.
    last: Option<(u64, P1)>,
    /// The last two gaps between P1s (frames and future extension frames may take turns).
    gaps: [u64; 2],
    /// How far the stream had come when it was last looked through everywhere.
    searched: u64,
}

/// Samples kept on either side of a frame, for the timing to wander in.
const MARGIN: usize = 500;
/// How far from where it should be a P1 is looked for, in samples.
const WINDOW: usize = 2_000;

impl Cutter {
    pub fn new(fs: f64) -> Cutter {
        Cutter { fs, buf: Vec::new(), base: 0, last: None, gaps: [0; 2], searched: 0 }
    }

    fn samples(&self) -> usize {
        self.buf.len() / 2
    }

    fn drop_before(&mut self, sample: u64) {
        let n = (sample.saturating_sub(self.base) as usize).min(self.samples());
        self.buf.drain(..2 * n);
        self.base += n as u64;
    }

    /// T2 P1s in the stream's samples [from, to), with where they start in the stream.
    fn find(&self, from: u64, to: u64) -> Vec<(u64, P1)> {
        let (a, b) = ((from - self.base) as usize, (to - self.base) as usize);
        let x = cs8_iq(&self.buf[2 * a..2 * b]);
        t2::find_p1(&x, self.fs).into_iter().filter(|(_, p)| p.s1 != 2).map(|(at, p)| (from + at as u64, p)).collect()
    }

    /// The next samples; the frames they completed.
    pub fn push(&mut self, cs8: &[u8], out: &mut Vec<Cut>) {
        self.buf.extend_from_slice(cs8);
        let end = self.base + self.samples() as u64;
        // a frame lasts 250 ms at most
        let longest = (0.25 * self.fs) as u64 + t2::LEN as u64;
        loop {
            let Some((at, p1)) = self.last.clone() else {
                // a frame's worth at least, and looked through again every 50 ms until two P1s are in
                if end - self.base < longest || end < self.searched + (0.05 * self.fs) as u64 {
                    return;
                }
                self.searched = end;
                let found = self.find(self.base, end);
                match found.as_slice() {
                    [a, b, ..] => {
                        self.gaps = [b.0 - a.0; 2];
                        self.last = Some(a.clone());
                        self.drop_before(a.0 - MARGIN.min(a.0 as usize) as u64);
                    }
                    _ if end - self.base >= 2 * longest => self.drop_before(end - longest),
                    _ => return,
                }
                continue;
            };
            let mut next = None;
            for gap in [self.gaps[0], self.gaps[1]] {
                let (from, to) = (at + gap - WINDOW as u64, at + gap + (t2::LEN + WINDOW) as u64);
                if to + MARGIN as u64 > end {
                    return;
                }
                if let Some(n) = self.find(from, to).into_iter().next() {
                    next = Some(n);
                    break;
                }
            }
            let Some((nat, np1)) = next else {
                self.last = None;
                self.drop_before(at + t2::LEN as u64);
                continue;
            };
            let from = at - MARGIN.min(at as usize) as u64;
            let (a, b) = ((from - self.base) as usize, (nat + MARGIN as u64 - self.base) as usize);
            out.push(Cut { cs8: self.buf[2 * a..2 * b].to_vec(), at: (at - from) as usize, p1, sample: at });
            self.gaps = [nat - at, self.gaps[0]];
            self.last = Some((nat, np1));
            self.drop_before(nat - MARGIN as u64);
        }
    }
}

// ---------- the transmitter (tests and the demo) ----------

/// The transport streams of a T2 multiplex's PLPs, one each (the demo's made-up ones), kept from one T2-frame to the
/// next.
pub struct Source {
    streams: Vec<(u8, Stream)>,
    rng: crate::ofdm::synth::Rng,
}

/// One PLP's transport stream as base-band frames.
struct Stream {
    mux: mpeg_ts::synth::Mux,
    /// What did not fit the last base-band frame of the user packet it was in.
    rest: Vec<u8>,
    /// The CRC-8 of the last user packet: normal mode carries it where the next one's sync byte was.
    crc: u8,
}

impl Source {
    pub fn new(seed: u64) -> Source {
        Source { streams: Vec::new(), rng: crate::ofdm::synth::Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1) }
    }

    /// PLP `plp` carries `mux` instead of the demo's made-up one.
    pub fn set_mux(&mut self, plp: u8, mux: mpeg_ts::synth::Mux) {
        self.streams.retain(|s| s.0 != plp);
        self.streams.push((plp, Stream { mux, rest: Vec::new(), crc: 0 }));
    }

    pub fn mux(&mut self, plp: u8) -> Option<&mut mpeg_ts::synth::Mux> {
        self.streams.iter_mut().find(|s| s.0 == plp).map(|s| &mut s.1.mux)
    }

    fn stream(&mut self, plp: u8) -> &mut Stream {
        let i = match self.streams.iter().position(|s| s.0 == plp) {
            Some(i) => i,
            None => {
                self.streams.push((plp, Stream { mux: mpeg_ts::synth::Mux::example(plp), rest: Vec::new(), crc: 0 }));
                self.streams.len() - 1
            }
        };
        &mut self.streams[i].1
    }

    fn dummy(&mut self) -> Complex32 {
        let mut b = || if self.rng.next() < 0.5 { 1.0 } else { -1.0 };
        Complex32::new(b(), b()) / 2f32.sqrt()
    }
}

impl Stream {
    /// One base-band frame of `kbch` bits, scrambled (clause 5.1.6 to 5.1.8); `hem` leaves the sync bytes out where
    /// normal mode puts the CRC-8s.
    fn bbframe(&mut self, kbch: usize, hem: bool) -> Vec<u8> {
        let room = (kbch - 80) / 8;
        let syncd = if self.rest.len() < room { self.rest.len() as u16 * 8 } else { 0xFFFF };
        let mut data = std::mem::take(&mut self.rest);
        while data.len() < room {
            let p = self.mux.packet();
            if !hem {
                data.push(self.crc);
                self.crc = dvb_fec::crc8(&p[1..]);
            }
            data.extend_from_slice(&p[1..]);
        }
        self.rest = data.split_off(room);
        let (upl, sync, mode): (u16, u8, u8) = if hem { (0, 0, 1) } else { (1504, 0x47, 0) };
        let dfl = (kbch - 80) as u16;
        // TS, one stream, constant coding, no ISSY, no deleted null packets
        let mut h = vec![0xF0, 0, (upl >> 8) as u8, upl as u8, (dfl >> 8) as u8, dfl as u8, sync, (syncd >> 8) as u8, syncd as u8];
        h.push(dvb_fec::crc8(&h) ^ mode);
        let mut bits: Vec<u8> = h.iter().chain(&data).flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1)).collect();
        for (b, s) in bits.iter_mut().zip(dvb_fec::bb_scrambler()) {
            *b ^= s;
        }
        bits
    }

}

impl Source {
    /// The cells of one interleaving frame of a PLP, as the frame builder takes them (clause 6).
    fn plp(&mut self, c: &PlpConfig) -> Option<Vec<Complex32>> {
        let code = dvb_fec::NORMAL.get(c.cod as usize)?;
        let eta = eta_of(c.modulation)?;
        let ncells = code.n / eta;
        let order = bit_order(code, eta, c.cod);
        let l0 = cell_permutation(ncells);
        let r = if c.rotation { rotation(eta) } else { Complex32::new(1.0, 0.0) };
        // the constellation by the value of a cell's bits, y0 the most significant
        let points: Vec<Complex32> = (0..1usize << eta)
            .map(|v| t2::map_cell(&(0..eta).map(|i| (v >> (eta - 1 - i) & 1) as u8).collect::<Vec<_>>()) * r)
            .collect();
        let nblocks = c.blocks as usize;
        let nti = if c.til_type { 1 } else { (c.til_length as usize).max(1) };
        let mut out = Vec::with_capacity(nblocks * ncells);
        for s in 0..nti {
            let nf = nblocks / nti + usize::from(s >= nti - nblocks % nti);
            let mut block = Vec::with_capacity(nf * ncells);
            for &p in &cell_shifts(ncells, nf) {
                let mut info = self.stream(c.id).bbframe(code.kbch, c.mode == 1);
                let parity = code.bch_parity(&info);
                info.extend(parity);
                let cw = code.encode(&info);
                let f: Vec<Complex32> = (0..ncells)
                    .map(|q| points[order[q * eta..(q + 1) * eta].iter().fold(0, |v, &o| v << 1 | cw[o as usize] as usize)])
                    .collect();
                // the imaginary part of each cell goes one cell later (clause 6.3)
                let g = |q: usize| if c.rotation { Complex32::new(f[q].re, f[(q + ncells - 1) % ncells].im) } else { f[q] };
                let mut d = vec![Complex32::default(); ncells];
                for (q, &l) in l0.iter().enumerate() {
                    d[(l + p) % ncells] = g(q);
                }
                block.extend(d);
            }
            if c.til_length == 0 {
                out.extend(block);
            } else {
                let (nr, nc) = (ncells / 5, 5 * nf);
                let mut t = vec![Complex32::default(); block.len()];
                for (i, &v) in block.iter().enumerate() {
                    t[(i % nr) * nc + i / nr] = v;
                }
                out.extend(t);
            }
        }
        Some(out)
    }
}

/// What the PLPs give one T2-frame: the cells after the L1 signalling in the P2 symbols (`p2_free` of them), and the
/// spectrum of each data symbol by carrier number. None when the layout is not one this module knows or the PLPs do
/// not fit; then the caller fills the frame with noise.
pub(crate) fn synth_symbols(pre: &L1Pre, post: &L1Post, src: &mut Source, p2_free: usize) -> Option<(Vec<Complex32>, Vec<Vec<Complex32>>)> {
    let lay = DataLayout::of(pre)?;
    let n = t2::fft_size(pre.s1, pre.s2)?;
    let symbols = pre.num_data_symbols as usize;
    let total = p2_free + lay.cells(symbols).sum::<usize>();
    // every PLP must be one this module decodes and fit the frame
    let fits = |c: &PlpConfig| -> Option<usize> {
        let code = dvb_fec::NORMAL.get(c.cod as usize)?;
        let end = c.start as usize + c.blocks as usize * (code.n / eta_of(c.modulation)?);
        (c.kind <= 1 && c.fec == 1 && !(c.til_type && c.til_length > 1) && end <= total).then_some(end)
    };
    if post.plps.iter().any(|c| fits(c).is_none()) {
        return None;
    }
    let mut cells: Vec<Complex32> = (0..total).map(|_| src.dummy()).collect();
    for c in &post.plps {
        let plp = src.plp(c)?;
        cells[c.start as usize..c.start as usize + plp.len()].copy_from_slice(&plp);
    }
    let mut at = p2_free;
    let mut spectra = Vec::with_capacity(symbols);
    for (i, used) in lay.cells(symbols).enumerate().collect::<Vec<_>>() {
        let l = lay.np2 + i;
        let map = match &lay.closing {
            Some((m, _)) if i == symbols - 1 => m,
            _ => &lay.normal[l % lay.normal.len()],
        };
        // a frame closing symbol's cells past CFC are not modulated
        let mut x = cells[at..at + used].to_vec();
        x.resize(map.data.len(), Complex32::default());
        at += used;
        let h = permutation(n, x.len(), l % 2 == 1);
        let a = t2::interleave(&x, &h, n, l);
        let mut spec = vec![Complex32::default(); lay.kmax + 1];
        for (&k, &v) in map.data.iter().zip(&a) {
            spec[k] = v;
        }
        let sign = if pn_chip(l) { -1.0 } else { 1.0 };
        for &(k, v) in &map.pilots {
            spec[k] = Complex32::new(v * sign, 0.0);
        }
        spectra.push(spec);
    }
    cells.truncate(p2_free);
    Some((cells, spectra))
}

// ---------- tables of EN 302 755 ----------

/// Column twist tc for 16-QAM: Nc = 8 columns, Nr = 8 100 rows.
const TWIST_16QAM: [u16; 8] = [0, 0, 2, 4, 4, 5, 7, 7];
/// Column twist tc for 64-QAM: Nc = 12 columns, Nr = 5 400 rows.
const TWIST_64QAM: [u16; 12] = [0, 0, 2, 2, 3, 4, 4, 5, 5, 7, 8, 9];
/// Column twist tc for 256-QAM: Nc = 16 columns, Nr = 4 050 rows.
const TWIST_256QAM: [u16; 16] = [0, 2, 2, 2, 2, 3, 7, 15, 16, 20, 22, 22, 27, 27, 28, 32];

/// (PP, Dx, Dy, A_SP). Pilot if k mod (Dx*Dy) = Dx*(l mod Dy) (normal), (k - Kext) mod (Dx*Dy) = Dx*(l mod Dy) (ext).
const PILOT_PATTERNS: [(u8, u32, u32, f64); 8] = [
    (1, 3, 4, 4.0 / 3.0),
    (2, 6, 2, 4.0 / 3.0),
    (3, 6, 4, 7.0 / 4.0),
    (4, 12, 2, 7.0 / 4.0),
    (5, 12, 4, 7.0 / 3.0),
    (6, 24, 2, 7.0 / 3.0),
    (7, 24, 4, 7.0 / 3.0),
    (8, 6, 16, 7.0 / 3.0),
];

/// A_CP per FFT size (table 62). A cell that is both a continual and a scattered pilot takes A_SP.
const A_CP: [(u32, f64); 6] = [
    (1, 4.0 / 3.0),
    (2, 4.0 / 3.0),
    (4, 4.0 * std::f64::consts::SQRT_2 / 3.0),
    (8, 8.0 / 3.0),
    (16, 8.0 / 3.0),
    (32, 8.0 / 3.0),
];
/// (FFT in K, number of CP groups used: CP1..CPn, Kmod) (table 61). Below 32K, k = k_32K mod Kmod; 32K uses k_32K.
const CP_GROUPS_USED: [(u32, usize, u32); 6] =
    [(1, 1, 1632), (2, 2, 1632), (4, 3, 3264), (8, 4, 6528), (16, 5, 13056), (32, 6, 0)];

// Table G.1: carrier indices k_32K of each CP group for each pilot pattern. A missing const is an empty cell.
// The same indices are used in extended carrier mode (no shift by Kext); table G.2 adds carriers on top.
/// CP1 (all modes), PP1: 20 carriers.
const CP1_PP1: &[u16] = &[
    116, 255, 285, 430, 518, 546, 601, 646, 744, 1662, 1893, 1995, 2322, 3309, 3351, 3567, 3813, 4032, 5568, 5706,
];
/// CP1 (all modes), PP2: 20 carriers.
const CP1_PP2: &[u16] = &[
    116, 318, 390, 430, 474, 518, 601, 646, 708, 726, 1752, 1758, 1944, 2100, 2208, 2466, 3792, 5322, 5454, 5640,
];
/// CP1 (all modes), PP3: 22 carriers.
const CP1_PP3: &[u16] = &[
    116, 318, 342, 426, 430, 518, 582, 601, 646, 816, 1758, 1764, 2400, 3450, 3504, 3888, 4020, 4932, 5154, 5250, 5292,
    5334,
];
/// CP1 (all modes), PP4: 20 carriers.
const CP1_PP4: &[u16] = &[
    108, 116, 144, 264, 288, 430, 518, 564, 636, 646, 828, 2184, 3360, 3396, 3912, 4032, 4932, 5220, 5676, 5688,
];
/// CP1 (all modes), PP5: 19 carriers.
const CP1_PP5: &[u16] = &[
    108, 116, 228, 430, 518, 601, 646, 804, 1644, 1680, 1752, 1800, 1836, 3288, 3660, 4080, 4932, 4968, 5472,
];
/// CP1 (all modes), PP7: 15 carriers.
const CP1_PP7: &[u16] = &[264, 360, 1848, 2088, 2112, 2160, 2256, 2280, 3936, 3960, 3984, 5016, 5136, 5208, 5664];
/// CP2 (2K-32K), PP1: 25 carriers.
const CP2_PP1: &[u16] = &[
    1022, 1224, 1302, 1371, 1495, 2261, 2551, 2583, 2649, 2833, 2925, 3192, 4266, 5395, 5710, 5881, 8164, 10568, 11069,
    11560, 12631, 12946, 13954, 16745, 21494,
];
/// CP2 (2K-32K), PP2: 22 carriers.
const CP2_PP2: &[u16] = &[
    1022, 1092, 1369, 1416, 1446, 1495, 2598, 2833, 2928, 3144, 4410, 4800, 5710, 5881, 6018, 6126, 10568, 11515,
    12946, 13954, 15559, 16681,
];
/// CP2 (2K-32K), PP3: 20 carriers.
const CP2_PP3: &[u16] = &[
    1022, 1495, 2261, 2551, 2802, 2820, 2833, 2922, 4422, 4752, 4884, 5710, 8164, 10568, 11069, 11560, 12631, 12946,
    16745, 21494,
];
/// CP2 (2K-32K), PP4: 23 carriers.
const CP2_PP4: &[u16] = &[
    601, 1022, 1092, 1164, 1369, 1392, 1452, 1495, 2261, 2580, 2833, 3072, 4320, 4452, 5710, 5881, 6048, 10568, 11515,
    12946, 13954, 15559, 16681,
];
/// CP2 (2K-32K), PP5: 23 carriers.
const CP2_PP5: &[u16] = &[
    852, 1022, 1495, 2508, 2551, 2604, 2664, 2736, 2833, 3120, 4248, 4512, 4836, 5710, 5940, 6108, 8164, 10568, 11069,
    11560, 12946, 13954, 21494,
];
/// CP2 (2K-32K), PP7: 30 carriers.
const CP2_PP7: &[u16] = &[
    116, 430, 518, 601, 646, 1022, 1296, 1368, 1369, 1495, 2833, 3024, 4416, 4608, 4776, 5710, 5881, 6168, 7013, 8164,
    10568, 10709, 11515, 12946, 15559, 23239, 24934, 25879, 26308, 26674,
];
/// CP3 (4K-32K), PP2: 2 carriers.
const CP3_PP2: &[u16] = &[2261, 8164];
/// CP3 (4K-32K), PP3: 1 carriers.
const CP3_PP3: &[u16] = &[13954];
/// CP3 (4K-32K), PP4: 1 carriers.
const CP3_PP4: &[u16] = &[8164];
/// CP3 (4K-32K), PP5: 3 carriers.
const CP3_PP5: &[u16] = &[648, 4644, 16745];
/// CP3 (4K-32K), PP7: 5 carriers.
const CP3_PP7: &[u16] = &[456, 480, 2261, 6072, 17500];
/// CP4 (8K-32K), PP2: 2 carriers.
const CP4_PP2: &[u16] = &[10709, 19930];
/// CP4 (8K-32K), PP4: 2 carriers.
const CP4_PP4: &[u16] = &[10709, 19930];
/// CP4 (8K-32K), PP5: 1 carriers.
const CP4_PP5: &[u16] = &[12631];
/// CP4 (8K-32K), PP7: 3 carriers.
const CP4_PP7: &[u16] = &[1008, 6120, 13954];
/// CP4 (8K-32K), PP8: 47 carriers.
const CP4_PP8: &[u16] = &[
    116, 132, 180, 430, 518, 601, 646, 1022, 1266, 1369, 1495, 2261, 2490, 2551, 2712, 2833, 3372, 3438, 4086, 4098,
    4368, 4572, 4614, 4746, 4830, 4968, 5395, 5710, 5881, 7649, 8164, 10568, 11069, 11560, 12631, 12946, 13954, 15760,
    16612, 16745, 17500, 19078, 19930, 21494, 22867, 25879, 26308,
];
/// CP5 (16K-32K), PP1: 44 carriers.
const CP5_PP1: &[u16] = &[
    1369, 7013, 7215, 7284, 7649, 7818, 8025, 8382, 8733, 8880, 9249, 9432, 9771, 10107, 10110, 10398, 10659, 10709,
    10785, 10872, 11115, 11373, 11515, 11649, 11652, 12594, 12627, 12822, 12984, 15760, 16612, 17500, 18358, 19078,
    19930, 20261, 20422, 22124, 22867, 23239, 24934, 25879, 26308, 26674,
];
/// CP5 (16K-32K), PP2: 41 carriers.
const CP5_PP2: &[u16] = &[
    6744, 7013, 7020, 7122, 7308, 7649, 7674, 7752, 7764, 8154, 8190, 8856, 8922, 9504, 9702, 9882, 9924, 10032, 10092,
    10266, 10302, 10494, 10530, 10716, 11016, 11076, 11160, 11286, 11436, 11586, 12582, 13002, 17500, 18358, 19078,
    22124, 23239, 24073, 24934, 25879, 26308,
];
/// CP5 (16K-32K), PP3: 44 carriers.
const CP5_PP3: &[u16] = &[
    1369, 5395, 5881, 6564, 6684, 7013, 7649, 8376, 8544, 8718, 8856, 9024, 9132, 9498, 9774, 9840, 10302, 10512,
    10566, 10770, 10914, 11340, 11418, 11730, 11742, 12180, 12276, 12474, 12486, 15760, 16612, 17500, 18358, 19078,
    19930, 20261, 20422, 22124, 22867, 23239, 24934, 25879, 26308, 26674,
];
/// CP5 (16K-32K), PP4: 44 carriers.
const CP5_PP4: &[u16] = &[
    6612, 6708, 7013, 7068, 7164, 7224, 7308, 7464, 7649, 7656, 7716, 7752, 7812, 7860, 8568, 8808, 8880, 9072, 9228,
    9516, 9696, 9996, 10560, 10608, 10728, 11148, 11232, 11244, 11496, 11520, 11664, 11676, 11724, 11916, 17500, 18358,
    19078, 21284, 22124, 23239, 24073, 24934, 25879, 26308,
];
/// CP5 (16K-32K), PP5: 44 carriers.
const CP5_PP5: &[u16] = &[
    1369, 2261, 5395, 5881, 6552, 6636, 6744, 6900, 7032, 7296, 7344, 7464, 7644, 7649, 7668, 7956, 8124, 8244, 8904,
    8940, 8976, 9216, 9672, 9780, 10224, 10332, 10709, 10776, 10944, 11100, 11292, 11364, 11496, 11532, 11904, 12228,
    12372, 12816, 15760, 16612, 17500, 19078, 22867, 25879,
];
/// CP5 (16K-32K), PP6: 88 carriers.
const CP5_PP6: &[u16] = &[
    116, 384, 408, 518, 601, 646, 672, 960, 1022, 1272, 1344, 1369, 1495, 1800, 2040, 2261, 2833, 3192, 3240, 3768,
    3864, 3984, 4104, 4632, 4728, 4752, 4944, 5184, 5232, 5256, 5376, 5592, 5616, 5710, 5808, 5881, 6360, 6792, 6960,
    7013, 7272, 7344, 7392, 7536, 7649, 7680, 7800, 8064, 8160, 8164, 8184, 8400, 8808, 8832, 9144, 9648, 9696, 9912,
    10008, 10200, 10488, 10568, 10656, 10709, 11088, 11160, 11515, 11592, 12048, 12264, 12288, 12312, 12552, 12672,
    12946, 13954, 15559, 16681, 17500, 19078, 20422, 21284, 22124, 23239, 24934, 25879, 26308, 26674,
];
/// CP5 (16K-32K), PP7: 35 carriers.
const CP5_PP7: &[u16] = &[
    6984, 7032, 7056, 7080, 7152, 7320, 7392, 7536, 7649, 7704, 7728, 7752, 8088, 8952, 9240, 9288, 9312, 9480, 9504,
    9840, 9960, 10320, 10368, 10728, 10752, 11448, 11640, 11688, 11808, 12192, 12240, 12480, 12816, 16681, 22124,
];
/// CP5 (16K-32K), PP8: 39 carriers.
const CP5_PP8: &[u16] = &[
    6720, 6954, 7013, 7026, 7092, 7512, 7536, 7596, 7746, 7758, 7818, 7986, 8160, 8628, 9054, 9096, 9852, 9924, 10146,
    10254, 10428, 10704, 11418, 11436, 11496, 11550, 11766, 11862, 12006, 12132, 12216, 12486, 12762, 18358, 20261,
    20422, 22124, 23239, 24934,
];
/// CP6 (32K only), PP2: 88 carriers.
const CP6_PP2: &[u16] = &[
    13164, 13206, 13476, 13530, 13536, 13764, 13848, 13938, 13968, 14028, 14190, 14316, 14526, 14556, 14562, 14658,
    14910, 14946, 15048, 15186, 15252, 15468, 15540, 15576, 15630, 15738, 15840, 16350, 16572, 16806, 17028, 17064,
    17250, 17472, 17784, 17838, 18180, 18246, 18480, 18900, 18960, 19254, 19482, 19638, 19680, 20082, 20310, 20422,
    20454, 20682, 20874, 21240, 21284, 21444, 21450, 21522, 21594, 21648, 21696, 21738, 22416, 22824, 23016, 23124,
    23196, 23238, 23316, 23418, 23922, 23940, 24090, 24168, 24222, 24324, 24342, 24378, 24384, 24540, 24744, 24894,
    24990, 25002, 25194, 25218, 25260, 25566, 26674, 26944,
];
/// CP6 (32K only), PP4: 86 carriers.
const CP6_PP4: &[u16] = &[
    13080, 13152, 13260, 13380, 13428, 13572, 13884, 13956, 14004, 14016, 14088, 14232, 14304, 14532, 14568, 14760,
    14940, 15168, 15288, 15612, 15684, 15888, 16236, 16320, 16428, 16680, 16812, 16908, 17184, 17472, 17508, 17580,
    17892, 17988, 18000, 18336, 18480, 18516, 19020, 19176, 19188, 19320, 19776, 19848, 20112, 20124, 20184, 20388,
    20532, 20556, 20676, 20772, 21156, 21240, 21276, 21336, 21384, 21816, 21888, 22068, 22092, 22512, 22680, 22740,
    22800, 22836, 22884, 23304, 23496, 23568, 23640, 24120, 24168, 24420, 24444, 24456, 24492, 24708, 24864, 25332,
    25536, 25764, 25992, 26004, 26674, 26944,
];
/// CP6 (32K only), PP6: 88 carriers.
const CP6_PP6: &[u16] = &[
    13080, 13368, 13464, 13536, 13656, 13728, 13824, 14112, 14232, 14448, 14472, 14712, 14808, 14952, 15000, 15336,
    15360, 15408, 15600, 15624, 15648, 16128, 16296, 16320, 16416, 16536, 16632, 16824, 16848, 17184, 17208, 17280,
    17352, 17520, 17664, 17736, 17784, 18048, 18768, 18816, 18840, 19296, 19392, 19584, 19728, 19752, 19776, 20136,
    20184, 20208, 20256, 21096, 21216, 21360, 21408, 21744, 21768, 22200, 22224, 22320, 22344, 22416, 22848, 22968,
    23016, 23040, 23496, 23688, 23904, 24048, 24168, 24360, 24408, 24984, 25152, 25176, 25224, 25272, 25344, 25416,
    25488, 25512, 25536, 25656, 25680, 25752, 25992, 26016,
];
/// CP6 (32K only), PP7: 92 carriers.
const CP6_PP7: &[u16] = &[
    13416, 13440, 13536, 13608, 13704, 13752, 14016, 14040, 14112, 14208, 14304, 14376, 14448, 14616, 14712, 14760,
    14832, 14976, 15096, 15312, 15336, 15552, 15816, 15984, 16224, 16464, 16560, 17088, 17136, 17256, 17352, 17400,
    17448, 17544, 17928, 18048, 18336, 18456, 18576, 18864, 19032, 19078, 19104, 19320, 19344, 19416, 19488, 19920,
    19930, 19992, 20424, 20664, 20808, 21168, 21284, 21360, 21456, 21816, 22128, 22200, 22584, 22608, 22824, 22848,
    22944, 22992, 23016, 23064, 23424, 23448, 23472, 23592, 24192, 24312, 24360, 24504, 24552, 24624, 24648, 24672,
    24768, 24792, 25080, 25176, 25224, 25320, 25344, 25584, 25680, 25824, 26064, 26944,
];
/// CP6 (32K only), PP8: 89 carriers.
const CP6_PP8: &[u16] = &[
    10709, 11515, 13254, 13440, 13614, 13818, 14166, 14274, 14304, 14364, 14586, 14664, 15030, 15300, 15468, 15474,
    15559, 15732, 15774, 16272, 16302, 16428, 16500, 16662, 16681, 16872, 17112, 17208, 17862, 18036, 18282, 18342,
    18396, 18420, 18426, 18732, 19050, 19296, 19434, 19602, 19668, 19686, 19728, 19938, 20034, 21042, 21120, 21168,
    21258, 21284, 21528, 21594, 21678, 21930, 21936, 21990, 22290, 22632, 22788, 23052, 23358, 23448, 23454, 23706,
    23772, 24048, 24072, 24073, 24222, 24384, 24402, 24444, 24462, 24600, 24738, 24804, 24840, 24918, 24996, 25038,
    25164, 25314, 25380, 25470, 25974, 26076, 26674, 26753, 26944,
];

/// CP_GROUPS[group - 1][pp - 1], table G.1.
const CP_GROUPS: [[&[u16]; 8]; 6] = [
    [CP1_PP1, CP1_PP2, CP1_PP3, CP1_PP4, CP1_PP5, &[], CP1_PP7, &[]],
    [CP2_PP1, CP2_PP2, CP2_PP3, CP2_PP4, CP2_PP5, &[], CP2_PP7, &[]],
    [&[], CP3_PP2, CP3_PP3, CP3_PP4, CP3_PP5, &[], CP3_PP7, &[]],
    [&[], CP4_PP2, &[], CP4_PP4, CP4_PP5, &[], CP4_PP7, CP4_PP8],
    [CP5_PP1, CP5_PP2, CP5_PP3, CP5_PP4, CP5_PP5, CP5_PP6, CP5_PP7, CP5_PP8],
    [&[], CP6_PP2, &[], CP6_PP4, &[], CP6_PP6, CP6_PP7, CP6_PP8],
];

// Table G.2: additional continual pilots in extended carrier mode, indexed by PP - 1 (absolute k, extended mode).
// Empty: "None" in the table, or "NA" (8K PP6, 32K PP1, PP5) or blank (32K PP3) for patterns not used there.
const CP_EXT_8K: [&[u16]; 8] = [
    &[], // PP1
    &[6820, 6847, 6869, 6898], // PP2
    &[6820, 6869], // PP3
    &[6820, 6869], // PP4
    &[], // PP5
    &[], // PP6
    &[6820, 6833, 6869, 6887, 6898], // PP7
    &[6820, 6833, 6869, 6887, 6898], // PP8
];
const CP_EXT_16K: [&[u16]; 8] = [
    &[13636, 13724, 13790, 13879], // PP1
    &[13636, 13790], // PP2
    &[13636, 13790], // PP3
    &[13636, 13790], // PP4
    &[13636, 13790], // PP5
    &[13636, 13790], // PP6
    &[13636, 13724, 13879], // PP7
    &[13636, 13724, 13879], // PP8
];
const CP_EXT_32K: [&[u16]; 8] = [
    &[], // PP1
    &[27268, 27688], // PP2
    &[], // PP3
    &[27268, 27688], // PP4
    &[], // PP5
    &[27268, 27448, 27688, 27758], // PP6
    &[27268, 27688], // PP7
    &[27268, 27368, 27448, 27580, 27688, 27758], // PP8
];

// Table H.2: carriers reserved in the data symbols for l mod Dy = 0 (clause 9.3).

/// Table H.2, 1K: 10 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_1K: &[u16] = &[109, 117, 122, 129, 139, 321, 350, 403, 459, 465];
/// Table H.2, 2K: 18 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_2K: &[u16] = &[
    250, 404, 638, 677, 700, 712, 755, 952, 1125, 1145, 1190, 1276, 1325, 1335, 1406, 1431, 1472, 1481,
];
/// Table H.2, 4K: 36 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_4K: &[u16] = &[
    170, 219, 405, 501, 597, 654, 661, 745, 995, 1025, 1319, 1361, 1394, 1623, 1658, 1913, 1961, 1971, 2106, 2117,
    2222, 2228, 2246, 2254, 2361, 2468, 2469, 2482, 2637, 2679, 2708, 2825, 2915, 2996, 3033, 3119,
];
/// Table H.2, 8K: 72 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_8K: &[u16] = &[
    111, 115, 123, 215, 229, 392, 613, 658, 831, 842, 997, 1503, 1626, 1916, 1924, 1961, 2233, 2246, 2302, 2331, 2778,
    2822, 2913, 2927, 2963, 2994, 3087, 3162, 3226, 3270, 3503, 3585, 3711, 3738, 3874, 3902, 4013, 4017, 4186, 4253,
    4292, 4339, 4412, 4453, 4669, 4910, 5015, 5030, 5061, 5170, 5263, 5313, 5360, 5384, 5394, 5493, 5550, 5847, 5901,
    5999, 6020, 6165, 6174, 6227, 6245, 6314, 6316, 6327, 6503, 6507, 6545, 6565,
];
/// Table H.2, 16K: 144 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_16K: &[u16] = &[
    109, 122, 139, 171, 213, 214, 251, 585, 763, 1012, 1021, 1077, 1148, 1472, 1792, 1883, 1889, 1895, 1900, 2013,
    2311, 2582, 2860, 2980, 3011, 3099, 3143, 3171, 3197, 3243, 3257, 3270, 3315, 3436, 3470, 3582, 3681, 3712, 3767,
    3802, 3979, 4045, 4112, 4197, 4409, 4462, 4756, 5003, 5007, 5036, 5246, 5483, 5535, 5584, 5787, 5789, 6047, 6349,
    6392, 6498, 6526, 6542, 6591, 6680, 6688, 6785, 6860, 7134, 7286, 7387, 7415, 7417, 7505, 7526, 7541, 7551, 7556,
    7747, 7814, 7861, 7880, 8045, 8179, 8374, 8451, 8514, 8684, 8698, 8804, 8924, 9027, 9113, 9211, 9330, 9479, 9482,
    9487, 9619, 9829, 10326, 10394, 10407, 10450, 10528, 10671, 10746, 10774, 10799, 10801, 10912, 11113, 11128, 11205,
    11379, 11459, 11468, 11658, 11776, 11791, 11953, 11959, 12021, 12028, 12135, 12233, 12407, 12441, 12448, 12470,
    12501, 12548, 12642, 12679, 12770, 12788, 12899, 12923, 12939, 13050, 13103, 13147, 13256, 13339, 13409,
];
/// Table H.2, 32K: 288 reserved carriers (l mod Dy = 0, normal carrier mode).
const TR_DATA_32K: &[u16] = &[
    164, 320, 350, 521, 527, 578, 590, 619, 635, 651, 662, 664, 676, 691, 723, 940, 1280, 1326, 1509, 1520, 1638, 1682,
    1805, 1833, 1861, 1891, 1900, 1902, 1949, 1967, 1978, 1998, 2006, 2087, 2134, 2165, 2212, 2427, 2475, 2555, 2874,
    3067, 3091, 3101, 3146, 3188, 3322, 3353, 3383, 3503, 3523, 3654, 3856, 4150, 4158, 4159, 4174, 4206, 4318, 4417,
    4629, 4631, 4875, 5104, 5106, 5111, 5131, 5145, 5146, 5177, 5181, 5246, 5269, 5458, 5474, 5500, 5509, 5579, 5810,
    5823, 6058, 6066, 6098, 6411, 6741, 6775, 6932, 7103, 7258, 7303, 7413, 7586, 7591, 7634, 7636, 7655, 7671, 7675,
    7756, 7760, 7826, 7931, 7937, 7951, 8017, 8061, 8071, 8117, 8317, 8321, 8353, 8806, 9010, 9237, 9427, 9453, 9469,
    9525, 9558, 9574, 9584, 9820, 9973, 10011, 10043, 10064, 10066, 10081, 10136, 10193, 10249, 10511, 10537, 11083,
    11350, 11369, 11428, 11622, 11720, 11924, 11974, 11979, 12944, 12945, 13009, 13070, 13110, 13257, 13364, 13370,
    13449, 13503, 13514, 13520, 13583, 13593, 13708, 13925, 14192, 14228, 14235, 14279, 14284, 14370, 14393, 14407,
    14422, 14471, 14494, 14536, 14617, 14829, 14915, 15094, 15138, 15155, 15170, 15260, 15283, 15435, 15594, 15634,
    15810, 16178, 16192, 16196, 16297, 16366, 16498, 16501, 16861, 16966, 17039, 17057, 17240, 17523, 17767, 18094,
    18130, 18218, 18344, 18374, 18657, 18679, 18746, 18772, 18779, 18786, 18874, 18884, 18955, 19143, 19497, 19534,
    19679, 19729, 19738, 19751, 19910, 19913, 20144, 20188, 20194, 20359, 20490, 20500, 20555, 20594, 20633, 20656,
    21099, 21115, 21597, 22139, 22208, 22244, 22530, 22547, 22562, 22567, 22696, 22757, 22798, 22854, 22877, 23068,
    23102, 23141, 23154, 23170, 23202, 23368, 23864, 24057, 24215, 24219, 24257, 24271, 24325, 24447, 25137, 25590,
    25702, 25706, 25744, 25763, 25811, 25842, 25853, 25954, 26079, 26158, 26285, 26346, 26488, 26598, 26812, 26845,
    26852, 26869, 26898, 26909, 26927, 26931, 26946, 26975, 26991, 27039,
];

/// The frame-level PN sequence (table 56), four chips a digit, MSB first; symbol l (0 = the first P2) uses chip l.
const PN_HEX: &str = "\
4DC2AF7BD8C3C9A1E76C9A090AF1C3114F07FCA2808E9462E9AD7B712D6F4AC8A59BB069CC50BF1149927E6BB1C9FC8C18BB\
949B30CD09DDD749E704F57B41DEC7E7B176E12C5657432B51B0B812DF0E14887E24D80C97F09374AD76270E58FE1774B278\
1D8D3821E393F2EA0FFD4D24DE20C05D0BA1703D10E52D61E013D837AA62D007CC2FD76D23A3E125BDE8A9A7C02A98B70251\
C556F6341EBDECB801AAD5D9FB8CBEA80BB619096527A8C475B3D8DB28AF8543A00EC3480DFF1E2CDA9F985B523B879007AA\
5D0CE58D21B18631006617F6F769EB947F924EA5161EC2C0488B63ED7993BA8EF4E552FA32FC3F1BDB19923902BCBBE5DDAB\
B824126E08459CA6CFA0267E5294A98C632569791E60EF659AEE9518CDF08D87833690C1B79183ED127E53360CD86514859A\
28B5494F51AA4882419A25A2D01A5F47AA27301E79A5370CCB3E197F\
";

/// Frame closing symbol: (FFT in K, PP, extended carriers, tone reservation, NFC data cells, CFC active cells).
/// Only the combinations of table 64 have a frame closing symbol. With tone reservation both lose NTR.
const FRAME_CLOSING: [(u32, u8, bool, bool, u32, u32); 98] = [
    (1, 1, false, false, 568, 402), (1, 1, false, true, 558, 392), (1, 2, false, false, 710, 654),
    (1, 2, false, true, 700, 644), (1, 3, false, false, 710, 490), (1, 3, false, true, 700, 480),
    (1, 4, false, false, 780, 707), (1, 4, false, true, 770, 697), (1, 5, false, false, 780, 544),
    (1, 5, false, true, 770, 534), (2, 1, false, false, 1136, 804), (2, 1, false, true, 1118, 786),
    (2, 2, false, false, 1420, 1309), (2, 2, false, true, 1402, 1291), (2, 3, false, false, 1420, 980),
    (2, 3, false, true, 1402, 962), (2, 4, false, false, 1562, 1415), (2, 4, false, true, 1544, 1397),
    (2, 5, false, false, 1562, 1088), (2, 5, false, true, 1544, 1070), (2, 7, false, false, 1632, 1396),
    (2, 7, false, true, 1614, 1378), (4, 1, false, false, 2272, 1609), (4, 1, false, true, 2236, 1573),
    (4, 2, false, false, 2840, 2619), (4, 2, false, true, 2804, 2583), (4, 3, false, false, 2840, 1961),
    (4, 3, false, true, 2804, 1925), (4, 4, false, false, 3124, 2831), (4, 4, false, true, 3088, 2795),
    (4, 5, false, false, 3124, 2177), (4, 5, false, true, 3088, 2141), (4, 7, false, false, 3266, 2792),
    (4, 7, false, true, 3230, 2756), (8, 1, false, false, 4544, 3218), (8, 1, false, true, 4472, 3146),
    (8, 2, false, false, 5680, 5238), (8, 2, false, true, 5608, 5166), (8, 3, false, false, 5680, 3922),
    (8, 3, false, true, 5608, 3850), (8, 4, false, false, 6248, 5662), (8, 4, false, true, 6176, 5590),
    (8, 5, false, false, 6248, 4354), (8, 5, false, true, 6176, 4282), (8, 7, false, false, 6532, 5585),
    (8, 7, false, true, 6460, 5513), (8, 1, true, false, 4608, 3264), (8, 1, true, true, 4536, 3192),
    (8, 2, true, false, 5760, 5312), (8, 2, true, true, 5688, 5240), (8, 3, true, false, 5760, 3978),
    (8, 3, true, true, 5688, 3906), (8, 4, true, false, 6336, 5742), (8, 4, true, true, 6264, 5670),
    (8, 5, true, false, 6336, 4416), (8, 5, true, true, 6264, 4344), (8, 7, true, false, 6624, 5664),
    (8, 7, true, true, 6552, 5592), (16, 1, false, false, 9088, 6437), (16, 1, false, true, 8944, 6293),
    (16, 2, false, false, 11360, 10476), (16, 2, false, true, 11216, 10332), (16, 3, false, false, 11360, 7845),
    (16, 3, false, true, 11216, 7701), (16, 4, false, false, 12496, 11324), (16, 4, false, true, 12352, 11180),
    (16, 5, false, false, 12496, 8709), (16, 5, false, true, 12352, 8565), (16, 6, false, false, 13064, 11801),
    (16, 6, false, true, 12920, 11657), (16, 7, false, false, 13064, 11170), (16, 7, false, true, 12920, 11026),
    (16, 1, true, false, 9280, 6573), (16, 1, true, true, 9136, 6429), (16, 2, true, false, 11600, 10697),
    (16, 2, true, true, 11456, 10553), (16, 3, true, false, 11600, 8011), (16, 3, true, true, 11456, 7867),
    (16, 4, true, false, 12760, 11563), (16, 4, true, true, 12616, 11419), (16, 5, true, false, 12760, 8893),
    (16, 5, true, true, 12616, 8749), (16, 6, true, false, 13340, 12051), (16, 6, true, true, 13196, 11907),
    (16, 7, true, false, 13340, 11406), (16, 7, true, true, 13196, 11262), (32, 2, false, false, 22720, 20952),
    (32, 2, false, true, 22432, 20664), (32, 4, false, false, 24992, 22649), (32, 4, false, true, 24704, 22361),
    (32, 6, false, false, 26128, 23603), (32, 6, false, true, 25840, 23315), (32, 2, true, false, 23200, 21395),
    (32, 2, true, true, 22912, 21107), (32, 4, true, false, 25520, 23127), (32, 4, true, true, 25232, 22839),
    (32, 6, true, false, 26680, 24102), (32, 6, true, true, 26392, 23814),
];

/// Table 64: (FFT in K, guard interval, PP) with a frame closing symbol in SISO. MISO: always, except PP8 (never).
const FC_SISO: [(u32, &str, u8); 43] = [
    (1, "1/16", 4), (1, "1/16", 5), (1, "1/8", 2), (1, "1/8", 3), (1, "1/4", 1), (2, "1/32", 7), (2, "1/16", 4),
    (2, "1/16", 5), (2, "1/8", 2), (2, "1/8", 3), (2, "1/4", 1), (4, "1/32", 7), (4, "1/16", 4), (4, "1/16", 5),
    (4, "1/8", 2), (4, "1/8", 3), (4, "1/4", 1), (8, "1/32", 7), (8, "1/16", 4), (8, "1/16", 5), (8, "19/256", 4),
    (8, "19/256", 5), (8, "1/8", 2), (8, "1/8", 3), (8, "19/128", 2), (8, "19/128", 3), (8, "1/4", 1), (16, "1/32", 6),
    (16, "1/32", 7), (16, "1/16", 4), (16, "1/16", 5), (16, "19/256", 4), (16, "19/256", 5), (16, "1/8", 2),
    (16, "1/8", 3), (16, "19/128", 2), (16, "19/128", 3), (16, "1/4", 1), (32, "1/32", 6), (32, "1/16", 4),
    (32, "19/256", 4), (32, "1/8", 2), (32, "19/128", 2),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Active cells Cdata in a normal symbol: (FFT in K, PP, extended carriers, tone reservation, Cdata).
    /// With tone reservation Cdata is the table value minus NTR (10, 18, 36, 72, 144, 288 for 1K..32K).
    const CDATA: [(u32, u8, bool, bool, u32); 114] = [
        (1, 1, false, false, 764), (1, 1, false, true, 754), (1, 2, false, false, 768), (1, 2, false, true, 758),
        (1, 3, false, false, 798), (1, 3, false, true, 788), (1, 4, false, false, 804), (1, 4, false, true, 794),
        (1, 5, false, false, 818), (1, 5, false, true, 808), (2, 1, false, false, 1522), (2, 1, false, true, 1504),
        (2, 2, false, false, 1532), (2, 2, false, true, 1514), (2, 3, false, false, 1596), (2, 3, false, true, 1578),
        (2, 4, false, false, 1602), (2, 4, false, true, 1584), (2, 5, false, false, 1632), (2, 5, false, true, 1614),
        (2, 7, false, false, 1646), (2, 7, false, true, 1628), (4, 1, false, false, 3084), (4, 1, false, true, 3048),
        (4, 2, false, false, 3092), (4, 2, false, true, 3056), (4, 3, false, false, 3228), (4, 3, false, true, 3192),
        (4, 4, false, false, 3234), (4, 4, false, true, 3198), (4, 5, false, false, 3298), (4, 5, false, true, 3262),
        (4, 7, false, false, 3328), (4, 7, false, true, 3292), (8, 1, false, false, 6208), (8, 1, false, true, 6136),
        (8, 2, false, false, 6214), (8, 2, false, true, 6142), (8, 3, false, false, 6494), (8, 3, false, true, 6422),
        (8, 4, false, false, 6498), (8, 4, false, true, 6426), (8, 5, false, false, 6634), (8, 5, false, true, 6562),
        (8, 7, false, false, 6698), (8, 7, false, true, 6626), (8, 8, false, false, 6698), (8, 8, false, true, 6626),
        (8, 1, true, false, 6296), (8, 1, true, true, 6224), (8, 2, true, false, 6298), (8, 2, true, true, 6226),
        (8, 3, true, false, 6584), (8, 3, true, true, 6512), (8, 4, true, false, 6588), (8, 4, true, true, 6516),
        (8, 5, true, false, 6728), (8, 5, true, true, 6656), (8, 7, true, false, 6788), (8, 7, true, true, 6716),
        (8, 8, true, false, 6788), (8, 8, true, true, 6716), (16, 1, false, false, 12418), (16, 1, false, true, 12274),
        (16, 2, false, false, 12436), (16, 2, false, true, 12292), (16, 3, false, false, 12988),
        (16, 3, false, true, 12844), (16, 4, false, false, 13002), (16, 4, false, true, 12858),
        (16, 5, false, false, 13272), (16, 5, false, true, 13128), (16, 6, false, false, 13288),
        (16, 6, false, true, 13144), (16, 7, false, false, 13416), (16, 7, false, true, 13272),
        (16, 8, false, false, 13406), (16, 8, false, true, 13262), (16, 1, true, false, 12678), (16, 1, true, true, 12534),
        (16, 2, true, false, 12698), (16, 2, true, true, 12554), (16, 3, true, false, 13262), (16, 3, true, true, 13118),
        (16, 4, true, false, 13276), (16, 4, true, true, 13132), (16, 5, true, false, 13552), (16, 5, true, true, 13408),
        (16, 6, true, false, 13568), (16, 6, true, true, 13424), (16, 7, true, false, 13698), (16, 7, true, true, 13554),
        (16, 8, true, false, 13688), (16, 8, true, true, 13544), (32, 2, false, false, 24886), (32, 2, false, true, 24598),
        (32, 4, false, false, 26022), (32, 4, false, true, 25734), (32, 6, false, false, 26592),
        (32, 6, false, true, 26304), (32, 7, false, false, 26836), (32, 7, false, true, 26548),
        (32, 8, false, false, 26812), (32, 8, false, true, 26524), (32, 2, true, false, 25412), (32, 2, true, true, 25124),
        (32, 4, true, false, 26572), (32, 4, true, true, 26284), (32, 6, true, false, 27152), (32, 6, true, true, 26864),
        (32, 7, true, false, 27404), (32, 7, true, true, 27116), (32, 8, true, false, 27376), (32, 8, true, true, 27088),
    ];

    /// The cells of a frame that PLPs may use.
    fn capacity(pre: &L1Pre) -> usize {
        t2::p2_free(pre).unwrap() + DataLayout::of(pre).unwrap().cells(pre.num_data_symbols as usize).sum::<usize>()
    }

    fn channel(x: &[Complex32], fs: f64, cfo_hz: f64, ppm: f64, snr_db: f32, echo: (usize, f32), seed: u64) -> Vec<Complex32> {
        let mut y = x.to_vec();
        for i in echo.0..y.len() {
            y[i] += x[i - echo.0] * Complex32::from_polar(echo.1, 2.0);
        }
        let noise = (0.5 * 10f32.powf(-snr_db / 10.0)).sqrt();
        crate::dvbt::synth::received(&y, fs, cfo_hz, ppm, noise, seed)
    }

    #[test]
    fn decodes_plps_to_service_names_through_noise_offset_drift_and_echo() {
        // (S2, guard, pilot pattern, PAPR, extended, symbols, rate, constellation, rotated, HEM, TI type and length,
        //  frequency error, ppm, SNR, echo)
        type Case = (u8, u8, u8, u8, bool, u16, u8, u8, bool, u8, (bool, u8), f64, f64, f32, (usize, f32));
        let cases: [Case; 4] = [
            (0b1010, 0, 3, 2, true, 19, 0, 1, true, 0, (false, 3), 4_000.0, 2.0, 12.0, (40, 0.3)),
            (0b0010, 2, 1, 0, false, 30, 1, 2, false, 1, (true, 1), -9_000.0, -3.0, 19.0, (60, 0.4)),
            (0b1010, 1, 3, 0, true, 6, 2, 3, true, 1, (false, 2), 1_500.0, 1.0, 26.0, (0, 0.0)),
            (0b0100, 3, 0, 0, false, 130, 3, 0, false, 0, (false, 0), -500.0, 0.5, 9.0, (10, 0.5)),
        ];
        for (i, &(s2, guard, pp, papr, ext, symbols, cod, modulation, rotation, mode, til, cfo, ppm, snr, echo)) in cases.iter().enumerate() {
            let (mut pre, mut post) = t2::example_l1(578_000_000);
            (pre.s2, pre.guard, pre.pilot_pattern, pre.papr, pre.bwt_ext, pre.num_data_symbols) = (s2, guard, pp, papr, ext, symbols);
            let c = &mut post.plps[0];
            (c.cod, c.modulation, c.rotation, c.mode, c.til_type, c.til_length) = (cod, modulation, rotation, mode, til.0, til.1);
            t2::fill_sizes(&mut pre, &post);
            let ncells = 64_800 / eta_of(modulation).unwrap();
            let blocks = (capacity(&pre) / ncells).min(40) as u16;
            (post.plps[0].blocks, post.plps[0].blocks_max) = (blocks, blocks);
            t2::fill_sizes(&mut pre, &post);
            let fs = t2::FS_8MHZ;
            let n = t2::fft_size(0, s2).unwrap();
            let frame = (t2::LEN + (t2::np2_of(n) + symbols as usize) * (n + t2::guard_len(n, guard))) as f64 / fs;
            let x = channel(&t2::synth_frames(&pre, &post, 0.3 * frame, 2.9 * frame, fs, i as u64), fs, cfo, ppm, snr, echo, i as u64);
            let r = t2::report_with_data(&x, fs, 0.0, 1000).unwrap_or_else(|| panic!("case {i}: no P1"));
            let d = r.data.as_ref().unwrap_or_else(|| panic!("case {i}: no data, L1 {:?}", r.l1));
            // decoding stops once every service has its name
            let p = &d.plps[0];
            assert!(p.blocks > 0 && p.good == p.blocks, "case {i}: {p:?}, {blocks} blocks a frame");
            assert!(p.packets > 50 && p.bad_packets == 0 && d.ts.errors == 0, "case {i}: {p:?}, {:?}", d.ts);
            let names: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
            assert_eq!(names, ["Demo 1 HD", "Demo 2 HD", "Demo Sport", "Demo Radio"], "case {i}");
            assert_eq!(d.ts.network_name.as_deref(), Some("Demo T2"), "case {i}");
            // the cells measure the noise on them, a rotated constellation turned back
            let c = d.constellation.as_ref().unwrap_or_else(|| panic!("case {i}: no constellation"));
            assert_eq!(c.modulation, ["qpsk", "qam16", "qam64", "qam256"][modulation as usize], "case {i}");
            assert!((c.mer_db - snr).abs() < 1.5, "case {i}: MER {} at {snr} dB", c.mer_db);
            let m: Vec<f32> = c.carriers.as_ref().expect("carriers").mer_db.iter().flatten().copied().collect();
            let (lo, hi) = m.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
            // carrier by carrier: an echo makes the channel rise and fall across it, and the noise with it
            assert!(m.len() > 90, "case {i}: {} groups", m.len());
            if echo.1 == 0.0 {
                assert!(hi - lo < 3.5, "case {i}: {lo}..{hi} dB on a flat channel");
            } else if echo.1 >= 0.4 {
                assert!(hi - lo > 4.5, "case {i}: {lo}..{hi} dB with an echo of {}", echo.1);
            }
        }
    }

    /// The demo's programmes on air come out whole: cut, decoded frame by frame, joined, and the first programme's
    /// pictures taken out of the stream, every access unit as it went in, from the first key frame on, 40 ms apart;
    /// and its sound, the demo's tone (scripts/tv_demo_clip.py) decoded from E-AC-3, 32 ms a frame on the same clock.
    #[test]
    fn the_demo_on_air_carries_its_pictures_and_sound_whole() {
        use crate::tv::synth::access_unit;
        let clip: Vec<Vec<u8>> = (0..25).map(|i| access_unit(i % 10 == 0, 700 + 37 * i)).collect();
        let tone = include_bytes!("../tests/data/tv-eac3.bin");
        let n = u32::from_be_bytes([tone[0], tone[1], tone[2], tone[3]]) as usize;
        let mut sound = Vec::new();
        let mut rest = &tone[4..4 + n];
        while let Some(i) = crate::eac3::info(rest) {
            sound.push(rest[..i.len].to_vec());
            rest = &rest[i.len..];
        }
        let fs = crate::dvbt2::FS_8MHZ;
        let mut tx = crate::dvbt2::LiveDemo::new(634_000_000, 0, vec![clip.clone()], 25.0, vec![sound], 5);
        let mut cutter = Cutter::new(fs);
        let (mut dec, mut streams) = (FrameDecoder::default(), Streams::default());
        let (mut video, mut units, mut frames) = (None, Vec::new(), 0);
        let (mut audio, mut sounds) = (None, Vec::new());
        for _ in 0..14 {
            let mut cuts = Vec::new();
            cutter.push(&tx.next(800_000), &mut cuts);
            for c in cuts {
                let f = dec.frame(&cs8_iq(&c.cs8), fs, &c.p1, c.at);
                assert!(f.as_ref().is_some_and(|f| f.plps[0].1.iter().all(Option::is_some)), "frame {frames}");
                frames += 1;
                streams.push(f.as_ref());
                if video.is_none() {
                    if let Some((list, false)) = streams.streams_of(0x0101) {
                        let pid = list.iter().find(|s| s.0 == "HEVC").expect("HEVC in the PMT").1;
                        let apid = list.iter().find(|s| s.0 == "E-AC-3").expect("E-AC-3 in the PMT").1;
                        streams.pass(&[pid, apid]);
                        video = Some(crate::tv::Video::new(pid, "HEVC"));
                        audio = Some(crate::tv::Audio::new(apid, "E-AC-3"));
                    }
                }
                if let (Some(v), Some(a)) = (&mut video, &mut audio) {
                    let passed = streams.take_passed();
                    units.extend(v.push(&passed));
                    sounds.extend(a.push(&passed));
                }
            }
        }
        let a = audio.unwrap();
        assert!(sounds.len() >= 12 && a.dropped == 0, "{} frames of sound, {} dropped", sounds.len(), a.dropped);
        let t: Vec<i64> = sounds.iter().map(|s| s.pts_us.unwrap()).collect();
        assert!(t.windows(2).all(|w| w[1] - w[0] == 32_000) && (t[0] - 1_000_000) % 32_000 == 0, "{t:?}");
        // 0.1 s of the left channel, past the first frame and clear of the pips each second: 440 Hz at 0.15
        let pcm: Vec<f32> = sounds.iter().flat_map(|s| s.samples.iter().step_by(2).copied()).collect();
        let mut from = t[0] + 64_000;
        if !(100_000..880_000).contains(&((from - 1_000_000) % 1_000_000)) {
            from += 200_000;
        }
        let at = ((from - t[0]) * 48 / 1000) as usize;
        let x = &pcm[at..at + 4800];
        let (c, s) = x.iter().enumerate().fold((0.0f64, 0.0f64), |(c, s), (n, &v)| {
            let a = 2.0 * std::f64::consts::PI * 440.0 * n as f64 / 48_000.0;
            (c + v as f64 * a.cos(), s + v as f64 * a.sin())
        });
        let amp = 2.0 * c.hypot(s) / x.len() as f64;
        assert!((amp / 0.15 - 1.0).abs() < 0.02, "440 Hz at {amp}");
        assert!(frames >= 12, "{frames} frames");
        let first = units.iter().position(|u| u.key).expect("a key frame");
        let k0 = clip.iter().position(|c| *c == units[first].data).expect("a unit of the clip");
        assert!(units.len() - first > 15, "{} units", units.len() - first);
        for (j, u) in units[first..].iter().enumerate() {
            assert_eq!(u.data, clip[(k0 + j) % clip.len()], "unit {j}");
        }
        let t: Vec<i64> = units[first..].iter().map(|u| u.pts_us.unwrap()).collect();
        assert!(t.windows(2).all(|w| w[1] - w[0] == 40_000), "{t:?}");
        assert_eq!(video.unwrap().codec.as_deref(), Some("hev1.1.6.L120.90"));
    }

    #[test]
    fn the_demo_s_second_multiplex_carries_a_programme_in_its_second_plp() {
        use crate::tv::synth::access_unit;
        let clips: Vec<Vec<Vec<u8>>> = (0..2).map(|k| (0..25).map(|i| access_unit(i % 10 == 0, 600 + 100 * k + 29 * i)).collect()).collect();
        let fs = crate::dvbt2::FS_8MHZ;
        let mut tx = crate::dvbt2::LiveDemo::new(626_000_000, 1, clips.clone(), 25.0, Vec::new(), 9);
        let mut cutter = Cutter::new(fs);
        let (mut dec, mut streams) = (FrameDecoder::default(), Streams::default());
        let (mut video, mut units) = (None, Vec::new());
        for _ in 0..10 {
            let mut cuts = Vec::new();
            cutter.push(&tx.next(800_000), &mut cuts);
            for c in cuts {
                let f = dec.frame(&cs8_iq(&c.cs8), fs, &c.p1, c.at);
                assert!(f.as_ref().is_some_and(|f| f.plps.len() == 2 && f.plps.iter().all(|p| p.1.iter().all(Option::is_some))));
                streams.push(f.as_ref());
                if video.is_none() {
                    if let Some((list, false)) = streams.streams_of(0x0201) {
                        let pid = list.iter().find(|s| s.0 == "HEVC").expect("HEVC in the PMT").1;
                        streams.pass(&[pid]);
                        video = Some(crate::tv::Video::new(pid, "HEVC"));
                    }
                }
                if let Some(v) = &mut video {
                    units.extend(v.push(&streams.take_passed()));
                }
            }
        }
        let first = units.iter().position(|u| u.key).expect("a key frame");
        assert!(units.len() - first > 10, "{} units", units.len() - first);
        // the second clip, as the demo gives it
        assert!(units[first..].iter().all(|u| clips[1].contains(&u.data)));
        let names: Vec<_> = streams.data().ts.services.iter().filter_map(|s| s.name.clone()).collect();
        assert!(names.iter().any(|n| n == "Demo Mobile") && names.iter().any(|n| n == "Demo 1 HD"), "{names:?}");
    }

    #[test]
    fn frames_decoded_apart_join_into_whole_streams() {
        let (mut pre, mut post) = t2::example_l1(578_000_000);
        (pre.s2, pre.guard, pre.pilot_pattern, pre.papr, pre.bwt_ext, pre.num_data_symbols) = (0b1010, 0, 3, 2, true, 19);
        let c = &mut post.plps[0];
        (c.cod, c.modulation, c.rotation, c.til_type, c.til_length) = (0, 2, true, false, 3);
        t2::fill_sizes(&mut pre, &post);
        let blocks = (capacity(&pre) / (64_800 / 6)).min(24) as u16;
        (post.plps[0].blocks, post.plps[0].blocks_max) = (blocks, blocks);
        t2::fill_sizes(&mut pre, &post);
        let fs = t2::FS_8MHZ;
        let n = 32_768;
        let len = t2::LEN + (t2::np2_of(n) + 19) * (n + t2::guard_len(n, 0));
        let x = channel(&t2::synth_frames(&pre, &post, 0.3 * len as f64 / fs, 4.9 * len as f64 / fs, fs, 7), fs, 3_000.0, 1.0, 15.0, (30, 0.3), 7);
        let p1s = t2::find_p1(&x, fs);
        assert!(p1s.len() >= 5, "{} P1s", p1s.len());
        // the radio's samples, in transfers that end anywhere, cut into frames
        let rms = (x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32).sqrt();
        let cs8: Vec<u8> = x.iter().flat_map(|v| [v.re, v.im]).map(|v| (v / rms * 30.0).round().clamp(-127.0, 127.0) as i8 as u8).collect();
        let mut cutter = Cutter::new(fs);
        let mut cuts = Vec::new();
        for chunk in cs8.chunks(123_456) {
            cutter.push(chunk, &mut cuts);
        }
        assert_eq!(cuts.len(), p1s.len() - 1);
        for (c, (at, _)) in cuts.iter().zip(&p1s) {
            assert!(c.sample.abs_diff(*at as u64) <= 2 && c.cs8.len() / 2 >= len, "cut at {} for a P1 at {at}", c.sample);
        }
        // two workers take turns, the frames going to the streams as bytes
        let mut workers = [FrameDecoder::default(), FrameDecoder::default()];
        let mut streams = Streams::default();
        let mut whole = 0;
        for (k, c) in cuts.iter().enumerate() {
            let f = workers[k % 2].frame(&cs8_iq(&c.cs8), fs, &c.p1, c.at);
            let f = f.as_ref().unwrap_or_else(|| panic!("frame {k} did not decode"));
            assert!(f.mer_db > 10.0, "frame {k}: MER {} dB", f.mer_db);
            assert!(f.plps[0].1.len() == blocks as usize && f.plps[0].1.iter().all(Option::is_some), "frame {k}");
            let b = Frame::from_bytes(&f.to_bytes()).unwrap();
            assert!(b.mer_db == f.mer_db && b.plps == f.plps, "frame {k}");
            whole += 1;
            streams.push(Some(&b));
        }
        let d = streams.data();
        let p = &d.plps[0];
        assert!(whole >= 4 && p.good == p.blocks && p.blocks >= whole * blocks as u32, "{p:?}");
        assert!(p.bad_packets == 0 && d.ts.errors == 0 && p.packets > 1000, "{p:?} {:?}", d.ts);
        // a frame lost between them breaks the packet that spans it and each table's continuity, and nothing else
        let mut gap = Streams::default();
        for (k, (at, p1)) in p1s.iter().enumerate().take(4) {
            let f = (k != 2).then(|| workers[0].frame(&x[..(at + len + 500).min(x.len())], fs, p1, *at)).flatten();
            gap.push(f.as_ref());
        }
        let g = gap.data();
        let q = &g.plps[0];
        assert!(g.frames == 3 && q.good == q.blocks && q.blocks == 3 * blocks as u32 && q.bad_packets == 0, "{q:?}");
        assert!(g.ts.errors < 10, "{:?}", g.ts);
        let names: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
        assert_eq!(names, ["Demo 1 HD", "Demo 2 HD", "Demo Sport", "Demo Radio"]);
    }

    #[test]
    fn layouts_have_the_cells_of_tables_48_and_49() {
        for &(k, pp, ext, tr, cdata) in &CDATA {
            let fft = k as usize * 1024;
            let lay = DataLayout::new(fft, ext, pp, tr, false).unwrap();
            for m in &lay.normal {
                assert_eq!(m.data.len(), cdata as usize, "{k}K PP{pp} ext {ext} tr {tr}");
            }
        }
        for &(k, pp, ext, tr, nfc, _) in &FRAME_CLOSING {
            let lay = DataLayout::new(k as usize * 1024, ext, pp, tr, true).unwrap();
            assert_eq!(lay.closing.unwrap().0.data.len(), nfc as usize, "{k}K PP{pp} ext {ext} tr {tr}");
        }
    }

    #[test]
    fn cell_interleaver_follows_the_standard() {
        assert_eq!(cell_shifts(10_800, 8), [0, 8192, 4096, 2048, 10_240, 6144, 1024, 9216]);
        for n in [32_400, 16_200, 10_800, 8100] {
            let mut l = cell_permutation(n);
            assert_eq!(l.len(), n);
            l.sort_unstable();
            assert!(l.iter().enumerate().all(|(i, &v)| i == v));
        }
    }

    #[test]
    fn bit_orders_are_permutations() {
        for (cod, eta) in [(0u8, 2usize), (0, 4), (1, 4), (1, 6), (3, 6), (2, 8), (1, 8), (5, 8)] {
            let mut o = bit_order(&dvb_fec::NORMAL[cod as usize], eta, cod);
            o.sort_unstable();
            assert!(o.iter().enumerate().all(|(i, &v)| i == v as usize));
        }
    }
}
