//! CDR, China's digital radio in the FM band (GY/T 268.1-2013 and 268.2-2013, "system H" of ITU-R BS.1114). It is sent
//! beside an analogue station, in two bands of 50 or 100 kHz at the edges of its channel, or alone in the station's place.
//!
//! All times are counts of 1/816000 s. A subframe lasts 160 ms: a beacon (a known sequence sent twice in a row) and 56,
//! 111 or 61 OFDM symbols, by the transmission mode. Four subframes make a frame, and four frames a superframe, over which
//! the subframes of a frame may be spread. The receiver finds the beacon by its repetition in the bands beside the
//! station, and the sequence gives the frequency error, the timing and which bands are in use. Then it reads:
//! - the system information in every subframe (CRC-6): the bands, the modulation, the code rate;
//! - the service description channel of every frame (CRC-8 and CRC-32): the network's name, country and frequencies, and
//!   the identities of the programmes;
//! - the headers of the data channel (LDPC and CRC-32): how each programme's sound is coded. The sound itself (DRA+) is
//!   not decoded, and no name of a programme has been seen on air yet: those go in the electronic guide.

use std::collections::BTreeMap;

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::cdr_fec::{Decoder, Rate, WORD};
use crate::constellation::{Constellation, measure_carriers, square};
use crate::dab::viterbi;
use crate::drm::to_rate;
use crate::dvb_fec::{crc32_bits, take};

/// Where CDR is sent, and the channels it is looked for on, 100 kHz apart.
pub const BAND_HZ: std::ops::RangeInclusive<f64> = 87.4e6..=108.1e6;
/// The rate everything here works at: a sample is the standard's unit of time.
pub const FS: f64 = 816e3;
/// Samples in a subframe.
const SUBFRAME: usize = 130_560;
/// A frame, seconds.
const FRAME_S: f64 = 0.64;
/// The farthest a carrier lies from the centre.
const REACH_HZ: f64 = 250e3;
/// The least repetition of the beacon worth a closer look, and the least likeness to its sequence: over four beacons noise
/// makes 0.15 of it at most.
const LEAST_REPEAT: f64 = 0.3;
const LEAST_SEQUENCE: f64 = 0.35;
/// How far off frequency the station may seem: 80 ppm at 108 MHz.
const MAX_ERROR_HZ: f64 = 9e3;

/// What a transmission mode fixes (table 1).
struct Mode {
    number: u8,
    /// Samples of a symbol's body and of its cyclic prefix; symbols in a subframe. The rest of it is the beacon: its
    /// prefix, and its sequence twice in the time of a body.
    body: usize,
    prefix: usize,
    symbols: usize,
    /// Carriers in half a subband, those of the beacon, and the beacon sequence's length and step.
    half: usize,
    beacon_half: usize,
    zc: (i64, i64),
    /// Whole symbols of the service description in a subframe, and its cells in the next one.
    description: (usize, usize),
    /// Symbols the system information takes before it comes again.
    system: usize,
}

const MODES: [Mode; 3] = [
    Mode {
        number: 1, body: 2048, prefix: 240, symbols: 56, half: 121, beacon_half: 60, zc: (967, 48), description: (2, 0),
        system: 27,
    },
    Mode {
        number: 2, body: 1024, prefix: 140, symbols: 111, half: 61, beacon_half: 30, zc: (487, 12), description: (3, 72),
        system: 54,
    },
    Mode {
        number: 3, body: 2048, prefix: 56, symbols: 61, half: 121, beacon_half: 60, zc: (967, 48), description: (1, 128),
        system: 27,
    },
];

/// A spectrum mode (table 2, annex C): the lowest carrier of every half subband in use, in modes 1 and 3 and in mode 2, and
/// the same of the beacon.
struct Spectrum {
    index: u8,
    carriers: [&'static [i32]; 2],
    beacon: [&'static [i32]; 2],
}

const SPECTRA: [Spectrum; 6] = [
    Spectrum {
        index: 1,
        carriers: [&[-121, 1], &[-61, 1]],
        beacon: [&[-60, 1], &[-30, 1]],
    },
    Spectrum {
        index: 2,
        carriers: [&[-247, -125, 5, 127], &[-123, -61, 1, 63]],
        beacon: [&[-123, -62, 3, 64], &[-61, -30, 1, 32]],
    },
    Spectrum {
        index: 9,
        carriers: [&[-497, 377], &[-249, 189]],
        beacon: [&[-248, 189], &[-124, 95]],
    },
    Spectrum {
        index: 10,
        carriers: [&[-623, -501, 381, 503], &[-311, -249, 189, 251]],
        beacon: [&[-311, -250, 191, 252], &[-155, -124, 95, 126]],
    },
    Spectrum {
        index: 22,
        carriers: [&[-371, 251], &[-187, 127]],
        beacon: [&[-185, 126], &[-93, 64]],
    },
    Spectrum {
        index: 23,
        carriers: [&[-497, -375, 255, 377], &[-249, -187, 127, 189]],
        beacon: [&[-248, -187, 128, 189], &[-124, -93, 64, 95]],
    },
];

/// Where the beacon is looked for: bands of 50 kHz about each side of the centre, by the beacon carriers (796.875 Hz apart)
/// their inner edges are moved to zero by. Every spectrum mode fills one of them.
const BANDS: [(i32, &[u8]); 3] = [(0, &[1, 2]), (186, &[9, 10, 23]), (124, &[22, 23])];

impl Mode {
    /// Which of a spectrum's two lists of carriers holds.
    fn list(&self) -> usize {
        (self.number == 2) as usize
    }

    fn spacing_hz(&self) -> f64 {
        FS / self.body as f64
    }

    /// The pilots of symbol `q` (from 0) in a subband, as columns from 0, left to right.
    fn pilots(&self, q: usize) -> impl Iterator<Item = usize> {
        let (up, down, n) = match (self.half, q % 3) {
            (121, 0) => (122, 121, 11),
            (121, 1) => (126, 117, 10),
            (121, _) => (130, 113, 10),
            (_, 0) => (62, 61, 6),
            (_, 1) => (66, 57, 5),
            _ => (70, 53, 5),
        };
        (0..n).rev().map(move |p| down - 12 * p - 1).chain((0..n).map(move |p| up + 12 * p - 1))
    }

    /// The columns of the system information in a subband: the lower half's, then the upper half's.
    fn system_columns(&self) -> &'static [usize] {
        if self.half == 121 { &[10, 54, 74, 102, 143, 163, 191, 227] } else { &[14, 42, 83, 103] }
    }

    /// The columns of the data in symbol `q`.
    fn data_columns(&self, q: usize) -> Vec<usize> {
        let mut free = vec![true; 2 * self.half];
        self.pilots(q).chain(self.system_columns().iter().copied()).for_each(|c| free[c] = false);
        (0..free.len()).filter(|&c| free[c]).collect()
    }
}

/// The pilots' bits, a pair for each, for the first three symbols; the rest repeat them (x^11 + x^9 + 1).
fn pilot_values(n: usize) -> Vec<Complex32> {
    let mut r = [1u8, 0, 1, 0, 0, 1, 0, 1, 0, 1, 0];
    let axis = |b: u8| 1.0 - 2.0 * b as f32;
    (0..n)
        .map(|_| {
            let v = Complex32::new(axis(r[10]), axis(r[2]));
            let next = r[10] ^ r[8];
            r.rotate_right(1);
            r[0] = next;
            v
        })
        .collect()
}

/// The beacon's sequence.
fn beacon(m: &Mode, n: usize) -> Vec<Complex32> {
    let (len, step) = m.zc;
    (0..n as i64)
        .map(|k| {
            let turn = (step * (k * (k + 1) / 2) % len) as f64 / len as f64 * std::f64::consts::TAU;
            Complex64::from_polar(1.0, if k % 2 == 0 { -turn } else { turn })
        })
        .map(|v| Complex32::new(v.re as f32, v.im as f32))
        .collect()
}

/// Where the interleaver takes each of `n` cells from.
fn interleaving(n: usize) -> Vec<usize> {
    let s = n.next_power_of_two();
    let mut p = 0;
    (0..s)
        .map(|i| {
            if i > 0 {
                p = (5 * p + s / 4 - 1) % s;
            }
            p
        })
        .filter(|&p| p < n)
        .collect()
}

/// The scrambler's bits (x^12 + x^11 + x^8 + x^6 + 1), the same from the start of every frame.
fn scrambling(n: usize) -> Vec<u8> {
    let mut r = [0u8; 12];
    r[0] = 1;
    (0..n)
        .map(|_| {
            let out = r[11];
            let next = r[11] ^ r[10] ^ r[7] ^ r[5];
            r.rotate_right(1);
            r[0] = next;
            out
        })
        .collect()
}

/// The system information's CRC (x^6 + x^5 + x^3 + x^2 + x + 1, from ones).
fn crc6(bits: &[u8]) -> u8 {
    bits.iter().fold(0x3F, |c, &b| {
        let next = (c << 1) & 0x3F;
        if (c >> 5) ^ b == 1 { next ^ 0x2F } else { next }
    })
}

/// The control frame's CRC (x^8 + x^5 + x^4 + 1, from ones, inverted).
fn crc8(bytes: &[u8]) -> u8 {
    !bytes.iter().fold(0xFF, |c, &b| (0..8).fold(c ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ 0x31 } else { c << 1 }))
}

/// Whether the four bytes after `body` are its CRC-32 (inverted).
fn crc32_holds(body: &[u8], sum: &[u8]) -> bool {
    sum.len() == 4 && !crc32_bits(&bits_of(body)) == u32::from_be_bytes([sum[0], sum[1], sum[2], sum[3]])
}

fn bits_of(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().flat_map(|b| (0..8).rev().map(move |i| b >> i & 1)).collect()
}

fn bytes_of(bits: &[u8]) -> Vec<u8> {
    bits.chunks_exact(8).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modulation {
    Qpsk,
    Qam16,
    Qam64,
}

impl Modulation {
    fn of(code: u8) -> Option<Self> {
        [Modulation::Qpsk, Modulation::Qam16, Modulation::Qam64].get(code as usize).copied()
    }

    fn name(self) -> &'static str {
        ["QPSK", "16-QAM", "64-QAM"][self as usize]
    }

    /// Bits of a cell.
    fn bits(self) -> usize {
        2 * (self as usize + 1)
    }

    /// The soft bits of a cell multiplied by its channel's conjugate, whose power is `p` (> 0 means a 0). The bits take
    /// turns: one for the real part, one for the imaginary.
    fn soft(self, v: Complex32, p: f32, out: &mut Vec<f32>) {
        // half the distance between points, on this scale
        let d = p / [2f32, 10.0, 42.0][self as usize].sqrt();
        let mut at = [v.re, v.im];
        for k in 0..=self as usize {
            out.extend(at);
            if k < self as usize {
                let fold = d * (1 << (self as usize - k)) as f32;
                at = at.map(|a| a.abs() - fold);
            }
        }
    }
}

/// The system information (table 6), of which the CRC held.
#[derive(Clone, Copy, Debug, PartialEq)]
struct System {
    spectrum: u8,
    /// The frame in its superframe and the subframe in its frame, as sent.
    frame: u8,
    subframe: u8,
    /// How many frames' subframes are mixed: 1, 2 or 4.
    spread: u8,
    description: Modulation,
    data: Modulation,
    /// Two layers of data in one constellation.
    layered: bool,
    /// One code rate for all the data.
    even: bool,
    rate: Rate,
}

impl System {
    fn read(bits: &[u8]) -> Option<Self> {
        let f = |a: usize, b: usize| bits[a..=b].iter().fold(0u8, |v, x| v << 1 | x);
        if crc6(&bits[..42]) != f(42, 47) {
            return None;
        }
        Some(Self {
            spectrum: f(13, 18),
            frame: f(19, 20),
            subframe: f(21, 22),
            spread: *[1, 2, 4].get(f(23, 24).checked_sub(1)? as usize)?,
            description: Modulation::of(f(25, 26))?,
            data: Modulation::of(f(27, 28))?,
            layered: f(29, 30) != 0,
            even: f(31, 31) == 1,
            rate: Rate::of(f(32, 33)),
        })
    }

    /// Which frame of the superframe the data of its subframe `at` belongs to, and its place in it (clause 5.10).
    fn place(&self, at: usize) -> (usize, usize) {
        let n = self.spread as usize;
        (at / (4 * n) * n + at % n, at % (4 * n) / n)
    }
}

/// One stream of sound.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Stream {
    /// "mono", "stereo" or "5.1".
    pub channels: Option<&'static str>,
    pub sample_rate_hz: Option<u32>,
    /// ISO 639-2.
    pub language: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Programme {
    /// None when only the data channel told of it.
    pub id: Option<u16>,
    /// Empty until the data channel has been read.
    pub streams: Vec<Stream>,
    /// What its sound takes, bit/s.
    pub bit_rate: Option<u32>,
    /// Carries data besides sound, or alone.
    pub data: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Neighbour {
    pub id: u64,
    pub frequencies_hz: Vec<f64>,
}

/// The network a station belongs to.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Network {
    /// Its number, of 36 bits.
    pub id: u64,
    /// ISO 3166-1, three letters.
    pub country: Option<String>,
    pub name: Option<String>,
    /// A name in Chinese characters (GB 18030), which only the browser has a table of.
    pub name_gb: Option<Vec<u8>>,
    pub frequencies_hz: Vec<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// The centre of the signal, and of the FM station it stands beside, against the centre of the capture, Hz.
    pub freq_offset_hz: f64,
    /// Transmission mode, 1 to 3.
    pub mode: u8,
    /// Spectrum mode: 1 and 2 are digital alone, 9, 10, 22 and 23 leave room for an FM station in the middle.
    pub spectrum: u8,
    /// Beside an analogue station.
    pub hybrid: bool,
    /// What all its bands take together, and from the lowest carrier to the highest.
    pub bandwidth_hz: u32,
    pub span_hz: u32,
    pub modulation: &'static str,
    pub code_rate: &'static str,
    /// What the data channel carries, bit/s.
    pub bit_rate: u32,
    pub network: Option<Network>,
    pub neighbours: Vec<Neighbour>,
    pub programmes: Vec<Programme>,
    /// An emergency broadcast is announced.
    pub emergency: bool,
    /// Subframes whose system information passed its CRC, of all received whole.
    pub subframes: u32,
    pub subframes_total: u32,
    pub snr_db: f32,
    pub seconds: f32,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

// ----------------------------------------------------------------------------------------------------------------------
// The receiver

/// A CDR signal centred within a few kHz of `offset_hz` in a capture at `fs`.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    Finder::new(iq, fs)?.report(iq, offset_hz)
}

/// What the beacon says.
#[derive(Clone, Debug)]
struct Sync {
    mode: usize,
    spectrum: usize,
    /// About where the first beacon's sequence begins, after its prefix, samples.
    start: f64,
    error_hz: f64,
}

/// Looks for CDR around any frequency of a capture. Most stations have nothing beside them, so this is quick: one
/// spectrum of a stretch of the capture, and of it only the bands where the beacon would be, at an eighth of `FS`.
pub struct Finder {
    fs: f64,
    f: Vec<Complex32>,
    /// Samples of the stretch at an eighth of `FS`.
    len: usize,
}

impl Finder {
    /// None when the capture is too short for two beacons and a subframe.
    pub fn new(iq: &[Complex32], fs: f64) -> Option<Self> {
        if (iq.len() as f64) < 0.35 * fs {
            return None;
        }
        // a stretch that is a whole number of samples at both rates, and quick to transform
        let (a, b) = (fs.round() as usize, (FS / 8.0) as usize);
        let common = (1..=b).rev().find(|d| a % d == 0 && b % d == 0)?;
        let most = iq.len().min((0.7 * fs) as usize) / (a / common);
        let smooth = |mut n: usize| {
            [2, 3, 5].iter().for_each(|p| while n % p == 0 { n /= p });
            n == 1
        };
        let k = (1..=most).rev().find(|&k| smooth(k))?;
        let mut f = iq[..k * (a / common)].to_vec();
        FftPlanner::new().plan_fft_forward(f.len()).process(&mut f);
        Some(Self { fs, f, len: k * (b / common) })
    }

    /// The signal centred within a few kHz of `offset_hz`, read from the whole capture.
    pub fn report(&self, iq: &[Complex32], offset_hz: f64) -> Option<Report> {
        let sync = self.find(offset_hz)?;
        let mut r = read(&to_rate(iq, self.fs, offset_hz, FS), &sync)?;
        r.freq_offset_hz += offset_hz;
        r.seconds = (iq.len() as f64 / self.fs) as f32;
        Some(r)
    }

    /// The beacon around `offset_hz`, if it is there.
    fn find(&self, offset_hz: f64) -> Option<Sync> {
        // the outer carriers of the widest signal have to be in the capture
        if offset_hz.abs() + 0.8 * REACH_HZ > 0.5 * self.fs {
            return None;
        }
        let sides = BANDS.map(|(shift, _)| self.sides(offset_hz, shift));
        let mut found: Vec<(f64, usize, usize, usize, f64)> = Vec::new();
        for (band, y) in sides.iter().enumerate() {
            for mode in [0, 1] {
                if let Some((score, at, turn)) = repetition(y, mode) {
                    found.push((score, band, mode, at, turn));
                }
            }
        }
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found.iter().take(3).find_map(|&(_, band, mode, at, turn)| sequence(&sides[band], band, mode, at, turn))
    }

    /// The two 50 kHz bands on both sides of `offset_hz`, `shift` beacon carriers from it, next to each other at an eighth
    /// of `FS`. The repetition of the beacon keeps its phase, as they are moved by whole carriers.
    fn sides(&self, offset_hz: f64, shift: i32) -> Vec<Complex32> {
        let n = self.f.len() as i64;
        let bins = |hz: f64| (hz * n as f64 / self.fs).round() as i64;
        let spacing = 2.0 * MODES[0].spacing_hz();
        let (middle, moved) = (bins(offset_hz), bins(shift as f64 * spacing));
        let scale = 1.0 / n as f32;
        let mut y = vec![Complex32::default(); self.len];
        for k in 0..bins(62.0 * spacing) {
            y[k as usize] = self.f[(middle + moved + k).rem_euclid(n) as usize] * scale;
            y[self.len - 1 - k as usize] = self.f[(middle - moved - 1 - k).rem_euclid(n) as usize] * scale;
        }
        FftPlanner::new().plan_fft_inverse(y.len()).process(&mut y);
        y
    }
}

/// `x` at `FS` with only what lies between `lo` and `hi` from the centre, on both sides, and soft edges outside it.
fn between(x: &[Complex32], lo: f64, hi: f64) -> Vec<Complex32> {
    const EDGE: f64 = 3e3;
    let mut f = x.to_vec();
    f.resize(x.len().next_multiple_of(1 << 17), Complex32::default());
    let n = f.len();
    let mut planner = FftPlanner::new();
    planner.plan_fft_forward(n).process(&mut f);
    let edge = |d: f64| 0.5 + 0.5 * (std::f64::consts::PI * (d / EDGE).clamp(0.0, 1.0)).cos();
    for (i, v) in f.iter_mut().enumerate() {
        let at = i.min(n - i) as f64 * FS / n as f64;
        *v *= (edge(lo - at) * edge(at - hi) / n as f64) as f32;
    }
    planner.plan_fft_inverse(n).process(&mut f);
    f.truncate(x.len());
    f
}

/// The beacon's carriers in a window from `at`, two bins apart, without a turn of `turns` over the window (the frequency
/// error). A cosine window over both periods keeps the analogue station's spectrum out of them.
fn beacon_spectrum(x: &[Complex32], at: usize, turns: f64, fft: &dyn rustfft::Fft<f32>) -> Vec<Complex32> {
    let n = fft.len();
    let mut y: Vec<Complex32> = x[at..at + n]
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let part = std::f64::consts::TAU * i as f64 / n as f64;
            v * Complex32::from_polar(0.5 - 0.5 * part.cos() as f32, -(part * turns) as f32)
        })
        .collect();
    fft.process(&mut y);
    y
}

/// How the carriers of a beacon follow its known sequence: the sum of the turns from one to the next, whose angle tells
/// how far into the sequence the window began, and the most it could be. Every carrier counts the same, or a station on
/// the next channel would decide with its few strong ones.
fn likeness(y: &[Complex32], m: &Mode, halves: &[i32], known: &[Complex32], shift: i32) -> (Complex64, f64) {
    let (mut sum, mut all) = (Complex64::default(), 0f64);
    for (&low, known) in halves.iter().zip(known.chunks(m.beacon_half)) {
        let z = |i: usize| y[(2 * (low + shift + i as i32)).rem_euclid(y.len() as i32) as usize] * known[i].conj();
        for i in 0..m.beacon_half - 1 {
            let (a, b) = (z(i), z(i + 1));
            let p = a.conj() * b;
            sum += Complex64::new(p.re as f64, p.im as f64) / (p.norm() as f64).max(1e-30);
            all += 1.0;
        }
    }
    (sum, all)
}

/// Whether what repeats at `at` in the two sides `y` of a band is the beacon's sequence: which spectrum mode, and the whole
/// carriers of the frequency error.
fn sequence(y: &[Complex32], band: usize, mode: usize, at: usize, turn: f64) -> Option<Sync> {
    let m = &MODES[mode];
    let (shift, spectra) = BANDS[band];
    let shift = if mode == 1 { shift / 2 } else { shift };
    // the turn from one period to the next is over half the window
    let turns = 2.0 * turn / std::f64::consts::TAU;
    let fft = FftPlanner::new().plan_fft_forward(m.body / 8);
    // so that the window lies in the beacon whether its prefix is mode 1's or mode 3's
    let at = at + if mode == 1 { 21 } else { 10 };
    let places = (at..).step_by(SUBFRAME / 8).take_while(|a| a + fft.len() <= y.len());
    let looks: Vec<Vec<Complex32>> = places.map(|a| beacon_spectrum(y, a, turns, &*fft)).collect();
    let most = (MAX_ERROR_HZ / (2.0 * m.spacing_hz())) as i32;
    let mut best: Option<(f64, usize, i32, f64)> = None;
    for (s, sp) in SPECTRA.iter().enumerate().filter(|(_, sp)| spectra.contains(&sp.index)) {
        let halves: Vec<i32> = sp.beacon[m.list()].iter().map(|&low| if low < 0 { low + shift } else { low - shift }).collect();
        let known = beacon(m, halves.len() * m.beacon_half);
        for error in -most..=most {
            let each = looks.iter().map(|y| likeness(y, m, &halves, &known, error));
            let (sum, all) = each.fold((Complex64::default(), 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
            let score = sum.norm() / all.max(1e-30);
            if best.is_none_or(|b| score > b.0) {
                best = Some((score, s, error, sum.arg()));
            }
        }
    }
    let (score, spectrum, error, slope) = best?;
    let into = slope / std::f64::consts::TAU * (m.body / 2) as f64;
    let error_hz = (turns + 2.0 * error as f64) * m.spacing_hz();
    (score > LEAST_SEQUENCE).then(|| Sync { mode, spectrum, start: 8.0 * at as f64 - into, error_hz })
}

/// The best place of something that repeats as the beacon does, in `y` at an eighth of the rate: how well it does, where it
/// begins (in the first subframe) and by how much it turns in between.
fn repetition(y: &[Complex32], mode: usize) -> Option<(f64, usize, f64)> {
    let (lag, len, frame) = if mode == 1 { (64, 105, SUBFRAME / 8) } else { (128, 149, SUBFRAME / 8) };
    let n = y.len().checked_sub(lag + len)?;
    let mut sums = vec![(Complex64::default(), 0f64); frame.min(n)];
    let one = |i: usize| {
        let (a, b) = (y[i], y[i + lag]);
        let p = a.conj() * b;
        (Complex64::new(p.re as f64, p.im as f64), 0.5 * (a.norm_sqr() + b.norm_sqr()) as f64)
    };
    let (mut p, mut e) = (0..len).map(one).fold((Complex64::default(), 0.0), |s, v| (s.0 + v.0, s.1 + v.1));
    for i in 0..n {
        let s = &mut sums[i % frame];
        *s = (s.0 + p, s.1 + e);
        let (out, new) = (one(i), one(i + len));
        (p, e) = (p + new.0 - out.0, e + new.1 - out.1);
    }
    let score = |s: &(Complex64, f64)| s.0.norm() / s.1.max(1e-30);
    let at = (0..sums.len()).max_by(|&a, &b| score(&sums[a]).total_cmp(&score(&sums[b])))?;
    let best = score(&sums[at]);
    (best > LEAST_REPEAT).then(|| (best, at, sums[at].0.arg()))
}

/// A subframe's cells: what each carrier in use brought in every symbol, times its channel's conjugate and over the noise,
/// and the channel's power over the noise.
struct Subframe {
    cells: Vec<Vec<(Complex32, f32)>>,
}

/// Mode 1 or mode 3: their beacons differ only by the length of the prefix. The prefixes of the symbols tell.
fn one_or_three(y: &[Complex32], start: f64) -> usize {
    let score = |mode: usize| {
        let m = &MODES[mode];
        let (mut p, mut e) = (0f64, 1e-30f64);
        let first = start as usize + m.body;
        for at in (0..4 * m.symbols).map(|i| first + i / m.symbols * SUBFRAME + i % m.symbols * (m.body + m.prefix)) {
            let Some(w) = y.get(at..at + m.prefix + m.body) else { break };
            let c: Complex32 = w[..m.prefix].iter().zip(&w[m.body..]).map(|(a, b)| a.conj() * b).sum();
            p += c.norm() as f64;
            e += w[..m.prefix].iter().zip(&w[m.body..]).map(|(a, b)| 0.5 * (a.norm_sqr() + b.norm_sqr())).sum::<f32>() as f64;
        }
        p / e
    };
    if score(0) >= score(2) { 0 } else { 2 }
}

/// Where every beacon's sequence begins, by a line through all of them: the first, and samples from one to the next.
fn pace(y: &[Complex32], m: &Mode, spectrum: &Spectrum, start: f64) -> (f64, f64) {
    let halves = spectrum.beacon[m.list()];
    let known = beacon(m, halves.len() * m.beacon_half);
    let fft = FftPlanner::new().plan_fft_forward(m.body);
    let mut seen: Vec<(f64, f64)> = Vec::new();
    for k in 0.. {
        // a clock may drift by more than a window allows, so each is looked for where the last one was
        let near = seen.last().map_or(start + k as f64 * SUBFRAME as f64, |l| l.1 + (k as f64 - l.0) * SUBFRAME as f64);
        let at = near - 60.0;
        if at < 0.0 {
            continue;
        }
        if at as usize + m.body > y.len() {
            break;
        }
        let (sum, all) = likeness(&beacon_spectrum(y, at as usize, 0.0, &*fft), m, halves, &known, 0);
        if sum.norm() > LEAST_SEQUENCE * all {
            seen.push((k as f64, at.floor() - sum.arg() / std::f64::consts::TAU * (m.body / 2) as f64));
        }
    }
    if seen.is_empty() {
        return (start, SUBFRAME as f64);
    }
    let mean = |v: fn(&(f64, f64)) -> f64| seen.iter().map(v).sum::<f64>() / seen.len() as f64;
    let (mk, mt) = (mean(|s| s.0), mean(|s| s.1));
    let (num, den) = seen.iter().fold((0.0, 0.0), |a, s| (a.0 + (s.0 - mk) * (s.1 - mt), a.1 + (s.0 - mk).powi(2)));
    // three beacons at least, and a clock off by 150 ppm at most
    let per = SUBFRAME as f64 + if seen.len() < 3 { 0.0 } else { (num / den - SUBFRAME as f64).clamp(-20.0, 20.0) };
    (mt - per * mk, per)
}

/// The symbols of the subframe whose beacon begins at `start`, equalised by the pilots of each symbol and its neighbours.
fn demodulate(y: &[Complex32], m: &Mode, carriers: &[i32], pilots: &[Complex32], start: f64, stretch: f64) -> Subframe {
    let n = m.body;
    let fft = FftPlanner::new().plan_fft_forward(n);
    let early = m.prefix / 4;
    let grid: Vec<Vec<Complex32>> = (0..m.symbols)
        .map(|q| {
            let begins = start + stretch * (n + q * (n + m.prefix) + m.prefix) as f64;
            let at = begins as usize - early;
            let before = begins - at as f64;
            let mut w = y[at..at + n].to_vec();
            fft.process(&mut w);
            let turn = std::f64::consts::TAU * before / n as f64;
            let back = |c: i32| Complex32::from_polar(1.0, (turn * c as f64 % std::f64::consts::TAU) as f32);
            carriers.iter().map(|&c| w[c.rem_euclid(n as i32) as usize] * back(c)).collect()
        })
        .collect();
    let columns = 2 * m.half;
    let subbands = carriers.len() / columns;
    // the channel at every pilot: they have the power of two
    let row = |q: usize| (0..subbands).flat_map(move |t| m.pilots(q).map(move |c| t * columns + c));
    let per_row: Vec<usize> = (0..3).map(|q| row(q).count()).collect();
    let seen: Vec<Vec<(usize, Complex32)>> = grid
        .iter()
        .enumerate()
        .map(|(q, g)| {
            let first: usize = per_row[..q % 3].iter().sum();
            row(q).zip(&pilots[first..]).map(|(c, p)| (c, 0.5 * g[c] * p.conj())).collect()
        })
        .collect();
    let channel: Vec<Vec<Complex32>> = (0..m.symbols)
        .map(|q| {
            let mid = q.clamp(1, m.symbols - 2);
            let mut sums = vec![(Complex32::default(), 0f32); carriers.len()];
            for &(c, h) in seen[mid - 1..=mid + 1].iter().flatten() {
                // over the carriers of its own half only: the next half may lie elsewhere
                let half = c / m.half;
                for k in c.saturating_sub(12).max(half * m.half)..(c + 13).min((half + 1) * m.half) {
                    let w = 1.0 - k.abs_diff(c) as f32 / 13.0;
                    sums[k].0 += h * w;
                    sums[k].1 += w;
                }
            }
            sums.iter().map(|(h, w)| h / w.max(1e-9)).collect()
        })
        .collect();
    // the noise around every carrier, from what the pilots stray by: beside an FM station it is not even
    let mut noise = vec![(0f32, 0f32); carriers.len()];
    for (seen, h) in seen.iter().zip(&channel) {
        for &(c, v) in seen {
            let e = (v - h[c]).norm_sqr();
            let half = c / m.half;
            for s in &mut noise[c.saturating_sub(12).max(half * m.half)..(c + 13).min((half + 1) * m.half)] {
                *s = (s.0 + e, s.1 + 1.0);
            }
        }
    }
    let noise: Vec<f32> = noise.iter().map(|(e, n)| (e / n.max(1.0)).max(1e-20)).collect();
    let equalised = |(g, h): (&Vec<Complex32>, &Vec<Complex32>)| {
        (0..carriers.len()).map(|c| (g[c] * h[c].conj() / noise[c], h[c].norm_sqr() / noise[c])).collect()
    };
    Subframe { cells: grid.iter().zip(&channel).map(equalised).collect() }
}

impl Subframe {
    /// The system information, sent over and over in every subband.
    fn system(&self, m: &Mode) -> Option<System> {
        let columns = m.system_columns();
        let half = columns.len() / 2;
        let mut soft = vec![0f32; 216];
        for (q, row) in self.cells.iter().enumerate() {
            for band in row.chunks(2 * m.half) {
                for (i, &c) in columns.iter().enumerate() {
                    let at = 2 * ((q % m.system) * half + i % half);
                    soft[at] += band[c].0.re;
                    soft[at + 1] += band[c].0.im;
                }
            }
        }
        System::read(&viterbi(&deinterleave(&soft, 1), 48))
    }

    /// The data cells of subband `t`: the service description's, or the rest.
    fn data(&self, m: &Mode, t: usize, description: bool) -> Vec<Vec<(Complex32, f32)>> {
        let (whole, more) = m.description;
        let rows = self.cells.iter().enumerate().filter(|(q, _)| if description { *q <= whole } else { *q >= whole });
        rows.map(|(q, row)| {
            let cells = m.data_columns(q).into_iter().map(|c| row[t * 2 * m.half + c]);
            match (q == whole, description) {
                (true, true) => cells.take(more).collect(),
                (true, false) => cells.skip(more).collect(),
                _ => cells.collect(),
            }
        })
        .collect()
    }
}

/// Undoes the interleaving of `v`, whose cells are of `size` values.
fn deinterleave(v: &[f32], size: usize) -> Vec<f32> {
    let mut out = vec![0f32; v.len()];
    for (from, to) in v.chunks_exact(size).zip(interleaving(v.len() / size)) {
        out[to * size..(to + 1) * size].copy_from_slice(from);
    }
    out
}

/// Reads all of `x` at `FS`.
fn read(x: &[Complex32], sync: &Sync) -> Option<Report> {
    let spectrum = &SPECTRA[sync.spectrum];
    let list = (sync.mode == 1) as usize;
    let lows = spectrum.carriers[list];
    let half = MODES[sync.mode].half;
    let carriers: Vec<i32> = lows.iter().flat_map(|&low| low..low + half as i32).collect();
    let spacing = MODES[sync.mode].spacing_hz();
    let mut y = x.to_vec();
    crate::fm::Mixer::new(sync.error_hz, FS).process(&mut y);
    let reach = |f: fn(f64, f64) -> f64, from: f64| carriers.iter().map(|c| c.abs() as f64 * spacing).fold(from, f);
    let y = between(&y, reach(f64::min, f64::MAX) - 1e3, reach(f64::max, 0.0) + 1e3);
    let mode = if sync.mode == 1 { 1 } else { one_or_three(&y, sync.start) };
    let m = &MODES[mode];
    let (start, per) = pace(&y, m, spectrum, sync.start);
    let subbands = lows.len() / 2;
    let pilots = pilot_values(subbands * (0..3).map(|q| m.pilots(q).count()).sum::<usize>());

    // every subframe that is there whole
    let whole = m.body + m.symbols * (m.body + m.prefix);
    let subframes: Vec<Subframe> = (0..)
        .map(|k| start + per * k as f64)
        .take_while(|s| s + whole as f64 + 8.0 < y.len() as f64)
        .map(|s| demodulate(&y, m, &carriers, &pilots, s, per / SUBFRAME as f64))
        .collect();
    let systems: Vec<Option<System>> =
        subframes.iter().map(|s| s.system(m).filter(|s| s.spectrum == spectrum.index)).collect();
    let system = systems.iter().flatten().next().copied()?;
    // a subframe's place among sixteen, which those that could be read agree on
    let at = |k: usize, s: &System| (4 * s.frame as usize + s.subframe as usize + 16 - k % 16) % 16;
    let votes: Vec<usize> = systems.iter().enumerate().filter_map(|(k, s)| Some(at(k, s.as_ref()?))).collect();
    let first = *votes.iter().max_by_key(|v| votes.iter().filter(|w| w == v).count())?;
    // frames whole in the capture: the subframes of each, wherever they were spread
    let mut frames: BTreeMap<(usize, usize), [Option<usize>; 4]> = BTreeMap::new();
    for k in 0..subframes.len() {
        let (frame, part) = system.place((k + first) % 16);
        frames.entry(((k + first) / 16, frame)).or_default()[part] = Some(k);
    }

    let mut r = Report {
        freq_offset_hz: sync.error_hz,
        mode: m.number,
        spectrum: spectrum.index,
        hybrid: spectrum.index > 2,
        bandwidth_hz: 100_000 * subbands as u32,
        span_hz: (2.0 * (reach(f64::max, 0.0) + 0.5 * spacing)).round() as u32,
        modulation: system.data.name(),
        code_rate: system.rate.name(),
        bit_rate: 0,
        network: None,
        neighbours: Vec::new(),
        programmes: Vec::new(),
        emergency: false,
        subframes: systems.iter().flatten().count() as u32,
        subframes_total: systems.len() as u32,
        snr_db: 0.0,
        seconds: 0.0,
        constellation: constellation(&subframes, m, &carriers, system.data),
    };
    r.snr_db = r.constellation.as_ref().map_or(0.0, |c| c.mer_db);

    // the service description: every frame by itself, and all of them together when noise is too much for one
    let part = |k: Option<usize>| k.map_or(Vec::new(), |k| described(&subframes[k], m, subbands, system.description));
    let described: Vec<[Vec<f32>; 4]> = frames.values().map(|f| f.map(part)).collect();
    let mut tables = Tables::default();
    for f in described.iter().filter(|f| f.iter().all(|p| !p.is_empty())) {
        tables.read(&control_frame(f, subbands));
    }
    if tables.network.is_none() || tables.frames.is_empty() {
        let mut sum: [Vec<f32>; 4] = Default::default();
        for (part, p) in described.iter().flat_map(|f| f.iter().enumerate()).filter(|(_, p)| !p.is_empty()) {
            let s = &mut sum[part];
            s.resize(p.len(), 0.0);
            s.iter_mut().zip(p).for_each(|(a, b)| *a += b);
        }
        if sum.iter().all(|p| !p.is_empty()) {
            tables.read(&control_frame(&sum, subbands));
        }
    }
    // the programmes by the frames that carry them, and the share of the time those take
    let mut listed: Vec<((u8, usize), f64, Programme)> = Vec::new();
    for f in &tables.frames {
        // a station on air says none, though it uses all
        let share = if f.pattern == 0 { 1.0 } else { f.pattern.count_ones() as f64 / 4.0 };
        for (i, &id) in f.services.iter().enumerate() {
            listed.push(((f.id, i), share, Programme { id: Some(id), ..Default::default() }));
        }
    }

    // the data channel, for the headers of what it carries
    if system.even && !system.layered {
        let cells: usize = (0..subbands).map(|t| subframes[0].data(m, t, false).iter().map(Vec::len).sum::<usize>()).sum();
        r.bit_rate = ((4 * cells * system.data.bits() / WORD * system.rate.data()) as f64 / FRAME_S).round() as u32;
        let decoder = Decoder::new(system.rate);
        for f in frames.values() {
            let Some(parts) = f.iter().map(|k| k.map(|k| &subframes[k])).collect::<Option<Vec<_>>>() else { continue };
            let mut bits: Vec<u8> = data_channel(&parts, m, subbands, system.data)
                .chunks_exact(WORD)
                .flat_map(|w| decoder.decode(w, 30).unwrap_or(vec![0; system.rate.data()]))
                .collect();
            let n = bits.len();
            bits.iter_mut().zip(scrambling(n)).for_each(|(a, b)| *a ^= b);
            let Some(frame) = ServiceFrame::read(&bytes_of(&bits)) else { continue };
            r.emergency |= frame.emergency;
            for (i, p) in frame.programmes.into_iter().enumerate().filter_map(|(i, p)| Some((i, p?))) {
                let key = (frame.id, i);
                match listed.iter_mut().find(|l| l.0 == key) {
                    Some((_, share, l)) => {
                        let bit_rate = p.bit_rate.map(|b| (b as f64 * *share).round() as u32);
                        *l = Programme { id: l.id, bit_rate, ..p };
                    }
                    None => listed.push((key, 1.0, p)),
                }
            }
            if listed.iter().all(|l| !l.2.streams.is_empty() || l.2.data) {
                break;
            }
        }
    }
    r.programmes = listed.into_iter().map(|l| l.2).collect();
    (r.network, r.neighbours) = (tables.network, tables.neighbours);
    Some(r)
}

/// The cells of the data as they came, against the points they should lie on.
fn constellation(subframes: &[Subframe], m: &Mode, carriers: &[i32], modulation: Modulation) -> Option<Constellation> {
    let (low, high) = (carriers[0], *carriers.last()?);
    let columns: Vec<Vec<usize>> = (0..3).map(|q| m.data_columns(q)).collect();
    let mut cells = Vec::new();
    for s in subframes.iter().take(4) {
        for (q, row) in s.cells.iter().enumerate().skip(m.description.0 + 1) {
            for (t, band) in row.chunks(2 * m.half).enumerate() {
                let carrier = |c: usize| (carriers[t * 2 * m.half + c] - low) as u32;
                cells.extend(columns[q % 3].iter().map(|&c| (band[c].0 / band[c].1.max(1e-9), carrier(c))));
            }
        }
    }
    let ideal = square([4, 16, 64][modulation as usize]);
    measure_carriers(modulation.name(), &cells, (high - low + 1) as u32, m.spacing_hz(), &ideal)
}

/// The soft bits of the service description in a subframe, one subband after another.
fn described(s: &Subframe, m: &Mode, subbands: usize, modulation: Modulation) -> Vec<f32> {
    let mut out = Vec::new();
    for (v, p) in (0..subbands).flat_map(|t| s.data(m, t, true)).flatten() {
        modulation.soft(v, p, &mut out);
    }
    out
}

/// The control frame that the service description of four subframes holds: a subband's cells of all four come first, then
/// the next one's (figure 19).
fn control_frame(parts: &[Vec<f32>; 4], subbands: usize) -> Vec<u8> {
    let n = parts[0].len() / subbands;
    let soft: Vec<f32> = (0..subbands).flat_map(|t| parts.iter().flat_map(move |p| &p[t * n..(t + 1) * n])).copied().collect();
    let bits = viterbi(&deinterleave(&soft, 1), soft.len() / 4 - 6);
    bytes_of(&bits.iter().zip(scrambling(bits.len())).map(|(a, b)| a ^ b).collect::<Vec<_>>())
}

/// The soft bits of a frame's data channel. The interleaver works on blocks of one subband's size, but takes the subbands
/// in turns from one symbol to the next (clause 5.7.1).
fn data_channel(parts: &[&Subframe], m: &Mode, subbands: usize, modulation: Modulation) -> Vec<f32> {
    // rows of cells by subband, over all four subframes
    let mut rows: Vec<Vec<Vec<(Complex32, f32)>>> =
        (0..subbands).map(|t| parts.iter().flat_map(|s| s.data(m, t, false)).collect()).collect();
    for j in 0..subbands {
        let band = |i: usize| (j + i * (subbands - 1)) % subbands;
        let block: Vec<(Complex32, f32)> = (0..rows[0].len()).flat_map(|i| rows[band(i)][i].clone()).collect();
        let mut out = vec![(Complex32::default(), 0f32); block.len()];
        for (v, to) in block.iter().zip(interleaving(block.len())) {
            out[to] = *v;
        }
        let mut at = 0;
        for i in 0..rows[0].len() {
            let row = &mut rows[band(i)][i];
            let n = row.len();
            row.copy_from_slice(&out[at..at + n]);
            at += n;
        }
    }
    let mut soft = Vec::new();
    for (v, p) in rows.into_iter().flatten().flatten() {
        modulation.soft(v, p, &mut soft);
    }
    soft
}

// ----------------------------------------------------------------------------------------------------------------------
// The multiplex (GY/T 268.2-2013)

/// A service frame as the control frame announces it.
#[derive(Clone, Debug, PartialEq)]
struct FrameServices {
    id: u8,
    /// Which of a superframe's four frames carry it.
    pattern: u8,
    services: Vec<u16>,
}

/// What the control frames said.
#[derive(Default)]
struct Tables {
    network: Option<Network>,
    neighbours: Vec<Neighbour>,
    frames: Vec<FrameServices>,
}

impl Tables {
    /// The tables of a control frame, those whose CRC holds.
    fn read(&mut self, frame: &[u8]) {
        let head = (frame[0] as usize) << 2 | frame[1] as usize >> 6;
        let count = frame[1] as usize & 0x3F;
        if head != 2 + 2 * count || head >= frame.len() || crc8(&frame[..head]) != frame[head] {
            return;
        }
        let mut at = head + 1;
        for l in frame[2..head].chunks(2) {
            let len = u16::from_be_bytes([l[0], l[1]]) as usize;
            let Some(table) = frame.get(at..at + len) else { return };
            at += len;
            if len < 8 || !crc32_holds(&table[..len - 4], &table[len - 4..]) {
                continue;
            }
            match table[0] {
                1 => self.multiplex(&table[..len - 4]),
                2 => self.network(&table[..len - 4]),
                _ => {}
            }
        }
    }

    /// The service multiplex configuration: which service each part of the data channel belongs to.
    fn multiplex(&mut self, table: &[u8]) {
        let bits = bits_of(table);
        let mut at = 8 + 16 + 4 + 4 + 4 + 6;
        for _ in 0..take(&bits, &mut at, 6) {
            let id = take(&bits, &mut at, 6) as u8;
            at += 2;
            let pattern = take(&bits, &mut at, 4) as u8;
            let services = (0..take(&bits, &mut at, 4)).map(|_| take(&bits, &mut at, 16) as u16).collect();
            at += 16;
            if at > bits.len() {
                return;
            }
            if self.frames.iter().all(|f| f.id != id) {
                self.frames.push(FrameServices { id, pattern, services });
            }
        }
    }

    /// The network information: the network's name and frequencies in the first segment, neighbours in all.
    fn network(&mut self, table: &[u8]) {
        let bits = bits_of(table);
        let mut at = 8 + 16;
        let segment = take(&bits, &mut at, 4);
        at += 4 + 4 + 4;
        // frequencies count by 10 Hz
        let list = |at: &mut usize, n: u64| -> Vec<f64> {
            let all = (0..n).map_while(|_| (*at + 32 <= bits.len()).then(|| take(&bits, at, 32) as f64 * 10.0));
            all.collect::<Vec<_>>().into_iter().filter(|f| (87e6..=108e6).contains(f)).collect()
        };
        if segment == 0 {
            let country: Vec<u8> = (0..3).map(|_| take(&bits, &mut at, 8) as u8).collect();
            let id = take(&bits, &mut at, 36);
            let n = take(&bits, &mut at, 12);
            let frequencies_hz = list(&mut at, n);
            let len = take(&bits, &mut at, 8);
            let name: Vec<u8> = (0..len).map(|_| take(&bits, &mut at, 8) as u8).collect();
            if at > bits.len() {
                return;
            }
            let (name, name_gb) = text(&name);
            let country = country.iter().all(u8::is_ascii_uppercase).then(|| country.iter().map(|&c| c as char).collect());
            self.network.get_or_insert(Network { id, country, name, name_gb, frequencies_hz });
        }
        let n = take(&bits, &mut at, 6);
        at += 2;
        for _ in 0..n {
            let id = take(&bits, &mut at, 36);
            let count = take(&bits, &mut at, 4);
            let frequencies_hz = list(&mut at, count);
            at += 16;
            if at > bits.len() {
                return;
            }
            if self.neighbours.iter().all(|n| n.id != id) {
                self.neighbours.push(Neighbour { id, frequencies_hz });
            }
        }
    }
}

/// A text by the rules of China's service information (GB/T 28161 annex A, as DVB's): the first byte may say how it is
/// written, and without it the characters are Chinese ones, two bytes each, among plain ASCII.
fn text(bytes: &[u8]) -> (Option<String>, Option<Vec<u8>>) {
    let (kind, rest) = match bytes {
        [k @ 1..0x20, rest @ ..] => (*k, rest),
        _ => (0, bytes),
    };
    let clean = |s: String| {
        let s = s.trim().trim_matches('\0').to_string();
        (!s.is_empty() && !s.chars().any(char::is_control)).then_some(s)
    };
    match kind {
        0x11 | 0x14 => {
            let wide: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            (clean(String::from_utf16_lossy(&wide)), None)
        }
        0x15 => (clean(String::from_utf8_lossy(rest).into_owned()), None),
        _ if rest.is_ascii() => (clean(rest.iter().map(|&b| b as char).collect()), None),
        _ => (None, Some(rest.to_vec())),
    }
}

/// A frame of the data channel, by its headers.
#[derive(Debug, PartialEq)]
struct ServiceFrame {
    id: u8,
    emergency: bool,
    /// What each of its parts carries, for the parts whose CRC held.
    programmes: Vec<Option<Programme>>,
}

impl ServiceFrame {
    fn read(frame: &[u8]) -> Option<Self> {
        let head = *frame.first()? as usize;
        if head < 6 || !crc32_holds(frame.get(..head)?, frame.get(head..head + 4)?) {
            return None;
        }
        let bits = bits_of(&frame[..head]);
        let mut at = 8 + 4;
        let emergency = take(&bits, &mut at, 2) != 0;
        at += 2;
        let id = take(&bits, &mut at, 6) as u8;
        at += 6 + 4 + 4 + 4 + 4;
        let count = take(&bits, &mut at, 4) as usize;
        let mut from = head + 4;
        let mut programmes = Vec::new();
        for _ in 0..count.min((head - 6) / 3) {
            let len = take(&bits, &mut at, 24) as usize;
            programmes.push(frame.get(from..from + len).and_then(programme));
            from += len;
        }
        Some(Self { id, emergency, programmes })
    }
}

/// What a part of a service frame says of itself.
fn programme(part: &[u8]) -> Option<Programme> {
    let head = *part.first()? as usize;
    if head < 2 || !crc32_holds(part.get(..head)?, part.get(head..head + 4)?) {
        return None;
    }
    let bits = bits_of(&part[..head]);
    let mut at = 8;
    let mut flag = || {
        at += 1;
        bits[at - 1] == 1
    };
    let (time, audio, data, more) = (flag(), flag(), flag(), flag());
    let mut at = 16 + if time { 32 } else { 0 };
    let (mut bytes, mut count) = (0, 0);
    if audio {
        (bytes, count) = (take(&bits, &mut at, 21), take(&bits, &mut at, 3));
    }
    if data {
        at += 24;
    }
    let mut streams = vec![Stream::default(); count as usize];
    let mut declared = 0;
    for s in streams.iter_mut().filter(|_| more) {
        at += 4;
        let [rate, sampling, language] = [(); 3].map(|_| take(&bits, &mut at, 1) == 1);
        s.channels = ["mono", "stereo", "5.1"].get((take(&bits, &mut at, 3) as usize).wrapping_sub(1)).copied();
        at += 6;
        if rate {
            declared += take(&bits, &mut at, 14) as u32 * 100;
            at += 2;
        }
        if sampling {
            at += 4;
            let code = take(&bits, &mut at, 4) as usize;
            s.sample_rate_hz = [0, 0, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 96_000].get(code).copied().filter(|&f| f > 0);
        }
        if language {
            let code: String = (0..3).map(|_| take(&bits, &mut at, 8) as u8 as char).collect();
            s.language = Some(code.to_ascii_lowercase()).filter(|c| c.chars().all(|c| c.is_ascii_lowercase()));
        }
    }
    let bit_rate = if declared > 0 { declared } else { (bytes as f64 * 8.0 / FRAME_S).round() as u32 };
    Some(Programme { id: None, streams, bit_rate: Some(bit_rate).filter(|&b| b > 0), data })
}

/// A transmitter, for the tests here and in `wasm.rs`.
#[cfg(test)]
pub(crate) mod synth {
    use super::*;
    use crate::cdr_fec::encode;
    use crate::dab::encode_step;
    use crate::dvb_fec::put;
    use crate::filter::resample_poly;
    use crate::ofdm::synth::{Rng, drift};

    #[derive(Clone, Debug)]
    pub(crate) struct Station {
        pub mode: u8,
        pub spectrum: u8,
        pub spread: u8,
        pub description: Modulation,
        pub data: Modulation,
        /// 1/2 or 3/4, the rates there is an encoder of.
        pub rate: Rate,
        pub name: Vec<u8>,
    }

    impl Default for Station {
        fn default() -> Self {
            Self {
                mode: 1,
                spectrum: 9,
                spread: 1,
                description: Modulation::Qpsk,
                data: Modulation::Qpsk,
                rate: Rate::R3_4,
                name: b"Demo network".to_vec(),
            }
        }
    }

    /// What every station here is: the frequency of its network and its two programmes.
    pub(crate) const FREQUENCY_HZ: f64 = 98.7e6;
    pub(crate) const SERVICES: [u16; 2] = [1201, 1202];

    fn with_crc32(mut bits: Vec<u8>) -> Vec<u8> {
        let sum = !crc32_bits(&bits);
        put(&mut bits, sum as u64, 32);
        bytes_of(&bits)
    }

    fn control(st: &Station) -> Vec<u8> {
        let mut multiplex = Vec::new();
        for (v, n) in [(1, 8), (0, 16), (0, 4), (0, 4), (1, 4), (0, 6), (1, 6), (1, 6), (0, 1), (1, 1), (15, 4), (2, 4)] {
            put(&mut multiplex, v, n);
        }
        SERVICES.iter().for_each(|&s| put(&mut multiplex, s as u64, 16));
        put(&mut multiplex, 0, 16);
        let mut network = Vec::new();
        for (v, n) in [(2, 8), (0, 16), (0, 4), (0, 4), (1, 4), (0, 4)] {
            put(&mut network, v, n);
        }
        b"CHN".iter().for_each(|&c| put(&mut network, c as u64, 8));
        put(&mut network, 0x123, 36);
        put(&mut network, 1, 12);
        put(&mut network, (FREQUENCY_HZ / 10.0) as u64, 32);
        put(&mut network, st.name.len() as u64, 8);
        st.name.iter().for_each(|&c| put(&mut network, c as u64, 8));
        // one neighbour on one frequency
        for (v, n) in [(1, 6), (0, 2), (0x456, 36), (1, 4), (10_130_000, 32), (0, 16)] {
            put(&mut network, v, n);
        }
        let tables = [multiplex, network].map(with_crc32);
        let mut head = Vec::new();
        put(&mut head, 2 + 2 * tables.len() as u64, 10);
        put(&mut head, tables.len() as u64, 6);
        tables.iter().for_each(|t| put(&mut head, t.len() as u64, 16));
        let mut frame = bytes_of(&head);
        frame.push(crc8(&frame));
        frame.extend(tables.concat());
        frame
    }

    /// A frame of the data channel with two programmes in stereo, the second of them in Chinese and with data.
    fn service(rng: &mut Rng) -> Vec<u8> {
        let parts = [0u64, 1].map(|second| {
            let mut bits = Vec::new();
            // the time, the sound, the data and the extension
            for (v, n) in [(0, 8), (1, 1), (1, 1), (second, 1), (1, 1), (0, 1), (0, 3), (77, 32), (1500, 21), (1, 3)] {
                put(&mut bits, v, n);
            }
            if second == 1 {
                put(&mut bits, 100 << 3 | 1, 24);
            }
            for (v, n) in [(1, 4), (second, 1), (1, 1), (second, 1), (2, 3), (0, 6)] {
                put(&mut bits, v, n);
            }
            if second == 1 {
                put(&mut bits, 480 << 2, 16);
            }
            put(&mut bits, 7, 8);
            if second == 1 {
                b"zho".iter().for_each(|&c| put(&mut bits, c as u64, 8));
            }
            let len = bits.len() as u64 / 8;
            let mut first = Vec::new();
            put(&mut first, len, 8);
            bits[..8].copy_from_slice(&first);
            let mut part = with_crc32(bits);
            part.extend((0..1500 + 100 * second).map(|_| (rng.next() * 256.0) as u8));
            part
        });
        let mut bits = Vec::new();
        let head = [(17, 8), (1, 4), (0, 2), (0, 2), (1, 6), (0, 6), (1, 4), (1, 4), (0, 4), (0, 4), (2, 4)];
        for (v, n) in head.into_iter().chain(parts.iter().map(|p| (p.len() as u64, 24))).chain([(0, 40)]) {
            put(&mut bits, v, n);
        }
        let mut frame = with_crc32(bits);
        frame.extend(parts.concat());
        frame
    }

    impl Modulation {
        fn map(self, bits: &[u8]) -> Complex32 {
            let sign = |b: u8| 1.0 - 2.0 * b as f32;
            let axis = |of: usize| {
                let mut a = 1.0;
                for k in (1..=self as usize).rev() {
                    a = (2 << (self as usize - k)) as f32 + sign(bits[2 * k + of]) * a;
                }
                sign(bits[of]) * a / [2f32, 10.0, 42.0][self as usize].sqrt()
            };
            Complex32::new(axis(0), axis(1))
        }
    }

    /// `bytes` and then ones, `n` bits in all, scrambled.
    fn filled(bytes: &[u8], n: usize) -> Vec<u8> {
        let mut bits = bits_of(bytes);
        assert!(bits.len() <= n, "{} bits in {n}", bits.len());
        bits.resize(n, 1);
        bits.iter().zip(scrambling(n)).map(|(a, b)| a ^ b).collect()
    }

    fn convolved(info: &[u8]) -> Vec<u8> {
        let mut state = 0;
        let steps = info.iter().copied().chain([0; 6]).flat_map(|a| {
            let out = encode_step(state, a as usize);
            state = (state << 1 | a as usize) & 63;
            out
        });
        let coded: Vec<u8> = steps.collect();
        interleaving(coded.len()).iter().map(|&i| coded[i]).collect()
    }

    /// `superframes` of a station at `FS`, of power 1.
    pub(crate) fn signal(st: &Station, superframes: usize, seed: u64) -> Vec<Complex32> {
        let mut rng = Rng(seed);
        let m = &MODES[st.mode as usize - 1];
        let sp = SPECTRA.iter().find(|s| s.index == st.spectrum).unwrap();
        let lows = sp.carriers[m.list()];
        let (subbands, columns, n) = (lows.len() / 2, 2 * m.half, m.body);
        let carriers: Vec<i32> = lows.iter().flat_map(|&low| low..low + m.half as i32).collect();
        let pilots = pilot_values(subbands * (0..3).map(|q| m.pilots(q).count()).sum::<usize>());
        let system = |frame: usize, subframe: usize| {
            let mut bits = Vec::new();
            let spread = [1, 2, 4].iter().position(|&s| s == st.spread).unwrap() as u64 + 1;
            let fields = [
                (1, 1), (0, 9), (0, 3), (st.spectrum as u64, 6), (frame as u64, 2), (subframe as u64, 2), (spread, 2),
                (st.description as u64, 2), (st.data as u64, 2), (0, 2), (1, 1), (st.rate as u64, 2), (0, 2), (0, 6),
            ];
            fields.iter().for_each(|&(v, n)| put(&mut bits, v, n));
            let sum = crc6(&bits) as u64;
            put(&mut bits, sum, 6);
            bits
        };
        let ifft = FftPlanner::new().plan_fft_inverse(n);
        let mut out = Vec::new();
        // the cells of 16 subframes, by what they are for
        for _ in 0..superframes {
            let mut cells: Vec<Vec<Vec<Complex32>>> = vec![vec![vec![Complex32::default(); carriers.len()]; m.symbols]; 16];
            for frame in 0..4 {
                let parts: Vec<usize> = (0..4)
                    .map(|part| {
                        let s = System::read(&system(0, 0)).unwrap();
                        (0..16).find(|&at| s.place(at) == (frame, part)).unwrap()
                    })
                    .collect();
                // every cell of the description, then of the data, in the order they are filled
                for description in [true, false] {
                    let places: Vec<Vec<Vec<(usize, usize, usize)>>> = (0..subbands)
                        .map(|t| {
                            let row = |q: usize| m.data_columns(q).into_iter().enumerate().filter(move |(i, _)| {
                                (q < m.description.0 || q == m.description.0 && *i < m.description.1) == description
                            });
                            let rows = parts.iter().flat_map(|&s| (0..m.symbols).map(move |q| (s, q)));
                            let cells = |(s, q)| row(q).map(move |(_, c)| (s, q, t * columns + c)).collect::<Vec<_>>();
                            rows.map(cells).filter(|r| !r.is_empty()).collect()
                        })
                        .collect();
                    let count: usize = places.iter().flatten().map(Vec::len).sum();
                    if description {
                        let coded = convolved(&filled(&control(st), count * st.description.bits() / 4 - 6));
                        for (&(s, q, c), b) in places.iter().flatten().flatten().zip(coded.chunks(st.description.bits())) {
                            cells[s][q][c] = st.description.map(b);
                        }
                        continue;
                    }
                    let words = count * st.data.bits() / WORD;
                    assert_eq!(words * WORD, count * st.data.bits());
                    let data = filled(&service(&mut rng), words * st.rate.data());
                    let coded: Vec<u8> = data.chunks(st.rate.data()).flat_map(|d| encode(st.rate, d)).collect();
                    let points: Vec<Complex32> = coded.chunks(st.data.bits()).map(|b| st.data.map(b)).collect();
                    let at = |t: usize, i: usize| {
                        places[..t].iter().flatten().chain(&places[t][..i]).map(Vec::len).sum::<usize>()
                    };
                    for j in 0..subbands {
                        let band = |i: usize| (j + i * (subbands - 1)) % subbands;
                        let rows: Vec<(usize, usize)> = (0..places[0].len()).map(|i| (band(i), i)).collect();
                        let of = |&(t, i): &(usize, usize)| (0..places[t][i].len()).map(move |k| (t, i, k));
                        let row = |r: &(usize, usize)| points[at(r.0, r.1)..][..places[r.0][r.1].len()].to_vec();
                        let block: Vec<Complex32> = rows.iter().flat_map(row).collect();
                        for ((t, i, k), from) in rows.iter().flat_map(of).zip(interleaving(block.len())) {
                            let (s, q, c) = places[t][i][k];
                            cells[s][q][c] = block[from];
                        }
                    }
                }
            }
            for (k, rows) in cells.iter_mut().enumerate() {
                let info = system(k / 4, k % 4);
                let coded = convolved(&info);
                let half = m.system_columns().len() / 2;
                for (q, row) in rows.iter_mut().enumerate() {
                    let first: usize = (0..q % 3).map(|q| subbands * m.pilots(q).count()).sum();
                    let places = (0..subbands).flat_map(|t| m.pilots(q).map(move |c| t * columns + c));
                    places.zip(&pilots[first..]).for_each(|(c, p)| row[c] = *p);
                    for t in 0..subbands {
                        for (i, &c) in m.system_columns().iter().enumerate() {
                            let at = 2 * ((q % m.system) * half + i % half);
                            row[t * columns + c] = Modulation::Qpsk.map(&coded[at..at + 2]) * 2f32.sqrt();
                        }
                    }
                }
                let halves = sp.beacon[m.list()];
                let known = beacon(m, halves.len() * m.beacon_half);
                let mut first = vec![Complex32::default(); n];
                for (i, v) in known.iter().enumerate() {
                    let c = 2 * (halves[i / m.beacon_half] + (i % m.beacon_half) as i32);
                    first[c.rem_euclid(n as i32) as usize] = v * (carriers.len() as f32 / known.len() as f32).sqrt();
                }
                let prefix = SUBFRAME - n - m.symbols * (n + m.prefix);
                let symbols = rows.iter().map(|row| {
                    let mut y = vec![Complex32::default(); n];
                    carriers.iter().zip(row).for_each(|(&c, v)| y[c.rem_euclid(n as i32) as usize] = *v);
                    (y, m.prefix)
                });
                for (mut y, prefix) in std::iter::once((first, prefix)).chain(symbols) {
                    ifft.process(&mut y);
                    let k = 1.0 / (carriers.len() as f32).sqrt();
                    out.extend(y[n - prefix..].iter().chain(&y).map(|v| v * k));
                }
            }
        }
        out
    }

    /// How a capture has the station: from `from` for `seconds`, `offset_hz` from the centre, with a clock off by `ppm`
    /// and noise `snr_db` under the station in its own carriers.
    #[derive(Clone, Copy, Debug)]
    pub(crate) struct Path {
        pub fs: f64,
        pub from: f64,
        pub seconds: f64,
        pub offset_hz: f64,
        pub ppm: f64,
        pub snr_db: f32,
    }

    pub(crate) fn received(st: &Station, p: Path) -> Vec<Complex32> {
        let x = signal(st, ((p.from + p.seconds) / 2.56).ceil() as usize, 7);
        let x = &x[(p.from * FS) as usize..((p.from + p.seconds) * FS) as usize];
        let common = (1..=FS as u64).rev().find(|d| p.fs as u64 % d == 0 && FS as u64 % d == 0).unwrap();
        let (up, down) = (p.fs as u64 / common, FS as u64 / common);
        let mut x = drift(&resample_poly(x, up as usize, down as usize), p.ppm);
        crate::fm::Mixer::new(-p.offset_hz, p.fs).process(&mut x);
        // the noise fills the capture, the signal 100 or 200 kHz of it
        let width = if [1, 9, 22].contains(&st.spectrum) { 100e3 } else { 200e3 };
        let sigma = (10f32.powf(-p.snr_db / 10.0) * (p.fs / width) as f32 / 2.0).sqrt();
        let mut rng = Rng(3);
        x.iter().map(|v| v + Complex32::new(rng.gauss(), rng.gauss()) * sigma).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::Rng;
    use synth::{Path, SERVICES, Station, received};

    #[test]
    fn stations_are_read_in_every_mode() {
        use Modulation::*;
        let cases = [
            (1, 9, 1, Qpsk, Qpsk, Rate::R3_4, 1.5, 9.0),
            (2, 10, 1, Qpsk, Qam16, Rate::R1_2, 1.5, 11.0),
            (3, 22, 1, Qam16, Qpsk, Rate::R1_2, 1.5, 9.0),
            (1, 23, 2, Qpsk, Qam64, Rate::R3_4, 2.6, 22.0),
            (2, 1, 4, Qpsk, Qpsk, Rate::R1_2, 5.2, 7.0),
            (3, 2, 4, Qam64, Qam16, Rate::R3_4, 5.2, 20.0),
        ];
        for (i, (mode, spectrum, spread, description, data, rate, seconds, snr_db)) in cases.into_iter().enumerate() {
            let st = Station { mode, spectrum, spread, description, data, rate, ..Default::default() };
            let (ppm, offset) = ([30.0, -40.0, 12.0][i % 3], [1_700.0, -3_300.0][i % 2]);
            let from = 0.31 + 0.07 * i as f64;
            let x = received(&st, Path { fs: 1.2e6, from, seconds, offset_hz: 90e3 + offset, ppm, snr_db });
            let r = report(&x, 1.2e6, 90e3).unwrap_or_else(|| panic!("{st:?}"));
            assert_eq!((r.mode, r.spectrum, r.hybrid), (mode, spectrum, spectrum > 2), "{st:?}");
            assert_eq!((r.modulation, r.code_rate), (data.name(), rate.name()));
            assert!((r.freq_offset_hz - 90e3 - offset).abs() < 15.0, "{st:?}: {}", r.freq_offset_hz);
            assert!(r.subframes == r.subframes_total && r.subframes >= 7, "{st:?}: {}/{}", r.subframes, r.subframes_total);
            assert!((r.snr_db - snr_db).abs() < 2.5, "{st:?}: {} dB", r.snr_db);
            let net = r.network.expect("a network");
            assert_eq!((net.id, net.country.as_deref(), net.name.as_deref()), (0x123, Some("CHN"), Some("Demo network")));
            assert_eq!(net.frequencies_hz, [synth::FREQUENCY_HZ]);
            assert_eq!(r.neighbours, [Neighbour { id: 0x456, frequencies_hz: vec![101.3e6] }]);
            let stream = |language: Option<&str>| {
                vec![Stream { channels: Some("stereo"), sample_rate_hz: Some(48_000), language: language.map(Into::into) }]
            };
            let first = Programme { id: Some(SERVICES[0]), streams: stream(None), bit_rate: Some(18_750), data: false };
            let second = Programme { id: Some(SERVICES[1]), streams: stream(Some("zho")), bit_rate: Some(48_000), data: true };
            assert_eq!(r.programmes, [first, second], "{st:?}");
        }
    }

    #[test]
    fn a_station_is_read_beside_a_stronger_fm_one() {
        let name = [&[0x13][..], &[0xB9, 0xE3, 0xB2, 0xA5]].concat();
        let path = Path { fs: 1.2e6, from: 0.5, seconds: 1.5, offset_hz: 200e3, ppm: 20.0, snr_db: 60.0 };
        let x = received(&Station { name: name.clone(), ..Default::default() }, path);
        let mut st = crate::rds_synth::SynthStation::example(200e3);
        st.level = 0.8;
        let fm = crate::filter::cs8_to_complex(&crate::rds_synth::synth_cs8(1.2e6, 1.5, &[st], 0.01, 4));
        // the FM station 15 dB stronger, and another one next to it
        let mut other = crate::rds_synth::SynthStation::example(-200e3);
        other.level = 0.8;
        let other = crate::filter::cs8_to_complex(&crate::rds_synth::synth_cs8(1.2e6, 1.5, &[other], 0.0, 5));
        let both: Vec<Complex32> = x.iter().zip(&fm).zip(&other).map(|((x, f), o)| x * 0.14 + f + o * 0.5).collect();
        let r = report(&both, 1.2e6, 200e3).expect("CDR");
        assert_eq!((r.mode, r.spectrum, r.subframes), (1, 9, r.subframes_total));
        let net = r.network.unwrap();
        assert_eq!((net.name, net.name_gb.as_deref()), (None, Some(&name[1..])));
        assert_eq!(r.programmes.iter().map(|p| p.streams.len()).collect::<Vec<_>>(), [1, 1]);
        // the station alone has nothing beside it, and neither has the CDR's own band as a centre
        assert!(report(&fm, 1.2e6, 200e3).is_none());
        for off in [-200e3, 0.0, 100e3, 300e3] {
            assert!(report(&both, 1.2e6, off).is_none(), "{off}");
        }
    }

    #[test]
    fn noise_and_other_ofdm_are_not_cdr() {
        let mut rng = Rng(11);
        for _ in 0..6 {
            let x: Vec<Complex32> = (0..840_000).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
            assert!(report(&x, 1.2e6, 0.0).is_none());
        }
        let ensemble = crate::dab::demo_ensemble();
        let dab = crate::filter::cs8_to_complex(&crate::dab::synth_capture(&ensemble, 0.0, 0.0, 0.0, 0.7, 2));
        assert!(report(&dab, crate::dab::FS, 0.0).is_none());
        // a tone repeats at any distance
        let tone: Vec<Complex32> = (0..840_000).map(|i| Complex32::from_polar(1.0, i as f32 * 0.9)).collect();
        assert!(report(&tone, 1.2e6, 170e3).is_none());
        assert!(report(&[], 1.2e6, 0.0).is_none());
    }

    #[test]
    fn sums_are_checked() {
        // x^6 + x^5 + x^3 + x^2 + x + 1 from ones, and CRC-8 with 0x31 inverted ("123456789" gives F7 before that)
        assert_eq!(crc8(b"123456789"), !0xF7);
        let bits = [1u8; 42];
        let sum = crc6(&bits);
        let word: Vec<u8> = bits.iter().copied().chain((0..6).rev().map(|i| sum >> i & 1)).collect();
        assert_eq!(crc6(&word), 0);
    }
}
