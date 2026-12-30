//! ATSC 3.0 (A/321, A/322): the bootstrap at the head of every frame, and the first part of the signalling behind it.
//!
//! The bootstrap is four OFDM symbols at 6.144 MS/s, 4.5 MHz wide whatever the channel. Each is a Zadoff-Chu sequence
//! under a pseudo-random one, which are the same for every station and say the version, and it carries 8 bits as a
//! cyclic shift against the symbol before: how long until the next bootstrap, how wide the channel is, and how the
//! next symbol, the preamble, is made. Parts of a symbol are sent three times, once a carrier higher or lower, so it
//! shows in a plain correlation of the capture with itself (`places`), and the known sequence proves it.
//!
//! The preamble opens with L1-Basic: 200 bits under a CRC, BCH and an LDPC code cut down to between 71 and 3820
//! cells. It describes the frame and its first subframe. L1-Detail behind it has the rest (the data pipes, the time)
//! and is not read. The order of its steps was read in drmpeg's transmitter, gr-atsc3 (GPL-3.0-or-later).

use std::f64::consts::PI;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::dvb_fec::{self, take};
use crate::dvbt2::{deinterleave, freq_permutation_with, smooth_grid};
use crate::filter::kaiser;

/// The bootstrap's sample rate.
pub const FS: f64 = 6.144e6;
const N: usize = 2048;
/// The parts of a symbol: A is the symbol itself, C its end sent once more, B a part of it a carrier off.
const NC: usize = 520;
const NB: usize = 504;
const SYMBOL: usize = NC + N + NB;
const SYMBOLS: usize = 4;
/// The Zadoff-Chu sequence: 1499 long, its middle falls on the empty carrier at 0 Hz.
const ZC: usize = 1499;
/// Seeds of the pseudo-random sequence for the minor versions 0 to 7 of major version 0, and of the ones after it.
const SEEDS: [[u16; 8]; 2] = [
    [0x019D, 0x00ED, 0x01E8, 0x00E8, 0x00FB, 0x0021, 0x0054, 0x00EC],
    [0xF110, 0x3D21, 0xE550, 0xBD49, 0x23CF, 0x0B50, 0x3D3C, 0xA216],
];
const ROOTS: [usize; 2] = [137, 197];
/// How long until the next bootstrap of the same version, ms: at least this much.
const NEXT_MS: [u16; 32] = [
    50, 100, 150, 200, 250, 300, 350, 400, 500, 600, 700, 800, 900, 1000, 1100, 1200, 1300, 1500, 1700, 1900, 2100, 2300,
    2500, 2700, 2900, 3300, 3700, 4100, 4500, 4900, 5300, 5700,
];
/// Guard intervals in samples, by their number in the signalling (0 is reserved).
const GUARDS: [u16; 13] = [0, 192, 384, 512, 768, 1024, 1536, 2048, 2432, 3072, 3648, 4096, 4864];
/// The window of an FFT opens this much before its symbol, for a path that comes earlier than the strongest.
const EARLY: usize = 96;
/// Carriers of tuning error looked over on each side: 50 kHz.
const REACH: i64 = 16;
/// Share of the energy that comes back within a symbol, for a place worth a look, and how many places get one.
const LOOK: f32 = 0.14;
const PLACES: usize = 12;
/// The least agreement of neighbouring carriers with the known sequence. Noise gives 0.07 at the most.
const AGREES: f32 = 0.12;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// Bootstraps found: each starts a frame.
    pub frames: u32,
    pub major: u8,
    pub minor: u8,
    /// The two bits that wake receivers up for an emergency message.
    pub wake_up: u8,
    /// The next frame of this version comes in this many ms or later.
    pub next_ms: u16,
    /// 6, 7 or 8 MHz, none when wider.
    pub width_mhz: Option<u8>,
    /// Sample rate of everything after the bootstrap.
    pub sample_rate: f64,
    /// The preamble: FFT size, guard interval in samples, and which of the ways to protect L1-Basic it uses.
    pub preamble: Option<Preamble>,
    /// From one bootstrap to the next, measured.
    pub frame_ms: Option<f32>,
    pub freq_offset_hz: f64,
    pub snr_db: f32,
    pub l1: Option<L1>,
    /// L1-Basic's cells, for the card (`wasm.rs`).
    #[serde(skip)]
    pub cells: Option<Constellation>,
    pub seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Preamble {
    pub fft: u32,
    pub guard: u16,
    pub l1_mode: u8,
    /// Every how many carriers the preamble has a pilot, and their power against the data's, dB.
    #[serde(skip)]
    dx: usize,
    #[serde(skip)]
    power_db: f32,
}

/// What L1-Basic says of the frame and its first subframe.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct L1 {
    pub version: u8,
    /// Some data pipe in this frame has the table of services (LLS).
    pub services: bool,
    /// L1-Detail has the time.
    pub time: bool,
    /// Length of the frame, where it is a whole number of 5 ms.
    pub frame_ms: Option<f32>,
    pub subframes: u16,
    pub preamble_symbols: u8,
    pub detail_bytes: u16,
    pub fft: u32,
    pub guard: u16,
    pub symbols: u16,
    /// Scattered pilots: every how many carriers, and every how many symbols.
    pub pilots: (u8, u8),
    pub mimo: bool,
    pub miso: bool,
}

/// The carriers of the four symbols before their shifts, −749 to 749, the middle one empty.
fn sequences(major: usize, minor: usize) -> [Vec<Complex32>; SYMBOLS] {
    let half = ZC / 2;
    let mut sr = SEEDS[major][minor] as u32;
    let pn: Vec<f32> = (0..half * SYMBOLS)
        .map(|_| {
            let out = sr & 1;
            let b = (sr ^ sr >> 1 ^ sr >> 14 ^ sr >> 15) & 1;
            sr = sr >> 1 | b << 15;
            1.0 - 2.0 * out as f32
        })
        .collect();
    std::array::from_fn(|l| {
        (0..ZC)
            .map(|n| match n.cmp(&half) {
                std::cmp::Ordering::Equal => Complex32::default(),
                side => {
                    // the upper half mirrors the lower one's bits
                    let bit = pn[l * half + if side.is_lt() { n } else { ZC - 1 - n }];
                    // the phase in whole turns of 2·1499ths, or it loses its precision
                    let turns = (ROOTS[major] * n * (n + 1)) % (2 * ZC);
                    Complex32::from_polar(bit, (-PI * turns as f64 / ZC as f64) as f32)
                }
            })
            .collect()
    })
}

/// The cyclic shift a symbol adds for its 8 bits: a Gray code of them, first bit first, so that a neighbouring shift
/// costs one bit, over 8 samples a step.
fn shift_of(byte: u8) -> usize {
    let bits = byte.reverse_bits();
    (0..8).fold(4, |m, k| m | ((bits & (0xFF >> (7 - k)) as u8).count_ones() as usize & 1) << (10 - k))
}

/// The capture between its samples: a windowed sinc in 24 taps, flat to 0.43 of the rate.
struct Between {
    table: Vec<[f32; TAPS]>,
}
const TAPS: usize = 24;
const PHASES: usize = 256;

impl Between {
    fn new() -> Self {
        let win = kaiser(TAPS * PHASES + 1, 5.0);
        let table = (0..=PHASES)
            .map(|p| {
                let mut row = [0f32; TAPS];
                for (k, r) in row.iter_mut().enumerate() {
                    let t = k as f64 - (TAPS / 2 - 1) as f64 - p as f64 / PHASES as f64;
                    let sinc = if t.abs() < 1e-9 { 1.0 } else { (PI * t).sin() / (PI * t) };
                    *r = (sinc * win[((t + (TAPS / 2) as f64) * PHASES as f64).round() as usize]) as f32;
                }
                row
            })
            .collect();
        Between { table }
    }

    /// `n` samples from `at` on, `step` apart, turned back by `turn` radians a sample of `x`. Past its ends is silence.
    fn read(&self, x: &[Complex32], at: f64, step: f64, n: usize, turn: f64) -> Vec<Complex32> {
        (0..n)
            .map(|i| {
                let t = at + i as f64 * step;
                let first = t.floor() as i64 - (TAPS / 2 - 1) as i64;
                let row = &self.table[((t - t.floor()) * PHASES as f64).round() as usize];
                let v = if first >= 0 && first as usize + TAPS <= x.len() {
                    x[first as usize..][..TAPS].iter().zip(row).map(|(v, h)| v * *h).sum()
                } else {
                    row.iter().enumerate().map(|(k, h)| usize::try_from(first + k as i64).ok().and_then(|k| x.get(k)).map_or(Complex32::default(), |v| v * *h)).sum::<Complex32>()
                };
                v * Complex32::from_polar(1.0, (-turn * (t - at)).rem_euclid(2.0 * PI) as f32)
            })
            .collect()
    }
}

/// Places where a bootstrap may start: the first symbol sends its end before itself, and a part of it once more a
/// carrier higher after itself. The best first.
fn places(x: &[Complex32], fs: f64) -> Vec<(usize, f64)> {
    let r = fs / FS;
    let at = |n: usize| (n as f64 * r).round() as usize;
    // C against the end of A, and the piece of A that B repeats against B
    let (len_c, lag_c) = (at(NC), at(N));
    let (from_b, len_b, lag_b) = (at(NC + N - NB), at(NB), at(NB));
    let whole = at(SYMBOL) + 2;
    if x.len() < whole * SYMBOLS {
        return Vec::new();
    }
    let turn = 2.0 * PI / (N as f64 * r);
    let term = |i: usize, lag: usize| {
        let (a, b) = (x[i], x[i + lag]);
        (a * b.conj(), 0.5 * (a.norm_sqr() + b.norm_sqr()))
    };
    // the products of B against A turn with the carrier between them: `w` follows, a sample a step
    let wide = |c: Complex32| Complex64::new(c.re as f64, c.im as f64);
    let turner = |i: usize| Complex64::from_polar(1.0, turn * i as f64);
    let one = turner(1);
    // running sums of C against A and of A against B, each with the energy that goes into it
    let (mut c, mut ec, mut b, mut eb) = (Complex64::default(), 1e-20f64, Complex64::default(), 1e-20f64);
    for i in 0..len_c {
        let (p, e) = term(i, lag_c);
        (c, ec) = (c + wide(p), ec + e as f64);
    }
    for i in from_b..from_b + len_b {
        let (p, e) = term(i, lag_b);
        (b, eb) = (b + wide(p) * turner(i), eb + e as f64);
    }
    let mut best: Vec<(usize, f32, f64)> = Vec::new();
    let (mut w_out, mut w_in) = (turner(from_b), turner(from_b + len_b));
    for n in 0..x.len() - whole {
        let score = (0.5 * (c.norm() / ec + b.norm() / eb)) as f32;
        if score > LOOK {
            // C turned over the length of A: the fraction of a carrier the capture is off by
            let off = -c.arg() / (2.0 * PI * lag_c as f64) * fs;
            match best.last_mut() {
                Some(l) if n - l.0 < whole / 2 => {
                    if score > l.1 {
                        *l = (n, score, off);
                    }
                }
                _ => best.push((n, score, off)),
            }
        }
        let ((p0, e0), (p1, e1)) = (term(n, lag_c), term(n + len_c, lag_c));
        (c, ec) = (c + wide(p1 - p0), ec + (e1 - e0) as f64);
        let ((p0, e0), (p1, e1)) = (term(n + from_b, lag_b), term(n + from_b + len_b, lag_b));
        (b, eb) = (b + wide(p1) * w_in - wide(p0) * w_out, eb + (e1 - e0) as f64);
        (w_out, w_in) = (w_out * one, w_in * one);
    }
    best.sort_by(|a, b| b.1.total_cmp(&a.1));
    best.truncate(PLACES);
    best.into_iter().map(|(n, _, off)| (n, off)).collect()
}

/// A bootstrap read: where it starts in the capture, and its 24 bits.
#[derive(Clone, Debug)]
struct Bootstrap {
    at: f64,
    off_hz: f64,
    version: (usize, usize),
    bytes: [u8; 3],
    snr: f32,
}

struct Receiver<'a> {
    x: &'a [Complex32],
    fs: f64,
    center_hz: f64,
    between: Between,
    fft: std::sync::Arc<dyn Fft<f32>>,
    ifft: std::sync::Arc<dyn Fft<f32>>,
    known: Vec<((usize, usize), [Vec<Complex32>; SYMBOLS])>,
}

impl<'a> Receiver<'a> {
    fn new(x: &'a [Complex32], fs: f64, center_hz: f64) -> Self {
        let mut p = FftPlanner::new();
        let known = (0..SEEDS.len()).flat_map(|a| (0..8).map(move |b| ((a, b), sequences(a, b)))).collect();
        Receiver { x, fs, center_hz, between: Between::new(), fft: p.plan_fft_forward(N), ifft: p.plan_fft_inverse(N), known }
    }

    /// Samples of the capture to one at `rate`: the crystal that tunes the radio off by `off_hz` samples off by as much.
    fn step(&self, rate: f64, off_hz: f64) -> f64 {
        self.fs / rate * if self.center_hz > 0.0 { 1.0 - off_hz / self.center_hz } else { 1.0 }
    }

    /// The carriers of symbol `l` of a bootstrap that starts `at`.
    fn symbol(&self, at: f64, off_hz: f64, l: usize) -> Vec<Complex32> {
        let step = self.step(FS, off_hz);
        let a = l * SYMBOL + if l == 0 { NC } else { NB + NC };
        let start = at + (a - EARLY) as f64 * step;
        let turn = 2.0 * PI * off_hz / self.fs;
        let mut s = self.between.read(self.x, start, step, N, turn);
        // in phase over the whole bootstrap
        let from = Complex32::from_polar(1.0, (-turn * (start - at)).rem_euclid(2.0 * PI) as f32);
        s.iter_mut().for_each(|v| *v *= from);
        self.fft.process(&mut s);
        s
    }

    fn bootstrap(&self, at: usize, off_hz: f64) -> Option<Bootstrap> {
        let bin = |k: i64| k.rem_euclid(N as i64) as usize;
        let half = (ZC / 2) as i64;
        let y = self.symbol(at as f64, off_hz, 0);
        // the known sequence taken off, neighbouring carriers differ by the channel's delay alone
        let mut best = (0f32, 0i64, 0usize);
        for (v, (_, known)) in self.known.iter().enumerate() {
            for s in -REACH..=REACH {
                let (mut c, mut e, mut last) = (Complex32::default(), 1e-20f32, Complex32::default());
                for (i, k) in known[0].iter().enumerate() {
                    let d = y[bin(i as i64 - half + s)] * k.conj();
                    c += d * last.conj();
                    e += d.norm_sqr();
                    last = d;
                }
                let q = c.norm() / e;
                if q > best.0 {
                    best = (q, s, v);
                }
            }
        }
        let (q, s, v) = best;
        if q < AGREES {
            return None;
        }
        let (version, known) = &self.known[v];
        let off = off_hz + s as f64 * FS / N as f64;
        let strip = |l: usize| {
            let y = self.symbol(at as f64, off, l);
            let mut d = vec![Complex32::default(); N];
            for (i, k) in known[l].iter().enumerate() {
                d[bin(i as i64 - half)] = y[bin(i as i64 - half)] * k.conj();
            }
            d
        };
        // the channel: what of the impulse response stands out, near its peak
        let mut h = strip(0);
        self.ifft.process(&mut h);
        let peak = (0..N).max_by(|&a, &b| h[a].norm_sqr().total_cmp(&h[b].norm_sqr()))?;
        let floor = h[peak].norm_sqr() * 0.02;
        for (i, v) in h.iter_mut().enumerate() {
            let after = (i + N - peak) % N;
            if v.norm_sqr() < floor || (after > NC && after < N - EARLY) {
                *v = Complex32::default();
            }
        }
        let main = (peak as i64 + (N / 2) as i64) % N as i64 - (N / 2) as i64;
        self.fft.process(&mut h);
        let mut bytes = [0u8; 3];
        let mut peaks = [Complex32::new(1.0, 0.0); SYMBOLS];
        peaks[0] = strip(0).iter().zip(&h).map(|(d, h)| d * h.conj()).sum();
        let mut shift = 0;
        for l in 1..SYMBOLS {
            let mut r: Vec<Complex32> = strip(l).iter().zip(&h).map(|(d, h)| d * h.conj()).collect();
            self.ifft.process(&mut r);
            let mut ranked: Vec<(f32, u8)> = (0..=255u8).map(|b| (r[(2 * N - shift - shift_of(b)) % N].norm_sqr(), b)).collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            if ranked[0].0 < 2.0 * ranked[1].0 {
                return None;
            }
            bytes[l - 1] = ranked[0].1;
            shift = (shift + shift_of(bytes[l - 1])) % N;
            peaks[l] = r[(N - shift) % N];
        }
        // the last symbol of a bootstrap is sent upside down, which tells there is no other after it
        let turned = [peaks[2] * peaks[1].conj(), -peaks[3] * peaks[2].conj()];
        if (turned[0] * turned[1].conj()).re <= 0.0 {
            return None;
        }
        // the rest of the tuning error: from symbol to symbol, then more finely from the first to the last
        let near = ((turned[0] + turned[1]).arg() as f64) / (2.0 * PI * SYMBOL as f64);
        let span = (SYMBOLS - 1) as f64 * SYMBOL as f64 + NB as f64;
        let turns = (-peaks[3] * peaks[0].conj()).arg() as f64 / (2.0 * PI);
        let fine = (turns + (near * span - turns).round()) / span * FS;
        let start = at as f64 + (main - EARLY as i64) as f64 * self.step(FS, off);
        Some(Bootstrap { at: start, off_hz: off + fine, version: *version, bytes, snr: q / (1.0 - q).max(1e-3) })
    }

    /// L1-Basic from the first preamble symbol, and its cells.
    fn l1(&self, b: &Bootstrap, p: &Preamble, rate: f64) -> Option<(L1, Option<Constellation>)> {
        let n = p.fft as usize;
        let step = self.step(rate, b.off_hz);
        let early = p.guard as usize / 4;
        let start = b.at + (SYMBOLS * SYMBOL) as f64 * self.step(FS, b.off_hz) + (p.guard as usize - early) as f64 * step;
        if start + n as f64 * step > self.x.len() as f64 {
            return None;
        }
        let mut y = self.between.read(self.x, start, step, n, 2.0 * PI * b.off_hz / self.fs);
        FftPlanner::new().plan_fft_forward(n).process(&mut y);
        let count = carriers(n);
        let cell = |k: usize| y[(k + n - count / 2) % n];
        let amp = 10f32.powf(p.power_db / 20.0);
        let pn = pilot_signs(count);
        let hp: Vec<(usize, Complex32)> = (0..count).step_by(p.dx).map(|k| (k, cell(k) * (pn[k] / amp))).collect();
        let slope = hp.windows(2).map(|w| w[1].1 * w[0].1.conj()).sum::<Complex32>().arg() / p.dx as f32;
        let (smooth, residual) = smooth_grid(&hp, p.dx, slope);
        // the pilots stand above the data, and so does the noise in the channel measured on them
        let noise = residual * amp * amp + 1e-12 * smooth.iter().map(|h| h.norm_sqr()).sum::<f32>() / count as f32;
        let on_air: Vec<(Complex32, f32)> = data_carriers(n, p.dx)
            .into_iter()
            .map(|k| {
                let h = smooth[k] * Complex32::from_polar(1.0, slope * k as f32);
                let power = h.norm_sqr().max(1e-30);
                (cell(k) * h.conj() / power, power / noise)
            })
            .collect();
        let order = freq_permutation_with(n, on_air.len(), false, n - 1);
        let cells = deinterleave(&on_air, &order, n, 0);
        let code = Basic::new(p.l1_mode);
        let cells = &cells[..code.cells()];
        let bits = code.decode(cells)?;
        let points: Vec<Complex32> = cells.iter().map(|c| c.0).collect();
        Some((L1::parse(&bits), constellation::measure(code.name(), 2, &points, &code.points)))
    }
}

/// Carriers of a preamble's first symbol: the fewest a frame may have, so that any receiver can start with it.
fn carriers(fft: usize) -> usize {
    match fft {
        8192 => 6529,
        16384 => 13057,
        _ => 26113,
    }
}

/// The pilots' signs, by carrier: x¹³ + x⁴ + x³ + x + 1.
fn pilot_signs(n: usize) -> Vec<f32> {
    let mut sr = 0x1Bu32;
    (0..n)
        .map(|_| {
            let out = sr & 1;
            let b = (sr ^ sr >> 1 ^ sr >> 3 ^ sr >> 4) & 1;
            sr = sr >> 1 | b << 12;
            1.0 - 2.0 * out as f32
        })
        .collect()
}

/// The carriers of a preamble's first symbol that have no pilot: neither its own, every `dx`, nor one of those that every
/// symbol has at the same place.
fn data_carriers(fft: usize, dx: usize) -> Vec<usize> {
    let count = carriers(fft);
    let (all, continual): (usize, &[u16]) = match fft {
        8192 => (6913, &CONTINUAL_8K),
        16384 => (13825, &CONTINUAL_16K),
        _ => (27649, &CONTINUAL_32K),
    };
    let shift = (all - count) / 2;
    let mut pilot = vec![false; count];
    pilot.iter_mut().step_by(dx).for_each(|p| *p = true);
    for &c in continual {
        if let Some(p) = (c as usize).checked_sub(shift).and_then(|k| pilot.get_mut(k)) {
            *p = true;
        }
    }
    (0..count).filter(|&k| !pilot[k]).collect()
}

impl Preamble {
    /// Table H.1.1 of A/322: an FFT size and a guard interval for every five values, for the five ways to send L1-Basic.
    fn of(structure: u8) -> Option<Preamble> {
        const DX_8K: [(u8, f32); 7] = [(16, 5.3), (8, 3.6), (6, 2.9), (4, 1.8), (3, 0.9), (4, 1.8), (3, 0.9)];
        const DX_16K: [(u8, f32); 11] =
            [(32, 6.8), (16, 5.3), (12, 4.6), (8, 3.6), (6, 2.9), (4, 2.1), (3, 1.3), (3, 1.3), (4, 2.1), (4, 2.1), (3, 1.3)];
        const DX_32K: [(u8, f32); 14] = [
            (32, 6.8), (32, 6.8), (24, 6.2), (16, 5.3), (12, 4.6), (8, 4.0), (6, 3.2), (6, 3.2), (8, 4.0), (3, 1.3), (8, 4.0),
            (3, 1.3), (3, 1.3), (3, 1.3),
        ];
        // two of 32K's guard intervals come with either of two pilot patterns
        const GUARDS_32K: [usize; 14] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 10, 10, 11, 12];
        let row = structure as usize / 5;
        let (fft, guard, (dx, power_db)) = match row {
            0..7 => (8192, GUARDS[row + 1], DX_8K[row]),
            7..18 => (16384, GUARDS[row - 6], DX_16K[row - 7]),
            18..32 => (32768, GUARDS[GUARDS_32K[row - 18]], DX_32K[row - 18]),
            _ => return None,
        };
        Some(Preamble { fft, guard, l1_mode: structure % 5 + 1, dx: dx as usize, power_db })
    }
}

/// LDPC of 16 200 bits at rate 3/15, whose first parity bits take part in the later ones like information.
const LDPC_N: usize = 16_200;
const LDPC_K: usize = 3_240;
const M1: usize = 1_080;
const M2: usize = 11_880;
const Q1: usize = 3;
const Q2: usize = 33;
/// Where each run of 360 bits adds to the parity checks; the last three runs are the first parity bits.
const LDPC_ROWS: [&[u16]; 12] = [
    &[8, 372, 841, 4522, 5253, 7430, 8542, 9822, 10550, 11896, 11988],
    &[80, 255, 667, 1511, 3549, 5239, 5422, 5497, 7157, 7854, 11267],
    &[257, 406, 792, 2916, 3072, 3214, 3638, 4090, 8175, 8892, 9003],
    &[80, 150, 346, 1883, 6838, 7818, 9482, 10366, 10514, 11468, 12341],
    &[32, 100, 978, 3493, 6751, 7787, 8496, 10170, 10318, 10451, 12561],
    &[504, 803, 856, 2048, 6775, 7631, 8110, 8221, 8371, 9443, 10990],
    &[152, 283, 696, 1164, 4514, 4649, 7260, 7370, 11925, 11986, 12092],
    &[127, 1034, 1044, 1842, 3184, 3397, 5931, 7577, 11898, 12339, 12689],
    &[107, 513, 979, 3934, 4374, 4658, 7286, 7809, 8830, 10804, 10893],
    &[2045, 2499, 7197, 8887, 9420, 9922, 10132, 10540, 10816, 11876],
    &[2932, 6241, 7136, 7835, 8541, 9403, 9817, 11679, 12377, 12810],
    &[2211, 2288, 3937, 4310, 5952, 6597, 9692, 10445, 11064, 11272],
];
/// The order in which L1-Basic's groups of 360 bits are filled with zeros that are not sent, and in which those of its
/// parity are sent.
const ZEROED: [usize; 9] = [4, 1, 5, 2, 8, 6, 0, 7, 3];
const SENT: [usize; 36] = [
    20, 23, 25, 32, 38, 41, 18, 9, 10, 11, 31, 24, 14, 15, 26, 40, 33, 19, 28, 34, 16, 39, 27, 30, 21, 44, 43, 35, 42, 36,
    12, 13, 29, 22, 37, 17,
];
/// For each of the five ways to send L1-Basic: parity bits left out, sent twice, and bits in a cell.
const MODES: [(usize, usize, usize); 5] = [(9_360, 3_672, 2), (11_460, 0, 2), (12_360, 0, 2), (12_292, 0, 4), (12_350, 0, 6)];
/// L1-Basic's bits, the last 32 of them a CRC, and with the BCH code's.
const BASIC: usize = 200;
const OUTER: usize = BASIC + 168;
/// The first quadrants of the constellations with uneven steps that L1-Basic uses.
const NUC_16: [(f32, f32); 4] = [(0.2535, 0.4923), (0.4923, 0.2535), (0.4927, 1.2044), (1.2044, 0.4927)];
const NUC_64: [(f32, f32); 16] = [
    (0.1305, 0.3311), (0.1633, 0.3162), (0.1622, 0.7113), (0.3905, 0.6163), (0.3311, 0.1305), (0.3162, 0.1633),
    (0.7113, 0.1622), (0.6163, 0.3905), (0.2909, 1.4626), (0.8285, 1.2399), (0.2062, 1.0367), (0.5872, 0.8789),
    (1.4626, 0.2909), (1.2399, 0.8285), (1.0367, 0.2062), (0.8789, 0.5872),
];

/// How L1-Basic is sent in one of its modes.
struct Basic {
    /// Bits in a cell, and the point of each of their values, the first bit on top.
    eta: usize,
    points: Vec<Complex32>,
    /// The bit of the LDPC codeword that each bit on air is.
    air: Vec<usize>,
    /// Bits of the codeword that are zeros, known and not sent.
    zeros: Vec<usize>,
}

impl Basic {
    fn new(mode: u8) -> Basic {
        let (punctured, repeated, eta) = MODES[(mode as usize).clamp(1, 5) - 1];
        // rounded up to whole cells
        let parity = (OUTER + LDPC_N - LDPC_K - punctured).next_multiple_of(eta) - OUTER;
        let mut known = vec![false; LDPC_K];
        ZEROED.iter().flat_map(|g| g * 360..(g + 1) * 360).take(LDPC_K - OUTER).for_each(|i| known[i] = true);
        let bit = |i: usize| SENT[i / 360] * 360 + i % 360;
        let info = (0..LDPC_K).filter(|&i| !known[i]);
        let air = info.chain((0..repeated).map(bit)).chain((0..parity).map(bit)).collect();
        let quadrant: Vec<Complex32> = match eta {
            2 => vec![Complex32::new(0.5f32.sqrt(), 0.5f32.sqrt())],
            4 => NUC_16.iter().map(|&(re, im)| Complex32::new(re, im)).collect(),
            _ => NUC_64.iter().map(|&(re, im)| Complex32::new(re, im)).collect(),
        };
        let points = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)].iter().flat_map(|&(a, b)| quadrant.iter().map(move |p| Complex32::new(a * p.re, b * p.im))).collect();
        Basic { eta, points, air, zeros: (0..LDPC_K).filter(|&i| known[i]).collect() }
    }

    fn cells(&self) -> usize {
        self.air.len() / self.eta
    }

    fn name(&self) -> &'static str {
        match self.eta {
            2 => "qpsk",
            4 => "qam16",
            _ => "qam64",
        }
    }

    /// The place on air of bit `i` of cell `q`: a column of the block for each bit of a cell, and above QPSK each cell
    /// begins with the next column.
    fn place(&self, q: usize, i: usize) -> usize {
        let turn = if self.eta > 2 { q % self.eta } else { 0 };
        (i + turn) % self.eta * self.cells() + q
    }

    /// The parity checks: which bits of the codeword add up to zero. Those of the last parity bits that are not sent
    /// tell nothing and are left out.
    fn checks(&self) -> Vec<Vec<u32>> {
        let mut sent = vec![false; LDPC_N];
        self.air.iter().for_each(|&i| sent[i] = true);
        let mut lists = vec![Vec::new(); M1 + M2];
        for (i, j) in accumulated() {
            lists[j].push(i as u32);
        }
        let mut out = Vec::new();
        for (j, mut l) in lists.into_iter().enumerate() {
            let own = parity_bit(j);
            if j < M1 {
                if j > 0 {
                    l.push(parity_bit(j - 1) as u32);
                }
            } else if !sent[own] {
                continue;
            }
            l.push(own as u32);
            out.push(l);
        }
        out
    }

    /// The 200 bits, if their CRC agrees, from the cells and their signal-to-noise ratios.
    fn decode(&self, cells: &[(Complex32, f32)]) -> Option<Vec<u8>> {
        let mut llr = vec![0f32; LDPC_N];
        for (q, &(z, w)) in cells.iter().enumerate() {
            let d: Vec<f32> = self.points.iter().map(|p| (z - p).norm_sqr() * w).collect();
            for i in 0..self.eta {
                let least = |one: usize| d.iter().enumerate().filter(|(v, _)| v >> (self.eta - 1 - i) & 1 == one).map(|(_, d)| *d).fold(f32::INFINITY, f32::min);
                llr[self.air[self.place(q, i)]] += (least(1) - least(0)).clamp(-40.0, 40.0);
            }
        }
        self.zeros.iter().for_each(|&i| llr[i] = 60.0);
        dvb_fec::Decoder::from_checks(LDPC_N, self.checks()).decode(&mut llr, 80);
        let mut bits: Vec<u8> = self.air[..BASIC].iter().map(|&i| (llr[i] < 0.0) as u8).collect();
        scramble(&mut bits);
        // zeros all through would pass a weaker check than this one, whose register starts at ones
        (crc32(&bits[..BASIC - 32]) == take(&bits, &mut { BASIC - 32 }, 32) as u32).then_some(bits)
    }

    /// The cells for 168 bits.
    fn encode(&self, bits: &[u8]) -> Vec<Complex32> {
        let mut b = bits[..BASIC - 32].to_vec();
        dvb_fec::put(&mut b, crc32(bits) as u64, 32);
        scramble(&mut b);
        b.extend(dvb_fec::bch_parity_short(&b));
        let mut word = vec![0u8; LDPC_N];
        b.iter().zip(&self.air).for_each(|(v, &i)| word[i] = *v);
        // the first parity bits run on from one to the next, and join the information for the rest
        let mut p = vec![0u8; M1 + M2];
        for (i, j) in accumulated().filter(|(i, _)| *i < LDPC_K) {
            p[j] ^= word[i];
        }
        for j in 0..M1 {
            p[j] ^= if j > 0 { p[j - 1] } else { 0 };
            word[parity_bit(j)] = p[j];
        }
        for (i, j) in accumulated().filter(|(i, _)| *i >= LDPC_K) {
            p[j] ^= word[i];
        }
        (M1..M1 + M2).for_each(|j| word[parity_bit(j)] = p[j]);
        (0..self.cells())
            .map(|q| self.points[(0..self.eta).fold(0, |v, i| v << 1 | word[self.air[self.place(q, i)]] as usize)])
            .collect()
    }
}

/// Every bit of the codeword that adds to a parity check, with the check.
fn accumulated() -> impl Iterator<Item = (usize, usize)> {
    LDPC_ROWS.iter().enumerate().flat_map(|(r, row)| {
        (0..360).flat_map(move |n| {
            row.iter().map(move |&x| {
                let x = x as usize;
                (360 * r + n, if x < M1 { (x + n * Q1) % M1 } else { M1 + (x - M1 + n * Q2) % M2 })
            })
        })
    })
}

/// The place in the codeword of the parity bit that check `j` gives.
fn parity_bit(j: usize) -> usize {
    if j < M1 { LDPC_K + 360 * (j % Q1) + j / Q1 } else { LDPC_K + M1 + 360 * ((j - M1) % Q2) + (j - M1) / Q2 }
}

/// x³² + x²¹ + x¹⁶ + x¹¹ + 1 from all ones.
fn crc32(bits: &[u8]) -> u32 {
    bits.iter().take(BASIC - 32).fold(u32::MAX, |crc, b| crc << 1 ^ if (crc >> 31) as u8 != *b { 0x0021_0801 } else { 0 })
}

/// The randomizer of ATSC 1.0, from its start.
fn scramble(bits: &mut [u8]) {
    let sequence = crate::atsc_data::randomizer();
    bits.iter_mut().enumerate().for_each(|(i, b)| *b ^= sequence[i / 8] >> (7 - i % 8) & 1);
}

impl L1 {
    fn parse(bits: &[u8]) -> L1 {
        let at = &mut 0;
        let mut f = |n: usize| take(bits, at, n) as usize;
        let version = f(3) as u8;
        f(1); // how the pilots of MIMO are coded
        let services = f(1) == 1;
        let time = f(2) != 0;
        f(1 + 2); // a return channel, and how the peaks are held down
        // a frame of whole 5 ms, or one of whole symbols that says when it was sent instead
        let aligned = f(1) == 0;
        let length = if aligned { f(10) } else { 0 };
        f(if aligned { 13 } else { 23 });
        let subframes = f(8) as u16 + 1;
        let preamble_symbols = f(3) as u8 + 1;
        f(3 + 2);
        let detail_bytes = f(13) as u16;
        f(3 + 2 + 19);
        let mimo = f(1) == 1;
        let miso = f(2) != 0;
        let fft = 8192u32 << f(2).min(2);
        f(3);
        let guard = GUARDS.get(f(4)).copied().unwrap_or(0);
        let symbols = f(11) as u16 + 1;
        let pattern = f(5);
        let pilots = ([3, 4, 6, 8, 12, 16, 24, 32][(pattern / 2).min(7)], if pattern % 2 == 0 { 2 } else { 4 });
        L1 { version, services, time, frame_ms: (length > 0).then_some(length as f32 * 5.0), subframes, preamble_symbols, detail_bytes, fft, guard, symbols, pilots, mimo, miso }
    }
}

/// The channel in `x`, a capture at `fs` centred on it at `center_hz` (0 when unknown).
pub fn report(x: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    if fs < 5e6 {
        return None;
    }
    let places = places(x, fs);
    if places.is_empty() {
        return None;
    }
    let rx = Receiver::new(x, fs, center_hz);
    let mut found: Vec<Bootstrap> = places.iter().filter_map(|&(at, off)| rx.bootstrap(at, off)).collect();
    found.sort_by(|a, b| b.snr.total_cmp(&a.snr));
    let best = found.first()?.clone();
    // other bytes behind the same version: a frame of another make-up, or a mistake
    found.retain(|b| b.version == best.version);
    let [timing, rate, structure] = best.bytes;
    let sample_rate = 0.384e6 * (16 + (rate & 0x7F) as u32) as f64;
    let preamble = Preamble::of(structure);
    let read = preamble.as_ref().filter(|_| best.version.0 == 0).and_then(|_| {
        found.iter().find_map(|b| rx.l1(b, &Preamble::of(b.bytes[2])?, 0.384e6 * (16 + (b.bytes[1] & 0x7F) as u32) as f64))
    });
    let (l1, cells) = read.map_or((None, None), |(l1, cells)| (Some(l1), cells));
    let mut starts: Vec<f64> = found.iter().map(|b| b.at / fs * 1e3).collect();
    starts.sort_by(f64::total_cmp);
    let frame_ms = starts.windows(2).map(|w| w[1] - w[0]).min_by(f64::total_cmp).map(|ms| (ms * 100.0).round() as f32 / 100.0);
    Some(Report {
        frames: found.len() as u32,
        major: best.version.0 as u8,
        minor: best.version.1 as u8,
        wake_up: (timing >> 7) << 1 | rate >> 7,
        next_ms: NEXT_MS[(timing >> 2 & 0x1F) as usize],
        width_mhz: [Some(6), Some(7), Some(8), None][(timing & 3) as usize],
        sample_rate,
        preamble,
        frame_ms,
        freq_offset_hz: best.off_hz,
        snr_db: 10.0 * best.snr.log10(),
        l1,
        cells,
        seconds: (x.len() as f64 / fs) as f32,
    })
}

/// The pilots every symbol has at the same carriers, counted from the first of the most carriers an FFT size may have.
const CONTINUAL_8K: [u16; 48] = [
    59, 167, 307, 469, 637, 751, 865, 1031, 1159, 1333, 1447, 1607, 1811, 1943, 2041, 2197, 2323, 2519, 2605, 2767,
    2963, 3029, 3175, 3325, 3467, 3665, 3833, 3901, 4073, 4235, 4325, 4511, 4627, 4825, 4907, 5051, 5227, 5389, 5531,
    5627, 5833, 5905, 6053, 6197, 6353, 6563, 6637, 6809,
];
const CONTINUAL_16K: [u16; 96] = [
    118, 178, 334, 434, 614, 670, 938, 1070, 1274, 1358, 1502, 1618, 1730, 1918, 2062, 2078, 2318, 2566, 2666, 2750,
    2894, 3010, 3214, 3250, 3622, 3686, 3886, 3962, 4082, 4166, 4394, 4558, 4646, 4718, 5038, 5170, 5210, 5342, 5534,
    5614, 5926, 5942, 6058, 6134, 6350, 6410, 6650, 6782, 6934, 7154, 7330, 7438, 7666, 7742, 7802, 7894, 8146, 8258,
    8470, 8494, 8650, 8722, 9022, 9118, 9254, 9422, 9650, 9670, 9814, 9902, 10102, 10166, 10454, 10598, 10778, 10822,
    11062, 11138, 11254, 11318, 11666, 11758, 11810, 11974, 12106, 12242, 12394, 12502, 12706, 12866, 13126, 13190,
    13274, 13466, 13618, 13666,
];
const CONTINUAL_32K: [u16; 192] = [
    236, 316, 356, 412, 668, 716, 868, 1100, 1228, 1268, 1340, 1396, 1876, 1916, 2140, 2236, 2548, 2644, 2716, 2860,
    3004, 3164, 3236, 3436, 3460, 3700, 3836, 4028, 4124, 4132, 4156, 4316, 4636, 5012, 5132, 5140, 5332, 5372, 5500,
    5524, 5788, 6004, 6020, 6092, 6428, 6452, 6500, 6740, 7244, 7316, 7372, 7444, 7772, 7844, 7924, 8020, 8164, 8308,
    8332, 8348, 8788, 8804, 9116, 9140, 9292, 9412, 9436, 9604, 10076, 10204, 10340, 10348, 10420, 10660, 10684,
    10708, 11068, 11132, 11228, 11356, 11852, 11860, 11884, 12044, 12116, 12164, 12268, 12316, 12700, 12772, 12820,
    12988, 13300, 13340, 13564, 13780, 13868, 14084, 14308, 14348, 14660, 14828, 14876, 14948, 15332, 15380, 15484,
    15532, 15604, 15764, 15788, 15796, 16292, 16420, 16516, 16580, 16940, 16964, 16988, 17228, 17300, 17308, 17444,
    17572, 18044, 18212, 18236, 18356, 18508, 18532, 18844, 18860, 19300, 19316, 19340, 19484, 19628, 19724, 19804,
    19876, 20204, 20276, 20332, 20404, 20908, 21148, 21196, 21220, 21556, 21628, 21644, 21860, 22124, 22148, 22276,
    22316, 22508, 22516, 22636, 23012, 23332, 23492, 23516, 23524, 23620, 23812, 23948, 24188, 24212, 24412, 24484,
    24644, 24788, 24932, 25004, 25100, 25412, 25508, 25732, 25772, 26252, 26308, 26380, 26420, 26548, 26780, 26932,
    26980, 27236, 27292, 27332, 27412,
];

/// The transmitter for the tests and the demo.
pub mod synth {
    use super::*;
    use crate::ofdm::synth::Rng;

    /// A station's frame: one subframe, sent over and over.
    #[derive(Clone, Copy, Debug)]
    pub struct Tx {
        pub minor: u8,
        /// `preamble_structure`: the preamble's FFT size, guard interval and way to send L1-Basic.
        pub structure: u8,
        /// The subframe's.
        pub fft: usize,
        pub guard: usize,
        pub pattern: u8,
        /// The frame's length in units of 5 ms.
        pub frame: usize,
        pub wake_up: u8,
    }

    /// The demo's: 32K in a frame of 200 ms, L1-Basic in QPSK.
    pub const DEMO: Tx = Tx { minor: 0, structure: 52, fft: 32768, guard: 5, pattern: 10, frame: 40, wake_up: 0 };
    const RATE: f64 = 6.912e6;

    impl Tx {
        fn symbols(&self) -> usize {
            let p = Preamble::of(self.structure).unwrap();
            let free = (self.frame as f64 * 5e-3 - 2e-3) * RATE - (p.fft as usize + p.guard as usize) as f64;
            free as usize / (self.fft + GUARDS[self.guard] as usize)
        }

        /// L1-Basic without its CRC.
        pub fn basic(&self) -> Vec<u8> {
            let mut b = Vec::new();
            let left = {
                let p = Preamble::of(self.structure).unwrap();
                let free = (self.frame as f64 * 5e-3 - 2e-3) * RATE - (p.fft as usize + p.guard as usize) as f64;
                free as usize / self.symbols() - self.fft - GUARDS[self.guard] as usize
            };
            for (v, n) in [
                (0, 3), (0, 1), (1, 1), (1, 2), (0, 1), (0, 2), (0, 1), (self.frame, 10), (left, 13), (0, 8), (0, 3), (0, 3),
                (0, 2), (52, 13), (2, 3), (0, 2), (1500, 19), (0, 1), (0, 2), (self.fft.trailing_zeros() as usize - 13, 2),
                (0, 3), (self.guard, 4), (self.symbols() - 1, 11), (self.pattern as usize, 5), (0, 3), (0, 1), (1, 1),
            ] {
                dvb_fec::put(&mut b, v as u64, n);
            }
            b.resize(BASIC - 32, 1);
            b
        }

        /// The bootstrap at 6.144 MS/s, with a mean power of 1.
        fn bootstrap(&self) -> Vec<Complex32> {
            let next = NEXT_MS.iter().rposition(|&ms| ms as usize <= self.frame * 5).unwrap_or(0) as u8;
            let bytes = [(self.wake_up >> 1) << 7 | next << 2, (self.wake_up & 1) << 7 | 2, self.structure];
            let ifft = FftPlanner::new().plan_fft_inverse(N);
            let (mut out, mut shift) = (Vec::new(), 0);
            for (l, s) in sequences(0, self.minor as usize).iter().enumerate() {
                let mut t = vec![Complex32::default(); N];
                for (i, v) in s.iter().enumerate() {
                    t[(i + N - ZC / 2) % N] = *v;
                }
                ifft.process(&mut t);
                if l > 0 {
                    shift += shift_of(bytes[l - 1]);
                }
                t.rotate_left(shift % N);
                let scale = if l == SYMBOLS - 1 { -1.0 } else { 1.0 } / ((ZC - 1) as f32).sqrt();
                t.iter_mut().for_each(|v| *v *= scale);
                let b = |from: usize, sign: f64| (0..NB).map(move |n| (n + from, Complex32::from_polar(1.0, (sign * 2.0 * PI * (n as f64 + sign * NC as f64) / N as f64) as f32)));
                if l == 0 {
                    out.extend(&t[N - NC..]);
                    out.extend(&t);
                    out.extend(b(N - NB, 1.0).map(|(n, w)| t[n] * w));
                } else {
                    out.extend(b(N - NC, -1.0).map(|(n, w)| t[n] * w));
                    out.extend(&t[N - NC..]);
                    out.extend(&t);
                }
            }
            out
        }

        /// The rest of a frame at 6.912 MS/s, with a mean power of 1: what follows L1-Basic is random.
        fn rest(&self, rng: &mut Rng) -> Vec<Complex32> {
            let p = Preamble::of(self.structure).unwrap();
            let q = |rng: &mut Rng| Complex32::new(if rng.next() < 0.5 { 1.0 } else { -1.0 }, if rng.next() < 0.5 { 1.0 } else { -1.0 }) * 0.5f32.sqrt();
            let mut out = Vec::new();
            let mut push = |spec: Vec<Complex32>, fft: usize, guard: usize| {
                let mut t = vec![Complex32::default(); fft];
                let count = spec.len();
                let scale = 1.0 / spec.iter().map(|v| v.norm_sqr()).sum::<f32>().sqrt();
                spec.into_iter().enumerate().for_each(|(k, v)| t[(k + fft - count / 2) % fft] = v * scale);
                FftPlanner::new().plan_fft_inverse(fft).process(&mut t);
                out.extend_from_slice(&t[fft - guard..]);
                out.extend(t);
            };
            let n = p.fft as usize;
            let count = carriers(n);
            let (amp, pn) = (10f32.powf(p.power_db / 20.0), pilot_signs(count));
            let data = data_carriers(n, p.dx);
            let mut cells = Basic::new(p.l1_mode).encode(&self.basic());
            cells.resize_with(data.len(), || q(rng));
            let mut spec: Vec<Complex32> = pn.iter().map(|s| Complex32::new(s * amp, 0.0)).collect();
            (0..count).filter(|k| k % p.dx != 0).for_each(|k| spec[k] = Complex32::new(pn[k] * 2.667, 0.0));
            let on_air = crate::dvbt2::interleave(&cells, &freq_permutation_with(n, data.len(), false, n - 1), n, 0);
            data.iter().zip(on_air).for_each(|(&k, v)| spec[k] = v);
            push(spec, n, p.guard as usize);
            let (n, guard) = (self.fft, GUARDS[self.guard] as usize);
            let left = ((self.frame as f64 * 5e-3 - 2e-3) * RATE) as usize - p.fft as usize - p.guard as usize;
            let symbols = self.symbols();
            for l in 0..symbols {
                // what does not divide among the guard intervals goes to the last one
                let each = left / symbols - n - guard;
                let more = if l + 1 == symbols { left - left / symbols * symbols } else { 0 };
                push((0..n / 128 * 108 + 1).map(|_| q(rng)).collect(), n, guard + each + more);
            }
            out
        }

        /// `seconds` from `t0` on, as a receiver at `fs` hears it whose clock is `slow_ppm` slow, tuned to `off_hz` below a
        /// channel at `center_hz`, with noise of this power over the capture's band.
        #[allow(clippy::too_many_arguments)]
        pub fn received(&self, fs: f64, center_hz: f64, off_hz: f64, slow_ppm: f64, t0: f64, seconds: f64, noise: f32, seed: u64) -> Vec<Complex32> {
            let mut rng = Rng(seed);
            let frame_s = self.frame as f64 * 5e-3;
            let (head, between) = (self.bootstrap(), Between::new());
            let k = 1.0 + slow_ppm * 1e-6;
            let n = (seconds * fs) as usize;
            let mut out = vec![Complex32::default(); n];
            // a sample of the capture is this much longer than it should be
            let time = |i: usize| t0 + i as f64 * k / fs;
            let mut f = (t0 / frame_s).floor();
            while f * frame_s < time(n) {
                let from = f * frame_s;
                let index = |t: f64| (((t - t0) * fs / k).ceil().max(0.0) as usize).min(n);
                let mut add = |x: &[Complex32], rate: f64, start: f64| {
                    let (a, b) = (index(start - 12.0 / rate), index(start + (x.len() + 12) as f64 / rate));
                    let part = between.read(x, (time(a) - start) * rate, rate * k / fs, b - a, 0.0);
                    out[a..b].iter_mut().zip(part).for_each(|(o, v)| *o += v);
                };
                add(&head, FS, from);
                add(&self.rest(&mut Rng(seed ^ f as u64)), RATE, from + 2e-3);
                f += 1.0;
            }
            let hz = off_hz + center_hz * slow_ppm * 1e-6;
            let turn = 2.0 * PI * hz / fs;
            let sigma = (noise / 2.0).sqrt();
            for (i, v) in out.iter_mut().enumerate() {
                *v = *v * Complex32::from_polar(1.0, (turn * i as f64).rem_euclid(2.0 * PI) as f32) + Complex32::new(rng.gauss(), rng.gauss()) * sigma;
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Tx, DEMO};
    use super::*;
    use crate::ofdm::synth::Rng;

    const RATE_6: f64 = 48e6 / 7.0;

    #[test]
    fn the_tables_agree_with_each_other() {
        // cells of the first preamble symbol, as A/322 counts them, for each FFT size and guard interval
        let cells = [
            6075, 5667, 5395, 4851, 4307, 4851, 4307, 12558, 12150, 11878, 11334, 10790, 9702, 8614, 8614, 9702, 9702, 8614, 25116,
            25116, 24844, 24300, 23756, 22668, 21580, 21580, 22668, 17228, 22668, 17228, 17228, 17228,
        ];
        for (row, count) in cells.into_iter().enumerate() {
            let p = Preamble::of(row as u8 * 5).unwrap();
            assert_eq!(data_carriers(p.fft as usize, p.dx).len(), count, "{p:?}");
        }
        assert_eq!(Preamble::of(160), None);
        // the 256 shifts are all different, a multiple of 8 apart
        let mut shifts: Vec<usize> = (0..=255).map(shift_of).collect();
        shifts.sort_unstable();
        assert!(shifts.windows(2).all(|w| w[1] - w[0] == 8) && shifts[0] == 4 && shifts[255] < N);
        // each way to send L1-Basic: its cells
        assert_eq!([1, 2, 3, 4, 5].map(|m| Basic::new(m).cells()), [3820, 934, 484, 259, 163]);
    }

    #[test]
    fn l1_basic_comes_back_from_every_mode_with_noise() {
        // the noise each can bear, dB below the signal, with a margin
        for (mode, snr_db) in [(1, -7.0), (2, 0.5), (3, 5.0), (4, 9.0), (5, 14.0)] {
            let code = Basic::new(mode);
            let sent = DEMO.basic();
            let w = 10f32.powf(snr_db / 10.0);
            let mut rng = Rng(mode as u64);
            let cells: Vec<(Complex32, f32)> = code.encode(&sent).into_iter().map(|c| (c + Complex32::new(rng.gauss(), rng.gauss()) * (0.5 / w).sqrt(), w)).collect();
            let got = code.decode(&cells).unwrap_or_else(|| panic!("mode {mode}"));
            assert_eq!(got[..BASIC - 32], sent[..]);
            // and noise alone gives nothing
            let noise: Vec<(Complex32, f32)> = cells.iter().map(|_| (Complex32::new(rng.gauss(), rng.gauss()), w)).collect();
            assert!(code.decode(&noise).is_none());
        }
    }

    fn check(tx: &Tx, r: &Report) {
        let p = Preamble::of(tx.structure).unwrap();
        assert_eq!((r.major, r.minor, r.wake_up, r.width_mhz, r.sample_rate), (0, tx.minor, tx.wake_up, Some(6), 6.912e6));
        assert!(r.next_ms as usize <= tx.frame * 5 && r.next_ms as usize + 100 >= tx.frame * 5);
        assert_eq!(r.preamble, Some(p));
        let l1 = r.l1.as_ref().expect("L1-Basic");
        assert_eq!((l1.fft as usize, l1.guard, l1.frame_ms), (tx.fft, GUARDS[tx.guard], Some(tx.frame as f32 * 5.0)));
        assert!(l1.services && l1.time && !l1.miso && !l1.mimo && l1.subframes == 1 && l1.preamble_symbols == 1);
    }

    #[test]
    fn a_station_is_read_with_noise_a_wrong_clock_and_tuning() {
        // every FFT size, short and long guard intervals, every way to send L1-Basic
        for (i, &(structure, fft, guard, snr_db)) in
            [(0u8, 8192, 1, 3.0), (27, 8192, 6, 8.0), (52, 32768, 5, 8.0), (88, 16384, 11, 14.0), (94, 16384, 2, 20.0), (131, 32768, 9, 5.0), (157, 32768, 12, 8.0)].iter().enumerate()
        {
            let tx = Tx { minor: i as u8, structure, fft, guard, pattern: 7, frame: 30, wake_up: i as u8 % 4 };
            let ppm = [0.0, 20.0, -35.0, 50.0, -10.0, 28.0, -50.0][i];
            let x = tx.received(RATE_6, 599e6, 120.0 * i as f64, ppm, 0.07, 0.2, 10f32.powf(-snr_db / 10.0), 7 + i as u64);
            let r = report(&x, RATE_6, 599e6).unwrap_or_else(|| panic!("structure {structure}"));
            check(&tx, &r);
            assert!((r.freq_offset_hz - 120.0 * i as f64 - 599e6 * ppm * 1e-6).abs() < 15.0, "{structure}: {}", r.freq_offset_hz);
            assert_eq!(r.l1.unwrap().pilots, (8, 4));
        }
    }

    #[test]
    fn in_a_capture_of_an_8_mhz_channel() {
        let fs = 64e6 / 7.0;
        let x = DEMO.received(fs, 602e6, 400.0, 12.0, 3.27, 0.5, 0.03, 11);
        let r = report(&x, fs, 602e6).expect("frames");
        check(&DEMO, &r);
        assert_eq!(r.frame_ms, Some(200.0));
    }

    #[test]
    fn echoes_and_two_frames() {
        let x = DEMO.received(RATE_6, 563e6, -900.0, 8.0, 0.0, 0.45, 0.05, 3);
        // 3.5 µs behind and 4 dB down, and one 20 µs behind
        let mut y = x.clone();
        for n in 137..y.len() {
            y[n] += x[n - 24] * Complex32::from_polar(0.63, 1.0) + x[n - 137] * Complex32::from_polar(0.3, -2.0);
        }
        let r = report(&y, RATE_6, 563e6).expect("frames");
        check(&DEMO, &r);
        assert_eq!((r.frames, r.frame_ms), (3, Some(200.0)));
        let c = r.cells.expect("cells");
        assert!(c.modulation == "qpsk" && c.mer_db > 8.0, "{}", c.mer_db);
    }

    #[test]
    fn a_weak_one_gives_its_bootstrap() {
        // noise 3 dB stronger than the signal: the bootstrap still comes, this L1-Basic does not
        let x = DEMO.received(RATE_6, 563e6, 700.0, -12.0, 0.1, 0.3, 2.0, 5);
        let r = report(&x, RATE_6, 563e6).expect("bootstrap");
        assert_eq!((r.minor, r.next_ms, r.preamble.map(|p| (p.fft, p.guard))), (0, 200, Some((16384, 768))));
        assert!((r.snr_db + 3.0).abs() < 2.0, "{}", r.snr_db);
    }

    #[test]
    fn noise_and_other_television_are_not_it() {
        let mut rng = Rng(9);
        let noise: Vec<Complex32> = (0..1_400_000).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert_eq!(report(&noise, RATE_6, 563e6), None);
        assert_eq!(report(&crate::atsc_data::synth::signal(RATE_6, 0.2, 500.0, 5.0, 0.05, 1), RATE_6, 563e6), None);
        let p = crate::dvbt::synth::Params { mode: 0, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 0, cell_id: None };
        assert_eq!(report(&crate::dvbt::synth::signal(&p, 6.0, 0.2, 1), RATE_6, 563e6), None);
    }
}
