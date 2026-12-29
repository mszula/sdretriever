//! NB-IoT: the 180 kHz LTE carriers for meters, trackers and sensors, and what their cells broadcast. A carrier sits
//! on the 100 kHz raster, in one resource block of an LTE carrier, in its guard band, or alone. It is found by the
//! NPSS, eleven symbols with one short Zadoff–Chu sequence in subframe 5 of every frame, and counts once the NSSS of
//! every other frame names the same cell identity in both halves of the capture. Then the MIB-NB (NPBCH, subframe 0,
//! 640 ms) gives the frame number, the operation mode and where SIB1-NB is, and SIB1-NB (NPDSCH, subframe 4 of every
//! other frame, up to 16 repetitions in 2.56 s) gives the operators, the tracking area and the cell identity.
//!
//! Constants from TS 36.211 §10.2 (signals and mapping), 36.212 §6.4 (coding), 36.213 §16.4.1 (SIB1-NB's schedule
//! and block sizes) and 36.331 §6.7.2 (the messages), V14.2; the bands from TS 36.104 V18.6 §5.5. FDD only: TDD
//! carriers have their signals in other subframes.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::kaiser;
use crate::fm::Mixer;
use crate::lte_cell::{Bits, Plmn, SI_RNTI, combine, crs_seq, descramble, equalised, gold, qpsk_llr};
use crate::turbo::{conv_decode, conv_encode, conv_positions, crc16, crc24a, gather, value_of};

/// Working rate: 32 samples a symbol. Prefixes are not whole samples here, so symbols are cut at the nearest one and
/// the rest is a phase ramp.
const FS: f64 = 480e3;
const N: usize = 32;
const FRAME: usize = 4800;
/// The first pass works at half of that, on this much of the capture.
const FRAME_1: usize = 2400;
const FIRST_S: f64 = 0.24;
/// Length of a symbol with its prefix, s.
const SYMBOL_S: f64 = 137.0 / 1.92e6;

/// Downlinks of the FDD bands NB-IoT is defined for, MHz: 1–5, 7, 8, 11–14, 17–21, 24–26, 28, 31, 65, 66, 70–74, 85,
/// 87, 88, 103 and 106.
const BANDS: [(f64, f64); 13] = [
    (420.0, 427.0),
    (460.0, 467.5),
    (617.0, 652.0),
    (728.0, 756.0),
    (757.0, 821.0),
    (859.0, 894.0),
    (925.0, 960.0),
    (1475.0, 1518.0),
    (1525.0, 1559.0),
    (1805.0, 1880.0),
    (1930.0, 2020.0),
    (2110.0, 2200.0),
    (2620.0, 2690.0),
];

/// Where some country's network could have a downlink.
pub fn in_bands(hz: f64) -> bool {
    BANDS.iter().any(|&(lo, hi)| (lo * 1e6..=hi * 1e6).contains(&hz))
}

#[derive(Clone, Debug, Serialize)]
pub struct Cell {
    pub pci: u16,
    /// The carrier's centre as measured, Hz.
    pub freq_hz: f64,
    pub snr_db: f32,
    /// "standalone", "guard", "inband" (from the MIB; None until it is read)
    pub mode: Option<&'static str>,
    pub mib: bool,
    pub plmns: Vec<Plmn>,
    pub tac: Option<u16>,
    /// 28 bits: eNodeB (20) and local cell (8).
    pub cell_id: Option<u32>,
    pub enb_id: Option<u32>,
    pub barred: Option<bool>,
    /// PCIs of weaker cells on the same carrier, usually the site's other sectors (`carrier` fills it).
    pub others: Vec<u16>,
    /// The broadcast channel (NPBCH) on the ports the MIB was read with.
    #[serde(skip)]
    pub constellation: Option<crate::constellation::Constellation>,
}

/// How a cell was read, for the diagnostics.
#[derive(Clone, Debug)]
pub struct Reading {
    pub cell: Cell,
    /// NPSS power over the rest of the frame, and the share of the NSSS's power in the identity's sequence.
    pub npss_over: f32,
    pub nsss_match: f32,
    /// Frames with an NSSS that took part.
    pub nsss_frames: usize,
    /// Antenna ports; 0 until the MIB is read.
    pub ports: u8,
    /// 80 ms blocks of the MIB in the capture, and those that decode with nothing but their own eight frames.
    pub mib_blocks: usize,
    pub mib_alone: usize,
    /// The same for whole repetitions of SIB1.
    pub sib1_reps: usize,
    pub sib1_alone: usize,
    pub sib1: bool,
}

// --- Signals and their places ---

/// Start of symbol `l` (0…13) of a subframe at 1.92 MS/s, and its prefix.
fn symbol_at(l: usize) -> (usize, usize) {
    let (slot, s) = (l / 7 * 960, l % 7);
    if s == 0 { (slot, 10) } else { (slot + 138 + (s - 1) * 137, 9) }
}

/// The NPSS's sign in symbols 3…13.
const NPSS_SIGN: [f32; 11] = [1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, 1.0];

fn npss_value(k: usize) -> Complex32 {
    Complex32::from_polar(1.0, -(std::f64::consts::PI * (5 * k * (k + 1) % 22) as f64 / 11.0) as f32)
}

/// The NSSS's binary sequences are Walsh functions: b(m) = (−1)^(ones in m & mask).
const NSSS_WALSH: [usize; 4] = [0, 31, 63, 127];

/// The 132 values of the NSSS without the frame's shift.
fn nsss_base(pci: usize) -> Vec<Complex32> {
    let (u, mask) = (pci % 126 + 3, NSSS_WALSH[pci / 126]);
    (0..132)
        .map(|n| {
            let m = n % 131;
            let turn = -(std::f64::consts::PI * (u * m * (m + 1) % 262) as f64 / 131.0);
            let sign = if (n % 128 & mask).count_ones() % 2 == 0 { 1.0 } else { -1.0 };
            Complex32::from_polar(sign, turn as f32)
        })
        .collect()
}

/// The shift of the frame: e^(−j2πθn) with θ = 33/132 · j, that is (−j)^(j·n).
fn quarter_turns(n: usize) -> Complex32 {
    [Complex32::new(1.0, 0.0), Complex32::new(0.0, -1.0), Complex32::new(-1.0, 0.0), Complex32::new(0.0, 1.0)][n % 4]
}

/// One resource block over a subframe: symbol, then subcarrier.
type Grid = [[Complex32; 12]; 14];

/// Reference signal (NRS) of `port` in subframe `sf`: symbol, subcarrier, value.
fn nrs(pci: u16, port: usize, sf: usize) -> Vec<(usize, usize, Complex32)> {
    let mut out = Vec::with_capacity(8);
    for l in [5usize, 6, 12, 13] {
        let r = crs_seq(pci, 2 * sf + l / 7, l % 7);
        let v = if (l % 7 == 5) == (port == 0) { 0 } else { 3 };
        for m in 0..2 {
            out.push((l, 6 * m + (v + pci as usize % 6) % 6, r[m + 109]));
        }
    }
    out
}

/// May LTE's own reference signals (four ports) be here? Their shift is the same as the NRS's.
fn is_crs(pci: u16, ports: usize, l: usize, k: usize) -> bool {
    match (l % 7, ports) {
        (0 | 4, 1) => k % 6 == (if l % 7 == 0 { 0 } else { 3 } + pci as usize) % 6,
        (0 | 4, _) | (1, 4) => k % 3 == pci as usize % 3,
        _ => false,
    }
}

fn is_nrs(pci: u16, ports: usize, l: usize, k: usize) -> bool {
    match (l % 7, ports) {
        (5 | 6, 1) => k % 6 == (if l % 7 == 5 { 0 } else { 3 } + pci as usize) % 6,
        (5 | 6, _) => k % 3 == pci as usize % 3,
        _ => false,
    }
}

/// The 100 elements of the NPBCH: from the fourth symbol on, around every reference signal there could be.
fn npbch_res(pci: u16) -> Vec<(usize, usize)> {
    let all = (3..14).flat_map(|l| (0..12).map(move |k| (l, k)));
    all.filter(|&(l, k)| !is_crs(pci, 4, l, k) && !is_nrs(pci, 2, l, k)).collect()
}

/// The elements of SIB1-NB in a subframe: all but the reference signals, and in an LTE carrier none of its control
/// region.
fn sib1_res(pci: u16, ports: usize, mode: &Mode) -> Vec<(usize, usize)> {
    let (first, crs) = match mode {
        Mode::Inband { four_crs, .. } => (3, if *four_crs { 4 } else { ports }),
        _ => (0, 0),
    };
    let all = (first..14).flat_map(|l| (0..12).map(move |k| (l, k)));
    all.filter(|&(l, k)| !(crs > 0 && is_crs(pci, crs, l, k)) && !is_nrs(pci, ports, l, k)).collect()
}

/// The turn of each NPBCH symbol in frame `nf`, which keeps the eight copies of a block from adding up in a
/// neighbour cell's receiver.
fn npbch_turns(pci: u16, nf: usize) -> Vec<Complex32> {
    let n = pci as u32;
    let c = gold((n + 1) * (nf as u32 % 8 + 1).pow(3) * (1 << 9) + n, 200);
    c.chunks(2)
        .map(|p| match (p[0], p[1]) {
            (0, 0) => Complex32::new(1.0, 0.0),
            (0, _) => Complex32::new(-1.0, 0.0),
            (_, 0) => Complex32::new(0.0, 1.0),
            _ => Complex32::new(0.0, -1.0),
        })
        .collect()
}

// --- From the capture to one carrier ---

/// The carrier at `hz` shifted to zero at `FS`; ±100 kHz pass, and what would fold onto them doesn't. The filter is
/// short (10 µs or so) for the sake of the 4.7 µs prefix, and as there is no common ratio between the rates it is
/// tabulated between the samples.
fn channel(iq: &[Complex32], fs: f64, hz: f64) -> Vec<Complex32> {
    const PHASES: usize = 64;
    let half = ((3.3 * fs / 280e3 / 2.0).ceil() as usize).next_multiple_of(4);
    let taps = 2 * half;
    let fc = 240e3 / fs;
    let turn = 2.0 * std::f64::consts::PI * hz / fs;
    let win = kaiser(taps * PHASES + 1, 5.0);
    // for each place between two samples, the taps that make the real part of the output and those for the imaginary,
    // laid out like the samples, so that each is a plain dot product
    let mut table = vec![0f32; (PHASES + 1) * 4 * taps];
    for (p, row) in table.chunks_exact_mut(4 * taps).enumerate() {
        let (for_re, for_im) = row.split_at_mut(2 * taps);
        for k in 0..taps {
            // from input sample k of the span to the output, in input samples
            let at = (p + (half - 1) * PHASES) as f64 - (k * PHASES) as f64;
            let tau = at / PHASES as f64;
            let x = 2.0 * std::f64::consts::PI * fc * tau;
            let sinc = if tau == 0.0 { 2.0 * fc } else { x.sin() / (std::f64::consts::PI * tau) };
            let h = Complex32::from_polar((sinc * win[(at + (half * PHASES) as f64) as usize]) as f32, (turn * tau) as f32);
            for_re[2 * k] = h.re;
            for_re[2 * k + 1] = -h.im;
            for_im[2 * k] = h.im;
            for_im[2 * k + 1] = h.re;
        }
    }
    let step = fs / FS;
    let mut out: Vec<Complex32> = (0..(iq.len() as f64 / step) as usize)
        .map(|n| {
            let t = n as f64 * step;
            let i = t as usize;
            if i + 1 < half || i + 1 + half > iq.len() {
                return Complex32::default();
            }
            let row = ((t - i as f64) * PHASES as f64).round() as usize;
            let (for_re, for_im) = table[row * 4 * taps..(row + 1) * 4 * taps].split_at(2 * taps);
            let (x, a, b) = (iq[i + 1 - half..i + 1 + half].as_chunks::<4>().0, for_re.as_chunks::<8>().0, for_im.as_chunks::<8>().0);
            let (mut re, mut im) = ([0f32; 8], [0f32; 8]);
            for c in 0..x.len().min(a.len()).min(b.len()) {
                let ([p, q, r, s], a, b) = (&x[c], &a[c], &b[c]);
                let x = [p.re, p.im, q.re, q.im, r.re, r.im, s.re, s.im];
                for j in 0..8 {
                    re[j] += x[j] * a[j];
                    im[j] += x[j] * b[j];
                }
            }
            Complex32::new(re.iter().sum(), im.iter().sum())
        })
        .collect();
    Mixer::new(hz, FS).process(&mut out);
    out
}

/// A place worth a closer look.
struct Candidate {
    /// Raster frequency from the centre of the capture, as a bin of `Start` and in Hz.
    bin: i64,
    hz: f64,
    /// Start of the NPSS's subframe in a frame, at `FS`.
    at: usize,
    /// Carrier from `hz`, up to a multiple of 1/`LAG_S`.
    cfo: f64,
    rho: f32,
}

/// A symbol in samples of the first pass (17.1).
const LAG: usize = 17;
const LAG_S: f64 = LAG as f64 / 240e3;

/// The start of the capture as a spectrum, a whole number of frames long.
struct Start {
    spec: Vec<Complex32>,
    frames: usize,
    planner: FftPlanner<f32>,
}

impl Start {
    fn new(iq: &[Complex32], fs: f64) -> Self {
        let frames = (iq.len() as f64 / fs * 100.0 + 1e-3).min(FIRST_S * 100.0) as usize;
        let mut spec = iq[..((frames as f64 * 0.01 * fs).round() as usize).min(iq.len())].to_vec();
        let mut planner = FftPlanner::<f32>::new();
        if frames > 0 {
            planner.plan_fft_forward(spec.len()).process(&mut spec);
        }
        Start { spec, frames, planner }
    }

    /// Bin nearest to `hz`.
    fn bin(&self, hz: f64, fs: f64) -> i64 {
        (hz * self.spec.len() as f64 / fs).round() as i64
    }

    /// The band around a bin, `frame` samples a frame.
    fn band(&mut self, bin: i64, frame: usize) -> Vec<Complex32> {
        let (n, m) = (self.spec.len() as i64, (self.frames * frame) as i64);
        let mut r: Vec<Complex32> = (0..m).map(|i| self.spec[(bin + if i < m / 2 { i } else { i - m }).rem_euclid(n) as usize]).collect();
        self.planner.plan_fft_inverse(m as usize).process(&mut r);
        r
    }
}

/// First pass: on every raster frequency, how alike neighbouring symbols are in the pattern of the NPSS's signs,
/// summed over the frames of the first quarter second. It needs no frequency, and gives it within a multiple of
/// 14 kHz.
fn candidates(start: &mut Start, fs: f64, raster: &[f64]) -> Vec<Candidate> {
    let threshold = 5.0 / (160.0 * start.frames as f32).sqrt();
    let mut out = Vec::new();
    for &hz in raster {
        let bin = start.bin(hz, fs);
        let r = start.band(bin, FRAME_1);
        let m = r.len();
        // folding can come first: everything after it is linear
        let mut like = vec![Complex32::default(); FRAME_1];
        let mut power = vec![0f32; FRAME_1];
        for i in 0..m {
            like[i % FRAME_1] += r[i].conj() * r[(i + LAG) % m];
            power[i % FRAME_1] += (r[i].norm_sqr() + r[(i + LAG) % m].norm_sqr()) * 0.5;
        }
        // a steady carrier is alike all the time
        let mean = like.iter().sum::<Complex32>() / FRAME_1 as f32;
        let window = |t: usize| {
            let (mut a, mut p) = (Complex32::default(), 0f32);
            for l in 0..10 {
                let s = NPSS_SIGN[l] * NPSS_SIGN[l + 1];
                let from = t + symbol_at(l + 3).0 / 8;
                for i in from..from + LAG {
                    a += (like[i % FRAME_1] - mean) * s;
                    p += power[i % FRAME_1];
                }
            }
            (a, p)
        };
        let all: Vec<(Complex32, f32)> = (0..FRAME_1).map(window).collect();
        let rho: Vec<f32> = all.iter().map(|(a, p)| a.norm() / p.max(1e-20)).collect();
        let mut taken: Vec<usize> = Vec::new();
        // two peaks: cells of one network share the carrier, not always the timing
        for _ in 0..2 {
            let far = |t: usize| taken.iter().all(|&u| (t + FRAME_1 - u + 240) % FRAME_1 > 480);
            let Some(t) = (0..FRAME_1).filter(|&t| far(t)).max_by(|&a, &b| rho[a].total_cmp(&rho[b])) else { break };
            if rho[t] < threshold {
                break;
            }
            taken.push(t);
            let cfo = all[t].0.arg() as f64 / (2.0 * std::f64::consts::PI * LAG_S);
            out.push(Candidate { bin, hz: bin as f64 * fs / start.spec.len() as f64, at: 2 * t, cfo, rho: rho[t] });
        }
    }
    out.sort_by(|a, b| b.rho.total_cmp(&a.rho));
    out
}

// --- NPSS ---

/// The NPSS as samples at `FS`, conjugated: for each symbol its first sample and the rest.
struct Npss {
    symbols: Vec<(usize, Vec<Complex32>)>,
}

impl Npss {
    fn new() -> Self {
        let symbols = (0..11)
            .map(|i| {
                let (at, cp) = symbol_at(i + 3);
                let samples = (at.div_ceil(4)..(at + cp + 128).div_ceil(4)).map(|n| {
                    let turn = 2.0 * std::f64::consts::PI * (n as f64 * 4.0 - (at + cp) as f64) / 128.0;
                    let wave = |k: usize| Complex32::from_polar(NPSS_SIGN[i], (turn * (k as f64 - 5.5)) as f32);
                    (0..11).map(|k| npss_value(k) * wave(k)).sum::<Complex32>().conj()
                });
                (at.div_ceil(4), samples.collect())
            })
            .collect();
        Npss { symbols }
    }

    /// The match of each symbol for a subframe that starts at `t`.
    fn per_symbol(&self, y: &[Complex32], t: usize) -> [Complex32; 11] {
        let mut z = [Complex32::default(); 11];
        for (z, (at, s)) in z.iter_mut().zip(&self.symbols) {
            *z = y[t + at..t + at + s.len()].iter().zip(s).map(|(a, b)| a * b).sum();
        }
        z
    }
}

/// Exact place, frequency (from that of `y`) and strength of the NPSS near a candidate, from the first quarter second.
struct Lock {
    at: usize,
    cfo: f64,
    power: f32,
    /// Its power over the median elsewhere in the frame.
    over: f32,
}

fn lock(y: &[Complex32], c: &Candidate, npss: &Npss, max_cfo: f64) -> Option<Lock> {
    const TRIALS: usize = 9;
    let trial_hz = |d: usize| (d as f64 - 4.0) * 150.0;
    let turns: Vec<[Complex32; 11]> = (0..TRIALS)
        .map(|d| std::array::from_fn(|l| Complex32::from_polar(1.0, -(2.0 * std::f64::consts::PI * trial_hz(d) * l as f64 * SYMBOL_S) as f32)))
        .collect();
    let sum_at = |x: &[Complex32], t: usize| -> [f32; TRIALS] {
        let mut acc = [0f32; TRIALS];
        let mut p = t;
        while p + FRAME / 10 <= x.len() {
            let z = npss.per_symbol(x, p);
            for (a, turn) in acc.iter_mut().zip(&turns) {
                *a += z.iter().zip(turn).map(|(z, t)| z * t).sum::<Complex32>().norm_sqr();
            }
            p += FRAME;
        }
        acc
    };
    let mut best: Option<(f32, usize, f64, usize, Vec<Complex32>)> = None;
    for m in -2..=2 {
        let f = c.cfo + m as f64 / LAG_S;
        if f.abs() > max_cfo {
            continue;
        }
        let mut x = y.to_vec();
        Mixer::new(f, FS).process(&mut x);
        // around the frame's edge the place may be just before the start
        let top = (0..=48)
            .map(|i| (c.at + FRAME + i - 24) % FRAME)
            .flat_map(|t| sum_at(&x, t).into_iter().enumerate().map(move |(d, v)| (v, t, d)))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        if best.as_ref().is_none_or(|b| top.0 > b.0) {
            best = Some((top.0, top.1, f, top.2, x));
        }
    }
    let (power, at, f, d, x) = best?;
    let mut rest: Vec<f32> = (0..40).map(|i| sum_at(&x, (at + 600 + i * 90 + i % 7) % FRAME)[d]).collect();
    rest.sort_by(f32::total_cmp);
    Some(Lock { at, cfo: f + trial_hz(d), power, over: power / rest[20].max(1e-20) })
}

/// Where subframe 5 of every frame starts, in samples of `y`: `at` + n · (FRAME + `drift`).
#[derive(Clone, Copy)]
struct Timing {
    at: f64,
    drift: f64,
}

impl Timing {
    /// Start of subframe `sf` of frame `f`.
    fn subframe(&self, f: usize, sf: usize) -> f64 {
        self.at + f as f64 * (FRAME as f64 + self.drift) + (sf as f64 - 5.0) * FRAME as f64 / 10.0
    }
}

/// Follows the NPSS through the whole capture (a receiver 10 ppm off slips seven samples in 1.5 s). Returns the
/// frequency error left, too.
fn track(y: &[Complex32], at: usize, npss: &Npss) -> (Timing, f64) {
    const BLOCK: usize = 10;
    let mut points: Vec<(f64, f64, f64)> = Vec::new();
    let mut slope = Complex32::default();
    let mut off = 0f64;
    let frames = y.len().saturating_sub(at + FRAME / 10) / FRAME;
    for f0 in (0..frames).step_by(BLOCK) {
        let block = f0..(f0 + BLOCK).min(frames);
        let mut power = [0f32; 7];
        for f in block.clone() {
            for (i, p) in power.iter_mut().enumerate() {
                let t = (at + f * FRAME) as isize + off.round() as isize + i as isize - 3;
                if t < 0 || t as usize + FRAME / 10 > y.len() {
                    continue;
                }
                let z = npss.per_symbol(y, t as usize);
                *p += z.iter().sum::<Complex32>().norm_sqr();
                if i == 3 {
                    slope += z.windows(2).map(|w| w[1] * w[0].conj()).sum::<Complex32>();
                }
            }
        }
        let i = (1..6).max_by(|&a, &b| power[a].total_cmp(&power[b])).unwrap();
        let (a, b, c) = (power[i - 1] as f64, power[i] as f64, power[i + 1] as f64);
        let curve = a - 2.0 * b + c;
        let part = if curve < 0.0 { ((a - c) / (2.0 * curve)).clamp(-0.5, 0.5) } else { 0.0 };
        let seen = off.round() + i as f64 - 3.0 + part;
        points.push(((block.start + block.end - 1) as f64 / 2.0, seen, b));
        off += 0.6 * (seen - off);
    }
    let w: f64 = points.iter().map(|p| p.2).sum::<f64>().max(1e-30);
    let (mx, my) = (points.iter().map(|p| p.0 * p.2).sum::<f64>() / w, points.iter().map(|p| p.1 * p.2).sum::<f64>() / w);
    let var: f64 = points.iter().map(|p| (p.0 - mx).powi(2) * p.2).sum();
    let cov: f64 = points.iter().map(|p| (p.0 - mx) * (p.1 - my) * p.2).sum();
    let drift = if var > 0.0 { (cov / var).clamp(-0.12, 0.12) } else { 0.0 };
    let cfo = slope.arg() as f64 / (2.0 * std::f64::consts::PI * SYMBOL_S);
    (Timing { at: at as f64 + my - drift * mx, drift }, cfo)
}

// --- OFDM and the channel ---

struct Demod {
    /// e^(−j2π(k−5.5)i/32)
    wave: Vec<[Complex32; N]>,
}

impl Demod {
    fn new() -> Self {
        let turn = |k: usize, i: usize| -(2.0 * std::f64::consts::PI * (k as f64 - 5.5) * i as f64 / N as f64) as f32;
        Demod { wave: (0..12).map(|k| std::array::from_fn(|i| Complex32::from_polar(1.0 / N as f32, turn(k, i)))).collect() }
    }

    /// The subframe that starts at `start`. Each symbol's window opens about a sample inside the prefix.
    fn subframe(&self, y: &[Complex32], start: f64) -> Option<Grid> {
        let mut g = [[Complex32::default(); 12]; 14];
        for (l, row) in g.iter_mut().enumerate() {
            let (at, cp) = symbol_at(l);
            let useful = start + (at + cp) as f64 / 4.0;
            let w = (useful - 1.0).round();
            if w < 0.0 || w as usize + N > y.len() {
                return None;
            }
            let x = &y[w as usize..w as usize + N];
            for (k, (v, wave)) in row.iter_mut().zip(&self.wave).enumerate() {
                let turn = -(2.0 * std::f64::consts::PI * (k as f64 - 5.5) * (w - useful) / N as f64) as f32;
                *v = x.iter().zip(wave).map(|(a, b)| a * b).sum::<Complex32>() * Complex32::from_polar(1.0, turn);
            }
        }
        Some(g)
    }
}

/// Channel of one antenna port on the twelve subcarriers, from its eight reference values: a level and a slope,
/// which is all a 180 kHz carrier has.
fn estimate(g: &Grid, pilots: &[(usize, usize, Complex32)]) -> [Complex32; 12] {
    let n = pilots.len() as f32;
    let mk = pilots.iter().map(|p| p.1 as f32).sum::<f32>() / n;
    let (mut level, mut slope, mut var) = (Complex32::default(), Complex32::default(), 0f32);
    for &(l, k, r) in pilots {
        let h = g[l][k] * r.conj();
        level += h / n;
        slope += h * (k as f32 - mk);
        var += (k as f32 - mk).powi(2);
    }
    std::array::from_fn(|k| level + slope / var * (k as f32 - mk))
}

/// The elements `res`, each turned back by `turns` first (NPBCH only), and the channel of each.
fn elements(g: &Grid, h: &[[Complex32; 12]; 2], res: &[(usize, usize)], turns: Option<&[Complex32]>) -> (Vec<Complex32>, Vec<[Complex32; 4]>) {
    let y: Vec<Complex32> = res.iter().enumerate().map(|(i, &(l, k))| g[l][k] * turns.map_or(Complex32::new(1.0, 0.0), |t| t[i].conj())).collect();
    let h: Vec<[Complex32; 4]> = res.iter().map(|&(_, k)| [h[0][k], h[1][k], Complex32::default(), Complex32::default()]).collect();
    (y, h)
}

/// Soft bits of the elements `res`, each turned back by `turns` first (NPBCH only).
fn soft_bits(g: &Grid, h: &[[Complex32; 12]; 2], res: &[(usize, usize)], ports: usize, turns: Option<&[Complex32]>) -> Vec<f32> {
    let (y, h) = elements(g, h, res, turns);
    qpsk_llr(&combine(&y, &h, ports))
}

/// Signal to noise ratio of the NPSS's elements: each subcarrier should keep its value through the eleven symbols.
fn snr(y: &[Complex32], t: Timing, frames: usize, demod: &Demod, pci: u16) -> f32 {
    let (mut signal, mut noise) = (0f32, 0f32);
    for g in (0..frames).filter_map(|f| demod.subframe(y, t.subframe(f, 5))) {
        for k in 0..11 {
            let v: Vec<Complex32> = (3..14).filter(|&l| !is_crs(pci, 4, l, k)).map(|l| g[l][k] * NPSS_SIGN[l - 3]).collect();
            let n = v.len() as f32;
            let h = v.iter().sum::<Complex32>() / n;
            let left = v.iter().map(|x| (x - h).norm_sqr()).sum::<f32>() / (n - 1.0);
            noise += left;
            signal += h.norm_sqr() - left / n;
        }
    }
    10.0 * (signal.max(1e-6 * noise) / noise.max(1e-20)).log10()
}

// --- NSSS ---

#[derive(Clone, Copy)]
struct Identity {
    pci: u16,
    /// Frame number of the first frame, modulo 8.
    phase: usize,
    /// Share of the NSSS's power that is in this identity's sequence.
    matched: f32,
    frames: usize,
}

/// Two identities look alike by up to 0.052 of the power (over all pairs and shifts).
const NSSS_CROSS: f32 = 0.08;

/// Cell identities, strongest first, and their frame numbers modulo 8. All 504 are scored in the eight phases, apart
/// over the two halves of the capture. Seven of the phases are wrong: only noise, or a signal that repeats itself
/// every frame, as an LTE carrier with no traffic does. So the right one has to stand out from them, in both halves.
/// Sectors of one site share the carrier and the timing, hence more than one identity.
fn identify(y: &[Complex32], t: Timing, frames: usize, demod: &Demod, bases: &[Vec<Complex32>]) -> Vec<Identity> {
    let mut score = vec![[[0f32; 2]; 8]; 504];
    for f in 0..frames {
        let Some(g) = demod.subframe(y, t.subframe(f, 9)) else { continue };
        let z = g[3..].as_flattened();
        let energy = 132.0 * z.iter().map(|v| v.norm_sqr()).sum::<f32>().max(1e-20);
        let half = (2 * f >= frames) as usize;
        for (score, base) in score.iter_mut().zip(bases) {
            let mut part = [Complex32::default(); 4];
            for (z, b) in z.as_chunks::<4>().0.iter().zip(base.as_chunks::<4>().0) {
                for i in 0..4 {
                    part[i] += z[i] * b[i].conj();
                }
            }
            for shift in 0..4 {
                let c: Complex32 = part.iter().enumerate().map(|(i, p)| p * quarter_turns(shift * i).conj()).sum();
                // the first frame's number (mod 8) that puts this shift here
                score[(2 * shift + 8 - f % 8) % 8][half] += c.norm_sqr() / energy;
            }
        }
    }
    // every other frame has an NSSS
    let n = frames / 2;
    if n < 4 {
        return Vec::new();
    }
    let mut out: Vec<Identity> = Vec::new();
    for (pci, phases) in score.iter().enumerate() {
        let sum = |p: usize| phases[p][0] + phases[p][1];
        let phase = (0..8).max_by(|&a, &b| sum(a).total_cmp(&sum(b))).unwrap();
        let stands_out = (0..2).all(|h| (0..8).all(|p| p == phase || phases[phase][h] > 1.8 * phases[p][h]));
        let matched = sum(phase) / n as f32;
        if stands_out && matched > 0.03 {
            out.push(Identity { pci: pci as u16, phase, matched, frames: n });
        }
    }
    out.sort_by(|a, b| b.matched.total_cmp(&a.matched));
    let top = out.first().map_or(0.0, |x| x.matched);
    out.retain(|x| x.matched > NSSS_CROSS * top || x.matched == top);
    out.truncate(3);
    out
}

// --- MIB ---

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Inband { four_crs: bool },
    Guard,
    Standalone,
}

#[derive(Clone, Debug, PartialEq)]
struct Mib {
    /// The four high bits of the frame number.
    sfn_high: u32,
    schedule: usize,
    mode: Mode,
}

fn parse_mib(bits: &[u8]) -> Option<Mib> {
    let mut r = Bits { b: bits, i: 0 };
    let sfn_high = r.take(4)?;
    r.take(2)?; // hyper frame number, low bits
    let schedule = r.take(4)? as usize;
    r.take(5 + 1)?; // value tag, access barring
    let kind = r.take(2)?;
    let info = r.take(5)?;
    let mode = match kind {
        0 => Mode::Inband { four_crs: false },
        1 => Mode::Inband { four_crs: info >> 4 == 1 },
        2 => Mode::Guard,
        _ => Mode::Standalone,
    };
    // 12 to 15 are reserved
    (schedule < SIB1_BITS.len()).then_some(Mib { sfn_high, schedule, mode })
}

/// Decodes a block of `k` bits from the soft bits sent; also how far they agree with the word found, in deviations of
/// noise. The best of 2^50 words agrees with nothing but noise at about 8.
fn decode_block(llr: &[f32], positions: &[(usize, usize)], k: usize) -> (Vec<u8>, f32) {
    let mut streams = [vec![0f32; k], vec![0f32; k], vec![0f32; k]];
    gather(llr, positions, &mut streams);
    let bits = conv_decode(&streams);
    let d = conv_encode(&bits);
    let agree: f32 = llr.iter().zip(positions).map(|(v, &(s, i))| if d[s][i] == 0 { *v } else { -v }).sum();
    let energy: f32 = llr.iter().map(|v| v * v).sum();
    (bits, agree / energy.max(1e-30).sqrt())
}

const MIN_AGREE: f32 = 10.5;

struct MibRead {
    mib: Mib,
    ports: usize,
    /// Number of the capture's first frame.
    sfn: usize,
    alone: usize,
    blocks: usize,
}

/// `soft` has the 200 soft bits of every frame for one and two ports.
fn read_mib(soft: &[[Vec<f32>; 2]], id: &Identity) -> Option<MibRead> {
    let blocks = (soft.len() + id.phase).div_ceil(8);
    let scramble = gold(id.pci as u32, 1600);
    let positions = conv_positions(50, 1600);
    let mut found: Vec<(usize, usize, usize, Mib, f32)> = Vec::new();
    let mut sums = [vec![vec![0f32; 200]; blocks], vec![vec![0f32; 200]; blocks]];
    for (f, frame) in soft.iter().enumerate() {
        for (sum, v) in sums.iter_mut().zip(frame) {
            sum[(f + id.phase) / 8].iter_mut().zip(v).for_each(|(a, b)| *a += b);
        }
    }
    let try_blocks = |ports: usize, first: usize, from: usize, to: usize| -> Option<(Mib, f32)> {
        // block g of the capture is block (g + first) mod 8 of its 640 ms
        let mut llr = vec![0f32; 1600];
        for g in from..to {
            let b = (g + first) % 8 * 200;
            llr[b..b + 200].copy_from_slice(&sums[ports - 1][g]);
        }
        descramble(&mut llr, &scramble);
        let (bits, agree) = decode_block(&llr, &positions, 50);
        let mask = [0, 0xFFFF][ports - 1];
        if agree < MIN_AGREE || crc16(&bits[..34]) ^ value_of(&bits[34..]) != mask {
            return None;
        }
        Some((parse_mib(&bits[..34])?, agree))
    };
    for ports in [1, 2] {
        for first in 0..8 {
            for tti in 0..(blocks + first).div_ceil(8) {
                let (from, to) = ((8 * tti).saturating_sub(first), (8 * tti + 8 - first).min(blocks));
                if let Some((mib, agree)) = try_blocks(ports, first, from, to) {
                    let sfn = (mib.sfn_high as usize * 64 + 1024 * 8 + id.phase + 8 * first - 64 * tti) % 1024;
                    found.push((ports, first, sfn, mib, agree));
                }
            }
        }
    }
    // the reading most of the capture agrees on
    let weight = |x: &(usize, usize, usize, Mib, f32)| found.iter().filter(|o| (o.0, o.2) == (x.0, x.2)).map(|o| o.4).sum::<f32>();
    let (ports, first, sfn, mib, _) = found.iter().max_by(|a, b| weight(a).total_cmp(&weight(b)))?.clone();
    let alone = (0..blocks).filter(|&g| try_blocks(ports, first, g, g + 1).is_some()).count();
    Some(MibRead { mib, ports, sfn, alone, blocks })
}

// --- SIB1 ---

/// Repetitions and block size of SIB1-NB by schedulingInfoSIB1 (36.213 tables 16.4.1.3-3 and 16.4.1.5.2-1).
const SIB1_REPS: [usize; 12] = [4, 8, 16, 4, 8, 16, 4, 8, 16, 4, 8, 16];
const SIB1_BITS: [usize; 12] = [208, 208, 208, 328, 328, 328, 440, 440, 440, 680, 680, 680];

/// Is there SIB1-NB in subframe 4 of frame `nf`? The part (0…7) of the block and the frame its repetition began in
/// (table 16.4.1.3-4).
fn sib1_part(pci: u16, reps: usize, nf: usize) -> Option<(usize, usize)> {
    let pci = pci as usize;
    let start = match reps {
        4 => pci % 4 * 16,
        8 => pci % 2 * 16,
        _ => pci % 2,
    };
    let into = (nf + 256 - start) % 256 % (256 / reps);
    (into < 16 && into.is_multiple_of(2)).then_some((into / 2, (nf + 1024 - into) % 1024))
}

fn sib1_scramble(pci: u16, first_frame: usize, len: usize) -> Vec<u8> {
    gold(SI_RNTI * (1 << 15) + (pci as u32 + 1) * (first_frame as u32 % 61 + 1), len)
}

#[derive(Clone, Debug, PartialEq)]
struct Sib1 {
    plmns: Vec<Plmn>,
    tac: u16,
    cell_id: u32,
    barred: bool,
}

/// SIB1-NB from a BCCH-DL-SCH-Message-NB (unaligned PER), as far as the cell access part goes.
fn parse_sib1(bits: &[u8]) -> Option<Sib1> {
    let mut r = Bits { b: bits, i: 0 };
    if r.take(2)? != 0b01 {
        return None; // not c1, or a SystemInformation message
    }
    r.take(10)?; // which of the ten optional fields are there: all of them come later
    r.take(8)?; // hyper frame number, high bits
    let n = r.take(3)? as usize + 1;
    if n > 6 {
        return None;
    }
    let digits = |r: &mut Bits, n: usize| -> Option<String> {
        (0..n).map(|_| r.take(4).filter(|&d| d < 10).map(|d| char::from(b'0' + d as u8))).collect()
    };
    let mut plmns: Vec<Plmn> = Vec::new();
    for _ in 0..n {
        r.take(1)?; // attachWithoutPDN-Connectivity: its presence is all it says
        let mcc = if r.take(1)? == 1 { digits(&mut r, 3)? } else { plmns.last()?.mcc.clone() };
        let len = 2 + r.take(1)? as usize;
        let mnc = digits(&mut r, len)?;
        r.take(1)?; // cellReservedForOperatorUse
        plmns.push(Plmn { mcc, mnc });
    }
    Some(Sib1 { plmns, tac: r.take(16)? as u16, cell_id: r.take(28)?, barred: r.take(1)? == 0 })
}

/// SIB1 of the capture: every subframe that carries it adds to one block. Also its whole repetitions and how many
/// of them decode on their own.
fn read_sib1(y: &[Complex32], t: Timing, frames: usize, demod: &Demod, pci: u16, m: &MibRead) -> (Option<Sib1>, usize, usize) {
    let (reps, k) = (SIB1_REPS[m.mib.schedule], SIB1_BITS[m.mib.schedule] + 24);
    let res = sib1_res(pci, m.ports, &m.mib.mode);
    let per = 2 * res.len();
    let pilots = [nrs(pci, 0, 4), nrs(pci, 1, 4)];
    let mut total = vec![0f32; 8 * per];
    // repetitions by the frame they began in, with a bit for each part
    let mut single: Vec<(usize, u8, Vec<f32>)> = Vec::new();
    for f in 0..frames {
        let Some((part, first)) = sib1_part(pci, reps, (m.sfn + f) % 1024) else { continue };
        let Some(g) = demod.subframe(y, t.subframe(f, 4)) else { continue };
        let h = [estimate(&g, &pilots[0]), if m.ports == 2 { estimate(&g, &pilots[1]) } else { Default::default() }];
        let mut llr = soft_bits(&g, &h, &res, m.ports, None);
        descramble(&mut llr, &sib1_scramble(pci, first, 8 * per)[part * per..(part + 1) * per]);
        if single.last().is_none_or(|s| s.0 != first) {
            single.push((first, 0, vec![0f32; 8 * per]));
        }
        let rep = single.last_mut().unwrap();
        rep.1 |= 1 << part;
        rep.2[part * per..(part + 1) * per].copy_from_slice(&llr);
        total[part * per..(part + 1) * per].iter_mut().zip(&llr).for_each(|(a, b)| *a += b);
    }
    let positions = conv_positions(k, 8 * per);
    let read = |llr: &[f32]| -> Option<Vec<u8>> {
        let (mut bits, agree) = decode_block(llr, &positions, k);
        if agree < MIN_AGREE || crc24a(&bits) != 0 {
            return None;
        }
        bits.truncate(k - 24);
        Some(bits)
    };
    if single.is_empty() {
        return (None, 0, 0);
    }
    let whole: Vec<&Vec<f32>> = single.iter().filter(|s| s.1 == 0xFF).map(|s| &s.2).collect();
    let alone: Vec<Vec<u8>> = whole.iter().filter_map(|s| read(s)).collect();
    // the sum fails if the content changed on the way; a repetition may still hold
    let bits = read(&total).or_else(|| alone.first().cloned());
    (bits.and_then(|b| parse_sib1(&b)), whole.len(), alone.len())
}

// --- All together ---

/// Whole frames from the first one with its subframe 0 in `y`; moves `t` there.
fn whole_frames(y: &[Complex32], t: &mut Timing) -> usize {
    if t.subframe(0, 0) < 1.0 {
        t.at += FRAME as f64 + t.drift;
    }
    (0..).take_while(|&f| t.subframe(f, 10) < y.len() as f64).count()
}

/// Reads the cells on a locked carrier; `y` is the whole capture at the carrier's frequency. Returns the frequency
/// error left, too.
fn read_carrier(y: &mut [Complex32], at: usize, npss: &Npss, demod: &Demod, bases: &[Vec<Complex32>]) -> (Vec<Reading>, f64) {
    let (mut t, cfo) = track(y, at, npss);
    Mixer::new(cfo, FS).process(y);
    let frames = whole_frames(y, &mut t);
    let ids = identify(y, t, frames, demod, bases);
    let Some(first) = ids.first() else { return (Vec::new(), cfo) };
    // the NPSS is the same in all cells, so its strength is theirs together
    let all = ids.iter().map(|x| x.matched).sum::<f32>();
    let snr = snr(y, t, frames, demod, first.pci);
    let mut out = Vec::new();
    for id in &ids {
        let mut r = read_cell(y, t, frames, demod, id);
        r.cell.snr_db = snr + 10.0 * (id.matched / all).log10();
        // a weaker one may be a likeness of the first: it has to prove itself
        if out.is_empty() || r.cell.mib {
            out.push(r);
        }
    }
    (out, cfo)
}

fn read_cell(y: &[Complex32], t: Timing, frames: usize, demod: &Demod, id: &Identity) -> Reading {
    let pci = id.pci;
    let mut out = Reading {
        cell: Cell {
            pci,
            freq_hz: 0.0,
            snr_db: 0.0,
            mode: None,
            mib: false,
            plmns: Vec::new(),
            tac: None,
            cell_id: None,
            enb_id: None,
            barred: None,
            others: Vec::new(),
            constellation: None,
        },
        npss_over: 0.0,
        nsss_match: id.matched,
        nsss_frames: id.frames,
        ports: 0,
        mib_blocks: 0,
        mib_alone: 0,
        sib1_reps: 0,
        sib1_alone: 0,
        sib1: false,
    };
    let res = npbch_res(pci);
    let pilots = [nrs(pci, 0, 0), nrs(pci, 1, 0)];
    let turns: Vec<Vec<Complex32>> = (0..8).map(|nf| npbch_turns(pci, nf)).collect();
    // the soft bits of every frame for one and two ports, and where its symbols lay
    let (soft, points): (Vec<[Vec<f32>; 2]>, Vec<[Vec<Complex32>; 2]>) = (0..frames)
        .map_while(|f| demod.subframe(y, t.subframe(f, 0)).map(|g| (f, g)))
        .map(|(f, g)| {
            let h = [estimate(&g, &pilots[0]), estimate(&g, &pilots[1])];
            let (y, hs) = elements(&g, &h, &res, Some(&turns[(f + id.phase) % 8][..]));
            ([qpsk_llr(&combine(&y, &hs, 1)), qpsk_llr(&combine(&y, &hs, 2))], [equalised(&y, &hs, 1), equalised(&y, &hs, 2)])
        })
        .unzip();
    let Some(m) = read_mib(&soft, id) else { return out };
    let all: Vec<Complex32> = points.iter().flat_map(|p| p[m.ports - 1].iter().copied()).collect();
    out.cell.constellation = crate::constellation::measure("qpsk", 2, &all, &crate::constellation::square(4));
    out.cell.mib = true;
    out.cell.mode = Some(match m.mib.mode {
        Mode::Inband { .. } => "inband",
        Mode::Guard => "guard",
        Mode::Standalone => "standalone",
    });
    (out.ports, out.mib_blocks, out.mib_alone) = (m.ports as u8, m.blocks, m.alone);
    let (sib1, reps, alone) = read_sib1(y, t, frames, demod, pci, &m);
    (out.sib1_reps, out.sib1_alone, out.sib1) = (reps, alone, sib1.is_some());
    if let Some(s) = sib1 {
        out.cell.plmns = s.plmns;
        out.cell.tac = Some(s.tac);
        out.cell.cell_id = Some(s.cell_id);
        out.cell.enb_id = Some(s.cell_id >> 8);
        out.cell.barred = Some(s.barred);
    }
    out
}

/// Is a match `ratio` times as strong as a cell's, `away` Hz from it, only the cell seen askew? Shifted by a symbol
/// or by part of its width, its own sequence still matches, and beyond that some of it leaks.
fn is_shadow(away: f64, ratio: f32) -> bool {
    match away.abs() {
        d if d < 20e3 => ratio < 0.05,
        d if d < 170e3 => ratio < 1.0,
        d if d < 300e3 => ratio < 0.01,
        _ => false,
    }
}

/// Cells on carriers between two offsets from the centre of the capture, with how they were read; strongest first.
pub fn read(iq: &[Complex32], fs: f64, center_hz: f64, lo_off: f64, hi_off: f64) -> Vec<Reading> {
    if fs < FS || (iq.len() as f64) < 0.1 * fs {
        return Vec::new();
    }
    // the standard's own offsets from the raster, and a receiver 10 ppm off
    let max_cfo = 7.5e3 + 10e-6 * center_hz.abs() + 500.0;
    let first = ((center_hz + lo_off - max_cfo) / 100e3).ceil() as i64;
    let last = ((center_hz + hi_off + max_cfo) / 100e3).floor() as i64;
    let raster: Vec<f64> = (first..=last).map(|i| i as f64 * 100e3 - center_hz).filter(|hz| hz.abs() + 100e3 < fs / 2.0).collect();
    if raster.is_empty() {
        return Vec::new();
    }
    let mut start = Start::new(iq, fs);
    let found = candidates(&mut start, fs, &raster);
    if found.is_empty() {
        return Vec::new();
    }
    let (npss, demod) = (Npss::new(), Demod::new());
    let bases: Vec<Vec<Complex32>> = (0..504).map(nsss_base).collect();
    // cells with the place and the power of their carrier's NPSS
    let mut out: Vec<(Reading, f64, f32)> = Vec::new();
    for c in found.iter().take(16) {
        let mut short = start.band(c.bin, FRAME);
        let Some(l) = lock(&short, c, &npss, max_cfo) else { continue };
        if l.over < 6.0 || out.iter().any(|(_, hz, power)| is_shadow(hz - c.hz - l.cfo, l.power / power)) {
            continue;
        }
        // most of what gets here is LTE: the identity in the first quarter second saves the work on the rest
        Mixer::new(l.cfo, FS).process(&mut short);
        let mut t = Timing { at: l.at as f64, drift: 0.0 };
        let frames = whole_frames(&short, &mut t);
        if identify(&short, t, frames, &demod, &bases).is_empty() {
            continue;
        }
        let mut y = channel(iq, fs, c.hz);
        Mixer::new(l.cfo, FS).process(&mut y);
        let (cells, more) = read_carrier(&mut y, l.at, &npss, &demod, &bases);
        let hz = c.hz + l.cfo + more;
        if hz < lo_off - max_cfo || hz > hi_off + max_cfo {
            continue;
        }
        for mut r in cells {
            r.cell.freq_hz = center_hz + hz;
            r.npss_over = l.over;
            if !out.iter().any(|(o, at, _)| o.cell.pci == r.cell.pci && (at - hz).abs() < 20e3) {
                out.push((r, hz, l.power));
            }
        }
    }
    // a shadow may have come before its cell
    let all: Vec<(f64, f32)> = out.iter().map(|x| (x.1, x.2)).collect();
    out.retain(|x| !all.iter().any(|&(hz, power)| is_shadow(x.1 - hz, x.2 / power)));
    out.sort_by(|a, b| b.0.cell.snr_db.total_cmp(&a.0.cell.snr_db));
    out.into_iter().map(|(r, _, _)| r).collect()
}

/// Cells on carriers between two offsets from the centre of the capture, strongest first.
pub fn cells(iq: &[Complex32], fs: f64, center_hz: f64, lo_off: f64, hi_off: f64) -> Vec<Cell> {
    read(iq, fs, center_hz, lo_off, hi_off).into_iter().map(|r| r.cell).collect()
}

/// The carrier between two offsets: its strongest cell, one that said whose it is before the others.
pub fn carrier(iq: &[Complex32], fs: f64, center_hz: f64, lo_off: f64, hi_off: f64) -> Option<Cell> {
    let all = cells(iq, fs, center_hz, lo_off, hi_off);
    let mut best = all.iter().find(|c| c.cell_id.is_some()).or(all.first())?.clone();
    best.others = all.iter().filter(|c| c.pci != best.pci && (c.freq_hz - best.freq_hz).abs() < 20e3).map(|c| c.pci).collect();
    Some(best)
}

/// A made-up cell, for the tests and the demo.
pub mod synth {
    use super::*;
    use crate::lte_cell::synth::{Rng, precode, qpsk};
    use crate::turbo::bits_of;

    /// What the MIB says about where the carrier is.
    #[derive(Clone, Copy, PartialEq)]
    pub enum Place {
        /// In an LTE carrier with the same identity, or another one and four reference ports.
        InbandSame,
        InbandOther,
        Guard,
        Standalone,
    }

    #[derive(Clone)]
    pub struct Tx {
        pub pci: u16,
        pub ports: usize,
        pub place: Place,
        /// schedulingInfoSIB1: repetitions and size.
        pub schedule: usize,
        pub plmns: Vec<(&'static str, &'static str)>,
        pub tac: u16,
        pub cell_id: u32,
        pub barred: bool,
        /// Share of the subframes with traffic in them.
        pub load: f64,
        /// Of the transmitter against the receiver, for the carrier and the symbols alike.
        pub ppm: f64,
        /// Second port through another channel, and an echo of both 1 µs later.
        pub echo: f32,
    }

    impl Default for Tx {
        fn default() -> Self {
            Tx {
                pci: 217,
                ports: 2,
                place: Place::Guard,
                schedule: 4,
                plmns: vec![("001", "01"), ("001", "02")],
                tac: 0x1A2B,
                cell_id: 0x00A_BC21,
                barred: false,
                load: 0.6,
                ppm: 0.0,
                echo: 0.0,
            }
        }
    }

    /// SIB1-NB as unaligned PER, up to and with the scheduling list, in `len` bits.
    pub(super) fn sib1_bits(c: &Tx, hyper: usize, len: usize) -> Vec<u8> {
        let inband = matches!(c.place, Place::InbandSame | Place::InbandOther);
        let mut b = vec![0, 1];
        // p-Max is there; in an LTE carrier the control region too, and with the same identity the power offset
        b.extend([1, 0, 0, 0, inband as u8, (c.place == Place::InbandSame) as u8, 0, 0, 0, 0]);
        b.extend(bits_of((hyper >> 2) as u32 & 0xFF, 8));
        b.extend(bits_of(c.plmns.len() as u32 - 1, 3));
        for (i, (mcc, mnc)) in c.plmns.iter().enumerate() {
            b.push((i == 0) as u8); // attachWithoutPDN-Connectivity
            let known = i > 0 && c.plmns[i - 1].0 == *mcc;
            b.push(!known as u8);
            if !known {
                mcc.bytes().for_each(|d| b.extend(bits_of((d - b'0') as u32, 4)));
            }
            b.push((mnc.len() == 3) as u8);
            mnc.bytes().for_each(|d| b.extend(bits_of((d - b'0') as u32, 4)));
            b.push(1);
        }
        b.extend(bits_of(c.tac as u32, 16));
        b.extend(bits_of(c.cell_id, 28));
        b.extend([!c.barred as u8, 0]);
        b.extend(bits_of(70 - 65, 6)); // q-RxLevMin −130 dBm
        b.extend(bits_of(34 - 20, 5)); // q-QualMin −20 dB
        b.extend(bits_of(23 + 30, 6));
        b.extend(bits_of(20 - 1, 8)); // band
        b.resize(len, 0);
        b
    }

    fn mib_bits(c: &Tx, frame: usize) -> Vec<u8> {
        let mut a = bits_of((frame % 1024 / 64) as u32, 4);
        a.extend(bits_of((frame / 1024 % 4) as u32, 2));
        a.extend(bits_of(c.schedule as u32, 4));
        a.extend(bits_of(9, 5));
        a.push(0);
        let (kind, info) = match c.place {
            Place::InbandSame => (0, 3),
            Place::InbandOther => (1, 0b10100),
            Place::Guard => (2, 0b10000),
            Place::Standalone => (3, 0),
        };
        a.extend(bits_of(kind, 2));
        a.extend(bits_of(info, 5));
        a.resize(34, 0);
        a
    }

    fn coded(bits: &[u8], crc: Vec<u8>, sent: usize) -> Vec<u8> {
        let mut a = bits.to_vec();
        a.extend(crc);
        let d = conv_encode(&a);
        conv_positions(a.len(), sent).iter().map(|&(s, i)| d[s][i]).collect()
    }

    impl Tx {
        fn put(&self, g: &mut [Grid], res: &[(usize, usize)], bits: &[u8], turns: Option<&[Complex32]>) {
            for (g, y) in g.iter_mut().zip(precode(&qpsk(bits), self.ports)) {
                for (i, (&(l, k), v)) in res.iter().zip(y).enumerate() {
                    g[l][k] = v * turns.map_or(Complex32::new(1.0, 0.0), |t| t[i]);
                }
            }
        }

        /// What each port sends in subframe `sf` of `frame`.
        fn subframe(&self, frame: usize, sf: usize, rng: &mut Rng) -> Vec<Grid> {
            let mut g = vec![[[Complex32::default(); 12]; 14]; self.ports];
            let nf = frame % 1024;
            let mode = match self.place {
                Place::InbandSame => Mode::Inband { four_crs: false },
                Place::InbandOther => Mode::Inband { four_crs: true },
                Place::Guard => Mode::Guard,
                Place::Standalone => Mode::Standalone,
            };
            let mut reference = true;
            let part = sib1_part(self.pci, SIB1_REPS[self.schedule], nf);
            if sf == 5 {
                reference = false;
                for l in 3..14 {
                    for k in 0..11 {
                        g[0][l][k] = npss_value(k) * NPSS_SIGN[l - 3];
                    }
                }
            } else if sf == 9 && nf % 2 == 0 {
                reference = false;
                for (n, b) in nsss_base(self.pci as usize).into_iter().enumerate() {
                    g[0][3 + n / 12][n % 12] = b * quarter_turns(nf / 2 % 4 * n);
                }
            } else if sf == 0 {
                let a = mib_bits(self, frame);
                let crc = bits_of(crc16(&a) ^ [0, 0xFFFF][self.ports - 1], 16);
                let sent: Vec<u8> = coded(&a, crc, 1600).iter().zip(gold(self.pci as u32, 1600)).map(|(a, b)| a ^ b).collect();
                let block = nf % 64 / 8 * 200;
                self.put(&mut g, &npbch_res(self.pci), &sent[block..block + 200], Some(&npbch_turns(self.pci, nf)));
            } else if let (4, Some((part, first))) = (sf, part) {
                let res = sib1_res(self.pci, self.ports, &mode);
                let per = 2 * res.len();
                let a = sib1_bits(self, frame / 1024, SIB1_BITS[self.schedule]);
                let sent = coded(&a, bits_of(crc24a(&a), 24), 8 * per);
                let bits: Vec<u8> = sent.iter().zip(sib1_scramble(self.pci, first, 8 * per)).map(|(a, b)| a ^ b).collect();
                self.put(&mut g, &res, &bits[part * per..(part + 1) * per], None);
            } else if rng.next() < self.load {
                let res = sib1_res(self.pci, self.ports, &mode);
                let bits: Vec<u8> = (0..2 * res.len()).map(|_| rng.bit()).collect();
                self.put(&mut g, &res, &bits, None);
            }
            if reference {
                for p in 0..self.ports {
                    for (l, k, r) in nrs(self.pci, p, sf) {
                        g[p][l][k] = r;
                    }
                }
            }
            // the LTE carrier around: its control region and its reference signals go over everything
            if let Mode::Inband { four_crs } = mode {
                let ports = if four_crs { 4 } else { self.ports };
                for l in 0..14 {
                    for k in 0..12 {
                        if l < 3 || is_crs(self.pci, ports, l, k) {
                            g.iter_mut().for_each(|g| g[l][k] = Complex32::default());
                            g[0][l][k] = qpsk(&[rng.bit(), rng.bit()])[0];
                        }
                    }
                }
            }
            g
        }

        /// The carrier with the 180 kHz at a mean power of about 1, `t0` seconds into the cell's frame count.
        pub fn downlink(&self, fs: f64, offset_hz: f64, t0: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
            let count = (seconds * fs).round() as usize;
            let mut out = vec![Complex32::default(); count];
            // sample n is at t0 + n/fs of the receiver's clock
            let rate = fs / (1.0 + self.ppm * 1e-6);
            let ports = [Complex32::from_polar(1.0, 0.7), Complex32::from_polar(0.8, -2.0)];
            let first = (t0 * 1e3).floor() as usize;
            let last = ((t0 + count as f64 / rate) * 1e3).ceil() as usize;
            for ms in first..last {
                let mut rng = Rng(seed.wrapping_add(ms as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
                let grids = self.subframe(ms / 10, ms % 10, &mut rng);
                for l in 0..14 {
                    let mut a = [Complex32::default(); 12];
                    for (k, a) in a.iter_mut().enumerate() {
                        // the echo as a ripple across the carrier: the second port's another way round
                        let ripple = |p: usize| {
                            let turn = (k as f32 - 5.5) * 0.094;
                            Complex32::new(1.0, 0.0) + Complex32::from_polar(self.echo, if p == 0 { -turn } else { turn + 1.0 })
                        };
                        *a = grids.iter().enumerate().map(|(p, g)| g[l][k] * ports[p] * ripple(p)).sum::<Complex32>() / 12f32.sqrt();
                    }
                    let (at, cp) = symbol_at(l);
                    let from = ms as f64 * 1e-3 + at as f64 / 1.92e6 - t0;
                    let useful = from + cp as f64 / 1.92e6;
                    let (n0, n1) = ((from * rate).ceil().max(0.0), ((from + (cp + 128) as f64 / 1.92e6) * rate).ceil().max(0.0));
                    let turn = |hz: f64, n: f64| Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * (hz * (n / rate - useful)).fract()) as f32);
                    // the sum over the subcarriers as a polynomial in e^(j2π·15 kHz·t)
                    let (mut w, mut low) = (turn(15e3, n0), turn(-82.5e3, n0));
                    let step = |hz: f64| Complex32::from_polar(1.0, (2.0 * std::f64::consts::PI * hz / rate) as f32);
                    let (dw, dlow) = (step(15e3), step(-82.5e3));
                    for v in &mut out[(n0 as usize).min(count)..(n1 as usize).min(count)] {
                        *v = a.iter().rev().fold(Complex32::default(), |sum, a| sum * w + a) * low;
                        w *= dw;
                        low *= dlow;
                    }
                }
            }
            Mixer::new(-offset_hz, fs).process(&mut out);
            out
        }
    }

    /// Adds noise with a deviation of `rms` a sample.
    pub fn add_noise(x: &mut [Complex32], rms: f32, seed: u64) {
        let mut rng = Rng(seed);
        for v in x.iter_mut() {
            *v += Complex32::new(rng.gauss(), rng.gauss()) * rms * std::f32::consts::FRAC_1_SQRT_2;
        }
    }

    /// cs8-scaled IQ of a made-up cell, `t0` seconds into its frame count: the carrier has an rms of 0.2, `noise` is
    /// that of the noise in the whole of `fs`.
    pub fn downlink(fs: f64, offset_hz: f64, t0: f64, seconds: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut x = Tx::default().downlink(fs, offset_hz, t0, seconds, seed);
        x.iter_mut().for_each(|v| *v *= 0.2);
        if noise > 0.0 {
            add_noise(&mut x, noise, seed ^ 0x5DEE_CE66);
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::synth::{Place, Tx, add_noise};
    use super::*;

    /// Noise for a signal to noise ratio in the carrier's 180 kHz, the carrier's power being 1.
    fn noise_for(snr_db: f64, fs: f64) -> f32 {
        (10f64.powf(-snr_db / 10.0) * fs / 180e3).sqrt() as f32
    }

    fn check(r: &Reading, tx: &Tx) {
        let c = &r.cell;
        assert_eq!(c.pci, tx.pci);
        let mode = match tx.place {
            Place::InbandSame | Place::InbandOther => "inband",
            Place::Guard => "guard",
            Place::Standalone => "standalone",
        };
        assert_eq!((c.mib, c.mode, r.ports as usize), (true, Some(mode), tx.ports), "{r:?}");
        assert!(r.sib1, "{r:?}");
        assert_eq!(c.plmns, tx.plmns.iter().map(|(a, b)| Plmn { mcc: a.to_string(), mnc: b.to_string() }).collect::<Vec<_>>());
        assert_eq!((c.tac, c.cell_id, c.enb_id, c.barred), (Some(tx.tac), Some(tx.cell_id), Some(tx.cell_id >> 8), Some(tx.barred)));
    }

    #[test]
    fn nsss_sequences_are_those_of_the_standard() {
        // table 10.2.7.2.1-1 of 36.211, −1 as a set bit
        for (q, row) in [(0, 0), (1, 0x69969669699696696996966969969669), (2, 0x69969669966969966996966996696996), (3, 0x69969669966969969669699669969669)] {
            let ours = (0..128usize).fold(0u128, |a, m| a << 1 | ((m & NSSS_WALSH[q]).count_ones() % 2) as u128);
            assert_eq!(ours, row, "q {q}");
        }
        // orthogonal to its own shifts, and unlike the others
        let base: Vec<Vec<Complex32>> = [0, 1, 126, 217, 503].into_iter().map(nsss_base).collect();
        let like = |a: usize, b: usize, s: usize| {
            let c: Complex32 = (0..132).map(|n| base[a][n] * (base[b][n] * quarter_turns(s * n)).conj()).sum();
            c.norm_sqr() / 132f32.powi(2)
        };
        for a in 0..5 {
            for b in 0..5 {
                for s in 0..4 {
                    let v = like(a, b, s);
                    assert!(if a == b && s == 0 { (v - 1.0).abs() < 1e-3 } else if a == b { v < 1e-4 } else { v < 0.053 }, "{a} {b} {s}: {v}");
                }
            }
        }
    }

    #[test]
    fn npss_has_a_flat_autocorrelation() {
        // a Zadoff–Chu sequence of prime length: every cyclic shift is orthogonal
        for shift in 0..11 {
            let c: Complex32 = (0..11).map(|k| npss_value(k) * npss_value((k + shift) % 11).conj()).sum();
            assert!((c.norm() - if shift == 0 { 11.0 } else { 0.0 }).abs() < 1e-3);
        }
    }

    #[test]
    fn elements_and_schedule_add_up() {
        for pci in 0..504 {
            assert_eq!(npbch_res(pci).len(), 100);
            assert_eq!(sib1_res(pci, 1, &Mode::Guard).len(), 160);
            assert_eq!(sib1_res(pci, 2, &Mode::Standalone).len(), 152);
            assert_eq!(sib1_res(pci, 2, &Mode::Inband { four_crs: false }).len(), 104);
            assert_eq!(sib1_res(pci, 2, &Mode::Inband { four_crs: true }).len(), 100);
            for port in 0..2 {
                assert!(nrs(pci, port, 0).iter().all(|&(l, k, _)| is_nrs(pci, port + 1, l, k)));
            }
            for reps in [4, 8, 16] {
                let parts: Vec<(usize, usize)> = (0..256).filter_map(|nf| sib1_part(pci, reps, nf)).collect();
                assert_eq!(parts.len(), 8 * reps);
                assert!((0..8).all(|p| parts.iter().filter(|x| x.0 == p).count() == reps));
            }
        }
    }

    #[test]
    fn sib1_parses_what_was_written() {
        let tx = Tx { place: Place::InbandSame, barred: true, plmns: vec![("001", "01"), ("001", "123"), ("999", "99")], ..Tx::default() };
        let s = parse_sib1(&synth::sib1_bits(&tx, 77, 328)).unwrap();
        assert_eq!((s.tac, s.cell_id, s.barred), (tx.tac, tx.cell_id, true));
        assert_eq!(s.plmns.iter().map(|p| (p.mcc.as_str(), p.mnc.as_str())).collect::<Vec<_>>(), tx.plmns);
    }

    #[test]
    fn reads_cells_at_awkward_rates_with_offset_and_drift() {
        // rate, carrier on the raster, its offset, receiver's error, start in the frame count
        for (fs, carrier, offset, ppm, t0) in [
            (2.28e6, 937.2e6, 2.5e3, 8.0, 3.217),
            (4.56e6, 937.2e6, -7.5e3, -10.0, 9.9013),
            (2_166_666.666_666_666_5, 937.2e6, 0.0, 1.0, 700.4561),
            (2.28e6, 2137.3e6, 7.5e3, 10.0, 1.0),
        ] {
            let tx = Tx { ppm, ..Tx::default() };
            let center = carrier - 36e3;
            let hz = carrier + offset + ppm * 1e-6 * carrier;
            let mut x = tx.downlink(fs, hz - center, t0, 1.5, 7);
            add_noise(&mut x, noise_for(3.0, fs), 8);
            let found = read(&x, fs, center, -100e3, 200e3);
            assert_eq!(found.len(), 1, "{fs}: {found:?}");
            check(&found[0], &tx);
            assert!((found[0].cell.freq_hz - hz).abs() < 30.0, "{} for {hz}", found[0].cell.freq_hz);
            assert!((found[0].cell.snr_db - 3.0).abs() < 1.5, "{}", found[0].cell.snr_db);
        }
    }

    #[test]
    fn reads_a_carrier_through_20_msps() {
        let tx = Tx { schedule: 5, ..Tx::default() };
        let mut x = tx.downlink(20e6, 4.0025e6, 1.0, 0.8, 3);
        add_noise(&mut x, noise_for(6.0, 20e6), 4);
        let found = read(&x, 20e6, 816e6, 3.5e6, 4.6e6);
        assert_eq!(found.len(), 1);
        check(&found[0], &tx);
    }

    #[test]
    fn reads_every_place_ports_and_schedule() {
        let fs = 2.28e6;
        let cases = [
            (Place::InbandSame, 1, 2, 5),
            (Place::InbandSame, 2, 1, 130),
            (Place::InbandOther, 2, 7, 257),
            (Place::Guard, 1, 0, 3),
            (Place::Standalone, 1, 8, 503),
            (Place::Standalone, 2, 11, 400),
        ];
        for (i, (place, ports, schedule, pci)) in cases.into_iter().enumerate() {
            let tx = Tx { place, ports, schedule, pci, echo: 0.3, ..Tx::default() };
            let mut x = tx.downlink(fs, 7.5e3 + 300.0, 20.0 + 0.7 * i as f64, 1.5, i as u64);
            add_noise(&mut x, noise_for(6.0, fs), 40 + i as u64);
            let found = read(&x, fs, 935e6, -300e3, 300e3);
            assert_eq!(found.len(), 1, "case {i}: {found:?}");
            check(&found[0], &tx);
        }
    }

    #[test]
    fn reads_both_sectors_of_a_site() {
        let fs = 2.28e6;
        let a = Tx::default();
        let b = Tx { pci: 218, cell_id: 0x00A_BC22, ..Tx::default() };
        let mut x = a.downlink(fs, 2.5e3, 5.0, 1.5, 1);
        for (x, y) in x.iter_mut().zip(b.downlink(fs, 2.5e3, 5.0, 1.5, 2)) {
            *x += y * Complex32::from_polar(0.75, 1.0);
        }
        add_noise(&mut x, noise_for(10.0, fs), 3);
        let found = read(&x, fs, 791e6, -100e3, 100e3);
        assert_eq!(found.iter().map(|r| r.cell.pci).collect::<Vec<_>>(), [217, 218]);
        check(&found[0], &a);
        check(&found[1], &b);
        let one = carrier(&x, fs, 791e6, -100e3, 100e3).unwrap();
        assert_eq!((one.pci, one.others, one.cell_id), (217, vec![218], Some(a.cell_id)));
    }

    #[test]
    fn reads_two_sites_out_of_step() {
        let fs = 2.28e6;
        let a = Tx::default();
        let b = Tx { pci: 90, cell_id: 0x00B_BC21, ..Tx::default() };
        let mut x = a.downlink(fs, 2.5e3, 5.0, 1.5, 1);
        for (x, y) in x.iter_mut().zip(b.downlink(fs, 2.5e3, 40.0034, 1.5, 2)) {
            *x += y * 0.75;
        }
        add_noise(&mut x, noise_for(10.0, fs), 3);
        let found = read(&x, fs, 791e6, -100e3, 100e3);
        assert_eq!(found.iter().map(|r| r.cell.pci).collect::<Vec<_>>(), [217, 90]);
        check(&found[0], &a);
        check(&found[1], &b);
    }

    #[test]
    fn a_cs8_capture_of_the_demo_cell() {
        let mut x = synth::downlink(2.28e6, 100e3, 0.0, 1.5, 0.1, 1);
        for v in &mut x {
            let q = |v: f32| (v * 128.0).round().clamp(-128.0, 127.0) / 128.0;
            *v = Complex32::new(q(v.re), q(v.im));
        }
        let found = cells(&x, 2.28e6, 800e6, 0.0, 200e3);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].pci, found[0].tac), (Tx::default().pci, Some(Tx::default().tac)));
    }

    #[test]
    fn the_broadcast_channels_constellation() {
        // one port and two, with a frequency offset and a receiver's clock error
        let fs = 2.28e6;
        for ports in [1, 2] {
            let mer = |snr_db: f64| {
                let tx = Tx { ports, ppm: 6.0, ..Tx::default() };
                let mut x = tx.downlink(fs, 2.5e3 + 6e-6 * 791e6, 2.0, 0.8, 5);
                add_noise(&mut x, noise_for(snr_db, fs), 6);
                let found = read(&x, fs, 791e6, -100e3, 100e3);
                let k = found.first().and_then(|r| r.cell.constellation.clone()).unwrap_or_else(|| panic!("{ports} ports, {snr_db} dB"));
                assert_eq!(k.modulation, "qpsk");
                k.mer_db
            };
            let (clean, noisy) = (mer(25.0), mer(6.0));
            assert!(clean > 18.0 && noisy < clean - 8.0 && noisy > 3.0, "{ports} ports: {clean} {noisy}");
        }
    }

    #[test]
    fn a_short_capture_is_enough_for_a_strong_cell() {
        let fs = 2.28e6;
        let tx = Tx::default();
        let mut x = tx.downlink(fs, 2.5e3, 5.0, 0.16, 1);
        add_noise(&mut x, noise_for(6.0, fs), 3);
        let found = read(&x, fs, 791e6, -100e3, 100e3);
        assert_eq!(found.iter().map(|r| r.cell.pci).collect::<Vec<_>>(), [tx.pci]);
        assert!(found[0].cell.mib);
    }

    #[test]
    fn noise_and_a_steady_carrier_give_nothing() {
        let fs = 2.28e6;
        for seed in 0..4 {
            let mut x = vec![Complex32::default(); (1.5 * fs) as usize];
            if seed % 2 == 1 {
                for (i, v) in x.iter_mut().enumerate() {
                    *v = Complex32::from_polar(3.0, (0.3 * i as f64 % (2.0 * std::f64::consts::PI)) as f32);
                }
            }
            add_noise(&mut x, 1.0, seed);
            assert!(cells(&x, fs, 791e6, -1e6, 1e6).is_empty());
        }
    }

    #[test]
    fn an_lte_carrier_gives_nothing() {
        use crate::lte_cell::synth as lte;
        // the middle of a 5 MHz carrier and its edge, one block repeated and with new traffic every frame
        for (n_rb, seed) in [(25usize, 3u64), (6, 4)] {
            let cell = lte::Cell { pci: 405, n_rb, ports: 2, sfn0: 100, sib1: lte::sib1_bits(&[("001", "01")], 0x2B4D, 0x01E_2A33, 20), use_1c: false, tdd: None, warnings: Vec::new() };
            let (x, fs) = lte::downlink(&cell, 600, 0.03, seed);
            assert!(cells(&x, fs, 806e6, -fs / 2.0, fs / 2.0).is_empty(), "{n_rb} RB");
            let frame = (fs / 100.0) as usize;
            let same: Vec<Complex32> = (0..x.len()).map(|i| x[i % frame]).collect();
            assert!(cells(&same, fs, 806e6, -fs / 2.0, fs / 2.0).is_empty(), "{n_rb} RB, every frame the same");
        }
    }

    #[test]
    fn a_guard_band_carrier_beside_a_stronger_lte_carrier() {
        use crate::lte_cell::synth as lte;
        let cell = lte::Cell { pci: 405, n_rb: 25, ports: 2, sfn0: 100, sib1: lte::sib1_bits(&[("001", "01")], 0x2B4D, 0x01E_2A33, 20), use_1c: false, tdd: None, warnings: Vec::new() };
        let (mut x, fs) = lte::downlink(&cell, 600, 0.01, 9);
        let tx = Tx { schedule: 5, ..Tx::default() };
        // LTE has 1/512 of its power on a subcarrier, this one 1/12: 10 dB under it on each
        let level = (12.0 / 512.0 * 0.1f32).sqrt();
        x.iter_mut().zip(tx.downlink(fs, 2.3975e6, 1.0, 0.6, 5)).for_each(|(x, y)| *x += y * level);
        let found = read(&x, fs, 806e6, 1.7e6, 2.9e6);
        assert_eq!(found.len(), 1, "{found:?}");
        check(&found[0], &tx);
    }

    #[test]
    fn bands_hold_the_downlinks_only() {
        for mhz in [462.6, 791.1, 805.0, 869.5, 937.0, 1842.5, 1960.0, 2112.0, 2650.0] {
            assert!(in_bands(mhz * 1e6), "{mhz}");
        }
        for mhz in [100.0, 433.9, 600.0, 840.0, 868.3 - 15.0, 900.0, 1090.0, 1750.0, 2450.0, 5800.0] {
            assert!(!in_bands(mhz * 1e6), "{mhz}");
        }
    }

    /// Run by hand: seconds of CPU for a target 1.2 MHz wide.
    #[test]
    #[ignore]
    fn speed() {
        for fs in [2.28e6, 4.56e6] {
            let t = std::time::Instant::now();
            let mut x = Tx::default().downlink(fs, 100e3, 1.0, 1.5, 1);
            println!("made in {:?}", t.elapsed());
            add_noise(&mut x, noise_for(5.0, fs), 2);
            let mut noise = vec![Complex32::default(); x.len()];
            add_noise(&mut noise, 1.0, 3);
            for (what, x) in [("a cell", &x), ("noise", &noise)] {
                let t = std::time::Instant::now();
                let n = (0..5).map(|_| cells(x, fs, 791e6, -600e3, 600e3).len()).sum::<usize>();
                println!("{fs}: {what}, {} found, {:?} each", n / 5, t.elapsed() / 5);
            }
        }
    }

    /// Run by hand: how weak a carrier can be.
    #[test]
    #[ignore]
    fn sensitivity() {
        let fs = 2.28e6;
        for snr in [-13.0, -12.0, -11.0, -10.0, -9.0, -8.0, -7.0, -6.0] {
            let mut n = [0; 4];
            for seed in 0..20u64 {
                let tx = Tx { ppm: 3.0, echo: 0.2, schedule: 4, ..Tx::default() };
                let mut x = tx.downlink(fs, 2.5e3 + 2400.0, 3.0 + seed as f64 * 1.37, 1.5, seed);
                add_noise(&mut x, noise_for(snr, fs), seed + 100);
                let found = read(&x, fs, 800e6, -100e3, 100e3);
                n[3] += found.iter().filter(|r| r.cell.pci != tx.pci).count();
                if let Some(r) = found.iter().find(|r| r.cell.pci == tx.pci) {
                    n[0] += 1;
                    n[1] += r.cell.mib as usize;
                    n[2] += r.sib1 as usize;
                }
            }
            println!("{snr:5.1} dB: identity {} MIB {} SIB1 {} of 20, wrong {}", n[0], n[1], n[2], n[3]);
        }
    }
}
