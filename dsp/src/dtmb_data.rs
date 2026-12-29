//! DTMB's data down to the transport stream: GB 20600-2006 read backwards. The header of each frame is pseudonoise that
//! the receiver knows, so it gives the channel's impulse response, averaged over the frames next to it, and the carrier's
//! phase. What the headers on both sides spill into the 3780 symbols between them is taken off and what those symbols
//! spill out is folded back, which makes them circular: a division in the frequency domain undoes the channel. The 3780
//! are either carriers (their order is a permutation) or symbols sent one after another. 36 of them say the
//! constellation, the code rate and the depth of the time interleaver. That one is convolutional over 52 branches and
//! spreads a frame's data over the 170 or 510 frames that follow. An LDPC code of 7493 bits (127 × 59, its first five
//! never sent), a BCH code of 762 bits and the scrambler, which starts anew in every frame, are what is left: two BCH
//! words are a packet. `mpeg_ts` reads the packets.
//!
//! The matrices are the standard's; its bit order, permutation and where a header begins were checked on two real
//! multiplexes, one with 3780 carriers and one with a single carrier.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::{Arc, OnceLock};

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::dvb_fec::{Decoder, LANES};
use crate::mpeg_ts::{self, Demux, PACKET};
use crate::tv_live::Stretch;

/// Symbols between two headers, and those of them that carry data.
pub(crate) const BODY: usize = 3780;
const DATA: usize = 3744;
/// Symbols a second for each sample a second of a capture at 8/7 of the channel's width: 7.56 to 64/7.
pub(crate) const SYMBOLS_PER_SAMPLE: f64 = 7.56 * 7.0 / 64.0;

/// What a look at the data gave.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Data {
    /// 3780, or 1 for a single carrier.
    pub carriers: u16,
    /// "QPSK", "QPSK-NR", "16-QAM", "32-QAM" or "64-QAM".
    pub constellation: &'static str,
    /// "0.4", "0.6" or "0.8".
    pub code_rate: &'static str,
    /// Frames the time interleaver spreads the data over: 170 or 510.
    pub interleaver: u16,
    /// How far the cells lie from the nearest point after the equaliser, dB.
    pub mer_db: f32,
    /// Useful bit rate of the transport stream, Mbit/s.
    pub bitrate_mbps: f32,
    /// Transport stream packets the codes bore out, and those they did not.
    pub packets: u32,
    pub bad_packets: u32,
    pub ts: mpeg_ts::Summary,
}

// ---------- what the system information says ----------

/// The system information's vectors (table 4): number 1, 3, 5… of 64, their first bit the highest. The even ones are the
/// same upside down.
const VECTORS: [u32; 12] = [
    0x1EAE48B3, 0x78C82ED5, 0x77C721DA, 0x2292748F, 0x4BFB1DE6, 0x11A147BC, 0x78372E2A, 0x2D9D7B80, 0x77382125, 0x226D7470,
    0x440B1216, 0x115E4743,
];

/// (bits a symbol carries, code rate) of vectors 3 and 4, 5 and 6… The first is 4-QAM with the inner NR code, which
/// leaves one bit a symbol.
const MODES: [(u8, u8); 11] = [(1, 2), (2, 0), (2, 1), (2, 2), (4, 0), (4, 1), (4, 2), (5, 2), (6, 0), (6, 1), (6, 2)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Profile {
    /// 3780 carriers, not one.
    pub multi: bool,
    /// Index into `MODES`.
    pub mode: usize,
    /// The interleaver of 510 frames, not 170.
    pub long: bool,
}

impl Profile {
    /// Bits of the LDPC code in a symbol.
    fn bits(&self) -> usize {
        MODES[self.mode].0 as usize
    }

    fn rate(&self) -> usize {
        MODES[self.mode].1 as usize
    }

    /// Rows of 52 symbols each branch of the interleaver is later than the one before.
    fn depth(&self) -> usize {
        if self.long { 720 } else { 240 }
    }

    /// Frames from the one a codeword begins in to the last that holds a part of it.
    pub fn delay(&self) -> usize {
        self.depth() * BRANCHES * (BRANCHES - 1) / DATA
    }

    /// Packets in a frame, and frames that hold whole codewords.
    fn packets(&self) -> usize {
        [2, 3, 4][self.rate()] * self.bits() / 2
    }

    fn group(&self) -> usize {
        if self.bits() % 2 == 1 { 2 } else { 1 }
    }

    fn constellation(&self) -> &'static str {
        match self.bits() {
            1 => "QPSK-NR",
            2 => "QPSK",
            4 => "16-QAM",
            5 => "32-QAM",
            _ => "64-QAM",
        }
    }

    /// The signs of the 36 known cells, in their order: four that tell the carriers, then the vector.
    fn known(&self) -> [f32; 36] {
        let number = 2 * self.mode + 3 + self.long as usize;
        let v = VECTORS[(number - 1) / 2] ^ if number % 2 == 0 { u32::MAX } else { 0 };
        std::array::from_fn(|i| {
            let one = if i < 4 { self.multi } else { v >> (35 - i) & 1 == 1 };
            if one { 1.0 } else { -1.0 }
        })
    }

    fn all() -> impl Iterator<Item = Profile> {
        [false, true].into_iter().flat_map(|multi| (0..MODES.len()).flat_map(move |mode| [false, true].map(|long| Profile { multi, mode, long })))
    }
}

/// Where the 36 known cells are among a frame's 3780, in their logical order.
fn known_at(multi: bool) -> [usize; 36] {
    std::array::from_fn(|i| if multi { 420 * (i / 4) + [0, 140, 279, 419][i % 4] } else { i })
}

/// The FFT bin of each cell of a frame with 3780 carriers: the frequency interleaver (clause 4.5.2).
fn bins() -> &'static [u16] {
    static AT: OnceLock<Vec<u16>> = OnceLock::new();
    AT.get_or_init(|| {
        // digits of the cell's place by 3, 3, 3, 2, 2, 5, 7, read the other way round
        (0..BODY)
            .map(|x| {
                let (o, n, m, l) = (x % 7, x / 7 % 5, x / 35 % 2, x / 70 % 2);
                let (k, j, i) = (x / 140 % 3, x / 420 % 3, x / 1260);
                (o * 540 + n * 108 + m * 54 + l * 27 + k * 9 + j * 3 + i) as u16
            })
            .collect()
    })
}

/// The places of a frame's data cells.
fn data_at(multi: bool) -> Vec<usize> {
    let known = known_at(multi);
    (0..BODY).filter(|i| !known.contains(i)).collect()
}

// ---------- the headers ----------

/// `len` signs of the sequence whose every bit is the sum of those `taps` before it, after a one and zeros.
pub(crate) fn sequence(taps: &[usize], len: usize) -> Vec<f32> {
    let n = *taps.iter().max().unwrap_or(&1);
    let mut s = vec![0u8; n];
    s[n - 1] = 1;
    while s.len() < len {
        let k = s.len();
        s.push(taps.iter().fold(0, |a, &t| a ^ s[k - t]));
    }
    s[..len].iter().map(|&b| 1.0 - 2.0 * b as f32).collect()
}

/// One of the three kinds of header.
pub(crate) struct Header {
    pub len: usize,
    /// The sequence as signs, all of its period, and how far before its start the header begins.
    pub ring: Vec<f32>,
    pub before: usize,
    /// Against the data's, which is one.
    pub amplitude: f32,
    /// How much later a part of the header comes again, and that part's length.
    pub lag: usize,
    pub part: usize,
    /// Symbols of echoes looked for before the strongest path and after it.
    ahead: usize,
    after: usize,
    /// Whether the header is the ring and more, starting elsewhere on it in every frame.
    turns: bool,
}

impl Header {
    /// The sign of the header's symbol `n` when it starts `phase` further on the ring.
    fn chip(&self, n: usize, phase: usize) -> f32 {
        let l = self.ring.len();
        self.ring[(n + l - self.before + phase) % l]
    }

    /// Where the header's stretch of a whole ring begins from which the channel is measured.
    fn window(&self) -> usize {
        self.len - self.ring.len() - self.ahead
    }
}

/// The three kinds of header. The one of 595 symbols begins a symbol before the start that the standard prints: so it is
/// on the air.
pub(crate) fn headers() -> &'static [Header; 3] {
    static ALL: OnceLock<[Header; 3]> = OnceLock::new();
    ALL.get_or_init(|| {
        let r = std::f32::consts::SQRT_2;
        [
            Header { len: 420, ring: sequence(&[1, 5, 6, 8], 255), before: 82, amplitude: r, lag: 255, part: 165, ahead: 30, after: 130, turns: true },
            Header { len: 595, ring: sequence(&[3, 10], 1023), before: 1, amplitude: 1.0, lag: 595 + BODY, part: 595, ahead: 50, after: 200, turns: false },
            Header { len: 945, ring: sequence(&[2, 7, 8, 9], 511), before: 217, amplitude: r, lag: 511, part: 434, ahead: 80, after: 340, turns: true },
        ]
    })
}

/// How the channel comes out of a received header.
enum Estimator {
    /// Correlation with the ring, whose spectrum this is, over `forward`'s length.
    Ring { forward: Arc<dyn Fft<f32>>, back: Arc<dyn Fft<f32>>, spectrum: Vec<Complex32> },
    /// Least squares: this matrix, a row for each of the taps, times the symbols from `after` to `ahead` before the end.
    Known(Vec<f32>),
}

impl Estimator {
    fn new(h: &Header, planner: &mut FftPlanner<f32>) -> Estimator {
        if h.turns {
            let l = h.ring.len();
            let (forward, back) = (planner.plan_fft_forward(l), planner.plan_fft_inverse(l));
            let mut spectrum: Vec<Complex32> = h.ring.iter().map(|&v| Complex32::new(v, 0.0)).collect();
            forward.process(&mut spectrum);
            return Estimator::Ring { forward, back, spectrum };
        }
        // the normal equations' inverse times the transposed matrix, by Cholesky's method
        let (rows, taps) = (h.len - h.ahead - h.after, h.ahead + h.after);
        let m: Vec<f64> = (0..rows * taps).map(|i| h.chip(h.after + i / taps + h.ahead - i % taps, 0) as f64).collect();
        let mut a = vec![0f64; taps * taps];
        for r in m.chunks_exact(taps) {
            for i in 0..taps {
                for j in 0..=i {
                    a[i * taps + j] += r[i] * r[j];
                }
            }
        }
        for i in 0..taps {
            for j in 0..=i {
                let s: f64 = (0..j).map(|k| a[i * taps + k] * a[j * taps + k]).sum();
                let v = a[i * taps + j] - s;
                a[i * taps + j] = if i == j { v.max(1e-9).sqrt() } else { v / a[j * taps + j] };
            }
        }
        let mut out = vec![0f32; taps * rows];
        let mut b = vec![0f64; taps];
        for (n, r) in m.chunks_exact(taps).enumerate() {
            b.copy_from_slice(r);
            for i in 0..taps {
                let s: f64 = (0..i).map(|k| a[i * taps + k] * b[k]).sum();
                b[i] = (b[i] - s) / a[i * taps + i];
            }
            for i in (0..taps).rev() {
                let s: f64 = (i + 1..taps).map(|k| a[k * taps + i] * b[k]).sum();
                b[i] = (b[i] - s) / a[i * taps + i];
            }
            for (i, v) in b.iter().enumerate() {
                out[i * rows + n] = *v as f32;
            }
        }
        Estimator::Known(out)
    }

    /// The echoes in the header `y`, in units of the data's symbols: for a ring, over all of it, from some place on that
    /// depends on the frame; else from `ahead` before the header's start on.
    fn echoes(&self, h: &Header, y: &[Complex32]) -> Vec<Complex32> {
        let unit = Complex32::new(1.0, -1.0) * std::f32::consts::FRAC_1_SQRT_2 / h.amplitude;
        match self {
            Estimator::Ring { forward, back, spectrum } => {
                let l = h.ring.len();
                let mut c = y[h.window()..h.window() + l].to_vec();
                forward.process(&mut c);
                for (v, s) in c.iter_mut().zip(spectrum) {
                    *v *= s.conj();
                }
                back.process(&mut c);
                // the ring's correlation with itself is −1 where it does not fit: that share of all the echoes comes off
                let scale = unit / (l * l) as f32;
                let sum = c.iter().sum::<Complex32>() * scale;
                let more = l as f32 / (l + 1) as f32;
                c.iter_mut().for_each(|v| *v = (*v * scale + sum) * more);
                c
            }
            Estimator::Known(m) => {
                let y = &y[h.after..h.len - h.ahead];
                m.chunks_exact(y.len()).map(|r| dot(y, r) * unit).collect()
            }
        }
    }
}

/// The sum of `x` times real `w`, in lanes so that the compiler takes several at a time.
fn dot(x: &[Complex32], w: &[f32]) -> Complex32 {
    let n = x.len().min(w.len());
    let (x, w) = (&x[..n], &w[..n]);
    let mut acc = [0f32; 8];
    let whole = n / 4 * 4;
    for (x, w) in x[..whole].chunks_exact(4).zip(w[..whole].chunks_exact(4)) {
        for i in 0..4 {
            acc[2 * i] += x[i].re * w[i];
            acc[2 * i + 1] += x[i].im * w[i];
        }
    }
    let mut s = Complex32::new(acc[0] + acc[2] + acc[4] + acc[6], acc[1] + acc[3] + acc[5] + acc[7]);
    for (x, w) in x[whole..].iter().zip(&w[whole..]) {
        s += x * w;
    }
    s
}

// ---------- the symbols ----------

/// Samples the matched filter reaches either way, and steps of its table in a sample.
const SPAN: usize = 20;
const OVER: usize = 256;
const ROLL_OFF: f64 = 0.05;

/// The matched filter at every fraction of a sample.
fn pulses() -> &'static [f32] {
    static BANK: OnceLock<Vec<f32>> = OnceLock::new();
    BANK.get_or_init(|| {
        let window = crate::filter::kaiser(2 * SPAN * OVER + 1, 4.0);
        let mut bank = Vec::with_capacity((OVER + 1) * 2 * SPAN);
        for step in 0..=OVER {
            // the first sample taken is SPAN − 1 before the one at or before the symbol
            for k in 0..2 * SPAN {
                let i = k * OVER + OVER - step;
                let t = i as f64 / OVER as f64 - SPAN as f64;
                bank.push((crate::atsc::rrc(t, 1.0 / SYMBOLS_PER_SAMPLE, ROLL_OFF) * window[i]) as f32);
            }
        }
        bank
    })
}

/// `n` symbols from sample `at` on, `step` samples apart, into `out`.
fn symbols(x: &[Complex32], at: f64, step: f64, n: usize, out: &mut Vec<Complex32>) {
    let bank = pulses();
    out.clear();
    for i in 0..n {
        let t = at + i as f64 * step;
        let c = t.floor();
        let first = c as isize + 1 - SPAN as isize;
        let f = ((t - c) * OVER as f64).round() as usize;
        let taps = &bank[f * 2 * SPAN..(f + 1) * 2 * SPAN];
        out.push(match usize::try_from(first).ok().and_then(|a| x.get(a..a + 2 * SPAN)) {
            Some(x) => dot(x, taps),
            None => Complex32::default(),
        });
    }
}

/// Where the frames are: the first one's start and the length of a symbol, in samples, the carrier's error in turns a
/// sample.
#[derive(Clone, Copy, Debug)]
struct Lock {
    header: usize,
    start: f64,
    step: f64,
    cfo: f64,
}

/// `x` with `turns` a sample taken off its carrier.
fn mixed(x: &[Complex32], turns: f64) -> Vec<Complex32> {
    let mut out = Vec::with_capacity(x.len());
    for (b, c) in x.chunks(256).enumerate() {
        let at = |n: usize| Complex32::from_polar(1.0, (-TAU * (turns * n as f64).fract()) as f32);
        // each block's first turn and those after it separately: no error piles up
        let (first, step) = (at(256 * b), at(1));
        let mut t = first;
        for v in c {
            out.push(v * t);
            t *= step;
        }
    }
    out
}

/// Frames laid over each other in one look for their headers.
const LOOK: usize = 48;

/// The header's repetition over up to `LOOK` frames of `y`: how well it correlates, where in the frame the header starts
/// and by what angle it turns over its lag.
fn fold(y: &[Complex32], h: &Header) -> Option<(f64, usize, f64)> {
    let frame = BODY + h.len;
    let frames = (y.len().saturating_sub(h.lag) / frame).min(LOOK);
    if frames < 4 {
        return None;
    }
    let (mut z, mut e) = (vec![Complex64::default(); frame], vec![0f64; frame]);
    for (i, (a, b)) in y.iter().zip(&y[h.lag..]).take(frames * frame).enumerate() {
        let c = b * a.conj();
        z[i % frame] += Complex64::new(c.re as f64, c.im as f64);
        e[i % frame] += 0.5 * (a.norm_sqr() + b.norm_sqr()) as f64;
    }
    let (mut zs, mut es) = (z[..h.part].iter().sum::<Complex64>(), e[..h.part].iter().sum::<f64>());
    let mut best = (0.0, 0, 0.0);
    for i in 0..frame {
        let q = zs.norm() / es.max(1e-30);
        if q > best.0 {
            best = (q, i, zs.arg());
        }
        let j = (i + h.part) % frame;
        zs += z[j] - z[i];
        es += e[j] - e[i];
    }
    Some(best)
}

/// The least a header may correlate with its repetition.
const LEAST: f64 = 0.1;
/// The most the carrier may be off, turns a symbol: 45 kHz of 7.56 MHz.
const WIDEST: f64 = 0.006;

/// What a decoder keeps from one stretch of a channel to the next.
#[derive(Default)]
pub(crate) struct Receiver {
    planner: Option<FftPlanner<f32>>,
    estimators: [Option<Estimator>; 3],
    lock: Option<Lock>,
    profile: Option<Profile>,
    fec: Option<Fec>,
}

/// One frame on its way through the equaliser.
struct Frame {
    y: Vec<Complex32>,
    /// Its echoes with the carrier's phase taken off, and that phase.
    echoes: Vec<Complex32>,
    phase: f64,
    /// Where on the ring its header starts.
    turn: usize,
}

/// Frames on either side whose echoes are averaged with a frame's own, and for how many frames an average serves.
const NEAR: usize = 4;
const EVERY: usize = 3;

/// The channel as one average of the echoes gives it.
struct Channel {
    /// (delay in symbols, echo).
    taps: Vec<(isize, Complex32)>,
    /// What each FFT bin is multiplied by, and how much a cell there counts: signal to noise.
    inverse: Vec<Complex32>,
    weight: Vec<f32>,
    /// One over the noise of the symbols, for a single carrier.
    single: f32,
}

/// What takes a frame's equalised cells: the frame's number, its FFT bins, and how much each counts.
type Sink<'a> = dyn FnMut(usize, Vec<Complex32>, &Channel) -> bool + 'a;

impl Receiver {
    fn prepare(&mut self, header: usize) {
        let planner = self.planner.get_or_insert_with(FftPlanner::new);
        if self.estimators[header].is_none() {
            self.estimators[header] = Some(Estimator::new(&headers()[header], planner));
        }
    }

    /// Finds the frames in `x`.
    fn acquire(&mut self, x: &[Complex32]) -> Option<Lock> {
        let nominal = self.lock.map_or(1.0 / SYMBOLS_PER_SAMPLE, |l| l.step);
        let from = SPAN as f64;
        let room = ((x.len() as f64 - 2.0 * SPAN as f64) / nominal) as usize;
        let mut y = Vec::new();
        let longest = (LOOK + 1) * (BODY + 945) + 595;
        symbols(x, from, nominal, room.min(longest), &mut y);
        let known = self.lock.map(|l| l.header);
        let look = |which: &mut dyn Iterator<Item = usize>| {
            which.filter_map(|i| Some((i, fold(&y, &headers()[i])?))).filter(|(_, f)| f.0 > LEAST).max_by(|a, b| a.1.0.total_cmp(&b.1.0))
        };
        let (header, (_, at, angle)) = known.and_then(|k| look(&mut std::iter::once(k))).or_else(|| look(&mut (0..3)))?;
        let h = &headers()[header];
        let frame = BODY + h.len;
        self.prepare(header);
        // which of the frequencies that fit the angle it is: the one at which the header is the pseudonoise it should be
        let base = angle / TAU / h.lag as f64;
        let most = (WIDEST * h.lag as f64) as i64 + 1;
        let looked = 12.min((y.len() - at.min(y.len())) / frame).max(1);
        let Some(est) = &self.estimators[header] else { return None };
        let mut best = (0f64, base, 0isize);
        if h.turns {
            for alias in -most..=most {
                let cfo = base + alias as f64 / h.lag as f64;
                let score: f64 = (0..looked)
                    .filter_map(|f| y.get(at + f * frame..at + f * frame + h.len))
                    .map(|y| est.echoes(h, &mixed(y, cfo)).iter().map(|v| v.norm()).fold(0.0, f32::max) as f64)
                    .sum();
                if score > best.0 {
                    best = (score, cfo, 0);
                }
            }
        } else {
            // the same sequence every time: its place within a few dozen symbols, and the tone it leaves when it is taken off
            const N: usize = 2048;
            let fft = self.planner.as_mut()?.plan_fft_forward(N);
            let mut power = vec![0f64; N];
            let mut tops: Vec<(f64, isize, f64)> = Vec::new();
            for d in -64isize..=64 {
                power.fill(0.0);
                for f in 0..looked {
                    let Some(a) = (at + f * frame).checked_add_signed(d) else { continue };
                    let Some(y) = y.get(a..a + h.len) else { continue };
                    let mut c: Vec<Complex32> = y.iter().enumerate().map(|(n, v)| v * h.chip(n, 0)).collect();
                    c.resize(N, Complex32::default());
                    fft.process(&mut c);
                    power.iter_mut().zip(&c).for_each(|(p, v)| *p += v.norm_sqr() as f64);
                }
                let reach = (WIDEST * N as f64) as isize + 1;
                let of = |k: isize| power[k.rem_euclid(N as isize) as usize];
                let k = (-reach..=reach).max_by(|&a, &b| of(a).total_cmp(&of(b)))?;
                let (l, c, r) = (of(k - 1), of(k), of(k + 1));
                let between = if l - 2.0 * c + r < 0.0 { 0.5 * (l - r) / (l - 2.0 * c + r) } else { 0.0 };
                tops.push((c, d, (k as f64 + between) / N as f64));
            }
            let (score, d, tone) = tops.into_iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
            let alias = ((tone - base) * h.lag as f64).round();
            best = (score, base + alias / h.lag as f64, d);
        }
        let cfo = best.1;
        let mut at = at as isize + best.2;
        if h.turns {
            // the header is as long as its symbols follow the ring that the frame's own strongest echo fits
            at += self.edge(&y, at, cfo, header, looked)?;
        }
        if at < 0 {
            at += frame as isize;
        }
        let mut step = nominal;
        if self.lock.is_none() {
            // the clock: where the headers are at the end of the capture
            let whole = (room / frame).saturating_sub(LOOK + 2);
            if whole > LOOK / 2 {
                let mut late = Vec::new();
                symbols(x, from + (whole * frame) as f64 * nominal, nominal, longest.min(room - whole * frame), &mut late);
                let mut early = fold(&y, h)?.1 as f64;
                if let Some((q, there, _)) = fold(&late, h) {
                    if q > LEAST {
                        early = (there as f64 - early + frame as f64 / 2.0).rem_euclid(frame as f64) - frame as f64 / 2.0;
                        // no radio's clock is 150 millionths off
                        if early.abs() < 1.5e-4 * (whole * frame) as f64 {
                            step *= 1.0 + early / (whole * frame) as f64;
                        }
                    }
                }
            }
        }
        Some(Lock { header, start: from + at as f64 * nominal, step, cfo: cfo / nominal })
    }

    /// How many symbols after `at` the header really starts: where a header's length of symbols fits its ring best.
    fn edge(&self, y: &[Complex32], at: isize, cfo: f64, header: usize, looked: usize) -> Option<isize> {
        const REACH: usize = 100;
        let h = &headers()[header];
        let (frame, l) = (BODY + h.len, h.ring.len());
        let est = self.estimators[header].as_ref()?;
        let mut fit = vec![0f32; h.len + 2 * REACH];
        for f in 0..looked {
            let Some(a) = usize::try_from(at + (f * frame) as isize - REACH as isize).ok() else { continue };
            let Some(y) = y.get(a..a + fit.len()) else { continue };
            let y = mixed(y, cfo);
            let e = est.echoes(h, &y[REACH..REACH + h.len]);
            let (k, top) = e.iter().enumerate().max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr()))?;
            let phase = turn(h, k);
            let back = top.conj() / top.norm().max(1e-20) * Complex32::new(1.0, -1.0);
            for (n, (s, v)) in fit.iter_mut().zip(&y).enumerate() {
                *s += (v * back).re * h.ring[(n + 4 * l - REACH - h.before + phase) % l];
            }
        }
        let mut sum: f32 = fit[..h.len].iter().sum();
        let mut best = (f32::MIN, 0isize);
        for d in 0..=2 * REACH {
            if sum > best.0 {
                best = (sum, d as isize - REACH as isize);
            }
            if d < 2 * REACH {
                sum += fit[d + h.len] - fit[d];
            }
        }
        Some(best.1)
    }

    /// Every frame from the lock on through the equaliser, until `sink` has enough. The carrier's error left and the
    /// clock's come back in the lock.
    fn frames(&self, x: &[Complex32], lock: &mut Lock, sink: &mut Sink) -> Option<()> {
        let h = &headers()[lock.header];
        let est = self.estimators[lock.header].as_ref()?;
        let frame = BODY + h.len;
        let mut planner = FftPlanner::new();
        let fft = planner.plan_fft_forward(BODY);
        let end = x.len() as f64 - SPAN as f64 - 2.0;
        let mut kept: VecDeque<Frame> = VecDeque::new();
        // the number of the first frame kept, and of the next one to equalise
        let (mut first, mut due) = (0usize, 0usize);
        let mut steady: Vec<Complex32> = Vec::new();
        let mut channel: Option<Channel> = None;
        let mut noise = 0f32;
        let mut phase = 0f64;
        let mut phases: Vec<f64> = Vec::new();
        let mut centre: Vec<(f64, f64)> = Vec::new();
        for f in 0.. {
            let at = lock.start + (f * frame) as f64 * lock.step;
            let room = at + (frame as f64 + 1.0) * lock.step < end;
            if room {
                let mut y = Vec::new();
                symbols(x, at, lock.step, frame, &mut y);
                let e = est.echoes(h, &y[..h.len]);
                let (echoes, turn) = if h.turns {
                    let l = e.len();
                    // where the echoes known fit best on the ring: at first the strongest is the header's own path
                    let s = if steady.is_empty() {
                        e.iter().enumerate().max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr()))?.0
                    } else {
                        let mut strong: Vec<(usize, Complex32)> = steady.iter().copied().enumerate().collect();
                        strong.sort_by(|a, b| b.1.norm_sqr().total_cmp(&a.1.norm_sqr()));
                        strong.truncate(6);
                        let fits = |s: usize| strong.iter().map(|&(j, v)| v.conj() * e[(s + l + j - h.ahead) % l]).sum::<Complex32>().norm_sqr();
                        (0..l).map(|s| (s, fits(s))).max_by(|a, b| a.1.total_cmp(&b.1))?.0
                    };
                    ((0..h.ahead + h.after).map(|j| e[(s + l + j - h.ahead) % l]).collect::<Vec<_>>(), turn(h, s))
                } else {
                    (e, 0)
                };
                // the carrier's phase against the echoes so far, which follow slowly
                if steady.is_empty() {
                    steady = echoes.clone();
                }
                let p = steady.iter().zip(&echoes).map(|(s, e)| s.conj() * e).sum::<Complex32>().arg() as f64;
                phase += (p - phase + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
                phases.push(phase);
                let back = Complex32::from_polar(1.0, -(phase.rem_euclid(TAU)) as f32);
                let echoes: Vec<Complex32> = echoes.iter().map(|v| v * back).collect();
                let share = (1.0 / (f + 1) as f32).max(1.0 / 16.0);
                steady.iter_mut().zip(&echoes).for_each(|(s, e)| *s += (e - *s) * share);
                if f % 16 == 15 {
                    centre.push((f as f64, middle(&steady)));
                }
                kept.push_back(Frame { y, echoes, phase, turn });
            }
            // a frame can go once the header after it and the echoes near it are in
            while due + 1 < first + kept.len() && (!room || due + NEAR < first + kept.len()) {
                let i = due - first;
                if channel.is_none() || due % EVERY == 0 {
                    let near = i.saturating_sub(NEAR)..(i + EVERY - 1 + NEAR + 1).min(kept.len());
                    let share = 1.0 / near.len() as f32;
                    let mut mean = vec![Complex32::default(); h.ahead + h.after];
                    for k in near.clone() {
                        mean.iter_mut().zip(&kept[k].echoes).for_each(|(m, e)| *m += e * share);
                    }
                    let taps = taps(&mean, h.ahead);
                    let left = header_noise(h, &kept[i], &taps);
                    noise = if noise == 0.0 { left } else { noise + (left - noise) * 0.1 };
                    channel = Some(Channel::new(taps, noise.max(1e-4), &*fft));
                }
                let ch = channel.as_ref()?;
                let mut c = circular(h, &kept[i], &kept[i + 1], ch, frame);
                fft.process(&mut c);
                c.iter_mut().zip(&ch.inverse).for_each(|(v, w)| *v *= w);
                if !sink(due, c, ch) {
                    return Some(());
                }
                due += 1;
                while first + NEAR < due {
                    kept.pop_front();
                    first += 1;
                }
            }
            if !room {
                break;
            }
        }
        // what the frames said of the carrier and the clock, for the next stretch
        let n = phases.len();
        if n > 32 {
            lock.cfo += (phases[n - 1] - phases[0]) / TAU / ((n - 1) * frame) as f64 / lock.step;
        }
        if let (Some(a), Some(b)) = (centre.get(1), centre.last()) {
            if b.0 - a.0 > 200.0 && (b.1 - a.1).abs() < 20.0 {
                lock.step *= 1.0 + (b.1 - a.1) / ((b.0 - a.0) * frame as f64);
            }
        }
        Some(())
    }
}

/// Where on the ring a header starts whose strongest path is at `k` of the echoes measured in its window.
fn turn(h: &Header, k: usize) -> usize {
    let l = h.ring.len();
    (3 * l + h.before - h.window() - k) % l
}

/// The delay of the strongest echo, between symbols.
fn middle(e: &[Complex32]) -> f64 {
    let Some(k) = (1..e.len() - 1).max_by(|&a, &b| e[a].norm_sqr().total_cmp(&e[b].norm_sqr())) else { return 0.0 };
    // the pulse is a sinc: its neighbours share out what is not in the middle
    let side = |v: Complex32| (v * e[k].conj()).re / e[k].norm_sqr().max(1e-30);
    let (l, r) = (side(e[k - 1]).max(0.0), side(e[k + 1]).max(0.0));
    k as f64 + (if r > l { r / (1.0 + r) } else { -l / (1.0 + l) }) as f64
}

/// The echoes that stand out of the noise, and what is right beside strong ones: the pulse's own skirts.
fn taps(mean: &[Complex32], ahead: usize) -> Vec<(isize, Complex32)> {
    const SKIRT: usize = 12;
    let mut sizes: Vec<f32> = mean.iter().map(|v| v.norm()).collect();
    let floor = 1.2 * *sizes.clone().select_nth_unstable_by(mean.len() / 2, f32::total_cmp).1;
    let strong: Vec<usize> = (0..sizes.len()).filter(|&i| sizes[i] > 20.0 * floor).collect();
    for i in strong {
        for v in &mut sizes[i.saturating_sub(SKIRT)..(i + SKIRT + 1).min(mean.len())] {
            *v = v.max(4.0 * floor);
        }
    }
    let out = |&i: &usize| sizes[i] > 3.0 * floor;
    (0..mean.len()).filter(out).map(|i| (i as isize - ahead as isize, mean[i])).collect()
}

/// The symbol of a header that starts at `turn` on its ring.
fn sent(h: &Header, n: usize, turn: usize) -> Complex32 {
    let v = h.chip(n, turn) * h.amplitude * std::f32::consts::FRAC_1_SQRT_2;
    Complex32::new(v, v)
}

/// What the echoes leave of a header where nothing but the header is in it: the noise, against the data's power of one.
fn header_noise(h: &Header, f: &Frame, taps: &[(isize, Complex32)]) -> f32 {
    let back = Complex32::from_polar(1.0, -(f.phase.rem_euclid(TAU)) as f32);
    let range = h.after..h.len - h.ahead;
    let n = range.len() as f32;
    let scale: f32 = taps.iter().map(|t| t.1.norm_sqr()).sum();
    let left: f32 = range
        .map(|n| {
            let known: Complex32 = taps.iter().map(|&(d, v)| v * sent(h, (n as isize - d) as usize, f.turn)).sum();
            (f.y[n] * back - known).norm_sqr()
        })
        .sum();
    left / n / scale.max(1e-20)
}

impl Channel {
    /// `noise` is a symbol's, against its power as received.
    fn new(taps: Vec<(isize, Complex32)>, noise: f32, fft: &dyn Fft<f32>) -> Channel {
        let mut spectrum = vec![Complex32::default(); BODY];
        for &(d, v) in &taps {
            spectrum[d.rem_euclid(BODY as isize) as usize] = v;
        }
        fft.process(&mut spectrum);
        let power = spectrum.iter().map(|v| v.norm_sqr()).sum::<f32>() / BODY as f32;
        let noise = noise * power.max(1e-20);
        // a single carrier's symbols get noise from every bin, so faded ones are held down; what that takes of the symbols
        // is given back
        let gain = (spectrum.iter().map(|v| v.norm_sqr() / (v.norm_sqr() + noise)).sum::<f32>() / BODY as f32).clamp(1e-3, 0.9999);
        let weight = spectrum.iter().map(|v| v.norm_sqr() / noise).collect();
        let inverse = spectrum.iter().map(|v| v.conj() / (v.norm_sqr() + noise)).collect();
        Channel { taps, inverse, weight, single: gain / (1.0 - gain) }
    }
}

/// The symbols between the header of `f` and the next one, with neither header in them and their own echoes folded back,
/// the carrier's phase taken off as it went from one header to the other.
fn circular(h: &Header, f: &Frame, next: &Frame, ch: &Channel, frame: usize) -> Vec<Complex32> {
    let (ahead, after) = (h.ahead as isize, h.after as isize);
    let turn = (next.phase - f.phase) / frame as f64;
    // the phases belong to the middle of what the headers were measured from
    let middle = (h.after + h.len - h.ahead) as f64 / 2.0;
    let mut back = Complex64::from_polar(1.0, -(f.phase + turn * (h.len as f64 - h.ahead as f64 - middle)));
    let step = Complex64::from_polar(1.0, -turn);
    let mut out = vec![Complex32::default(); BODY];
    let b = BODY as isize;
    let from = h.len - h.ahead;
    for (i, v) in f.y[from..].iter().chain(&next.y[..h.after]).enumerate() {
        out[(i as isize - ahead).rem_euclid(b) as usize] += v * Complex32::new(back.re as f32, back.im as f32);
        back *= step;
    }
    for &(d, v) in &ch.taps {
        // the header before, as far as this echo carries it into the data, and the one after
        for n in -ahead..d.min(after) {
            out[n.rem_euclid(b) as usize] -= v * sent(h, (n - d + h.len as isize) as usize, f.turn);
        }
        for n in (d.max(-ahead))..after {
            out[n.rem_euclid(b) as usize] -= v * sent(h, (n - d) as usize, next.turn);
        }
    }
    out
}

// ---------- from cells to bits ----------

/// How many steps of a soft bit a log-likelihood ratio of one is.
const STEPS: f32 = 4.0;

/// The points of 32-QAM (figure 4), number b0 + 2·b1 + … + 16·b4, in units of half their spacing.
const QAM32: [(i8, i8); 32] = [
    (-1, -1), (-5, -3), (1, -1), (5, -3), (-3, -1), (-5, -1), (3, -1), (5, -1), (-1, 1), (-5, 3), (1, 1), (5, 3), (-3, 1), (-5, 1), (3, 1), (5, 1),
    (-1, -3), (-1, -5), (1, -3), (1, -5), (-3, -3), (-3, -5), (3, -3), (3, -5), (-1, 3), (-1, 5), (1, 3), (1, 5), (-3, 3), (-3, 5), (3, 3), (3, 5),
];

/// A cell's bits as log-likelihood ratios in steps, positive for 0: the lowest bit first, those of I before those of Q.
/// `w` is the signal to noise ratio.
fn demap(z: Complex32, w: f32, bits: usize, out: &mut Vec<i8>) {
    let mut put = |v: f32| out.push((v * STEPS).clamp(-127.0, 127.0) as i8);
    let w = w.min(400.0);
    match bits {
        1 | 2 => {
            let c = -2.0 * std::f32::consts::SQRT_2 * w;
            put(c * z.re);
            put(c * z.im);
        }
        4 => {
            // levels −3, −1, 1, 3 as 0, 1, 3, 2
            let u = 10f32.sqrt();
            let c = 4.0 * w / 10.0;
            for v in [z.re * u, z.im * u] {
                put(c * (v.abs() - 2.0));
                put(-c * v);
            }
        }
        6 => {
            // levels −7, −5… 7 as 0, 1, 3, 2, 6, 7, 5, 4
            let u = 42f32.sqrt();
            let c = 4.0 * w / 42.0;
            for v in [z.re * u, z.im * u] {
                put(c * ((v.abs() - 4.0).abs() - 2.0));
                put(c * (v.abs() - 4.0));
                put(-c * v);
            }
        }
        _ => {
            let u = 20f32.sqrt();
            let (re, im) = (z.re * u, z.im * u);
            let mut near = [[f32::MAX; 2]; 5];
            for (i, p) in QAM32.iter().enumerate() {
                let d = (re - p.0 as f32).powi(2) + (im - p.1 as f32).powi(2);
                for (b, n) in near.iter_mut().enumerate() {
                    let n = &mut n[i >> b & 1];
                    *n = n.min(d);
                }
            }
            for n in near {
                put((n[1] - n[0]) * w / 20.0);
            }
        }
    }
}

/// The NR code (appendix C): eight bits and the eight that go with them, the first bit the highest.
fn nr_parity(x: u8) -> u8 {
    let bit = |i: usize| x >> (7 - i) & 1;
    let mut parity = 0;
    let mut last = (x.count_ones() & 1) as u8;
    for i in 0..7 {
        let at = |j: usize| bit((i + j) % 7);
        let y = bit(7) ^ at(6) ^ at(0) ^ at(1) ^ at(3) ^ ((at(0) ^ at(4)) & (at(1) ^ at(2) ^ at(3) ^ at(5))) ^ ((at(1) ^ at(2)) & (at(3) ^ at(5)));
        parity |= y << (7 - i);
        last ^= y;
    }
    parity | last
}

/// Eight soft bits out of the sixteen that the NR code made of them: for each, the likeliest of the 256 words with a zero
/// there against the likeliest with a one.
fn nr_decode(soft: &[i8], out: &mut Vec<i8>) {
    static PARITY: OnceLock<[u8; 256]> = OnceLock::new();
    let parity = PARITY.get_or_init(|| std::array::from_fn(|i| nr_parity(i as u8)));
    // what the ones of each half of a word cost
    let (mut head, mut tail) = ([0i32; 256], [0i32; 256]);
    for v in 1..256usize {
        let (b, before) = (v.trailing_zeros() as usize, v & (v - 1));
        head[v] = head[before] + soft[7 - b] as i32;
        tail[v] = tail[before] + soft[15 - b] as i32;
    }
    let mut least = [[i32::MAX; 2]; 8];
    for v in 0..256usize {
        let cost = head[v] + tail[parity[v] as usize];
        for (b, l) in least.iter_mut().enumerate() {
            let l = &mut l[v >> (7 - b) & 1];
            *l = (*l).min(cost);
        }
    }
    out.extend(least.iter().map(|l| (l[1] - l[0]).clamp(-127, 127) as i8));
}

/// The branches of the time interleaver.
const BRANCHES: usize = 52;

/// The LDPC code's words, the part of them never sent, and the bits of a BCH word with and without its parity.
const WORD: usize = 59 * CIRCLE;
const CIRCLE: usize = 127;
const SENT: usize = WORD - 5;
const BCH: usize = 762;
const BCH_DATA: usize = 752;

/// Each parity check of an LDPC code, 127 at a time: (block of 127 bits, the bit of it in the first of the checks).
type Checks = &'static [&'static [(u8, u8)]];

/// The checks of a code, bit by bit.
fn checks(rate: usize) -> Vec<Vec<u32>> {
    let row = |r: &&'static [(u8, u8)], i: usize| r.iter().map(|&(b, s)| (b as usize * CIRCLE + (s as usize + i) % CIRCLE) as u32).collect();
    CODES[rate].iter().flat_map(|r| (0..CIRCLE).map(move |i| row(r, i))).collect()
}

/// The remainder of a BCH word by x¹⁰ + x³ + 1: nothing when it is whole.
fn bch_remainder(bits: impl Iterator<Item = u8>) -> u16 {
    bits.fold(0u16, |r, b| {
        let r = r << 1 | b as u16;
        if r & 0x400 != 0 { r ^ 0x409 } else { r }
    })
}

/// The scrambler's bytes for a frame: DVB's energy dispersal, from the same start (clause 4.3.1).
fn scrambler() -> &'static [u8] {
    static SEQ: OnceLock<Vec<u8>> = OnceLock::new();
    SEQ.get_or_init(|| {
        let mut st = 0xA9u16;
        (0..24 * PACKET)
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

struct Fec {
    rate: usize,
    decoder: Decoder,
}

impl Fec {
    fn new(rate: usize) -> Fec {
        Fec { rate, decoder: Decoder::from_checks(WORD, checks(rate)) }
    }

    /// Up to [`LANES`] codewords by their numbers, each as its packets: None for one that a BCH word of it does not bear out.
    fn words(&self, soft: &dyn Fn(usize) -> i8, numbers: &[usize]) -> Vec<Vec<Option<[u8; PACKET]>>> {
        let mut blocks: Vec<Vec<f32>> = numbers
            .iter()
            .map(|&k| {
                let mut b = vec![0f32; WORD];
                b[5..].iter_mut().enumerate().for_each(|(i, v)| *v = soft(k * SENT + i) as f32 / STEPS);
                b
            })
            .collect();
        let mut lanes: Vec<&mut [f32]> = blocks.iter_mut().map(Vec::as_mut_slice).collect();
        self.decoder.decode_lanes(&mut lanes, 40);
        let info = CODES[self.rate].len() * CIRCLE;
        blocks
            .iter()
            .map(|b| {
                b[info..]
                    .chunks_exact(2 * BCH)
                    .map(|two| {
                        let bit = |v: &f32| (*v < 0.0) as u8;
                        let whole = two.chunks_exact(BCH).all(|w| bch_remainder(w.iter().map(bit)) == 0);
                        whole.then(|| {
                            let mut p = [0u8; PACKET];
                            let bits = two.chunks_exact(BCH).flat_map(|w| &w[..BCH_DATA]);
                            bits.enumerate().for_each(|(i, v)| p[i / 8] |= bit(v) << (7 - i % 8));
                            p
                        })
                    })
                    .collect()
            })
            .collect()
    }
}

// ---------- a stretch of a channel ----------

/// The soft bits of a capture's frames in the order they were sent, and what they are.
struct Soft {
    lock: Lock,
    profile: Profile,
    frames: usize,
    bits: Vec<i8>,
    mer_db: f32,
    constellation: Option<Constellation>,
}

/// Frames the system information is read from, and the least it has to fit (1: all of it).
const READ: usize = 16;
const FITS: f32 = 0.35;

impl Receiver {
    /// Finds the frames, reads what they say of themselves and takes the bits out of all of them.
    fn soft(&mut self, x: &[Complex32], show: bool) -> Option<Soft> {
        let before = self.lock;
        let found = self.acquire(x).or_else(|| {
            // what was known of the channel may not hold any more
            self.lock = None;
            before.and_then(|_| self.acquire(x))
        });
        let mut lock = found?;
        let x = mixed(x, lock.cfo);
        let back = FftPlanner::new().plan_fft_inverse(BODY);
        // a frame's cells in their logical order, out of its FFT bins, `late` symbols later
        let cells = |mut c: Vec<Complex32>, multi: bool, late: isize| -> Vec<Complex32> {
            if late != 0 {
                let turn = TAU * late as f64 / BODY as f64;
                c.iter_mut().enumerate().for_each(|(k, v)| *v *= Complex32::from_polar(1.0, ((turn * k as f64) % TAU) as f32));
            }
            if multi {
                let scale = 1.0;
                bins().iter().map(|&b| c[b as usize] * scale).collect()
            } else {
                back.process(&mut c);
                c.iter_mut().for_each(|v| *v /= BODY as f32);
                c
            }
        };
        const LATE: isize = 3;
        let tries = (2 * LATE + 1) as usize;
        // the known cells of the first frames added up, for one carrier and for many, and for a header a few symbols off
        let mut sums = vec![[Complex32::default(); 36]; 2 * tries];
        // many carriers' known cells are too close together to tell that: the fourth powers of all the cells do, which for
        // every constellation lean one way unless a delay turns each carrier a little further than the last
        let mut fourth = vec![Complex32::default(); tries];
        let mut looked = 0;
        self.frames(&x, &mut lock.clone(), &mut |_, c, ch| {
            let gain = 1.0 / (1.0 + 1.0 / ch.single);
            for (i, s) in sums.iter_mut().enumerate() {
                let c = cells(c.clone(), i % 2 == 1, (i / 2) as isize - LATE);
                // a frame of carriers is as strong as one of symbols only after the transform's scale
                let scale = if i % 2 == 1 { 1.0 / (BODY as f32).sqrt() } else { 1.0 / gain };
                s.iter_mut().zip(known_at(i % 2 == 1)).for_each(|(s, at)| *s += c[at] * scale);
                if i % 2 == 1 {
                    fourth[i / 2] += c.iter().map(|v| (v * scale).powu(4)).sum::<Complex32>();
                }
            }
            looked += 1;
            looked < READ
        })?;
        let carriers_late = (0..tries).max_by(|&a, &b| fourth[a].norm_sqr().total_cmp(&fourth[b].norm_sqr()))?;
        let mut best = (0f32, None);
        for (i, s) in sums.iter().enumerate().filter(|(i, _)| i % 2 == 0 || i / 2 == carriers_late) {
            for p in Profile::all().filter(|p| p.multi == (i % 2 == 1)) {
                let known = p.known();
                let fit = s.iter().zip(known).map(|(v, k)| (v.re + v.im) * k).sum::<f32>() / 36.0 / looked as f32 * std::f32::consts::FRAC_1_SQRT_2;
                if fit > best.0 {
                    best = (fit, Some((p, (i / 2) as isize - LATE)));
                }
            }
        }
        let (fit, (profile, late)) = (best.0, best.1?);
        if fit < FITS {
            self.lock = None;
            return None;
        }
        lock.start += late as f64 * lock.step;
        while lock.start < SPAN as f64 {
            lock.start += (BODY + headers()[lock.header].len) as f64 * lock.step;
        }
        let bits = profile.bits();
        let most = (x.len() as f64 / lock.step) as usize / (BODY + 420) + 1;
        let mut soft: Vec<i8> = Vec::with_capacity(most * DATA * bits);
        let at = data_at(profile.multi);
        let bins = bins();
        let mut frames = 0;
        let (mut error, mut counted) = (0f64, 0u32);
        let mut seen: Vec<Complex32> = Vec::new();
        let mut sixteen: Vec<i8> = Vec::new();
        let scale = if profile.multi { 1.0 / (BODY as f32).sqrt() } else { 1.0 };
        self.frames(&x, &mut lock, &mut |_, c, ch| {
            let mut c = cells(c, profile.multi, 0);
            let gain = ch.single / (1.0 + ch.single);
            if profile.multi {
                // the division held faded carriers down: here each counts for itself, with its own weight
                c.iter_mut().zip(bins).for_each(|(v, &b)| *v *= scale * (1.0 + 1.0 / ch.weight[b as usize].max(1e-3)));
            } else {
                c.iter_mut().for_each(|v| *v /= gain);
            }
            for &i in at.iter().step_by(37) {
                error += (c[i] - profile.nearest(c[i])).norm_sqr() as f64;
                counted += 1;
            }
            if show && seen.len() < 6000 {
                seen.extend(at.iter().step_by(5).map(|&i| c[i]));
            }
            let weight = |i: usize| if profile.multi { ch.weight[bins[i] as usize] } else { ch.single };
            if bits == 1 {
                sixteen.clear();
                at.iter().for_each(|&i| demap(c[i], weight(i), 1, &mut sixteen));
                sixteen.chunks_exact(16).for_each(|s| nr_decode(s, &mut soft));
            } else {
                at.iter().for_each(|&i| demap(c[i], weight(i), bits, &mut soft));
            }
            frames += 1;
            true
        })?;
        (self.lock, self.profile) = (Some(lock), Some(profile));
        let mer_db = (-10.0 * (error / counted.max(1) as f64).max(1e-6).log10()) as f32;
        let constellation = show.then(|| constellation::measure(profile.shown(), 2, &seen, &profile.points())).flatten();
        Some(Soft { lock, profile, frames, bits: soft, mer_db, constellation })
    }

    /// The packets of the frames of `soft` that start before sample `limit`, group after group, until `sink` has enough.
    fn packets(&mut self, soft: &Soft, limit: f64, sink: &mut dyn FnMut(f64, Option<[u8; PACKET]>) -> bool) {
        let p = soft.profile;
        if self.fec.as_ref().is_none_or(|f| f.rate != p.rate()) {
            self.fec = Some(Fec::new(p.rate()));
        }
        let Some(fec) = &self.fec else { return };
        let long = (BODY + headers()[soft.lock.header].len) as f64 * soft.lock.step;
        let start = |f: f64| soft.lock.start + f * long;
        let last = soft.frames.saturating_sub(p.delay());
        let last = (0..last).take_while(|&f| start(f as f64) < limit).count();
        // bit n as it was before the interleaver: its cell's branch sent it so many rows later
        let (b, depth) = (p.bits(), p.depth());
        let bit = |n: usize| {
            let (cell, i) = (n / b, n % b);
            soft.bits[(cell + cell % BRANCHES * depth * BRANCHES) * b + i]
        };
        let group = p.group();
        let words = DATA * b * group / SENT;
        let per_group = words * [2, 3, 4][p.rate()];
        // with codewords two frames long, which of the frames they start in
        let mut first = 0;
        if group == 2 && last >= group + 1 {
            let good = |first: usize| {
                let of = |n: usize| bit(n + first * DATA * b);
                fec.words(&of, &(0..words).collect::<Vec<_>>()).iter().flatten().filter(|p| p.is_some()).count()
            };
            first = (good(1) > good(0)) as usize;
        }
        let of = |n: usize| bit(n + first * DATA * b);
        let total = (last.saturating_sub(first)) / group * words;
        let mut waiting: Vec<Option<[u8; PACKET]>> = Vec::new();
        let mut done = 0;
        for from in (0..total).step_by(LANES) {
            let numbers: Vec<usize> = (from..(from + LANES).min(total)).collect();
            waiting.extend(fec.words(&of, &numbers).into_iter().flatten());
            while waiting.len() >= per_group {
                // the scrambler starts anew with each frame: a frame's packets, or a group's when they are not whole in one
                let each = if per_group % group == 0 { per_group / group } else { per_group };
                for (i, w) in waiting.drain(..per_group).enumerate() {
                    let at = start((first + done * group) as f64 + i as f64 * group as f64 / per_group as f64);
                    let clear = w.map(|w| {
                        let with = |k: usize| -> [u8; PACKET] { std::array::from_fn(|j| w[j] ^ scrambler()[k * PACKET + j]) };
                        let a = with(i % each);
                        if a[0] == 0x47 || each == per_group { a } else { with(i) }
                    });
                    if !sink(at, clear.filter(|p| p[0] == 0x47)) {
                        return;
                    }
                }
                done += 1;
            }
        }
    }

    /// The packets of a stretch of the channel, each with the sample it begins at, as far as `limit`.
    pub fn stretch(&mut self, x: &[Complex32], limit: f64) -> Option<Stretch> {
        let soft = self.soft(x, false)?;
        let mut out = Stretch { mer_db: soft.mer_db, packets: Vec::new() };
        self.packets(&soft, limit, &mut |at, p| {
            out.packets.push((at, p));
            true
        });
        // a gap in the samples passes for a clock far off, which would spoil every stretch after this one
        if out.packets.iter().filter(|p| p.1.is_none()).count() * 4 > out.packets.len() {
            (self.lock, self.profile) = (None, None);
        }
        Some(out)
    }
}

impl Profile {
    /// The constellation's name on the card.
    fn shown(&self) -> &'static str {
        match self.bits() {
            1 | 2 => "qpsk",
            4 => "qam16",
            5 => "qam32",
            _ => "qam64",
        }
    }

    /// The point nearest to `z`.
    fn nearest(&self, z: Complex32) -> Complex32 {
        let (side, unit) = match self.bits() {
            4 => (3f32, 10f32.sqrt()),
            5 => (5.0, 20f32.sqrt()),
            6 => (7.0, 42f32.sqrt()),
            _ => (1.0, 2f32.sqrt()),
        };
        let level = |v: f32| (((v * unit + side) / 2.0).round() * 2.0 - side).clamp(-side, side);
        let (mut re, mut im) = (level(z.re), level(z.im));
        if self.bits() == 5 && re.abs() == 5.0 && im.abs() == 5.0 {
            // the corners of 32-QAM's square are empty
            if (z.re * unit).abs() > (z.im * unit).abs() { im = im.signum() * 3.0 } else { re = re.signum() * 3.0 }
        }
        Complex32::new(re, im) / unit
    }

    /// The points by their numbers, with a mean power of one.
    fn points(&self) -> Vec<Complex32> {
        let bits = self.bits().max(2);
        let axis = |v: usize| -> f32 {
            let n = bits / 2;
            let label = v & ((1 << n) - 1);
            let level = (0..1usize << n).find(|l| l ^ l >> 1 == label).unwrap_or(0);
            2.0 * level as f32 - ((1 << n) - 1) as f32
        };
        let scale = 1.0 / [2f32, 10.0, 20.0, 42.0][bits - if bits == 2 { 2 } else { 3 }].sqrt();
        (0..1usize << bits)
            .map(|v| if bits == 5 { Complex32::new(QAM32[v].0 as f32, QAM32[v].1 as f32) } else { Complex32::new(axis(v), axis(v >> (bits / 2))) } * scale)
            .collect()
    }
}

/// The data of the DTMB signal at the centre of a capture at 8/7 of the channel's width, `fs`: at most `most` packets, or
/// until every service has its name.
pub(crate) fn read(x: &[Complex32], fs: f64, most: usize) -> Option<(Data, Option<Constellation>)> {
    let mut r = Receiver::default();
    let soft = r.soft(x, true)?;
    let p = soft.profile;
    let frame_s = (BODY + headers()[soft.lock.header].len) as f64 / (fs * SYMBOLS_PER_SAMPLE);
    let mut demux = Demux::of_dtmb();
    let (mut good, mut bad) = (0u32, 0u32);
    r.packets(&soft, f64::MAX, &mut |_, packet| {
        match packet {
            Some(p) => {
                good += 1;
                demux.push(&p);
            }
            None => bad += 1,
        }
        // where nothing comes out of the codes there is no point in going on
        ((good + bad) as usize) < most && !demux.complete() && (good > 0 || bad < 200)
    });
    let data = Data {
        carriers: if p.multi { BODY as u16 } else { 1 },
        constellation: p.constellation(),
        code_rate: ["0.4", "0.6", "0.8"][p.rate()],
        interleaver: p.delay() as u16,
        mer_db: soft.mer_db,
        bitrate_mbps: ((p.packets() * PACKET * 8) as f64 / frame_s / 1e6) as f32,
        packets: good,
        bad_packets: bad,
        ts: demux.summary(),
    };
    Some((data, soft.constellation))
}

/// The parity checks of the three codes (appendix A), as circulant blocks of 127.
const CODES: [Checks; 3] = [
    &[
        &[(32, 67), (33, 41), (34, 21), (35, 74), (43, 3), (51, 13), (53, 117)],
        &[(1, 1), (33, 67), (34, 41), (35, 21), (47, 29), (51, 92), (55, 23), (58, 79)],
        &[(1, 32), (2, 1), (34, 67), (35, 41), (45, 3), (50, 34), (55, 117), (57, 68)],
        &[(1, 104), (2, 32), (3, 1), (35, 67), (42, 115), (52, 84), (55, 28), (58, 68)],
        &[(2, 104), (3, 32), (4, 1), (39, 53), (48, 62), (51, 12), (55, 13), (57, 117)],
        &[(3, 104), (4, 32), (5, 1), (36, 67), (49, 62), (50, 102), (55, 92), (58, 117)],
        &[(4, 104), (5, 32), (6, 1), (38, 41), (49, 3), (50, 62), (56, 92), (57, 13)],
        &[(5, 104), (6, 32), (7, 1), (42, 53), (48, 122), (51, 62), (54, 12), (58, 13)],
        &[(6, 104), (7, 32), (8, 1), (41, 21), (43, 53), (50, 8), (55, 12), (58, 92)],
        &[(0, 126), (7, 104), (8, 32), (9, 1), (49, 78), (53, 62), (54, 102), (56, 12)],
        &[(8, 104), (9, 32), (10, 1), (36, 126), (46, 110), (51, 122), (53, 3)],
        &[(9, 104), (10, 32), (11, 1), (39, 81), (43, 41), (52, 122), (53, 8)],
        &[(10, 104), (11, 32), (12, 1), (40, 81), (46, 74), (49, 70), (53, 122), (58, 29)],
        &[(11, 104), (12, 32), (13, 1), (41, 81), (47, 74), (50, 70), (55, 8), (57, 62)],
        &[(12, 104), (13, 32), (14, 1), (40, 126), (47, 21), (51, 70), (54, 78), (56, 8)],
        &[(13, 104), (14, 32), (15, 1), (42, 60), (45, 66), (51, 110), (54, 115)],
        &[(14, 104), (15, 32), (16, 1), (37, 116), (44, 81), (51, 53), (55, 115), (56, 78)],
        &[(0, 40), (15, 104), (16, 32), (17, 1), (46, 42), (50, 21), (54, 70), (58, 122)],
        &[(16, 104), (17, 32), (18, 1), (36, 40), (49, 67), (50, 41), (54, 110), (57, 115)],
        &[(17, 104), (18, 32), (19, 1), (41, 16), (48, 42), (50, 67), (55, 110), (57, 17)],
        &[(0, 18), (18, 104), (19, 32), (20, 1), (44, 2), (52, 41), (56, 110), (57, 70)],
        &[(19, 104), (20, 32), (21, 1), (37, 69), (49, 81), (50, 42), (53, 41), (56, 53)],
        &[(20, 104), (21, 32), (22, 1), (38, 69), (48, 126), (52, 66), (53, 67), (57, 53)],
        &[(21, 104), (22, 32), (23, 1), (39, 69), (43, 24), (52, 42), (54, 67), (56, 21)],
        &[(22, 104), (23, 32), (24, 1), (38, 89), (49, 31), (50, 126), (56, 41)],
        &[(23, 104), (24, 32), (25, 1), (38, 48), (49, 2), (52, 60), (53, 81), (56, 67)],
        &[(24, 104), (25, 32), (26, 1), (40, 89), (46, 24), (51, 31), (54, 81), (57, 67)],
        &[(25, 104), (26, 32), (27, 1), (40, 48), (44, 22), (51, 2), (54, 60), (58, 67)],
        &[(26, 104), (27, 32), (28, 1), (42, 89), (44, 69), (52, 2), (55, 60), (58, 66)],
        &[(27, 104), (28, 32), (29, 1), (36, 93), (45, 69), (52, 63), (53, 2), (57, 81)],
        &[(28, 104), (29, 32), (30, 1), (41, 120), (49, 57), (50, 24), (53, 63), (58, 81)],
        &[(29, 104), (30, 32), (31, 1), (37, 105), (49, 40), (51, 24), (54, 63), (57, 126)],
        &[(30, 104), (31, 32), (32, 1), (39, 93), (45, 48), (52, 24), (55, 63), (58, 126)],
        &[(31, 104), (32, 32), (33, 1), (37, 90), (49, 69), (52, 57), (54, 116), (56, 63)],
        &[(0, 0), (32, 104), (33, 32), (34, 1), (47, 48), (52, 40), (53, 57), (56, 16)],
    ],
    &[
        &[(20, 24), (21, 116), (22, 16), (28, 81), (31, 67), (35, 53), (45, 102), (47, 12), (51, 13), (53, 117), (56, 65), (57, 79)],
        &[(0, 1), (21, 24), (22, 116), (26, 31), (30, 42), (36, 53), (45, 62), (48, 12), (49, 34), (54, 117), (55, 23), (57, 65), (58, 79)],
        &[(0, 32), (1, 1), (22, 24), (23, 116), (30, 81), (38, 110), (43, 122), (48, 29), (51, 84), (54, 28), (56, 23), (57, 68), (58, 65)],
        &[(0, 104), (1, 32), (2, 1), (27, 2), (34, 67), (40, 70), (44, 122), (46, 3), (49, 29), (53, 92), (55, 28), (56, 117)],
        &[(1, 104), (2, 32), (3, 1), (28, 2), (30, 126), (38, 74), (45, 122), (47, 3), (50, 29), (54, 92), (55, 13), (57, 117), (58, 23)],
        &[(2, 104), (3, 32), (4, 1), (28, 63), (34, 42), (41, 110), (45, 78), (49, 62), (50, 102), (52, 12), (54, 84), (56, 13), (57, 28)],
        &[(3, 104), (4, 32), (5, 1), (27, 116), (33, 60), (38, 41), (45, 115), (48, 8), (51, 102), (53, 12), (55, 84), (56, 92), (58, 28)],
        &[(4, 104), (5, 32), (6, 1), (24, 22), (29, 16), (36, 42), (46, 115), (47, 78), (50, 3), (54, 12), (56, 84), (57, 92), (58, 13)],
        &[(5, 104), (6, 32), (7, 1), (24, 69), (31, 63), (37, 42), (43, 53), (48, 78), (51, 3), (54, 29), (55, 12), (57, 84)],
        &[(6, 104), (7, 32), (8, 1), (26, 22), (35, 126), (36, 60), (41, 41), (49, 78), (50, 122), (52, 3), (55, 29), (56, 12), (58, 84)],
        &[(7, 104), (8, 32), (9, 1), (29, 57), (32, 16), (37, 60), (44, 74), (46, 110), (49, 115), (54, 62), (55, 102), (57, 12), (58, 34)],
        &[(8, 104), (9, 32), (10, 1), (25, 89), (32, 116), (38, 60), (43, 41), (47, 110), (50, 115), (54, 3), (56, 102), (57, 29), (58, 12)],
        &[(9, 104), (10, 32), (11, 1), (27, 18), (33, 116), (37, 31), (45, 21), (47, 53), (51, 115), (53, 122), (56, 62), (57, 102), (58, 29)],
        &[(10, 104), (11, 32), (12, 1), (28, 18), (31, 40), (39, 126), (42, 42), (46, 21), (52, 115), (53, 78), (55, 8), (56, 3), (58, 102)],
        &[(11, 104), (12, 32), (13, 1), (24, 124), (30, 69), (39, 31), (43, 42), (47, 21), (51, 70), (54, 78), (55, 122), (56, 8), (58, 62)],
        &[(12, 104), (13, 32), (14, 1), (29, 89), (33, 40), (35, 24), (42, 60), (46, 67), (50, 53), (53, 17), (55, 78), (57, 8), (58, 3)],
        &[(13, 104), (14, 32), (15, 1), (25, 5), (35, 57), (39, 63), (42, 126), (46, 66), (49, 21), (53, 70), (54, 17), (57, 122), (58, 8)],
        &[(14, 104), (15, 32), (16, 1), (25, 83), (33, 69), (37, 24), (44, 60), (47, 66), (52, 53), (54, 70), (55, 17), (56, 115), (58, 122)],
        &[(15, 104), (16, 32), (17, 1), (27, 5), (31, 48), (39, 116), (41, 63), (49, 67), (52, 74), (54, 110), (55, 70), (56, 17), (58, 78)],
        &[(16, 104), (17, 32), (18, 1), (29, 124), (32, 48), (36, 22), (42, 63), (48, 42), (50, 67), (54, 53), (55, 110), (57, 17), (58, 115)],
        &[(17, 104), (18, 32), (19, 1), (23, 101), (34, 89), (40, 24), (44, 2), (46, 126), (51, 67), (54, 74), (55, 53), (56, 110), (57, 70)],
        &[(18, 104), (19, 32), (20, 1), (26, 47), (34, 48), (40, 57), (45, 2), (48, 60), (52, 67), (54, 21), (55, 74), (56, 53), (57, 110)],
        &[(19, 104), (20, 32), (21, 1), (23, 0), (32, 124), (40, 40), (41, 57), (48, 126), (52, 66), (54, 41), (55, 21), (56, 74), (57, 53)],
    ],
    &[
        &[(8, 83), (9, 5), (10, 124), (11, 120), (15, 18), (17, 22), (19, 57), (24, 2), (26, 126), (29, 42), (32, 41), (33, 21), (38, 17), (39, 115), (42, 8), (46, 29), (49, 84), (50, 92), (51, 13), (52, 28), (53, 117), (54, 23), (55, 68), (56, 65), (57, 79), (58, 114)],
        &[(0, 1), (9, 83), (10, 5), (13, 113), (14, 48), (18, 22), (20, 57), (22, 116), (26, 31), (29, 81), (31, 66), (35, 74), (37, 110), (40, 115), (41, 78), (45, 62), (48, 12), (49, 34), (50, 84), (51, 92), (52, 13), (53, 28), (54, 117), (55, 23), (56, 68), (57, 65), (58, 79)],
        &[(0, 32), (1, 1), (10, 83), (11, 5), (15, 48), (19, 22), (22, 24), (24, 16), (25, 63), (28, 126), (30, 81), (35, 21), (38, 110), (41, 115), (44, 8), (45, 3), (48, 29), (49, 12), (50, 34), (51, 84), (52, 92), (53, 13), (54, 28), (55, 117), (56, 23), (57, 68), (58, 65)],
        &[(0, 104), (1, 32), (2, 1), (12, 5), (15, 113), (16, 48), (20, 22), (23, 24), (25, 16), (28, 31), (30, 60), (35, 41), (36, 21), (41, 17), (43, 78), (46, 3), (47, 62), (49, 29), (50, 12), (51, 34), (52, 84), (53, 92), (54, 13), (55, 28), (56, 117), (57, 23), (58, 68)],
        &[(1, 104), (2, 32), (3, 1), (11, 93), (16, 113), (17, 48), (21, 22), (24, 24), (26, 16), (29, 31), (31, 60), (35, 67), (36, 41), (40, 110), (43, 115), (46, 8), (47, 3), (49, 102), (50, 29), (51, 12), (52, 34), (53, 84), (54, 92), (55, 13), (56, 28), (57, 117), (58, 23)],
        &[(2, 104), (3, 32), (4, 1), (12, 93), (15, 124), (17, 113), (21, 69), (22, 22), (27, 16), (28, 63), (32, 60), (34, 42), (37, 41), (40, 53), (43, 17), (44, 115), (48, 3), (49, 62), (50, 102), (51, 29), (52, 12), (53, 34), (54, 84), (55, 92), (56, 13), (57, 28), (58, 117)],
        &[(3, 104), (4, 32), (5, 1), (12, 105), (14, 83), (19, 48), (20, 89), (23, 22), (25, 57), (30, 2), (32, 126), (34, 81), (38, 41), (39, 21), (42, 110), (44, 17), (49, 3), (50, 62), (51, 102), (52, 29), (53, 12), (54, 34), (55, 84), (56, 92), (57, 13), (58, 28)],
        &[(4, 104), (5, 32), (6, 1), (13, 105), (14, 93), (18, 120), (21, 89), (23, 69), (25, 40), (27, 24), (32, 31), (34, 60), (37, 66), (40, 21), (42, 53), (45, 17), (49, 8), (50, 3), (51, 62), (52, 102), (53, 29), (54, 12), (55, 34), (56, 84), (57, 92), (58, 13)],
        &[(5, 104), (6, 32), (7, 1), (13, 47), (16, 83), (18, 124), (21, 48), (23, 18), (27, 57), (28, 24), (31, 63), (33, 31), (36, 81), (38, 66), (43, 53), (44, 110), (48, 78), (49, 122), (50, 8), (51, 3), (52, 62), (53, 102), (54, 29), (55, 12), (56, 34), (57, 84), (58, 92)],
        &[(6, 104), (7, 32), (8, 1), (13, 90), (14, 47), (18, 5), (19, 124), (24, 18), (27, 40), (29, 24), (31, 16), (33, 2), (36, 60), (39, 66), (41, 41), (46, 70), (47, 17), (49, 78), (50, 122), (51, 8), (52, 3), (53, 62), (54, 102), (55, 29), (56, 12), (57, 34), (58, 84)],
        &[(7, 104), (8, 32), (9, 1), (12, 30), (16, 105), (17, 93), (20, 124), (22, 113), (26, 69), (30, 24), (33, 63), (34, 2), (37, 60), (39, 42), (42, 41), (45, 53), (47, 70), (49, 115), (50, 78), (51, 122), (52, 8), (53, 3), (54, 62), (55, 102), (56, 29), (57, 12), (58, 34)],
    ],
];

// ---------- the transmitter (tests and the demo) ----------

/// A made-up transport stream through every step the other way, as symbols.
pub mod synth {
    use super::*;
    use rustfft::Fft;

    /// The LDPC code's parity bits out of its information bits.
    struct Encoder {
        parity: usize,
        /// For each parity bit that the checks fix, its place and the information bits it is the sum of.
        rows: Vec<(usize, Vec<u64>)>,
    }

    impl Encoder {
        /// The checks solved for the parity bits, by elimination.
        fn new(rate: usize) -> Encoder {
            let parity = CODES[rate].len() * CIRCLE;
            let words = WORD.div_ceil(64);
            let mut m: Vec<Vec<u64>> = checks(rate)
                .iter()
                .map(|c| {
                    let mut r = vec![0u64; words];
                    c.iter().for_each(|&v| r[v as usize / 64] ^= 1 << (v % 64));
                    r
                })
                .collect();
            let has = |r: &[u64], c: usize| r[c / 64] >> (c % 64) & 1 == 1;
            let (mut done, mut places) = (0, Vec::new());
            for c in 0..parity {
                let Some(p) = (done..m.len()).find(|&i| has(&m[i], c)) else { continue };
                m.swap(done, p);
                let pivot = m[done].clone();
                for (i, r) in m.iter_mut().enumerate() {
                    if i != done && has(r, c) {
                        r[c / 64..].iter_mut().zip(&pivot[c / 64..]).for_each(|(a, b)| *a ^= b);
                    }
                }
                places.push(c);
                done += 1;
            }
            let info = |r: &[u64]| {
                let mut out = vec![0u64; (WORD - parity).div_ceil(64)];
                (parity..WORD).filter(|&c| has(r, c)).for_each(|c| out[(c - parity) / 64] |= 1 << ((c - parity) % 64));
                out
            };
            Encoder { parity, rows: places.into_iter().zip(&m).map(|(c, r)| (c, info(r))).collect() }
        }

        fn encode(&self, info: &[u8]) -> Vec<u8> {
            let mut packed = vec![0u64; info.len().div_ceil(64)];
            info.iter().enumerate().for_each(|(i, &b)| packed[i / 64] |= (b as u64) << (i % 64));
            let mut out = vec![0u8; self.parity];
            for (c, r) in &self.rows {
                out[*c] = (r.iter().zip(&packed).map(|(a, b)| (a & b).count_ones()).sum::<u32>() & 1) as u8;
            }
            out.extend_from_slice(info);
            out
        }
    }

    /// `n` samples `step` symbols apart from the pulses of `symbols`, the first one at the first of them.
    pub fn shape(symbols: &[Complex32], step: f64, n: usize) -> Vec<Complex32> {
        const REACH: isize = 24;
        const FINE: usize = 512;
        let table: Vec<f32> = (0..=(REACH as usize + 1) * FINE).map(|i| crate::atsc::rrc(i as f64 / FINE as f64, 1.0, ROLL_OFF) as f32).collect();
        (0..n)
            .map(|i| {
                let t = i as f64 * step;
                let c = t.floor() as isize;
                ((c - REACH + 1).max(0)..(c + REACH + 1).min(symbols.len() as isize))
                    .map(|k| symbols[k as usize] * table[((k as f64 - t).abs() * FINE as f64).round() as usize])
                    .sum()
            })
            .collect()
    }

    /// The header of the `n`th frame: the short ones start a little further round their ring to one side and the other.
    pub fn header(kind: usize, n: usize) -> Vec<Complex32> {
        let h = &headers()[kind];
        let l = h.ring.len();
        let k = n % (l / 2 - 20);
        let turn = if !h.turns { 0 } else if k % 2 == 1 { k.div_ceil(2) } else { (l - k / 2) % l };
        (0..h.len).map(|i| sent(h, i, turn)).collect()
    }

    /// A DTMB station: its frames one after another, a symbol at a time.
    pub struct Source {
        mux: mpeg_ts::synth::Mux,
        kind: usize,
        profile: Profile,
        encoder: Encoder,
        /// What each branch of the interleaver holds: points, or bits where the NR code comes after it.
        branches: Vec<VecDeque<u8>>,
        waiting: VecDeque<u8>,
        points: Vec<Complex32>,
        at: Vec<usize>,
        back: Arc<dyn Fft<f32>>,
        frame: usize,
    }

    impl Source {
        /// `header`: 420, 595 or 945 symbols; `bits` a symbol carries: 1 (4-QAM with NR), 2, 4, 5 or 6; `rate`: 0, 1, 2 for
        /// 0.4, 0.6, 0.8. None for a pair that the standard does not have.
        pub fn new(mux: mpeg_ts::synth::Mux, header: usize, multi: bool, bits: u8, rate: u8, long: bool) -> Option<Source> {
            let mode = MODES.iter().position(|&m| m == (bits, rate))?;
            let profile = Profile { multi, mode, long };
            Some(Source {
                mux,
                kind: headers().iter().position(|h| h.len == header)?,
                profile,
                encoder: Encoder::new(rate as usize),
                branches: (0..BRANCHES).map(|j| (0..j * profile.depth()).map(|i| ((i * 7 + j * 3) % (1 << bits)) as u8).collect()).collect(),
                waiting: VecDeque::new(),
                points: profile.points(),
                at: data_at(multi),
                back: FftPlanner::new().plan_fft_inverse(BODY),
                frame: 0,
            })
        }

        /// Packets a second for a channel `width_hz` wide.
        pub fn packets_per_s(&self, width_hz: f64) -> f64 {
            width_hz * 8.0 / 7.0 * SYMBOLS_PER_SAMPLE / (BODY + headers()[self.kind].len) as f64 * self.profile.packets() as f64
        }

        /// As many frames as hold whole codewords: their bits.
        fn fill(&mut self) {
            let (p, per_word) = (self.profile, [2, 3, 4][self.profile.rate()]);
            let packets = p.packets() * p.group();
            // the scrambler starts anew with each frame, or with the codeword that is two frames long
            let each = if packets % p.group() == 0 { packets / p.group() } else { packets };
            let mut data = Vec::new();
            for i in 0..packets {
                let k = i % each;
                data.extend(self.mux.packet().iter().zip(&scrambler()[k * PACKET..]).map(|(a, b)| a ^ b));
            }
            for word in data.chunks_exact(per_word * PACKET) {
                let bits: Vec<u8> = word.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
                let mut info = Vec::new();
                for m in bits.chunks_exact(BCH_DATA) {
                    let r = bch_remainder(m.iter().copied().chain([0; BCH - BCH_DATA]));
                    info.extend_from_slice(m);
                    info.extend((0..BCH - BCH_DATA).rev().map(|i| (r >> i & 1) as u8));
                }
                self.waiting.extend(&self.encoder.encode(&info)[5..]);
            }
        }

        /// The next frame's symbols: its header and the 3780 after it.
        pub fn frame(&mut self) -> Vec<Complex32> {
            let bits = self.profile.bits();
            while self.waiting.len() < DATA * bits {
                self.fill();
            }
            let cells: Vec<u8> = (0..DATA)
                .map(|i| {
                    let v = (0..bits).fold(0, |v, b| v | self.waiting.pop_front().unwrap_or(0) << b);
                    let branch = &mut self.branches[i % BRANCHES];
                    branch.push_back(v);
                    branch.pop_front().unwrap_or(0)
                })
                .collect();
            let points: Vec<Complex32> = if bits == 1 {
                let words = cells.chunks_exact(8).map(|b| b.iter().fold(0u8, |v, b| v << 1 | b & 1));
                let coded: Vec<u8> = words.flat_map(|w| [w, nr_parity(w)]).flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect();
                coded.chunks_exact(2).map(|b| self.points[(b[0] | b[1] << 1) as usize]).collect()
            } else {
                cells.iter().map(|&v| self.points[v as usize]).collect()
            };
            let mut body = vec![Complex32::default(); BODY];
            let known = known_at(self.profile.multi).into_iter().zip(self.profile.known().map(|s| Complex32::new(s, s) * std::f32::consts::FRAC_1_SQRT_2));
            for (i, v) in self.at.iter().copied().zip(points).chain(known) {
                body[if self.profile.multi { bins()[i] as usize } else { i }] = v;
            }
            if self.profile.multi {
                self.back.process(&mut body);
                body.iter_mut().for_each(|v| *v /= (BODY as f32).sqrt());
            }
            let mut out = header(self.kind, self.frame);
            out.extend(body);
            self.frame += 1;
            out
        }

        /// `seconds` of it in a capture at 8/7 of 8 MHz.
        pub fn signal(&mut self, seconds: f64) -> Vec<Complex32> {
            let n = (seconds * 64e6 / 7.0) as usize;
            let mut s = Vec::new();
            while (s.len() as f64) < n as f64 * SYMBOLS_PER_SAMPLE + 30.0 {
                s.extend(self.frame());
            }
            shape(&s, SYMBOLS_PER_SAMPLE, n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbt::synth::received;

    const FS: f64 = 64e6 / 7.0;

    #[test]
    fn the_nr_code_is_the_standard_s() {
        // lines of appendix C
        for (x, y) in [(0x00, 0x00), (0x01, 0xFE), (0x02, 0x97), (0x10, 0xB9), (0x18, 0x36), (0x1F, 0xD6), (0x22, 0xAA), (0x24, 0xB4)] {
            assert_eq!(nr_parity(x), y, "{x:02X}");
        }
    }

    #[test]
    fn carriers_and_cells_have_their_places() {
        let mut b = bins().to_vec();
        b.sort_unstable();
        assert!(b.iter().enumerate().all(|(i, &v)| i == v as usize));
        assert_eq!((data_at(true).len(), data_at(false).len()), (DATA, DATA));
        assert_eq!(checks(0).len() + checks(1).len() + checks(2).len(), (35 + 23 + 11) * CIRCLE);
    }

    #[test]
    fn names_through_echoes_noise_an_error_and_drift() {
        let mux = mpeg_ts::synth::Mux::example_dvbt;
        // (header, carriers, bits, rate, long, noise, frequency error, clock error)
        let cases = [
            (945, true, 2, 0, true, 0.25, -8_500.0, 13.0),
            (595, false, 2, 2, true, 0.12, 14_300.0, -21.0),
            (420, true, 6, 1, false, 0.03, 5_100.0, 35.0),
            (420, false, 4, 1, false, 0.06, -21_000.0, -9.0),
            (945, true, 4, 2, false, 0.05, 600.0, 2.0),
            (595, true, 5, 2, false, 0.03, 9_000.0, 11.0),
            (945, false, 1, 2, false, 0.3, -3_000.0, 7.0),
        ];
        for (header, multi, bits, rate, long, noise, cfo, ppm) in cases {
            let what = format!("PN{header} {multi} {bits} {rate}");
            let mut source = synth::Source::new(mux(), header, multi, bits, rate, long).unwrap();
            let seconds = if long { 0.5 } else { 0.25 };
            let mut x = source.signal(seconds + 0.02);
            // echoes 1.6 µs and 7.7 µs late, and one a little early
            for i in (70..x.len() - 9).rev() {
                x[i] = x[i] + x[i - 15] * Complex32::new(0.25, -0.2) + x[i - 70] * Complex32::new(-0.1, 0.15);
            }
            let x = &received(&x, FS, cfo, ppm, noise, 5)[12_345..];
            let (d, _) = read(x, FS, usize::MAX).unwrap_or_else(|| panic!("{what}: nothing"));
            let (carriers, delay) = (if multi { 3780 } else { 1 }, if long { 510 } else { 170 });
            assert_eq!((d.carriers, d.interleaver, d.code_rate), (carriers, delay, ["0.4", "0.6", "0.8"][rate as usize]), "{what}");
            let names: Vec<_> = d.ts.services.iter().filter_map(|s| s.name.as_deref()).collect();
            assert_eq!(names, ["Demo One", "Demo Kids", "Demo FM"], "{what}: {d:?}");
            assert!(d.packets > 100 && d.bad_packets == 0 && d.ts.errors == 0, "{what}: {d:?}");
        }
    }

    #[test]
    fn stretches_that_overlap_give_every_packet_once() {
        let mut source = synth::Source::new(mpeg_ts::synth::Mux::example_dvbt(), 945, true, 4, 1, false).unwrap();
        let x = received(&source.signal(0.62), FS, 4_000.0, 18.0, 0.04, 9);
        let whole = Receiver::default().stretch(&x, f64::MAX).unwrap();
        let mut r = Receiver::default();
        let (step, over) = ((0.2 * FS) as usize, (0.13 * FS) as usize);
        let mut joined: Vec<(f64, [u8; PACKET])> = Vec::new();
        for k in 0..2 {
            let s = r.stretch(&x[k * step..(k + 1) * step + over], (step + 10_000) as f64).unwrap();
            for (at, p) in s.packets {
                let at = at + (k * step) as f64;
                if joined.last().is_none_or(|l| at > l.0 + 500.0) {
                    joined.push((at, p.expect("whole")));
                }
            }
        }
        let same = joined.iter().zip(&whole.packets).filter(|(a, b)| Some(a.1) == b.1).count();
        assert!(joined.len() > 1500 && same == joined.len(), "{} of {}", same, joined.len());
    }
}
