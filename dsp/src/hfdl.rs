//! HFDL, the data link of aircraft over oceans and poles, where nothing on VHF reaches (ICAO Annex 10, volume III,
//! chapter 11; the frames are from the draft manual in the report of AMCP/5, appendices C and D). About fifteen ground
//! stations cover the world between 2.8 and 22 MHz. Each repeats a squitter every 32 s on each of its frequencies, and
//! aircraft answer in the slots between them: where they are, and ACARS messages.
//!
//! A burst is a carrier 1440 Hz above the channel's frequency, on for a quarter of a second as it is, then with phase
//! shift keying at 1800 symbols a second. It opens with two sequences A of 127 symbols, a sequence M1 whose shift tells
//! the rate and the length, and nine probes T. After that come 72 or 168 times 30 symbols of data and a probe. The
//! data's two, four or eight phases carry a convolutional code, interleaved over the whole burst.
//!
//! The listener takes a stream apart with one large FFT, so that all the channels in it cost as much as one: a line
//! that has stood for a tenth of a second and then spreads opens its channel. Short waves arrive by several paths a few
//! milliseconds apart, so the symbols go through an equaliser fitted to the opening and refitted at every probe.

use std::f64::consts::TAU;
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::acars::{self, Acars};
use crate::arinc622;
use crate::constellation::{self, Constellation};
use crate::vdl2::crc_x25;
use crate::voice::viterbi;

/// Where aircraft have short waves to themselves (the ITU's allocations to the aeronautical mobile service, the same
/// everywhere but for a few edges), Hz.
pub const BANDS: [(f64, f64); 12] = [
    (2.85e6, 3.155e6),
    (3.4e6, 3.5e6),
    (4.65e6, 4.75e6),
    (5.45e6, 5.73e6),
    (6.525e6, 6.765e6),
    (8.815e6, 9.04e6),
    (10.005e6, 10.1e6),
    (11.175e6, 11.4e6),
    (13.2e6, 13.36e6),
    (15.01e6, 15.1e6),
    (17.9e6, 18.03e6),
    (21.924e6, 22e6),
];
/// Whether any of `lo..hi` (Hz) lies in them.
pub fn in_range(lo: f64, hi: f64) -> bool {
    BANDS.iter().any(|&(a, b)| lo < b && hi > a)
}

/// The carrier lies this far above the frequency a channel goes by (that of a receiver of its upper sideband).
const CARRIER_HZ: f64 = 1440.0;
const BAUD: f64 = 1800.0;
const ROLLOFF: f64 = 0.31;

// ---------- the burst ----------

const A: [u8; 127] = bits_of(b"0101101110111100011101000101011100000011110110011000100100110011111001000001000110101010011011010010100001011000011001011111110");
/// M1 before its shift: a maximal sequence.
const M1: [u8; 127] = bits_of(b"0111011011110100010110010111110001000000110011011000111001110101110000100110000010101011010010010100111100100011010100001111111");
const T: [u8; 15] = bits_of(b"000100110101111");
const SCRAMBLER: u128 = 0x131B_C425_0F8C_15EF_CD6A_EC99_6E23_68;
/// The symbols before the data: A twice, M1, the first 15 of M1 again, and nine probes.
const OPENING: usize = 531;
const DATA: usize = 30;
const FRAME: usize = 45;
/// The convolutional code (133 and 171 octal, the newest bit last).
const POLYS: [u32; 2] = [0o155, 0o117];

const fn bits_of<const N: usize, const M: usize>(s: &[u8; M]) -> [u8; N] {
    let mut out = [0; N];
    let mut i = 0;
    while i < N && i < M {
        out[i] = s[i] - b'0';
        i += 1;
    }
    out
}

/// What M1's shift says.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mode {
    /// Bits a second.
    rate: u16,
    /// Seconds of data: 4.2 rather than 1.8.
    long: bool,
    shift: usize,
}

const MODES: [Mode; 8] = [
    Mode { rate: 300, long: false, shift: 72 },
    Mode { rate: 600, long: false, shift: 82 },
    Mode { rate: 1200, long: false, shift: 113 },
    Mode { rate: 1800, long: false, shift: 123 },
    Mode { rate: 300, long: true, shift: 61 },
    Mode { rate: 600, long: true, shift: 103 },
    Mode { rate: 1200, long: true, shift: 93 },
    Mode { rate: 1800, long: true, shift: 9 },
];

impl Mode {
    fn frames(&self) -> usize {
        if self.long { 168 } else { 72 }
    }

    fn bits_per_symbol(&self) -> usize {
        match self.rate {
            1200 => 2,
            1800 => 3,
            _ => 1,
        }
    }

    fn coded(&self) -> usize {
        self.frames() * DATA * self.bits_per_symbol()
    }

    fn symbols(&self) -> usize {
        OPENING + self.frames() * FRAME
    }

    /// Which of the coder's bits is the `i`th sent: 40 rows are filled column by column, every ninth row, and read
    /// going down and 17 or 23 columns back.
    fn interleaved(&self, i: usize) -> usize {
        let columns = (self.coded() / 40) as i64;
        let back = if self.long { 23 } else { 17 };
        let (row, turn) = ((i % 40) as i64, (i / 40) as i64);
        let column = (turn * (1 - 40 * back) - back * row).rem_euclid(columns);
        column as usize * 40 + (9 * row as usize) % 40
    }

    /// The symbols whose phase is known, from the first of A.
    fn known(&self, n: usize) -> Option<f64> {
        let bit = match n {
            0..254 => A[n % 127],
            254..396 => M1[(n - 254 + self.shift) % 127],
            396..OPENING => T[(n - 396) % 15],
            _ => T[((n - OPENING) % FRAME).checked_sub(DATA)?],
        };
        Some(1.0 - 2.0 * bit as f64)
    }
}

/// Gray's order: the phase, in steps of a turn over the points there are, that stands for some bits, the first in the
/// lowest place.
const PHASES: [&[usize]; 4] = [&[0], &[0, 1], &[0, 1, 3, 2], &[0, 1, 3, 2, 7, 6, 4, 5]];

/// The points of a constellation in the order of the bits they stand for.
fn points(bits: usize) -> Vec<Complex64> {
    let turn = PHASES[bits];
    (0..1 << bits).map(|v| Complex64::from_polar(1.0, TAU * turn[v] as f64 / turn.len() as f64)).collect()
}

fn scrambled(n: usize) -> f64 {
    1.0 - 2.0 * (SCRAMBLER >> (119 - n % 120) & 1) as f64
}

/// Octets of a burst from the likelihood of each bit sent.
fn decode(soft: &[f32], mode: Mode) -> Vec<u8> {
    let mut code = vec![0f32; mode.coded()];
    for (i, &s) in soft.iter().enumerate() {
        code[mode.interleaved(i)] = s;
    }
    if mode.rate == 300 {
        code = code.chunks_exact(2).map(|c| c[0] + c[1]).collect();
    }
    viterbi(&code, POLYS, 6).chunks_exact(8).map(|b| b.iter().enumerate().fold(0, |a, (i, &x)| a | x << i)).collect()
}

// ---------- the frames ----------

/// A stretch of octets that ends with its own check sequence, without it.
fn checked(b: &[u8]) -> Option<&[u8]> {
    (b.len() > 2 && crc_x25(b, 0xFFFF) == 0xF0B8).then(|| &b[..b.len() - 2])
}

/// Where an aircraft says it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Position {
    pub flight: String,
    pub lat: f64,
    pub lon: f64,
    /// UTC, seconds since midnight.
    pub at_s: u32,
}

/// What a burst says, once its check sequences held.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Packet {
    /// "squitter" (a ground station's, every 32 s), "up" (to aircraft) or "down" (from one).
    pub kind: &'static str,
    /// The ground station's number.
    pub station: u8,
    /// Its clock runs on UTC.
    pub synced: bool,
    /// The number the station gave the aircraft that sends, for as long as they are in touch (255: none yet).
    pub number: Option<u8>,
    /// Aircraft joining the station, by their address, and the number each is given in the answer.
    pub log_ons: Vec<(u32, Option<u8>)>,
    pub positions: Vec<Position>,
    pub acars: Vec<Acars>,
    /// Packets with other contents, or parts of longer ones.
    pub others: u32,
}

fn address(b: [u8; 3]) -> u32 {
    b.iter().fold(0, |v, b| v << 8 | b.reverse_bits() as u32)
}

/// 20 bits as a signed share of 180 degrees.
fn degrees(v: u32) -> f64 {
    let v = v as i32 & 0xF_FFFF;
    (if v >> 19 == 1 { v - (1 << 20) } else { v }) as f64 * 180.0 / 0x7_FFFF as f64
}

impl Packet {
    fn parse(b: &[u8]) -> Option<Packet> {
        let station = |b: &[u8]| (b[1] & 0x7F, b[1] >> 7 == 1);
        if b[0] & 1 == 0 {
            let s = checked(b.get(..66)?)?;
            let (station, synced) = station(s);
            return Some(Packet { kind: "squitter", station, synced, ..Default::default() });
        }
        let down = b[0] & 2 != 0;
        // sizes of the packets, by the header
        let mut sizes: Vec<usize> = Vec::new();
        let head = if down {
            let n = (b[0] >> 2 & 15) as usize;
            sizes.extend(b.get(6..6 + n)?.iter().map(|&s| s as usize + 1));
            6 + n
        } else {
            let mut at = 2;
            for _ in 0..=(b[0] >> 4 & 7) {
                let n = (b.get(at + 1)? >> 4) as usize;
                sizes.extend(b.get(at + 2..at + 2 + n)?.iter().map(|&s| s as usize + 1));
                at += 2 + n;
            }
            at
        };
        let (station, synced) = station(checked(b.get(..head + 2)?)?);
        let mut p = Packet { kind: if down { "down" } else { "up" }, station, synced, number: down.then_some(b[2]), ..Default::default() };
        let mut at = head + 2;
        for n in sizes {
            if let Some(l) = b.get(at..at + n).and_then(checked) {
                p.link(l);
            }
            at += n;
        }
        Some(p)
    }

    /// One packet of the link layer: its type, then what it carries.
    fn link(&mut self, l: &[u8]) {
        match (l[0], &l[1..]) {
            // log-on requests (new, resumed), then their answers. The address goes out from its highest bit, unlike the
            // rest (the draft doesn't say; a recorded one lies in the block of the flight's country only this way)
            (0x8F | 0xBF | 0x4F, &[a, b, c, ..]) => self.log_ons.push((address([a, b, c]), None)),
            (0x9F | 0x5F, &[a, b, c, number, ..]) => self.log_ons.push((address([a, b, c]), Some(number))),
            (_, [0xFF, 0xD1, d @ ..]) if d.len() >= 13 => {
                let v = u64::from_le_bytes([d[6], d[7], d[8], d[9], d[10], d[11], d[12], 0]);
                let flight = d[..6].iter().map(|&c| (c & 0x7F) as char).filter(|c| c.is_ascii_graphic()).collect();
                let (lat, lon) = (degrees(v as u32 & 0xF_FFFF), degrees((v >> 20) as u32 & 0xF_FFFF));
                let at_s = (v >> 40) as u32 * 2;
                // an aircraft without a position yet sends one that cannot be
                if lat.abs() <= 90.0 && at_s < 86_400 && (lat, lon) != (0.0, 0.0) {
                    self.positions.push(Position { flight, lat, lon, at_s });
                } else {
                    self.others += 1;
                }
            }
            (_, [0xFF, 0xFF, 0x01, d @ ..]) => match acars::parse(d) {
                Some(a) => self.acars.push(a),
                None => self.others += 1,
            },
            _ => self.others += 1,
        }
    }
}

// ---------- one channel ----------

/// Taps of the equaliser on each side of the symbol, half a symbol apart.
const REACH: usize = 12;
const TAPS: usize = 2 * REACH + 1;
/// What counts of the past after each symbol: about 130 of them, 70 ms, shape the equaliser.
const MEMORY: f64 = 0.9925;

/// The least squares behind an equaliser: what came in against what was sent.
struct Fit {
    r: Vec<Complex64>,
    b: [Complex64; TAPS],
}

impl Fit {
    fn new() -> Self {
        Self { r: vec![Complex64::default(); TAPS * TAPS], b: [Complex64::default(); TAPS] }
    }

    fn fade(&mut self, by: f64) {
        self.r.iter_mut().chain(&mut self.b).for_each(|v| *v *= by);
    }

    fn add(&mut self, x: &[Complex64; TAPS], sent: Complex64, weight: f64) {
        for i in 0..TAPS {
            let c = x[i].conj() * weight;
            self.b[i] += c * sent;
            for j in 0..=i {
                self.r[i * TAPS + j] += c * x[j];
            }
        }
    }

    /// The taps, by Cholesky's method. The band beyond the signal's is empty, so the matrix needs something on its
    /// diagonal.
    fn solve(&self) -> [Complex64; TAPS] {
        let mut a = self.r.clone();
        let mut w = self.b;
        let hold = 1e-3 * (0..TAPS).map(|i| a[i * TAPS + i].re).sum::<f64>() / TAPS as f64 + 1e-30;
        for i in 0..TAPS {
            for j in 0..=i {
                let dot: Complex64 = (0..j).map(|k| a[i * TAPS + k] * a[j * TAPS + k].conj()).sum();
                let v = a[i * TAPS + j] - dot;
                a[i * TAPS + j] = if i == j { Complex64::new((v.re + hold).max(hold).sqrt(), 0.0) } else { v / a[j * TAPS + j].re };
            }
        }
        for i in 0..TAPS {
            let s: Complex64 = (0..i).map(|k| a[i * TAPS + k] * w[k]).sum();
            w[i] = (w[i] - s) / a[i * TAPS + i].re;
        }
        for i in (0..TAPS).rev() {
            let s: Complex64 = (i + 1..TAPS).map(|k| a[k * TAPS + i].conj() * w[k]).sum();
            w[i] = (w[i] - s) / a[i * TAPS + i].re;
        }
        w
    }
}

fn dot(w: &[Complex64; TAPS], x: &[Complex64; TAPS]) -> Complex64 {
    w.iter().zip(x).map(|(a, b)| a * b).sum()
}

/// A channel whose carrier has just begun to move.
struct Channel {
    /// Its carrier, from the centre of the stream: a whole bin.
    bin: i64,
    /// The samples it gives, `rate` a second, already through the matched filter; the first at `begins` of the stream.
    y: Vec<Complex32>,
    begins: f64,
    /// Where A may start, in its samples.
    from: usize,
    /// Once the opening is found.
    found: Option<Found>,
}

#[derive(Clone, Copy, Debug)]
struct Found {
    /// The first symbol of A, in the channel's samples.
    at: f64,
    level: f64,
    /// The carrier from the bin's middle.
    off_hz: f64,
    mode: Mode,
}

/// A burst whose opening was heard.
struct Burst {
    t: f64,
    /// The power of its opening.
    level: f64,
    carrier_hz: f64,
    mode: Mode,
    packet: Option<Packet>,
    points: Vec<Complex32>,
}

impl Channel {
    /// The channel at `t` of its samples, turned back by `off_hz`: between two samples by eight of them.
    fn sample(&self, t: f64, off_hz: f64, rate: f64) -> Complex64 {
        let i = t.floor();
        let mut acc = Complex64::default();
        for k in -3..=4 {
            let Some(v) = usize::try_from(i as i64 + k).ok().and_then(|i| self.y.get(i)) else { continue };
            let d = t - i - k as f64;
            let sinc = if d.abs() < 1e-9 { 1.0 } else { (d * TAU / 2.0).sin() / (d * TAU / 2.0) };
            acc += Complex64::new(v.re as f64, v.im as f64) * sinc * (0.5 + 0.5 * (d * TAU / 9.0).cos());
        }
        acc * Complex64::from_polar(1.0, -TAU * off_hz * t / rate)
    }

    /// The opening among the samples there are: both sequences A, then the shift of M1.
    fn search(&self, to: usize, rate: f64) -> Option<Found> {
        let sps = rate / BAUD;
        let sign = |n: usize| 1.0 - 2.0 * A[n % 127] as f64;
        // the carrier may be half a bin off, a turn over A: the place first, from the nearest samples, in stretches short
        // enough not to mind
        let rough = |t: usize| {
            let (mut c, mut e) = (0.0, 0.0);
            for part in 0..8 {
                let mut sum = Complex64::default();
                for n in part * 32..(part * 32 + 32).min(254) {
                    let Some(v) = self.y.get(t + (n as f64 * sps + 0.5) as usize) else { continue };
                    e += v.norm_sqr() as f64;
                    sum += Complex64::new(v.re as f64, v.im as f64) * sign(n);
                }
                c += sum.norm_sqr();
            }
            (c / (32.0 * e + 1e-30)).sqrt()
        };
        let (at, score) = (self.from..to).map(|t| (t as f64, rough(t))).max_by(|a, b| a.1.total_cmp(&b.1))?;
        if score < 0.35 {
            return None;
        }
        // then the place between samples and the frequency together
        let turned = |v: &[Complex64], hz: f64| v.iter().enumerate().map(|(n, v)| v * Complex64::from_polar(1.0, -TAU * hz * n as f64 / BAUD)).sum::<Complex64>();
        let mut best = (0.0, 0.0, 0.0);
        for t in (-8..=8).map(|k| at + k as f64 / 8.0) {
            let v: Vec<Complex64> = (0..254).map(|n| self.sample(t + n as f64 * sps, 0.0, rate) * sign(n)).collect();
            let e: f64 = v.iter().map(|v| v.norm_sqr()).sum();
            for hz in (-20..=20).map(f64::from) {
                let score = (turned(&v, hz).norm_sqr() / (254.0 * e + 1e-30)).sqrt();
                if score > best.0 {
                    best = (score, t, hz);
                }
            }
        }
        let (score, at, off_hz) = best;
        if score < 0.35 {
            return None;
        }
        let mut all: Vec<(f64, Mode)> = MODES
            .iter()
            .map(|&mode| {
                // in thirds, for the carrier's offset is known only so well
                let third = |k: usize| {
                    let n = 254 + k * 47..254 + (k + 1) * 47;
                    n.map(|n| self.sample(at + n as f64 * sps, off_hz, rate) * mode.known(n).unwrap_or(0.0)).sum::<Complex64>().norm()
                };
                ((0..3).map(third).sum(), mode)
            })
            .collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (level, mode) = all[0];
        // the frequency once more, by how far the phase went between the halves of the opening: the equaliser looks back
        // over a tenth of a second and would lag behind half a hertz
        let half = |n: std::ops::Range<usize>| n.map(|n| self.sample(at + n as f64 * sps, off_hz, rate) * mode.known(n).unwrap_or(0.0)).sum::<Complex64>();
        let off_hz = off_hz + (half(265..530) * half(0..265).conj()).arg() / TAU * BAUD / 265.0;
        (level > 1.4 * all[1].0).then_some(Found { at, level, off_hz, mode })
    }

    /// The likelihood of each bit of the data, and the symbols it was read from.
    fn demodulate(&self, f: Found, rate: f64) -> (Vec<f32>, Vec<Complex32>) {
        let sps = rate / BAUD;
        let mode = f.mode;
        let around = |n: usize| -> [Complex64; TAPS] {
            std::array::from_fn(|k| self.sample(f.at + (n as f64 + (k as f64 - REACH as f64) / 2.0) * sps, f.off_hz, rate))
        };
        let mut fit = Fit::new();
        for n in 0..OPENING {
            fit.fade(MEMORY);
            fit.add(&around(n), mode.known(n).unwrap_or(0.0).into(), 1.0);
        }
        let ideal = points(mode.bits_per_symbol());
        let nearest = |v: Complex64| *ideal.iter().min_by(|a, b| (v - **a).norm_sqr().total_cmp(&(v - **b).norm_sqr())).unwrap();
        let mut soft = Vec::with_capacity(mode.coded());
        let mut points = Vec::with_capacity(mode.frames() * DATA);
        let probe = |k: usize| (0..15).map(move |i| OPENING + k * FRAME - 15 + i);
        for k in 0..mode.frames() {
            // the probe behind the data as well as the one before it
            fit.fade(MEMORY.powi(FRAME as i32));
            for n in probe(k + 1) {
                fit.add(&around(n), mode.known(n).unwrap_or(0.0).into(), 1.0);
            }
            let w = fit.solve();
            let mut noise = 0.0;
            for n in probe(k).chain(probe(k + 1)) {
                noise += (dot(&w, &around(n)) - mode.known(n).unwrap_or(0.0)).norm_sqr();
            }
            let data: Vec<([Complex64; TAPS], Complex64)> = (0..DATA)
                .map(|i| {
                    let x = around(OPENING + k * FRAME + i);
                    (x, dot(&w, &x) * scrambled(k * DATA + i))
                })
                .collect();
            noise += data.iter().map(|(_, v)| (v - nearest(*v)).norm_sqr()).sum::<f64>();
            let noise = (noise / 60.0).max(1e-4);
            for (i, (x, v)) in data.iter().enumerate() {
                let near: Vec<f64> = ideal.iter().map(|p| 2.0 * (v * p.conj()).re / noise).collect();
                for bit in 0..mode.bits_per_symbol() {
                    let best = |one: usize| near.iter().enumerate().filter(|(v, _)| v >> bit & 1 == one).map(|(_, m)| *m).fold(f64::MIN, f64::max);
                    soft.push((best(1) - best(0)).clamp(-60.0, 60.0) as f32);
                }
                // a symbol that is as good as certain teaches the equaliser too
                let top = near.iter().fold(f64::MIN, |a, &b| a.max(b));
                let sum: f64 = near.iter().map(|m| (m - top).exp()).sum();
                let mean: Complex64 = near.iter().zip(&ideal).map(|(m, p)| p * ((m - top).exp() / sum)).sum();
                fit.add(x, nearest(*v) * scrambled(k * DATA + i), mean.norm_sqr());
                points.push(Complex32::new(v.re as f32, v.im as f32));
            }
        }
        (soft, points)
    }
}

// ---------- the stream ----------

/// A line stands this far over what is around it...
const LINE: f32 = 12.0;
/// ...for at least this many blocks (half an FFT apart, 14 to 28 ms).
const STOOD: u8 = 6;
/// Blocks kept, for a channel opened once its line has spread.
const KEPT: usize = 8;
/// Channels read at the same time, at most.
const MOST: usize = 48;

/// Every HFDL channel in a stream.
pub struct Listener {
    fs: f64,
    center_hz: f64,
    /// Length of the FFT; blocks overlap by half.
    n: usize,
    forward: Arc<dyn Fft<f32>>,
    /// A channel's samples a block (half of them stay), and the filter over them.
    m: usize,
    back: Arc<dyn Fft<f32>>,
    shape: Vec<f32>,
    pending: Vec<Complex32>,
    /// Spectra of the latest blocks, the newest last.
    spectra: Vec<Vec<Complex32>>,
    blocks: u64,
    samples: u64,
    /// The bins to look for lines in, from the centre.
    ranges: Vec<(i64, i64)>,
    /// For each bin: blocks a line has stood there, and its power.
    stood: Vec<(u8, f32)>,
    open: Vec<Channel>,
    /// Bursts read, and the block that completed them: they wait for what else ends just then.
    done: Vec<(u64, Burst)>,
    pub summary: Summary,
}

impl Listener {
    /// All the channels in a stream around `center_hz`.
    pub fn new(fs: f64, center_hz: f64) -> Self {
        Self::within(fs, center_hz, &BANDS)
    }

    /// Only those whose carrier lies in one of `bands`.
    pub fn within(fs: f64, center_hz: f64, bands: &[(f64, f64)]) -> Self {
        let n = ((fs * 0.028) as usize).next_power_of_two();
        let m = ((4.0 * BAUD * n as f64 / fs / 4.0).ceil() as usize * 4).min(n);
        let bin = fs / n as f64;
        // the square root of a raised cosine; the rest of the band is somebody else's
        let shape = (0..m)
            .map(|k| {
                let f = (if k < m / 2 { k as f64 } else { k as f64 - m as f64 } * bin).abs();
                let (flat, end) = (BAUD / 2.0 * (1.0 - ROLLOFF), BAUD / 2.0 * (1.0 + ROLLOFF));
                (if f <= flat { 1.0 } else if f < end { (TAU / 4.0 * (f - flat) / (end - flat)).cos() } else { 0.0 }) as f32 / n as f32
            })
            .collect();
        let edge = (0.46 * n as f64) as i64;
        let ranges = bands
            .iter()
            .map(|&(lo, hi)| ((((lo - center_hz) / bin) as i64).max(-edge), (((hi - center_hz) / bin) as i64).min(edge)))
            .filter(|(lo, hi)| hi - lo > 8)
            .collect();
        let mut planner = FftPlanner::new();
        Self {
            fs,
            center_hz,
            n,
            forward: planner.plan_fft_forward(n),
            m,
            back: planner.plan_fft_inverse(m),
            shape,
            pending: Vec::new(),
            spectra: Vec::new(),
            blocks: 0,
            samples: 0,
            ranges,
            stood: vec![(0, 0.0); n],
            open: Vec::new(),
            done: Vec::new(),
            summary: Summary::default(),
        }
    }

    /// Whether any of the stream lies where aircraft have their channels.
    pub fn covers(&self) -> bool {
        !self.ranges.is_empty()
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    fn rate(&self) -> f64 {
        self.fs * self.m as f64 / self.n as f64
    }

    /// New samples; returns how many bursts they completed.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        if !self.covers() {
            return 0;
        }
        self.pending.extend_from_slice(iq);
        let mut heard = 0;
        let mut at = 0;
        while at + self.n <= self.pending.len() {
            // the oldest spectrum's room is used again
            let mut x = if self.spectra.len() == KEPT { self.spectra.remove(0) } else { Vec::with_capacity(self.n) };
            x.clear();
            x.extend_from_slice(&self.pending[at..at + self.n]);
            self.forward.process(&mut x);
            self.spectra.push(x);
            self.blocks += 1;
            for i in 0..self.open.len() {
                let mut c = std::mem::take(&mut self.open[i].y);
                self.extract(self.open[i].bin, self.spectra.len() - 1, &mut c);
                self.open[i].y = c;
            }
            for bin in self.lines() {
                self.start(bin);
            }
            heard += self.advance();
            at += self.n / 2;
        }
        self.pending.drain(..at);
        heard
    }

    /// The channel around `bin` out of the `which`th spectrum kept: the middle half of a block, where the filter has
    /// not gone round.
    fn extract(&self, bin: i64, which: usize, out: &mut Vec<Complex32>) {
        let (x, m, n) = (&self.spectra[which], self.m, self.n as i64);
        let mut y: Vec<Complex32> = (0..m as i64)
            .map(|k| {
                let k = if k < m as i64 / 2 { k } else { k - m as i64 };
                x[(bin + k).rem_euclid(n) as usize] * self.shape[k.rem_euclid(m as i64) as usize]
            })
            .collect();
        self.back.process(&mut y);
        // the carrier's phase goes on from block to block: half a turn for each odd bin and block
        let block = self.blocks - (self.spectra.len() - which) as u64;
        let sign = if bin & 1 == 1 && block & 1 == 1 { -1.0 } else { 1.0 };
        out.extend(y[m / 4..m / 4 * 3].iter().map(|v| v * sign));
    }

    /// Follows the lines; the bins of those that have just spread.
    fn lines(&mut self) -> Vec<i64> {
        let n = self.n as i64;
        let x = self.spectra.last().expect("a block");
        // through Hann's window, which on a spectrum is its neighbours
        let power = |k: i64| {
            let v = |k: i64| x[k.rem_euclid(n) as usize];
            (v(k) * 0.5 - (v(k - 1) + v(k + 1)) * 0.25).norm_sqr()
        };
        let around = (1200.0 / (self.fs / self.n as f64)) as i64;
        let mut spread = Vec::new();
        for &(lo, hi) in &self.ranges {
            let p: Vec<f32> = (lo - around - 1..=hi + around + 1).map(power).collect();
            let of = |k: i64| p[(k - lo + around + 1) as usize];
            let mut sum: f64 = p[1..=2 * around as usize + 1].iter().map(|&v| v as f64).sum();
            let before: Vec<(u8, f32)> = (lo - 1..=hi + 1).map(|k| self.stood[k.rem_euclid(n) as usize]).collect();
            for k in lo..=hi {
                let line = of(k - 1) + of(k) + of(k + 1);
                let floor = ((sum - line as f64) / (2 * around - 2) as f64) as f32;
                let peak = of(k);
                // the line may move by a bin between blocks
                let old = &before[(k - lo) as usize..(k - lo) as usize + 3];
                let (blocks, was) = *old.iter().max_by_key(|o| o.0).unwrap();
                let slot = &mut self.stood[k.rem_euclid(n) as usize];
                if peak > LINE * floor && peak >= of(k - 1) && peak > of(k + 1) {
                    *slot = (blocks.saturating_add(1), if blocks == 0 { peak } else { was + (peak - was) * 0.3 });
                } else {
                    *slot = (0, 0.0);
                    let (blocks, was) = old[1];
                    let next = (k - 1..=k + 1).map(of).fold(0.0, f32::max);
                    if blocks >= STOOD && next < 0.3 * was {
                        spread.push(k);
                    } else if blocks >= STOOD && next < LINE * floor {
                        // it is on its way down: another block tells
                        *slot = (blocks, was);
                    }
                }
                sum += (of(k + around + 1) - of(k - around)) as f64;
            }
        }
        spread
    }

    fn start(&mut self, bin: i64) {
        if self.open.len() >= MOST || self.open.iter().any(|c| c.found.is_none() && (c.bin - bin).abs() < 4) {
            return;
        }
        let kept = self.spectra.len();
        let mut y = Vec::new();
        (0..kept).for_each(|i| self.extract(bin, i, &mut y));
        // a block's samples begin a quarter of it in
        let begins = (self.blocks - kept as u64) as f64 * (self.n / 2) as f64 + self.n as f64 / 4.0;
        self.open.push(Channel { bin, from: y.len().saturating_sub(5 * self.m / 2), y, begins, found: None });
    }

    /// Goes on with the open channels; the bursts that ended.
    fn advance(&mut self) -> usize {
        let rate = self.rate();
        let sps = rate / BAUD;
        let mut i = 0;
        while i < self.open.len() {
            let c = &mut self.open[i];
            // where A starts at the latest
            let to = c.from + 5 * self.m / 2;
            let need = |at: f64, symbols: usize| (at + (symbols + REACH) as f64 * sps) as usize + 5;
            if c.found.is_none() && c.y.len() >= need(to as f64, OPENING) {
                c.found = c.search(to, rate);
                if c.found.is_none() {
                    self.open.remove(i);
                    continue;
                }
            }
            let Some(f) = c.found.filter(|f| c.y.len() >= need(f.at, f.mode.symbols())) else {
                i += 1;
                continue;
            };
            let c = self.open.remove(i);
            let (soft, points) = c.demodulate(f, rate);
            let bin = self.fs / self.n as f64;
            let burst = Burst {
                level: f.level,
                t: (c.begins + f.at * self.n as f64 / self.m as f64) / self.fs,
                carrier_hz: self.center_hz + c.bin as f64 * bin + f.off_hz,
                mode: f.mode,
                packet: Packet::parse(&decode(&soft, f.mode)),
                points,
            };
            // the same one on two bins, or a second time where a strong signal overloads the receiver: an aircraft
            // sends on one channel at a time
            let same = |b: &Burst| {
                let packet = burst.packet.as_ref().is_some_and(|p| p.kind == "down" && b.packet.as_ref() == Some(p));
                (b.t - burst.t).abs() < 0.02 && (packet || (b.carrier_hz - burst.carrier_hz).abs() < 1.5e3)
            };
            match self.done.iter_mut().find(|(_, b)| same(b)) {
                Some((_, b)) if (burst.packet.is_some(), burst.level) > (b.packet.is_some(), b.level) => *b = burst,
                Some(_) => {}
                None => self.done.push((self.blocks, burst)),
            }
        }
        let mut heard = 0;
        while self.done.first().is_some_and(|d| d.0 + 4 < self.blocks) {
            self.summary.add(self.done.remove(0).1);
            heard += 1;
        }
        heard
    }
}

// ---------- what was heard ----------

/// The ground stations by the numbers they send (ARINC's network; the table that aircraft load over the air has them
/// too, in pieces).
fn station_name(id: u8) -> Option<&'static str> {
    Some(match id {
        1 => "San Francisco",
        2 => "Molokai",
        3 => "Reykjavik",
        4 => "Riverhead",
        5 => "Auckland",
        6 => "Hat Yai",
        7 => "Shannon",
        8 => "Johannesburg",
        9 => "Barrow",
        10 => "Muan",
        11 => "Albrook",
        13 => "Santa Cruz",
        14 => "Krasnoyarsk",
        15 => "Al Muharraq",
        16 => "Agana",
        17 => "Canarias",
        _ => return None,
    })
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Station {
    pub id: u8,
    pub name: Option<&'static str>,
    pub squitters: u32,
    /// The frequencies its own bursts were heard on.
    pub channels_hz: Vec<f64>,
    pub last_s: f64,
}

/// An aircraft that said who it is.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Aircraft {
    /// Its 24-bit address in hex, as in ADS-B.
    pub icao: Option<String>,
    pub flight: Option<String>,
    pub reg: Option<String>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// When it was there: UTC, seconds since midnight.
    pub at_s: Option<u32>,
    /// The ground station it talks to.
    pub station: u8,
    pub messages: u32,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// Bursts read.
    pub bursts: u32,
    /// Bursts whose opening was heard, and nothing after it that would pass a check.
    pub lost: u32,
    pub channels_hz: Vec<f64>,
    pub stations: Vec<Station>,
    pub aircraft: Vec<Aircraft>,
    /// The last hundred.
    pub messages: Vec<acars::Message>,
    /// The latest bursts: when, on what channel, bits a second, and what they were.
    #[serde(skip)]
    pub log: Vec<(f64, f64, u16, bool, Option<Packet>)>,
    /// Which aircraft goes by which number at which station.
    #[serde(skip)]
    numbers: Vec<((u8, u8), String)>,
    #[serde(skip)]
    points: Vec<Complex32>,
    #[serde(skip)]
    bits: usize,
}

impl Summary {
    /// Where the symbols of the latest burst read lay.
    pub fn constellation(&self) -> Option<Constellation> {
        let name = ["", "bpsk", "qpsk", "psk8"][self.bits];
        (self.bits > 0).then(|| constellation::measure(name, 2, &self.points, &constellation::phases(1 << self.bits, 0.0))).flatten()
    }

    fn add(&mut self, b: Burst) {
        let channel_hz = ((b.carrier_hz - CARRIER_HZ) / 1e3).round() * 1e3;
        if self.log.len() == 200 {
            self.log.remove(0);
        }
        self.log.push((b.t, channel_hz, b.mode.rate, b.mode.long, b.packet.clone()));
        let Some(p) = b.packet else {
            self.lost += 1;
            return;
        };
        self.bursts += 1;
        (self.points, self.bits) = (b.points, b.mode.bits_per_symbol());
        if !self.channels_hz.contains(&channel_hz) {
            self.channels_hz.push(channel_hz);
            self.channels_hz.sort_by(f64::total_cmp);
        }
        let i = self.stations.iter().position(|s| s.id == p.station).unwrap_or_else(|| {
            self.stations.push(Station { id: p.station, name: station_name(p.station), ..Default::default() });
            self.stations.len() - 1
        });
        let s = &mut self.stations[i];
        s.last_s = b.t;
        s.squitters += (p.kind == "squitter") as u32;
        if p.kind != "down" && !s.channels_hz.contains(&channel_hz) {
            s.channels_hz.push(channel_hz);
        }
        for (icao, number) in p.log_ons {
            let icao = format!("{icao:06x}");
            let a = self.aircraft(Some(&icao), None, None);
            (a.station, a.last_s) = (p.station, b.t);
            if let Some(n) = number {
                self.numbers.retain(|(at, _)| *at != (p.station, n));
                self.numbers.push(((p.station, n), icao));
            }
        }
        let sender = p.number.and_then(|n| Some(self.numbers.iter().find(|(at, _)| *at == (p.station, n))?.1.clone()));
        for at in p.positions {
            let a = self.aircraft(sender.as_deref(), Some(&at.flight), None);
            (a.lat, a.lon, a.at_s) = (Some(at.lat), Some(at.lon), Some(at.at_s));
            (a.station, a.last_s) = (p.station, b.t);
        }
        for m in p.acars {
            let reg = m.reg.trim_start_matches('.').trim().to_string();
            // from an aircraft, whatever it answers to
            if !reg.is_empty() {
                let a = self.aircraft(sender.as_deref(), m.flight.as_deref(), Some(&reg));
                a.messages += 1;
                (a.station, a.last_s) = (p.station, b.t);
            }
            self.messages.push(acars::Message { t: b.t, channel_hz, down: p.kind == "down", acars: m });
            if self.messages.len() > 100 {
                self.messages.remove(0);
            }
        }
    }

    /// The aircraft by whatever is known of it. What was two so far may turn out to be one.
    fn aircraft(&mut self, icao: Option<&str>, flight: Option<&str>, reg: Option<&str>) -> &mut Aircraft {
        let flight = flight.filter(|f| !f.is_empty());
        let agree = |known: &Option<String>, now: Option<&str>| Some(known.as_deref()? == now?);
        // the address and the registration are the aircraft's own; a flight's name passes to another one
        let same = |a: &Aircraft| agree(&a.icao, icao).or(agree(&a.reg, reg)).or(agree(&a.flight, flight)).unwrap_or(false);
        let mut one = Aircraft::default();
        self.aircraft.retain(|a| {
            if same(a) {
                one = Aircraft {
                    icao: a.icao.clone().or(one.icao.take()),
                    flight: a.flight.clone().or(one.flight.take()),
                    reg: a.reg.clone().or(one.reg.take()),
                    messages: a.messages + one.messages,
                    ..if a.lat.is_some() { a.clone() } else { one.clone() }
                };
            }
            !same(a)
        });
        for (known, now) in [(&mut one.icao, icao), (&mut one.flight, flight), (&mut one.reg, reg)] {
            if let Some(v) = now {
                *known = Some(v.to_string());
            }
        }
        self.aircraft.push(one);
        self.aircraft.last_mut().unwrap()
    }
}

/// The bursts within `reach_hz` of `offset_hz` of a capture; none when nothing passed its check.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64, reach_hz: f64) -> Option<Summary> {
    let hz = center_hz + offset_hz;
    let mut l = Listener::within(fs, center_hz, &[(hz - reach_hz, hz + reach_hz)]);
    l.push(iq);
    // room for the last blocks
    l.push(&vec![Complex32::default(); 5 * l.n]);
    (l.summary.bursts > 0).then_some(l.summary)
}

// ---------- synthesis (tests and the demo) ----------

fn seal(mut b: Vec<u8>) -> Vec<u8> {
    let c = !crc_x25(&b, 0xFFFF);
    b.extend(c.to_le_bytes());
    b
}

/// A ground station's squitter.
pub fn squitter(station: u8) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[1] = 0x80 | station;
    seal(b)
}

/// An aircraft's request to join a station, or the answer with its `number` there.
pub fn log_on(icao: u32, number: Option<u8>) -> Vec<u8> {
    let mut l = vec![if number.is_some() { 0x9F } else { 0x8F }];
    l.extend(icao.to_be_bytes()[1..].iter().map(|b| b.reverse_bits()));
    l.extend(number);
    l.extend([0; 2]);
    l
}

/// A burst with some packets of the link layer (without their check sequences): from the aircraft with this `number`,
/// or, with none, to it.
pub fn packets(station: u8, number: Option<u8>, links: &[Vec<u8>]) -> Vec<u8> {
    let odd = |v: u8| if v.count_ones() % 2 == 0 { v | 0x80 } else { v };
    let sizes = links.iter().map(|l| (l.len() + 1) as u8);
    let mut b = match number {
        Some(n) => vec![odd(3 | (links.len() as u8) << 2), 0x80 | station, n, 0, 0, 0],
        None => vec![1, 0x80 | station, 0x21, (links.len() as u8) << 4],
    };
    b.extend(sizes);
    let mut b = seal(b);
    links.iter().for_each(|l| b.extend(seal(l.clone())));
    b
}

/// Where a flight is, `at_s` seconds of the day.
pub fn position(flight: &str, lat: f64, lon: f64, at_s: u32) -> Vec<u8> {
    let part = |d: f64| (d / 180.0 * 0x7_FFFF as f64).round() as i64 as u64 & 0xF_FFFF;
    let v = part(lat) | part(lon) << 20 | ((at_s / 2) as u64) << 40;
    let mut l = vec![0x0D, 0xFF, 0xD1];
    l.extend(format!("{flight:<6}").bytes());
    l.extend(&v.to_le_bytes()[..7]);
    l.extend([0; 32]);
    l
}

/// An ACARS message, its octets as `acars::downlink` gives them.
pub fn message(acars: &[u8]) -> Vec<u8> {
    [&[0x0D, 0xFF, 0xFF, 0x01], acars].concat()
}

/// A burst to synthesise.
pub struct Sent {
    pub start_s: f64,
    /// The channel's frequency.
    pub channel_hz: f64,
    /// 300 to 1800 bits a second.
    pub rate: u16,
    pub octets: Vec<u8>,
}

/// What short waves do to it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Path {
    pub noise: f32,
    /// How far the receiver's tuning is off.
    pub off_hz: f64,
    /// How much faster than ours the transmitter's clock is.
    pub drift_ppm: f64,
    /// A second path: its strength, how much later it comes, and how fast its phase turns against the first.
    pub echo: (f32, f64, f64),
}

const SPS: usize = 8;

/// The burst at SPS samples a symbol, its data in the shorter length when it fits.
fn modulate(octets: &[u8], rate: u16) -> Vec<Complex32> {
    let bytes = |m: &Mode| m.coded() / if m.rate == 300 { 32 } else { 16 };
    let mode = *MODES.iter().find(|m| m.rate == rate && bytes(m) > octets.len()).expect("a burst that fits");
    let mut bits: Vec<u8> = octets.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).collect();
    let repeat = if rate == 300 { 2 } else { 1 };
    bits.resize(mode.coded() / 2 / repeat, 0);
    let code: Vec<u8> = crate::voice::conv_encode(&bits, POLYS).into_iter().flat_map(|b| std::iter::repeat_n(b, repeat)).collect();
    let (per, ideal) = (mode.bits_per_symbol(), points(mode.bits_per_symbol()));
    // the carrier alone, at the phase of a one
    let mut symbols = vec![Complex64::new(-1.0, 0.0); 448];
    let mut n = 0;
    for k in 0..mode.symbols() {
        symbols.push(match mode.known(k) {
            Some(v) => v.into(),
            None => {
                let v = (0..per).fold(0, |v, i| v | (code[mode.interleaved(n * per + i)] as usize) << i);
                n += 1;
                ideal[v] * scrambled(n - 1)
            }
        });
    }
    let a = ROLLOFF;
    let pulse = |t: f64| crate::atsc::rrc(t, 1.0, a);
    let reach = 8 * SPS as i64;
    let mut out = vec![Complex32::default(); (symbols.len() + 16) * SPS];
    let table: Vec<f64> = (-reach..=reach).map(|i| pulse(i as f64 / SPS as f64)).collect();
    for (k, s) in symbols.iter().enumerate() {
        for (i, p) in table.iter().enumerate() {
            let v = s * p;
            out[k * SPS + i] += Complex32::new(v.re as f32, v.im as f32);
        }
    }
    out
}

/// Bursts as a receiver at `fs` hears them around `center_hz`, at an amplitude of 0.2.
pub fn synth_capture(sent: &[Sent], path: Path, seconds: f64, fs: f64, center_hz: f64, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let mut out: Vec<Complex32> = (0..(seconds * fs) as usize).map(|_| Complex32::new(path.noise * g.next(), path.noise * g.next())).collect();
    let scale = 0.2 / modulate(&squitter(1), 300)[100 * SPS].norm();
    for s in sent {
        let x = modulate(&s.octets, s.rate);
        let step = BAUD * SPS as f64 * (1.0 + path.drift_ppm * 1e-6) / fs;
        let at = |t: f64| {
            let i = t.floor();
            let v = |i: f64| if i >= 0.0 { x.get(i as usize).copied().unwrap_or_default() } else { Complex32::default() };
            v(i) + (v(i + 1.0) - v(i)) * (t - i) as f32
        };
        let hz = s.channel_hz + CARRIER_HZ - center_hz + path.off_hz;
        let (strength, late_s, turns_hz) = path.echo;
        let first = (s.start_s * fs) as i64;
        let long = ((x.len() as f64 / step) + late_s * fs) as i64;
        for i in first.max(0)..(first + long).min(out.len() as i64) {
            let t = (i - first) as f64;
            let mut v = at(t * step);
            if strength > 0.0 {
                v += at((t - late_s * fs) * step) * Complex32::from_polar(strength, (TAU * (turns_hz * t / fs).fract()) as f32);
            }
            out[i as usize] += v * scale * Complex32::from_polar(1.0, (TAU * (hz * i as f64 / fs).fract()) as f32);
        }
    }
    out
}

/// Where the demo's receiver is tuned, between the channels of its two stations.
pub const DEMO_HZ: f64 = 8.96e6;
/// How long a turn of the demo lasts, seconds.
pub const DEMO_TURN_S: f64 = 4.0;

/// One turn of the demo's traffic: made-up flights over the North Atlantic and the stations they talk to, two bursts a
/// turn, over again after six turns.
pub fn demo(turn: u32, fs: f64) -> Vec<Complex32> {
    let (shannon, reykjavik) = (8.942e6, 8.977e6);
    let hour = 10 * 3600 + turn * 60;
    let planes = [(0xABC001u32, 11u8, "XX0815", "EI-XYZ"), (0xABC002, 12, "XY0042", "G-ABCD"), (0xABC003, 21, "ZZ1204", "TF-ZZZ")];
    let joins = |k: usize| packets(if k < 2 { 7 } else { 3 }, None, &[log_on(planes[k].0, Some(planes[k].1))]);
    let from = |k: usize, link: Vec<u8>| packets(if k < 2 { 7 } else { 3 }, Some(planes[k].1), &[link]);
    let says = |k: usize, label: &str, text: &str| from(k, message(&acars::downlink(planes[k].3, label, planes[k].2, text)));
    let (first, second) = match turn % 6 {
        0 => ((shannon, 300, squitter(7)), (reykjavik, 300, squitter(3))),
        1 => ((shannon, 600, joins(0)), (reykjavik, 600, joins(2))),
        2 => ((shannon, 600, from(0, position(planes[0].2, 52.4, -24.1, hour))), (reykjavik, 600, from(2, position(planes[2].2, 63.8, -31.6, hour)))),
        3 => {
            let (label, text) = arinc622::demo(turn as i64 / 6, planes[2].3, planes[2].2, 63.9, -33.2);
            ((shannon, 600, joins(1)), (reykjavik, 1200, says(2, label, &text)))
        }
        4 => ((shannon, 600, from(1, position(planes[1].2, 49.7, -17.3, hour))), (reykjavik, 1200, says(2, "80", "3701 POSRPT ALT 360 TEMP -54"))),
        _ => ((shannon, 1200, says(0, "H1", "#DFB/PER/FUEL 9.8 ETA 1932")), (reykjavik, 300, squitter(3))),
    };
    let sent = [(0.3, first), (1.1, second)].map(|(start_s, (channel_hz, rate, octets))| Sent { start_s, channel_hz, rate, octets });
    synth_capture(&sent, Path { noise: 0.05, off_hz: 21.0, drift_ppm: 15.0, ..Default::default() }, DEMO_TURN_S, fs, DEMO_HZ, turn as u64 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acars::downlink;
    use crate::voice::noise_for;

    const FS: f64 = 250e3;
    const CENTER: f64 = 8.9e6;

    fn heard(sent: &[Sent], path: Path, seconds: f64) -> Listener {
        let mut l = Listener::new(FS, CENTER);
        // in pieces, as they come from the radio
        synth_capture(sent, path, seconds, FS, CENTER, 5).chunks(7001).for_each(|c| {
            l.push(c);
        });
        l
    }

    /// A position and a message whose length fills the shorter burst at `rate`.
    fn full(rate: u16) -> Vec<u8> {
        let text = "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG ".repeat(5);
        let room = rate as usize * 9 / 40;
        let mut links = vec![position("XY0123", 47.5, -31.25, 45_678)];
        if room > 130 {
            links.push(message(&downlink("G-ABCD", "H1", "XY0123", &text[..(room - 110).min(200)])));
        }
        packets(5, Some(33), &links)
    }

    /// The noise that leaves bursts `snr_db` over it in the 2.4 kHz of a channel.
    fn noise(snr_db: f64) -> f32 {
        noise_for(snr_db, 0.04, 2400.0, FS)
    }

    #[test]
    fn every_rate_with_the_tuning_and_the_clock_off() {
        for (k, rate) in [300, 600, 1200, 1800].into_iter().enumerate() {
            let sent = [Sent { start_s: 0.3, channel_hz: 8.912e6 + 3e3 * k as f64, rate, octets: full(rate) }];
            let l = heard(&sent, Path { noise: noise(20.0), off_hz: 37.0, drift_ppm: 60.0, ..Default::default() }, 3.4);
            let s = &l.summary;
            assert_eq!((s.bursts, s.lost), (1, 0), "{rate}: {:?}", s.log);
            assert_eq!(s.channels_hz, [sent[0].channel_hz], "{rate}");
            assert_eq!(s.log[0].2, rate);
            let a = &s.aircraft[0];
            assert_eq!((a.flight.as_deref(), a.at_s, a.station), (Some("XY0123"), Some(45_678), 5), "{rate}");
            assert!((a.lat.unwrap() - 47.5).abs() < 1e-3 && (a.lon.unwrap() + 31.25).abs() < 1e-3, "{rate}: {a:?}");
            assert_eq!(s.messages.len(), (rate > 300) as usize, "{rate}");
            let c = s.constellation().expect("points");
            assert!(c.mer_db > 14.0, "{rate}: {}", c.mer_db);
        }
    }

    #[test]
    fn a_long_burst() {
        let text = "POSITION REPORT ".repeat(10);
        let one = message(&downlink("G-ABCD", "80", "XY0123", &text));
        let octets = packets(3, Some(8), &[one.clone(), one.clone(), one]);
        let sent = [Sent { start_s: 0.2, channel_hz: 8.834e6, rate: 1200, octets }];
        let l = heard(&sent, Path { noise: noise(20.0), off_hz: -12.0, drift_ppm: -30.0, ..Default::default() }, 5.6);
        assert!(l.summary.log[0].3);
        assert_eq!((l.summary.bursts, l.summary.messages.len()), (1, 3));
        assert_eq!(l.summary.messages[0].acars.text, text.trim());
    }

    #[test]
    fn an_aircraft_joins_a_station_and_is_known_by_its_number_there() {
        let fix = |flight| position(flight, 50.0, -20.0, 600);
        let bursts = [
            packets(7, Some(255), &[log_on(0xABCDEF, None)]),
            packets(7, None, &[log_on(0xABCDEF, Some(12))]),
            // the same number at another station is another aircraft
            packets(3, Some(12), &[fix("ZZ0001")]),
            packets(7, Some(12), &[fix("XY0123")]),
            packets(7, Some(12), &[message(&downlink("G-ABCD", "H1", "XY0123", "FUEL 9.8"))]),
        ];
        let sent: Vec<Sent> = bursts.into_iter().enumerate().map(|(k, octets)| Sent { start_s: 0.2 + 2.6 * k as f64, channel_hz: 8.927e6, rate: 600, octets }).collect();
        let s = heard(&sent, Path { noise: noise(15.0), ..Default::default() }, 13.4).summary;
        assert_eq!((s.bursts, s.lost), (5, 0), "{:?}", s.log);
        let who: Vec<_> = s.aircraft.iter().map(|a| (a.icao.as_deref(), a.flight.as_deref(), a.reg.as_deref(), a.lat.is_some(), a.messages)).collect();
        assert_eq!(who, [(None, Some("ZZ0001"), None, true, 0), (Some("abcdef"), Some("XY0123"), Some("G-ABCD"), true, 1)]);
    }

    #[test]
    fn the_demo_is_heard_whole() {
        let mut l = Listener::new(FS, DEMO_HZ);
        for turn in 0..6 {
            l.push(&demo(turn, FS));
        }
        let s = &l.summary;
        assert_eq!((s.bursts, s.lost, s.stations.len(), s.aircraft.len(), s.messages.len()), (12, 0, 2, 3, 3), "{:?}", s.log);
        assert!(s.aircraft.iter().all(|a| a.icao.is_some()), "{:?}", s.aircraft);
    }

    #[test]
    fn squitters_on_several_channels_at_once_and_a_carrier_beside_them() {
        let hz = [8.834e6, 8.843e6, 8.936e6];
        let sent: Vec<Sent> = hz.iter().enumerate().map(|(k, &channel_hz)| Sent { start_s: 0.2 + 0.1 * k as f64, channel_hz, rate: 300, octets: squitter(7 + k as u8) }).collect();
        let mut iq = synth_capture(&sent, Path { noise: noise(15.0), ..Default::default() }, 3.4, FS, CENTER, 3);
        // somebody's carrier, much stronger, all the time
        for (i, v) in iq.iter_mut().enumerate() {
            *v += Complex32::from_polar(1.0, (TAU * (-40e3 * i as f64 / FS).fract()) as f32);
        }
        let mut l = Listener::new(FS, CENTER);
        l.push(&iq);
        let s = &l.summary;
        assert_eq!((s.bursts, s.channels_hz.as_slice()), (3, hz.as_slice()), "{:?}", s.log);
        let names: Vec<_> = s.stations.iter().map(|s| (s.name, s.squitters)).collect();
        assert_eq!(names, [(Some("Shannon"), 1), (Some("Johannesburg"), 1), (Some("Barrow"), 1)]);
        assert!(s.aircraft.is_empty());
    }

    #[test]
    fn weak_bursts_and_two_paths() {
        // what the standard's receivers have to cope with: two paths of the same strength, 2 ms apart, that fade a
        // turn a second
        for (rate, snr_db, paths_snr_db, least) in [(300, 1.0, 9.0, 7), (600, 4.0, 11.0, 7), (1200, 8.0, 17.0, 6), (1800, 14.0, 23.0, 5)] {
            for (snr_db, echo) in [(snr_db, (0.0, 0.0, 0.0)), (paths_snr_db, (0.9, 2e-3, 1.0))] {
                let sent: Vec<Sent> = (0..8).map(|k| Sent { start_s: 0.1 + 3.0 * k as f64, channel_hz: 8.927e6, rate, octets: full(rate) }).collect();
                let l = heard(&sent, Path { noise: noise(snr_db), off_hz: 11.0, drift_ppm: 20.0, echo }, 24.5);
                assert!(l.summary.bursts >= least, "{rate} at {snr_db} dB, {echo:?}: {} of 8", l.summary.bursts);
            }
        }
    }

    #[test]
    fn noise_keying_and_a_damaged_burst_give_nothing() {
        let mut iq = synth_capture(&[], Path { noise: noise(10.0), ..Default::default() }, 30.0, FS, CENTER, 8);
        // dashes of Morse, whose carrier also stands and stops
        for (i, v) in iq.iter_mut().enumerate() {
            if (i as f64 / FS / 0.25) as usize % 2 == 0 {
                *v += Complex32::from_polar(0.2, (TAU * (20e3 * i as f64 / FS).fract()) as f32);
            }
        }
        let mut l = Listener::new(FS, CENTER);
        l.push(&iq);
        assert_eq!((l.summary.bursts, l.summary.lost), (0, 0));
        let mut octets = squitter(5);
        octets[10] ^= 4;
        let l = heard(&[Sent { start_s: 0.2, channel_hz: 8.834e6, rate: 300, octets }], Path { noise: noise(15.0), ..Default::default() }, 3.4);
        assert_eq!((l.summary.bursts, l.summary.lost, l.summary.stations.len()), (0, 1, 0));
    }

    #[test]
    fn a_capture_of_one_channel_from_an_odd_rate() {
        let sent = [Sent { start_s: 0.2, channel_hz: 13.351e6, rate: 600, octets: full(600) }];
        let iq = synth_capture(&sent, Path { noise: 0.05, off_hz: 200.0, ..Default::default() }, 2.7, 2_280_000.0, 13.05e6, 4);
        let s = report(&iq, 2_280_000.0, 13.05e6, 301e3, 20e3).expect("a burst");
        assert_eq!((s.bursts, s.channels_hz.as_slice()), (1, [13.351e6].as_slice()));
        assert!(report(&iq, 2_280_000.0, 13.05e6, 351e3, 20e3).is_none());
    }
}
