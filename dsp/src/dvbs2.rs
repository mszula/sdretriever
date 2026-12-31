//! DVB-S2 from symbols to base-band frames (ETSI EN 302 307-1); `dvbs.rs` finds the carrier and brings its symbols here.
//!
//! A physical layer frame begins with a header of 90 symbols in π/2-BPSK: 26 that are always the same, and 64 that say
//! in seven bits which modulation and code rate the frame has, how long it is and whether pilots interrupt it. The turn
//! from each symbol to the next one is known for most of a header whatever the carrier's frequency, so a sum over them
//! finds it before anything is known about the carrier. One header says where the next begins, and a row of them gives
//! the frequency, the phase at each, and how strong the noise is, as their symbols are known. Between two headers a loop
//! follows the phase forwards and another one backwards; where both kept their footing their mean is taken, and where
//! one slipped, the other's. Then the scrambling comes off, the symbols become log-likelihood ratios, LDPC corrects them
//! and BCH checks what came out. The base-band frame inside says what it carries: a transport stream, or other data
//! (generic streams), which is only named.

use std::f32::consts::{FRAC_1_SQRT_2, PI, TAU};
use std::sync::{Arc, OnceLock};

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::dvb_fec::{self, Code, Decoder, LANES};
use crate::dvbs2_tables::{NORMAL, RATES, SHORT};

/// Symbols of a header and of a slot, and of a block of pilots, which follows every 16th slot.
pub const SLOT: usize = 90;
const PILOTS: usize = 36;
const BETWEEN: usize = 16 * SLOT;
/// The longest frame there is: QPSK in 360 slots, with pilots.
pub const LONGEST: usize = SLOT + 360 * SLOT + 22 * PILOTS;

/// The start of a frame, 26 bits (clause 5.5.2.1), and what the signalling after it is scrambled with (5.5.2.4).
const SOF: u32 = 0x18D_2E82;
const PLS_SCRAMBLE: u64 = 0x719D_83C9_5342_2DFA;

/// Bits a symbol and the code rate (its place in [`RATES`]) of each MODCOD (table 12); 0 is the empty frame.
const MODCODS: [(u8, u8); 29] = [
    (0, 0),
    (2, 0), (2, 1), (2, 2), (2, 3), (2, 4), (2, 5), (2, 6), (2, 7), (2, 8), (2, 9), (2, 10),
    (3, 4), (3, 5), (3, 6), (3, 8), (3, 9), (3, 10),
    (4, 5), (4, 6), (4, 7), (4, 8), (4, 9), (4, 10),
    (5, 6), (5, 7), (5, 8), (5, 9), (5, 10),
];

/// What a frame's header says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub modcod: u8,
    pub short: bool,
    pub pilots: bool,
}

impl Mode {
    /// From the seven bits of the signalling.
    fn new(pls: u8) -> Mode {
        Mode { modcod: pls >> 2, short: pls >> 1 & 1 == 1, pilots: pls & 1 == 1 }
    }

    fn pls(self) -> u8 {
        self.modcod << 2 | (self.short as u8) << 1 | self.pilots as u8
    }

    fn entry(self) -> Option<(usize, usize)> {
        MODCODS.get(self.modcod as usize).filter(|m| m.0 > 0).map(|m| (m.0 as usize, m.1 as usize))
    }

    /// Bits a symbol; none for an empty frame and the numbers DVB-S2 left free.
    pub fn bits(self) -> Option<usize> {
        self.entry().map(|m| m.0)
    }

    pub fn modulation(self) -> &'static str {
        ["", "", "QPSK", "8PSK", "16APSK", "32APSK"][self.bits().unwrap_or(0)]
    }

    pub fn code_rate(self) -> &'static str {
        self.entry().map_or("", |m| RATES[m.1])
    }

    /// Bits of the stream in a frame: what BCH leaves, without the base-band header.
    pub fn useful_bits(self) -> usize {
        self.code().map_or(0, |c| c.kbch - 80)
    }

    fn code(self) -> Option<&'static Code> {
        let rate = self.entry()?.1;
        if self.short { SHORT.get(rate) } else { NORMAL.get(rate) }
    }

    /// Symbols of data in the frame, and the blocks of pilots among them.
    fn data(self) -> (usize, usize) {
        match self.bits() {
            Some(b) => {
                let slots = if self.short { 16_200 } else { 64_800 } / b / SLOT;
                (slots * SLOT, if self.pilots { (slots - 1) / 16 } else { 0 })
            }
            None => (36 * SLOT, 0),
        }
    }

    /// Symbols from this frame's start to the next one's.
    pub fn len(self) -> usize {
        let (data, blocks) = self.data();
        SLOT + data + blocks * PILOTS
    }
}

/// The header of a frame, as its signalling bits number them.
fn header(pls: u8) -> [Complex32; SLOT] {
    // the first six bits through a (32,6) code; the last one says whether each coded bit comes twice or turned over
    let word = |i: usize| (0..5).fold(pls >> 1 & 1, |v, r| v ^ (pls >> (6 - r) & 1) & (i >> r & 1) as u8);
    std::array::from_fn(|k| {
        let bit = match k.checked_sub(26) {
            None => (SOF >> (25 - k) & 1) as u8,
            Some(p) => word(p / 2) ^ (pls & 1) & (p & 1) as u8 ^ (PLS_SCRAMBLE >> (63 - p) & 1) as u8,
        };
        let v = Complex32::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2) * (1.0 - 2.0 * bit as f32);
        if k % 2 == 0 { v } else { v * Complex32::i() }
    })
}

/// All 128 headers, and the turns from each of their symbols to the next, conjugate.
fn headers() -> &'static [([Complex32; SLOT], [Complex32; SLOT - 1])] {
    static H: OnceLock<Vec<([Complex32; SLOT], [Complex32; SLOT - 1])>> = OnceLock::new();
    H.get_or_init(|| {
        (0..128)
            .map(|p| {
                let h = header(p);
                (h, std::array::from_fn(|k| h[k + 1].conj() * h[k]))
            })
            .collect()
    })
}

/// The quarter turns each symbol after a header was scrambled by (clause 5.5.4), with the default code number 0.
fn scrambling() -> &'static [u8] {
    static R: OnceLock<Vec<u8>> = OnceLock::new();
    R.get_or_init(|| {
        const HALF: usize = 131_072;
        let len = HALF + LONGEST;
        let (mut x, mut y) = (vec![0u8; len + 18], vec![1u8; len + 18]);
        x[0] = 1;
        for i in 0..len {
            x[i + 18] = x[i + 7] ^ x[i];
            y[i + 18] = y[i + 10] ^ y[i + 7] ^ y[i + 5] ^ y[i];
        }
        // the period, 2^18 - 1, is longer than what is needed here
        let z = |i: usize| x[i] ^ y[i];
        (0..LONGEST).map(|i| 2 * z(i + HALF) + z(i)).collect()
    })
}

fn quarter(v: Complex32, turns: u8) -> Complex32 {
    match turns & 3 {
        0 => v,
        1 => Complex32::new(-v.im, v.re),
        2 => -v,
        _ => Complex32::new(v.im, -v.re),
    }
}

/// The constellation of a mode, by the label of each point, with a mean power of one (figures 9 to 12, tables 9 and 10).
pub fn points(mode: Mode) -> Vec<Complex32> {
    let Some((bits, rate)) = mode.entry() else { return Vec::new() };
    let polar = |r: f32, twelfths: f32| Complex32::from_polar(r, twelfths * PI / 12.0);
    match bits {
        2 => [3.0, -3.0, 9.0, -9.0].iter().map(|&a| polar(1.0, a)).collect(),
        3 => [3.0, 0.0, 12.0, 15.0, 6.0, 21.0, 9.0, 18.0].iter().map(|&a| polar(1.0, a)).collect(),
        4 => {
            let g = [3.15f32, 2.85, 2.75, 2.70, 2.60, 2.57][rate - 5];
            let inner = (4.0 / (1.0 + 3.0 * g * g)).sqrt();
            let outer = [3.0, -3.0, 9.0, -9.0, 1.0, -1.0, 11.0, -11.0, 5.0, -5.0, 7.0, -7.0];
            outer.iter().map(|&a| polar(g * inner, a)).chain([3.0, -3.0, 9.0, -9.0].iter().map(|&a| polar(inner, a))).collect()
        }
        _ => {
            let (g1, g2) = [(2.84f32, 5.27f32), (2.72, 4.87), (2.64, 4.64), (2.54, 4.33), (2.53, 4.30)][rate - 6];
            let r1 = (8.0 / (1.0 + 3.0 * g1 * g1 + 4.0 * g2 * g2)).sqrt();
            let (r2, r3) = (g1 * r1, g2 * r1);
            let at = |(r, a): (f32, f32)| polar(r, a);
            [
                (r2, 3.0), (r2, 5.0), (r2, -3.0), (r2, -5.0), (r2, 9.0), (r2, 7.0), (r2, -9.0), (r2, -7.0),
                (r3, 1.5), (r3, 4.5), (r3, -3.0), (r3, -6.0), (r3, 9.0), (r3, 6.0), (r3, -10.5), (r3, -7.5),
                (r2, 1.0), (r1, 3.0), (r2, -1.0), (r1, -3.0), (r2, 11.0), (r1, 9.0), (r2, -11.0), (r1, -9.0),
                (r3, 0.0), (r3, 3.0), (r3, -1.5), (r3, -4.5), (r3, 10.5), (r3, 7.5), (r3, 12.0), (r3, -9.0),
            ]
            .map(at)
            .to_vec()
        }
    }
}

// ---------- finding the frames ----------

/// A header found, and what its known symbols say.
#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub at: usize,
    pub mode: Mode,
    /// The carrier: how far it turns in a symbol, and its phase in the middle of the header.
    freq: f32,
    phase: f32,
    amplitude: f32,
    /// The noise's power.
    noise: f32,
}

/// How well a header has to fit: 1 is one without noise. Among all headers and turns of the carrier the likeliest place in a
/// stretch of noise comes to 0.5, and the weakest frame that its codes still put right to 0.6. Another header has to be
/// where the first one says, unless that one is sure.
const FITS: f32 = 0.48;
const SURE: f32 = 0.62;
/// Where one is due it may be a little worse.
const DUE: f32 = 0.42;

/// How much the turns from `at` on look like a header's, whatever it says: the 25 of its start, and the 32 between the
/// two symbols that each coded bit of the signalling became, which agree with each other up to a common sign.
fn likeness(d: &[Complex32], at: usize) -> f32 {
    static KNOWN: OnceLock<Vec<(usize, Complex32)>> = OnceLock::new();
    let known = KNOWN.get_or_init(|| {
        let h = &headers()[0].1;
        (0..25).chain((26..SLOT - 1).step_by(2)).map(|k| (k, h[k])).collect()
    });
    let d = &d[at..at + SLOT - 1];
    let sum = |part: &[(usize, Complex32)]| part.iter().map(|&(k, e)| d[k] * e).sum::<Complex32>();
    let (a, b) = (sum(&known[..25]), sum(&known[25..]));
    let all: f32 = known.iter().map(|&(k, _)| d[k].norm()).sum();
    (a + b).norm().max((a - b).norm()) / all.max(1e-20)
}

/// Reads headers: whatever one says and however the carrier turns, all of it adds up at one place of a spectrum.
struct Signalling {
    fft: Arc<dyn Fft<f32>>,
    x: Vec<Complex32>,
    scratch: Vec<Complex32>,
}

impl Signalling {
    const N: usize = 256;

    fn new() -> Signalling {
        let fft = FftPlanner::new().plan_fft_forward(Self::N);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Signalling { fft, x: vec![Complex32::default(); Self::N], scratch }
    }

    /// Which header the first symbols of `s` are, how well it fits and how far the carrier turns in a symbol, roughly.
    fn read(&mut self, s: &[Complex32]) -> (Mode, f32, f32) {
        let s = &s[..SLOT];
        let all: f32 = s.iter().map(|v| v.norm()).sum();
        let mut best = (0, 0f32, 0);
        for (p, h) in headers().iter().enumerate() {
            self.x.fill(Complex32::default());
            self.x.iter_mut().zip(s).zip(&h.0).for_each(|((x, v), k)| *x = v * k.conj());
            self.fft.process_with_scratch(&mut self.x, &mut self.scratch);
            for (i, v) in self.x.iter().enumerate() {
                if v.norm_sqr() > best.1 {
                    best = (p, v.norm_sqr(), i);
                }
            }
        }
        let turns = best.2 as f32 / Self::N as f32;
        (Mode::new(best.0 as u8), best.1.sqrt() / all.max(1e-20), wrap(turns * TAU))
    }
}

fn wrap(a: f32) -> f32 {
    (a + PI).rem_euclid(TAU) - PI
}

/// What the known symbols of the header at `at` say about the carrier.
fn measured(s: &[Complex32], at: usize, mode: Mode, mut freq: f32) -> Header {
    let h = &headers()[mode.pls() as usize].0;
    let z: Vec<Complex32> = s[at..at + SLOT].iter().zip(h).map(|(a, b)| a * b.conj()).collect();
    // over longer and longer distances: each says the frequency finer, and the one before which turn is meant
    for lag in [15usize, 45] {
        let r: Complex32 = (lag..SLOT).map(|k| z[k] * z[k - lag].conj()).sum();
        freq += wrap(r.arg() - freq * lag as f32) / lag as f32;
    }
    let mut out = Header { at, mode, freq, phase: 0.0, amplitude: 0.0, noise: 0.0 };
    steady(&mut out, &z);
    out
}

/// Phase, amplitude and noise of a header whose symbols, free of what they say, are `z`.
fn steady(h: &mut Header, z: &[Complex32]) {
    let middle = (SLOT - 1) as f32 / 2.0;
    let sum: Complex32 = z.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, -h.freq * (k as f32 - middle))).sum();
    let power = z.iter().map(|v| v.norm_sqr()).sum::<f32>() / SLOT as f32;
    let amplitude = sum.norm() / SLOT as f32;
    (h.phase, h.amplitude, h.noise) = (sum.arg(), amplitude, (power - amplitude * amplitude).max(0.0) * SLOT as f32 / (SLOT - 1) as f32);
}

/// The frames in a row of symbols, one after another. The symbols are turned over first when the spectrum came upside down, as
/// from an LNB whose oscillator lies above the band: a header fits either way, but in one of them the carrier would be half
/// the symbol rate off. Says whether it did. Under strong noise something else passes for a header now and then, so the
/// longest chain, where each frame ends at the next header, says which way up it is and where the carrier is.
pub fn frames(s: &mut [Complex32]) -> (Vec<Header>, bool) {
    let mut reader = Signalling::new();
    let mut out = chains(&mut reader, s);
    let Some(turn) = longest(&out).map(|h| h.freq) else { return (out, false) };
    let inverted = turn.abs() > PI / 2.0;
    if inverted {
        s.iter_mut().for_each(|v| *v = v.conj());
        out = chains(&mut reader, s);
    }
    if let Some(turn) = longest(&out).map(|h| h.freq) {
        out.retain(|h| wrap(h.freq - turn).abs() < 0.05);
    }
    (out, inverted)
}

/// The header in the middle of the longest chain of frames.
fn longest(headers: &[Header]) -> Option<&Header> {
    let mut best = 0..headers.len().min(1);
    let mut start = 0;
    for i in 1..headers.len() {
        if headers[i].at != headers[i - 1].at + headers[i - 1].mode.len() {
            start = i;
        }
        if i + 1 - start > best.len() {
            best = start..i + 1;
        }
    }
    headers.get((best.start + best.end) / 2)
}

/// All headers, each where the frame before it ends. Where that breaks (samples lost, a header under noise) the next one is
/// looked for again.
fn chains(reader: &mut Signalling, s: &[Complex32]) -> Vec<Header> {
    let mut out: Vec<Header> = Vec::new();
    let mut next = search(reader, s, 0);
    let mut searches = 0;
    while let Some(mut at) = next {
        while at + SLOT <= s.len() {
            let (mode, score, freq) = reader.read(&s[at..]);
            if score < DUE {
                break;
            }
            out.push(measured(s, at, mode, freq));
            at += mode.len();
        }
        searches += 1;
        next = None;
        if at + SLOT <= s.len() && searches < 8 {
            // the last one may have been misread, so what it said about its length is not trusted
            let from = out.last().map_or(0, |h| h.at + 1);
            next = search(reader, s, from);
        }
    }
    out
}

/// The next header from `from` on. A stream of frames has one in every `LONGEST` symbols.
fn search(reader: &mut Signalling, s: &[Complex32], from: usize) -> Option<usize> {
    let last = s.len().checked_sub(SLOT)?;
    let mut from = from;
    for _ in 0..3 {
        if from > last {
            return None;
        }
        let to = (from + LONGEST).min(last + 1);
        let d: Vec<Complex32> = s[from..to + SLOT - 1].windows(2).map(|w| w[1] * w[0].conj()).collect();
        let mut found: Vec<(usize, f32)> = (0..to - from).map(|k| (from + k, likeness(&d, k))).collect();
        // of those most alike the first one that fits
        found.select_nth_unstable_by(64.min(to - from - 1), |a, b| b.1.total_cmp(&a.1));
        found.truncate(64);
        found.sort_by_key(|f| f.0);
        for (at, _) in found {
            let (mode, score, _) = reader.read(&s[at..]);
            let sure = score > SURE || score > FITS && s.get(at + mode.len()..).is_some_and(|s| s.len() >= SLOT && reader.read(s).1 > DUE);
            if sure {
                return Some(at);
            }
        }
        from = to;
    }
    None
}

// ---------- the carrier and the bits ----------

/// What each place on the plane says at one signal-to-noise ratio: how likely each bit of the symbol is a 0 against a 1,
/// which way the carrier is off, and how likely it is that a symbol comes to lie there. Worked out once for a grid of places.
pub(crate) struct Plane {
    bits: usize,
    cells: Vec<[f32; 7]>,
}

/// How fast a loop may follow the carrier, as shares of the symbol rate. The faster, the more noise it takes for a turn and
/// the sooner it slips from one point onto the next; the slower, the more of the converter's phase noise it lets through.
const PACES: [f32; 5] = [0.0006, 0.0015, 0.004, 0.01, 0.025];
/// The power at which all points of a constellation of so many bits fall together.
const POWER: [i32; 4] = [4, 8, 12, 16];

const SIDE: usize = 128;
const REACH: f32 = 2.0;

impl Plane {
    /// `noise` is the power of the noise beside symbols with a mean power of one.
    pub fn new(mode: Mode, noise: f32) -> Plane {
        let points = points(mode);
        let bits = mode.bits().unwrap_or(2);
        let mut cells = vec![[0f32; 7]; SIDE * SIDE];
        let mut here = vec![0f32; SIDE * SIDE];
        let place = |k: usize| (k as f32 + 0.5) * 2.0 * REACH / SIDE as f32 - REACH;
        for (i, cell) in cells.iter_mut().enumerate() {
            let z = Complex32::new(place(i % SIDE), place(i / SIDE));
            let far: Vec<f32> = points.iter().map(|p| (z - p).norm_sqr() / noise).collect();
            let near = far.iter().copied().fold(f32::INFINITY, f32::min);
            let likely: Vec<f32> = far.iter().map(|f| (near - f).exp()).collect();
            for b in 0..bits {
                let mut part = [1e-20f32; 2];
                likely.iter().enumerate().for_each(|(p, l)| part[p >> (bits - 1 - b) & 1] += l);
                // where even the likelier side is far away the sums run out of digits, the distances do not
                let least = |v: usize| far.iter().enumerate().filter(|(p, _)| p >> (bits - 1 - b) & 1 == v).map(|f| *f.1).fold(f32::INFINITY, f32::min);
                cell[b] = if part[0].min(part[1]) > 1e-12 { (part[0] / part[1]).ln() } else { least(1) - least(0) };
            }
            let all: f32 = likely.iter().sum();
            let mean = points.iter().zip(&likely).map(|(p, l)| p * *l).sum::<Complex32>() / all;
            cell[5] = (z * mean.conj()).im;
            cell[6] = all.ln() - near;
            here[i] = cell[6].exp();
        }
        // how much of a small turn the error shows, over all places a symbol may come to: near a neighbouring point little
        let mut plane = Plane { bits, cells };
        let small = Complex32::from_polar(1.0, 0.1);
        let shows = here.iter().enumerate().map(|(i, w)| {
            let z = Complex32::new(place(i % SIDE), place(i / SIDE));
            w * (plane.at(z * small)[5] - plane.at(z * small.conj())[5]) / 0.2
        });
        let slope = (shows.sum::<f32>() / here.iter().sum::<f32>().max(1e-20)).max(0.05);
        plane.cells.iter_mut().for_each(|c| c[5] = (c[5] / slope).clamp(-2.0, 2.0));
        plane
    }

    /// A turn past this at a known place means that a loop slipped onto a neighbouring point.
    fn slip(&self) -> f32 {
        PI / [4.0, 8.0, 12.0, 14.0][self.bits - 2]
    }

    #[inline]
    fn at(&self, z: Complex32) -> &[f32; 7] {
        // what lies outside is brought in without a turn, as its angle is what counts
        let far = z.norm_sqr();
        let z = if far > REACH * REACH { z * (REACH / far.sqrt()) } else { z };
        let place = |v: f32| ((v + REACH) * (SIDE as f32 / (2.0 * REACH))).clamp(0.0, SIDE as f32 - 1.0) as usize;
        &self.cells[place(z.im) * SIDE + place(z.re)]
    }
}

/// A phase loop's state.
#[derive(Clone, Copy, Default)]
pub(crate) struct Loop {
    pub phase: f32,
    pub freq: f32,
    /// How much the frequency itself is known to change from symbol to symbol.
    pub bend: f32,
}

/// The phase over a stretch of symbols, in their order or backwards, at a pace of [`PACES`]. How likely the symbols are at the
/// phases it expected of them comes back (the logarithm).
pub(crate) fn follow(z: &[Complex32], backwards: bool, plane: &Plane, pace: f32, state: &mut Loop, out: &mut [f32]) -> f32 {
    // the frequency it starts with is a good one, so it changes that slowly, and the noise reaches the phase less
    let a = 2.7 * pace;
    let b = a * a / 8.0;
    let mut likely = 0f32;
    let mut step = |k: usize| {
        let y = z[k] * Complex32::from_polar(1.0, -state.phase);
        out[k] = state.phase;
        let cell = plane.at(y);
        let e = cell[5];
        likely += cell[6];
        state.freq += b * e + state.bend;
        state.phase += state.freq + a * e;
    };
    if backwards {
        (0..z.len()).rev().for_each(&mut step);
    } else {
        (0..z.len()).for_each(&mut step);
    }
    likely
}

/// The pace at which the symbols of `z` are the likeliest: each comes with where its loop begins and, where it is known, the
/// phase at its end.
pub(crate) fn pace(z: &[(&[Complex32], Loop, Option<f32>)], plane: &Plane) -> f32 {
    let mut out = vec![0f32; z.iter().map(|z| z.0.len()).max().unwrap_or(0)];
    let mut fit = |pace: f32| {
        let one = |&(z, mut state, end): &(&[Complex32], Loop, Option<f32>)| {
            let likely = follow(z, false, plane, pace, &mut state, &mut out[..z.len()]);
            likely - if end.is_some_and(|e| wrap(e - state.phase).abs() > plane.slip()) { 20.0 } else { 0.0 }
        };
        z.iter().map(one).sum::<f32>()
    };
    PACES.into_iter().map(|p| (p, fit(p))).max_by(|a, b| a.1.total_cmp(&b.1)).map_or(PACES[2], |p| p.0)
}

/// The phase at a header's middle over the one at the header of the frame before, as `freq` leaves it.
fn turned(h: &Header, next: &Header, freq: f32) -> f32 {
    wrap(((next.phase - h.phase) as f64 - (freq as f64 * h.mode.len() as f64) % std::f64::consts::TAU) as f32)
}

/// The carrier's course: how much it turns in a symbol in the middle of a frame, at symbol `at`, beyond the frequency that all
/// headers together gave, and how much that changes from symbol to symbol.
#[derive(Clone, Copy, Debug, Default)]
struct Course {
    at: f32,
    turn: f32,
    bend: f32,
    /// It comes from a frame decoded, not only from the first look at the symbols.
    followed: bool,
}

/// The middle of a frame.
fn middle(h: &Header) -> f32 {
    h.at as f32 + h.mode.len() as f32 / 2.0
}

/// A straight line through the headers' frequencies: how far the first of `from` is from `freq`, and how much that changes from
/// symbol to symbol. A few headers don't tell a drift from their own noise, so they give none.
fn trend(headers: &[Header], freq: f32, from: &Header) -> Option<(f32, f32)> {
    let near: Vec<(f64, f64)> = headers.iter().filter(|h| (h.freq - freq).abs() < 0.02).map(|h| (h.at as f64, (h.freq - freq) as f64)).collect();
    if near.len() < 8 {
        return None;
    }
    let n = near.len() as f64;
    let (x, y) = (near.iter().map(|p| p.0).sum::<f64>() / n, near.iter().map(|p| p.1).sum::<f64>() / n);
    let slope = near.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f64>() / near.iter().map(|p| (p.0 - x).powi(2)).sum::<f64>().max(1.0);
    Some(((y + slope * (middle(from) as f64 - x)) as f32, slope as f32))
}

/// The course where the first frames are. The phases at two known places, headers or blocks of pilots, say how the carrier
/// turns but for the whole turns between them, for which `freq` is too coarse when the signal is weak or the carrier drifts.
/// Raised to a power at which all points of the constellation fall together, the symbols between them say how many there
/// were. Frames without pilots may be so long that the turns differ from one to the next: that is tried out as well.
fn course(s: &[Complex32], headers: &[Header], freq: f32, noise: f32) -> Course {
    /// Symbols that are added up as one: over more of them phase noise blurs the sum.
    const TOGETHER: usize = 4_096;
    let follows = |i: usize| headers.get(i + 1).is_some_and(|n| n.at == headers[i].at + headers[i].mode.len());
    let blocks = |m: Mode| m.data().1;
    let Some(first) = (0..headers.len()).find(|&i| headers[i].mode.bits().is_some() && follows(i)) else { return Course::default() };
    let mode = headers[first].mode;
    let line = trend(headers, freq, &headers[first]);
    let (ahead_of, growth) = line.unwrap_or((0.0, 0.0));
    // which frame it is, the symbols between two known places, how far the first of them is from the middle of the place
    // before, the phase there, and how much more than `freq` says the carrier turns up to the next place
    let mut between: Vec<(usize, &[Complex32], f64, f32, f32)> = Vec::new();
    let len = if blocks(mode) > 1 { BETWEEN + PILOTS } else { mode.len() };
    if blocks(mode) > 1 {
        let ahead = PILOTS as f64 - (PILOTS - 1) as f64 / 2.0;
        for h in (first..headers.len()).filter(|&i| headers[i].mode == mode && follows(i)).take(3).map(|i| &headers[i]) {
            let body = &s[h.at + SLOT..h.at + mode.len()];
            let phases: Vec<(usize, f32)> = (0..blocks(mode)).map(|b| (b + 1) * BETWEEN + b * PILOTS).map(|at| (at, pilot_phase(&body[at..], at, freq))).collect();
            for w in phases.windows(2) {
                between.push((0, &body[w[0].0 + PILOTS..w[1].0], ahead, w[0].1, wrap(w[1].1 - w[0].1 - (freq * len as f32) % TAU)));
            }
        }
    } else {
        for i in (first..headers.len()).take_while(|&i| headers[i].mode == mode && follows(i)).take((130_000 / len).clamp(2, 8)) {
            let (h, next) = (&headers[i], &headers[i + 1]);
            let (a, b) = (measured_again(s, h, freq), measured_again(s, next, freq));
            between.push((i - first, &s[h.at + SLOT..next.at], SLOT as f64 - (SLOT - 1) as f64 / 2.0, a.phase, turned(&a, &b, freq)));
        }
    }
    let mean = |turns: &mut dyn Iterator<Item = f32>| turns.map(|t| Complex32::from_polar(1.0, t)).sum::<Complex32>().arg();
    // from one frame to the next the turns grow by this and a number of whole ones
    // the nearest to what the line through the headers says
    let nearest = |t: f32, to: f32| to + wrap(t - to);
    let more = if blocks(mode) > 1 { 0.0 } else { nearest(mean(&mut between.windows(2).map(|w| w[1].4 - w[0].4)), growth * (len as f32).powi(2)) };
    let bends = if blocks(mode) > 1 { 0 } else { [1, 2, 4][(len > 12_000) as usize + (len > 20_000) as usize] };
    let usual = nearest(mean(&mut between.iter().map(|b| b.4 - more * b.0 as f32)), ahead_of * len as f32);
    // how far off the headers may leave the frequency under this noise and with a drift, and how many symbols still add up then
    let power = POWER[mode.bits().unwrap_or(2) - 2];
    let unsure = 6.0 * (6.0 * noise / (SLOT as f32).powi(3) / headers.len() as f32).sqrt();
    let reach = if line.is_some() { 0.001 + 2.0 * unsure } else { 0.004 + unsure }.min(0.012);
    let most = (reach * len as f32 / TAU).ceil() as i32;
    let block = ((1.0 / (power as f32 * reach)) as usize).clamp(4, 64);
    let mut fit = vec![0f32; ((2 * bends + 1) * (2 * most + 1)) as usize];
    for (n, z, ahead, phase, turn) in between {
        let turn = usual + more * n as f32 + wrap(turn - usual - more * n as f32);
        let step = freq as f64 + turn as f64 / len as f64;
        let sums: Vec<Complex32> = z
            .chunks(block)
            .enumerate()
            .map(|(i, z)| {
                let one = |(k, v): (usize, &Complex32)| {
                    let expected = phase as f64 + step * ((i * block + k) as f64 + ahead);
                    let turn = power as f64 * (v.arg() as f64 - expected) % std::f64::consts::TAU;
                    Complex32::from_polar(v.norm_sqr(), turn as f32)
                };
                z.iter().enumerate().map(one).sum()
            })
            .collect();
        let tries = (-bends..=bends).flat_map(|j| (-most..=most).map(move |m| (j, m)));
        for ((j, m), f) in tries.zip(&mut fit) {
            // the turns up to a place in the frame, `x` of its length, if there are so many more of them and they grow so
            let (turns, grow) = (TAU * (m + j * n as i32) as f32, more + TAU * j as f32);
            let whole = block as f32 / len as f32;
            *f += sums
                .chunks(TOGETHER / block)
                .enumerate()
                .map(|(c, part)| {
                    let one = |(i, v): (usize, &Complex32)| {
                        let x = (c * (TOGETHER / block) + i) as f32 * whole;
                        v * Complex32::from_polar(1.0, -(power as f32 * (turns * x + 0.5 * grow * (x * x - x))) % TAU)
                    };
                    part.iter().enumerate().map(one).sum::<Complex32>().norm()
                })
                .sum::<f32>();
        }
    }
    let best = fit.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |f| f.0 as i32);
    let (j, m) = (best / (2 * most + 1) - bends, best % (2 * most + 1) - most);
    Course { at: middle(&headers[first]), turn: (usual + TAU * m as f32) / len as f32, bend: if blocks(mode) > 1 { growth } else { (more + TAU * j as f32) / (len as f32).powi(2) }, followed: false }
}

/// The phase in the middle of the block of pilots that `s` begins with, `at` symbols after the header of its frame.
fn pilot_phase(s: &[Complex32], at: usize, freq: f32) -> f32 {
    let pilot = Complex32::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2);
    let one = |(k, (v, &r)): (usize, (&Complex32, &u8))| quarter(*v, 4 - r) * pilot * Complex32::from_polar(1.0, -freq * (k as f32 - (PILOTS - 1) as f32 / 2.0));
    s[..PILOTS].iter().zip(&scrambling()[at..]).enumerate().map(one).sum::<Complex32>().arg()
}

/// The symbols of a frame free of the scrambling and of the carrier. `freq` is what the carrier turns in a symbol, `next` the
/// header after it, when it was found. Pilots are left out.
fn steadied(s: &[Complex32], h: &Header, freq: f32, next: Option<&Header>, plane: &Plane, course: &mut Course, pace: &mut Option<f32>) -> Vec<Complex32> {
    let (data, blocks) = h.mode.data();
    let scramble = scrambling();
    let body = &s[h.at + SLOT..h.at + h.mode.len()];
    let from_middle = SLOT as f64 - (SLOT - 1) as f64 / 2.0;
    let gain = 1.0 / h.amplitude;
    let z: Vec<Complex32> = body
        .iter()
        .zip(scramble)
        .enumerate()
        .map(|(k, (v, &r))| {
            let turn = (h.phase as f64 + freq as f64 * (k as f64 + from_middle)) % std::f64::consts::TAU;
            quarter(*v, 4 - r) * Complex32::from_polar(gain, -turn as f32)
        })
        .collect();
    // where the phase is known: at the header, at each block of pilots, at the next header
    let pilot = Complex32::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2);
    let mut known = vec![Some(0f32)];
    let mut parts = Vec::new();
    for b in 0..=blocks {
        let from = b * (BETWEEN + PILOTS);
        let to = if b < blocks { from + BETWEEN } else { data + blocks * PILOTS };
        parts.push(from..to);
        known.push(if b < blocks {
            Some(z[to..to + PILOTS].iter().map(|v| v * pilot).sum::<Complex32>().arg())
        } else {
            next.map(|n| turned(h, n, freq))
        });
    }
    let slip = plane.slip();
    let (mut there, mut back) = (vec![0f32; z.len()], vec![0f32; z.len()]);
    let (mut slid, mut slid_back) = (vec![false; parts.len()], vec![false; parts.len()]);
    // the loop comes to a known place: whether it slipped, and the phase put right
    let correct = |state: &mut Loop, known: Option<f32>, gap: f32| {
        state.phase += state.freq * gap;
        let Some(known) = known else { return false };
        let off = wrap(known - state.phase);
        state.phase += if off.abs() > slip { off } else { 0.5 * off };
        off.abs() > slip
    };
    // how far the carrier turns from one known place to the next, but for whole turns, which its course so far tells
    let expected = course.turn + course.bend * (middle(h) - course.at);
    let (mut turns, mut way) = (0f32, 0f32);
    for (i, k) in known.windows(2).enumerate() {
        let [Some(a), Some(b)] = *k else { break };
        let gap = (parts[i].len() + if blocks == 0 { SLOT } else if i == 0 || i == blocks { (SLOT + PILOTS) / 2 } else { PILOTS }) as f32;
        turns += expected * gap + wrap(b - a - expected * gap);
        way += gap;
    }
    let mut turn = if way > 0.0 { turns / way } else { expected };
    // the frequency at the start of the frame and at its end
    let half = course.bend * h.mode.len() as f32 / 2.0;
    let pace = *pace.get_or_insert_with(|| {
        let start = |i: usize| Loop { phase: known[i].unwrap_or(0.0), freq: turn - half + course.bend * parts[i].start as f32, bend: course.bend };
        let some: Vec<_> = parts.iter().enumerate().take(12).map(|(i, p)| (&z[p.clone()], start(i), known[i + 1])).collect();
        self::pace(&some, plane)
    });
    let end = known[parts.len()];
    for again in [true, false] {
        let mut state = Loop { phase: 0.0, freq: turn - half, bend: course.bend };
        for (i, p) in parts.iter().enumerate() {
            follow(&z[p.clone()], false, plane, pace, &mut state, &mut there[p.clone()]);
            slid[i] = correct(&mut state, known[i + 1], PILOTS as f32);
        }
        // without pilots it is the loop that counts the turns, and when they were not those expected it does better a second time
        let counted = end.filter(|_| blocks == 0 && !slid[0]).map(|e| (e + TAU * ((state.phase - e) / TAU).round()) / h.mode.len() as f32);
        let Some(counted) = counted.filter(|c| (c - turn).abs() * h.mode.len() as f32 > 1.0) else { break };
        turn = counted;
        if !again {
            break;
        }
    }
    if let Some(end) = end {
        let mut state = Loop { phase: end, freq: -turn - half, bend: course.bend };
        for (i, p) in parts.iter().enumerate().rev() {
            follow(&z[p.clone()], true, plane, pace, &mut state, &mut back[p.clone()]);
            slid_back[i] = correct(&mut state, known[i], if i > 0 { PILOTS as f32 } else { 0.0 });
        }
        // half of what is new about the bend, as phase noise passes for one from frame to frame
        let bend = if course.followed { 0.5 * (course.bend + (turn - course.turn) / (middle(h) - course.at)) } else { course.bend };
        *course = Course { at: middle(h), turn, bend, followed: true };
    }
    let mut out = Vec::with_capacity(data);
    for (i, p) in parts.iter().enumerate() {
        let middle = (p.start + p.end) / 2;
        for k in p.clone() {
            let (f, b) = (there[k], back[k]);
            let phase = match (slid[i], slid_back[i]) {
                _ if end.is_none() => f,
                (false, false) => f + 0.5 * wrap(b - f),
                (true, false) => b,
                (false, true) => f,
                _ if k < middle => f,
                _ => b,
            };
            out.push(z[k] * Complex32::from_polar(1.0, -phase));
        }
    }
    out
}

/// The coded bits' log-likelihood ratios (positive for 0) of a frame's symbols, out of the bit interleaver (clause 5.3.3):
/// written down its columns, one for each bit of a symbol, and read along its rows.
fn soft_bits(z: &[Complex32], mode: Mode, plane: &Plane) -> Vec<f32> {
    let bits = plane.bits;
    let mut out = vec![0f32; z.len() * bits];
    let rows = z.len();
    // 8PSK at 3/5 reads its columns from the last to the first
    let backwards = bits == 3 && mode.code_rate() == "3/5";
    for (k, v) in z.iter().enumerate() {
        for (b, &l) in plane.at(*v)[..bits].iter().enumerate() {
            let to = match bits {
                2 => 2 * k + b,
                _ if backwards => (bits - 1 - b) * rows + k,
                _ => b * rows + k,
            };
            out[to] = l;
        }
    }
    out
}

// ---------- the codes ----------

/// A frame's base-band frame (its bytes, descrambled), or none where the codes could not put it right.
pub struct Decoded {
    /// Which of the headers it came with.
    pub frame: usize,
    pub bb: Option<Vec<u8>>,
}

/// What stays the same from frame to frame.
#[derive(Default)]
pub struct Frames {
    planes: Vec<(Mode, i32, Plane)>,
    decoders: Vec<(Mode, Decoder)>,
}

/// Passes over the checks before LDPC gives up.
const ITERATIONS: usize = 40;

impl Frames {
    /// The frames `headers` found in `s`, decoded in their order. `sink` gets them and says whether to go on. The symbols of
    /// the first ones, as the receiver decided on them, are added to `shown`.
    pub fn decode(&mut self, s: &[Complex32], headers: &[Header], shown: &mut Vec<Complex32>, sink: &mut dyn FnMut(Decoded) -> bool) {
        let Some((freq, noise)) = carrier(headers) else { return };
        let mut course = course(s, headers, freq, noise);
        // each modulation's pace, which its first frame tells
        let mut paces = [None; 32];
        let mut batch: Vec<(usize, Mode, Option<Vec<f32>>)> = Vec::new();
        for (i, h) in headers.iter().enumerate() {
            if h.at + h.mode.len() > s.len() {
                break;
            }
            // a header that the next one does not follow was misread, or samples are missing before the next
            let next = headers.get(i + 1).filter(|n| n.at == h.at + h.mode.len());
            let whole = next.is_some() || i + 1 == headers.len();
            let soft = match h.mode.code() {
                Some(_) if whole => {
                    let plane = self.plane(h.mode, noise);
                    let mut fresh = measured_again(s, h, freq);
                    fresh.amplitude = h.amplitude;
                    let next = next.map(|n| measured_again(s, n, freq));
                    let z = steadied(s, &fresh, freq, next.as_ref(), plane, &mut course, &mut paces[h.mode.modcod as usize]);
                    if shown.len() < 4_000 {
                        shown.extend(z.iter().step_by((z.len() / 1_500).max(1)));
                    }
                    Some(soft_bits(&z, h.mode, plane))
                }
                // an empty frame: nothing is missing
                None if h.mode.modcod == 0 => continue,
                _ => None,
            };
            batch.push((i, h.mode, soft));
            if batch.len() == LANES && !self.flush(&mut batch, sink) {
                return;
            }
        }
        self.flush(&mut batch, sink);
    }

    fn plane(&mut self, mode: Mode, noise: f32) -> &Plane {
        // the ratio in steps of a decibel: finer makes no difference to the codes
        let level = (-10.0 * noise.log10()).round().clamp(-4.0, 24.0) as i32;
        let same = |m: &Mode| m.modcod == mode.modcod;
        if let Some(i) = self.planes.iter().position(|p| same(&p.0) && p.1 == level) {
            return &self.planes[i].2;
        }
        self.planes.retain(|p| !same(&p.0));
        self.planes.push((mode, level, Plane::new(mode, 10f32.powf(-level as f32 / 10.0))));
        &self.planes.last().unwrap().2
    }

    /// The frames collected, those of one code side by side.
    fn flush(&mut self, batch: &mut Vec<(usize, Mode, Option<Vec<f32>>)>, sink: &mut dyn FnMut(Decoded) -> bool) -> bool {
        let same = |a: Mode, b: Mode| a.short == b.short && a.code_rate() == b.code_rate();
        let mut out: Vec<Option<Vec<u8>>> = batch.iter().map(|_| None).collect();
        let mut done = vec![false; batch.len()];
        for i in 0..batch.len() {
            let mode = batch[i].1;
            let Some(code) = mode.code().filter(|_| !done[i]) else { continue };
            if !self.decoders.iter().any(|d| same(d.0, mode)) {
                self.decoders.truncate(3);
                self.decoders.insert(0, (mode, code.decoder()));
            }
            let decoder = &self.decoders.iter().find(|d| same(d.0, mode)).unwrap().1;
            let mut which = Vec::new();
            let mut blocks: Vec<&mut [f32]> = Vec::new();
            for (j, b) in batch.iter_mut().enumerate().skip(i) {
                if same(b.1, mode) {
                    done[j] = true;
                    if let Some(l) = &mut b.2 {
                        which.push(j);
                        blocks.push(l);
                    }
                }
            }
            let good = decoder.decode_lanes(&mut blocks, ITERATIONS);
            for ((&j, l), _) in which.iter().zip(&blocks).zip(&good).filter(|g| *g.1) {
                let bits: Vec<u8> = l[..code.k].iter().map(|&v| (v < 0.0) as u8).collect();
                out[j] = checked(code, &bits);
            }
        }
        batch.drain(..).zip(out).all(|((frame, _, _), bb)| sink(Decoded { frame, bb }))
    }
}

/// The carrier's turn in a symbol and the noise over the signal's power, by all headers together.
pub fn carrier(headers: &[Header]) -> Option<(f32, f32)> {
    let mut freqs: Vec<f32> = headers.iter().map(|h| h.freq).collect();
    if freqs.is_empty() {
        return None;
    }
    freqs.sort_by(f32::total_cmp);
    let middle = freqs[freqs.len() / 2];
    // the mean of those near the middle one
    let near: Vec<f32> = freqs.into_iter().filter(|f| (f - middle).abs() < 0.02).collect();
    let freq = near.iter().sum::<f32>() / near.len() as f32;
    let sum = |f: fn(&Header) -> f32| headers.iter().map(f).sum::<f32>();
    Some((freq, (sum(|h| h.noise) / sum(|h| h.amplitude * h.amplitude).max(1e-20)).max(1e-3)))
}

/// A header's phase with the frequency that all of them gave.
fn measured_again(s: &[Complex32], h: &Header, freq: f32) -> Header {
    let known = &headers()[h.mode.pls() as usize].0;
    let z: Vec<Complex32> = s[h.at..h.at + SLOT].iter().zip(known).map(|(a, b)| a * b.conj()).collect();
    let mut out = Header { freq, ..*h };
    steady(&mut out, &z);
    out
}

/// The base-band frame of a codeword whose BCH parity agrees.
fn checked(code: &Code, bits: &[u8]) -> Option<Vec<u8>> {
    let (data, parity) = bits.split_at(code.kbch);
    if code.bch_parity(data) != parity {
        return None;
    }
    let plain = data.iter().zip(dvb_fec::bb_scrambler()).map(|(a, b)| a ^ b);
    let plain: Vec<u8> = plain.collect();
    Some(plain.chunks_exact(8).map(|b| b.iter().fold(0, |v, &x| v << 1 | x)).collect())
}

// ---------- the transmitter (the synthesis) ----------

pub mod synth {
    use super::*;
    use crate::mpeg_ts::synth::Mux;

    /// A made-up transport stream as the symbols of DVB-S2, for as long as one likes.
    pub struct Transmitter {
        mux: Mux,
        /// Frames in turn: all of one mode, or several (VCM).
        modes: Vec<Mode>,
        sent: usize,
        /// The roll-off as the base-band header gives it: 0 for 0.35, 1 for 0.25, 2 for 0.20.
        roll_off: u8,
        /// The unit on its way: its bytes, the first of which is the CRC-8 of the one before.
        unit: Vec<u8>,
        crc: u8,
    }

    impl Transmitter {
        pub fn new(mux: Mux, modes: &[(u8, bool, bool)], roll_off: u8) -> Transmitter {
            let modes = modes.iter().map(|&(modcod, short, pilots)| Mode { modcod, short, pilots }).collect();
            Transmitter { mux, modes, sent: 0, roll_off, unit: Vec::new(), crc: 0 }
        }

        /// The base-band frame of `kbch` bits.
        fn base_band(&mut self, kbch: usize) -> Vec<u8> {
            let bytes = kbch / 8 - 10;
            let ccm = self.modes.len() == 1;
            let first = self.unit.len();
            let mut data = Vec::with_capacity(bytes + 188);
            data.append(&mut self.unit);
            while data.len() < bytes {
                let p = self.mux.packet();
                data.push(self.crc);
                data.extend_from_slice(&p[1..]);
                self.crc = dvb_fec::crc8(&p[1..]);
            }
            self.unit = data.split_off(bytes);
            let dfl = (8 * bytes) as u16;
            let mut bb = vec![0xD0 | (ccm as u8) << 5 | self.roll_off, 0];
            bb.extend((188u16 * 8).to_be_bytes());
            bb.extend(dfl.to_be_bytes());
            bb.push(0x47);
            bb.extend((8 * first.min(8_191) as u16).to_be_bytes());
            bb.push(dvb_fec::crc8(&bb));
            bb.append(&mut data);
            bb
        }

        /// The symbols of the next frame.
        pub fn frame(&mut self) -> Vec<Complex32> {
            let mode = self.modes[self.sent % self.modes.len()];
            self.sent += 1;
            let (data, blocks) = mode.data();
            let pilot = Complex32::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
            let mut z = match mode.code() {
                None => vec![pilot; data],
                Some(code) => {
                    let bb = self.base_band(code.kbch);
                    let bits = bb.iter().flat_map(|&b| (0..8).rev().map(move |i| b >> i & 1));
                    let mut word: Vec<u8> = bits.zip(dvb_fec::bb_scrambler()).map(|(a, b)| a ^ b).collect();
                    word.extend(code.bch_parity(&word));
                    let word = code.encode(&word);
                    let (points, n) = (points(mode), mode.bits().unwrap());
                    let rows = word.len() / n;
                    let backwards = n == 3 && mode.code_rate() == "3/5";
                    (0..rows)
                        .map(|k| {
                            let bit = |b: usize| match n {
                                2 => word[2 * k + b],
                                _ if backwards => word[(n - 1 - b) * rows + k],
                                _ => word[b * rows + k],
                            };
                            points[(0..n).fold(0, |v, b| v << 1 | bit(b) as usize)]
                        })
                        .collect()
                }
            };
            for b in 0..blocks {
                let at = b * (BETWEEN + PILOTS) + BETWEEN;
                z.splice(at..at, [pilot; PILOTS]);
            }
            let body = z.iter().zip(scrambling()).map(|(v, &r)| quarter(*v, r));
            header(mode.pls()).into_iter().chain(body).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbt2_data::Packets;
    use crate::mpeg_ts::synth::Mux;
    use crate::mpeg_ts::Demux;

    /// The demo's multiplex, its tables coming round every so many packets.
    fn mux(every: usize) -> Mux {
        let mut mux = Mux::example_dvbt();
        mux.every = every;
        mux
    }

    fn noisy(s: &[Complex32], snr_db: f32, freq: f64, seed: u64) -> Vec<Complex32> {
        let sigma = 10f32.powf(-snr_db / 20.0) * FRAC_1_SQRT_2;
        let mut g = crate::ofdm::synth::Rng(seed);
        s.iter()
            .enumerate()
            .map(|(k, v)| v * Complex32::from_polar(1.0, (freq * k as f64 % std::f64::consts::TAU) as f32) + Complex32::new(sigma * g.gauss(), sigma * g.gauss()))
            .collect()
    }

    /// Frames decoded, frames lost, and what the transport stream said.
    fn receive(mut s: Vec<Complex32>) -> (usize, usize, bool, crate::mpeg_ts::Summary) {
        let (headers, inverted) = frames(&mut s);
        let (mut good, mut bad) = (0, 0);
        let (mut packets, mut demux) = (Packets::default(), Demux::new());
        Frames::default().decode(&s, &headers, &mut Vec::new(), &mut |f| {
            match &f.bb {
                Some(bb) => {
                    good += 1;
                    assert!(packets.frame(bb, &mut |p| demux.push(p)));
                }
                None => bad += 1,
            }
            true
        });
        assert_eq!(packets.bad, 0);
        (good, bad, inverted, demux.summary())
    }

    #[test]
    fn frames_have_the_lengths_of_the_standard() {
        for (modcod, short, pilots, len) in [(4, false, false, 32_490), (8, false, true, 33_282), (13, false, false, 21_690), (13, true, true, 5_598), (28, true, false, 3_330), (0, false, false, 3_330)] {
            assert_eq!(Mode { modcod, short, pilots }.len(), len, "{modcod}");
        }
        assert!(MODCODS.iter().enumerate().skip(1).all(|(m, _)| (Mode { modcod: m as u8, short: false, pilots: true }).len() <= LONGEST));
    }

    /// Every header differs from every other in at least 32 of its 64 symbols, which only the right generator gives.
    #[test]
    fn headers_lie_far_apart() {
        let all = headers();
        for a in 0..128 {
            for b in 0..a {
                let differ = all[a].0.iter().zip(&all[b].0).filter(|(x, y)| (*x - *y).norm() > 0.1).count();
                assert!(differ >= 32, "{a} {b}: {differ}");
            }
        }
    }

    #[test]
    fn constellations_have_unit_power_and_gray_labels() {
        for modcod in 1..29u8 {
            let p = points(Mode { modcod, short: false, pilots: false });
            assert_eq!(p.len(), 1 << MODCODS[modcod as usize].0);
            let power = p.iter().map(|v| v.norm_sqr()).sum::<f32>() / p.len() as f32;
            assert!((power - 1.0).abs() < 1e-3, "{modcod}: {power}");
            // the nearest neighbour differs in one bit, but for the outer ring of 32APSK, whose labels are not all Gray
            let most = if p.len() == 32 { 2 } else { 1 };
            for (i, a) in p.iter().enumerate() {
                let (j, _) = p.iter().enumerate().filter(|&(j, _)| j != i).min_by(|x, y| (a - x.1).norm_sqr().total_cmp(&(a - y.1).norm_sqr())).unwrap();
                assert!((i ^ j).count_ones() <= most, "{modcod}: {i} {j}");
            }
        }
    }

    /// Each of the 21 codes: a frame of it through noise near what the standard promises for it (table 13), 1.2 dB above.
    #[test]
    fn every_code_corrects_what_it_should() {
        let least = [-2.35f32, -1.24, -0.30, 1.00, 2.23, 3.10, 4.03, 4.68, 5.18, 6.20, 6.42];
        for short in [false, true] {
            for rate in 0..if short { 10 } else { 11 } {
                let mode = Mode { modcod: rate as u8 + 1, short, pilots: false };
                let mut tx = synth::Transmitter::new(mux(60), &[(mode.modcod, short, false)], 0);
                let sent: Vec<Complex32> = (0..3).flat_map(|_| tx.frame()).collect();
                let (good, bad, ..) = receive(noisy(&sent, least[rate] + 1.2 + short as u8 as f32 * 0.4, 0.003, rate as u64 + 9));
                assert_eq!((good, bad), (3, 0), "{} short {short}", mode.code_rate());
            }
        }
    }

    #[test]
    fn every_modulation_is_read_through_a_turning_carrier() {
        for (modcod, snr) in [(12, 7.0), (14, 9.2), (17, 12.4), (18, 10.4), (23, 14.6), (24, 14.2), (28, 17.6)] {
            for pilots in [true, false] {
                let mut tx = synth::Transmitter::new(mux(60), &[(modcod, false, pilots)], 2);
                let sent: Vec<Complex32> = (0..6).flat_map(|_| tx.frame()).skip(5_000).collect();
                let (good, bad, inverted, ts) = receive(noisy(&sent, snr, -0.11, modcod as u64));
                assert_eq!((good, bad, inverted), (5, 0, false), "{modcod} pilots {pilots}");
                assert_eq!(ts.services.len(), 3, "{modcod}");
            }
        }
    }

    #[test]
    fn a_spectrum_upside_down_and_frames_of_several_kinds() {
        // VCM, with an empty frame among them
        let mut tx = synth::Transmitter::new(mux(60), &[(8, true, true), (13, true, true), (0, false, false), (20, true, true)], 1);
        let sent: Vec<Complex32> = (0..40).flat_map(|_| tx.frame()).map(|v| v.conj()).collect();
        let (good, bad, inverted, ts) = receive(noisy(&sent, 13.0, 0.2, 3));
        assert_eq!((good, bad, inverted), (30, 0, true));
        assert_eq!(ts.services.len(), 3);
    }

    #[test]
    fn lost_samples_cost_only_the_frame_they_were_in() {
        let mut tx = synth::Transmitter::new(mux(60), &[(6, true, false)], 0);
        let mut sent: Vec<Complex32> = (0..20).flat_map(|_| tx.frame()).collect();
        sent.drain(70_000..70_333);
        let (good, bad, ..) = receive(noisy(&sent, 8.0, 0.01, 3));
        assert!(good >= 18 && bad <= 2, "{good} {bad}");
    }

    #[test]
    fn noise_has_no_frames() {
        let (good, bad, ..) = receive(noisy(&vec![Complex32::default(); 120_000], 0.0, 0.0, 5));
        assert_eq!((good, bad), (0, 0));
    }
}
