//! Inmarsat Classic Aero, the link that carries ACARS to aircraft over oceans, where nothing on VHF reaches, by way of the
//! satellites over the equator (ICAO's aeronautical mobile satellite service; Annex 10, volume III, chapter 4 up to 2007
//! and its manual). Only what goes to the aircraft can be heard on the ground, around 1545 and 1546 MHz: the P channels,
//! which each ground station keeps on the air all the time. What aircraft answer comes down in C band.
//!
//! The bits go out one at a time, each a quarter of a turn from the axis of the one before: at 600 and 1200 bit/s as
//! differential BPSK with a roll-off of 0.4 (A-BPSK), at 10 500 bit/s as offset QPSK with one of 1.0 (A-QPSK). A frame has
//! a unique word of 32 bits (at 10 500 bit/s on both axes), 16 bits that number it, and signal units under a scrambler, a
//! convolutional code (K = 7, 133 before 171 octal) that runs on from frame to frame, and an interleaver of 64 rows. A
//! signal unit is 12 octets with a CRC of its own. The first unit of a message says which aircraft and station it is
//! between, and those after it count down to its last. Where the text of the standard is not to be had, the numbers are
//! from the decoder JAERO (Jonti, MIT), checked against one another; the code is not.
//!
//! The channels are where the satellite's operator put them, so none is looked for by its frequency. The listener takes
//! the stream apart with one large FFT, as hfdl.rs does, and tries whatever stands over the noise and is about as wide as a
//! channel. Squared, either modulation is two lines, as far apart as there are bits in a second: that gives the rate, the
//! carrier in the middle, and the clock from their phases. The unique word and the CRCs have the last word.
//!
//! Voice calls have channels of their own, which are left alone, and so are the signal units that set a call up.

use std::f64::consts::{PI, TAU};
use std::sync::Arc;

use rustfft::num_complex::{Complex32, Complex64};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::acars;
use crate::vdl2::crc_x25;
use crate::voice::{conv_encode, root_raised_cosine, viterbi};

/// What satellites send to mobiles, aircraft among them, Hz.
pub const RANGE: (f64, f64) = (1525e6, 1559e6);

// ---------- the frame ----------

const UNIQUE: u32 = 0xE15A_E893;
/// 133 and 171 octal, by the register of voice::conv_encode, which takes a new bit in at the bottom.
const POLYS: [u32; 2] = [0x6D, 0x4F];
const ROWS: usize = 64;
/// Octets in a signal unit, the last two its CRC.
const UNIT: usize = 12;
/// Bits of the code around a frame that settle its first and last ones, and those that let the decoder start anywhere.
const CONTEXT: usize = 64;
const ANYWHERE: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mode {
    /// Bits of the code a second.
    baud: f64,
    /// A-QPSK: two axes, each with every other bit.
    quad: bool,
    /// Bits in a frame, and how they are interleaved: so many blocks of 64 rows of so many bits.
    frame: usize,
    blocks: usize,
    columns: usize,
    /// Bits after the header that mean nothing.
    idle: usize,
}

const MODES: [Mode; 3] = [
    Mode { baud: 600.0, quad: false, frame: 1200, blocks: 3, columns: 6, idle: 0 },
    Mode { baud: 1200.0, quad: false, frame: 1200, blocks: 2, columns: 9, idle: 0 },
    Mode { baud: 10_500.0, quad: true, frame: 5250, blocks: 1, columns: 78, idle: 178 },
];

impl Mode {
    /// Bits of the unique word.
    fn word(&self) -> usize {
        if self.quad { 64 } else { 32 }
    }

    /// Where the signal units begin.
    fn units_at(&self) -> usize {
        self.word() + 16 + self.idle
    }

    /// Which bit of the frame is the `i`th of the code: a block is filled by columns, and its rows go out in another order.
    fn place(&self, i: usize) -> usize {
        let block = ROWS * self.columns;
        let (row, column) = (i % ROWS, i % block / ROWS);
        self.units_at() + i / block * block + row * 27 % ROWS * self.columns + column
    }

    fn coded(&self) -> usize {
        self.blocks * ROWS * self.columns
    }

    /// The matched filter, at `hz` from the carrier.
    fn shape(&self, hz: f64) -> f64 {
        if self.quad { root_raised_cosine(hz.abs() / (self.baud / 2.0), 1.0) } else { root_raised_cosine(hz.abs() / self.baud, 0.4) }
    }

    /// The signal reaches this far from its carrier.
    fn half_width(&self) -> f64 {
        self.baud * if self.quad { 0.5 } else { 0.7 }
    }

    /// How far from a hump's middle its carrier is looked for.
    fn reach(&self) -> f64 {
        if self.quad { 800.0 } else { 0.25 * self.baud }
    }
}

/// The scrambler's bits: 1 + x + x¹⁵ from the same start in every frame.
fn scrambler() -> impl Iterator<Item = u8> {
    let mut state = [1u8, 1, 0, 1, 0, 0, 1, 0, 1, 0, 1, 1, 0, 0, 1];
    std::iter::from_fn(move || {
        let out = state[0] ^ state[14];
        state.rotate_right(1);
        state[0] = out;
        Some(out)
    })
}

/// The octets of a frame's signal units from its bits, each as sure as it is far from zero, and those of the frames around
/// it, where they were heard.
fn decode(before: Option<&[f32]>, frame: &[f32], after: Option<&[f32]>, mode: &Mode) -> Vec<u8> {
    let n = mode.coded();
    let mut code = vec![0f32; ANYWHERE];
    code.extend((n - CONTEXT..n).map(|i| before.map_or(0.0, |f| f[mode.place(i)])));
    code.extend((0..n).map(|i| frame[mode.place(i)]));
    code.extend((0..CONTEXT).map(|i| after.map_or(0.0, |f| f[mode.place(i)])));
    code.extend([0.0; ANYWHERE]);
    let bits = viterbi(&code, POLYS, 6);
    let own: Vec<u8> = bits[(ANYWHERE + CONTEXT) / 2..][..n / 2].iter().zip(scrambler()).map(|(b, s)| b ^ s).collect();
    own.chunks_exact(8).map(|b| b.iter().enumerate().fold(0, |a, (i, &x)| a | x << i)).collect()
}

/// How well the unique word fits the bits at `o` (0‥1), and the signs that turn each axis the right way up.
fn fit(soft: &[f32], o: usize, mode: &Mode) -> (f32, [f32; 2]) {
    let axes = if mode.quad { 2 } else { 1 };
    let mut sums = [0f32; 2];
    let mut all = 1e-12;
    for (i, &s) in soft[o..o + mode.word()].iter().enumerate() {
        sums[i % axes] += if UNIQUE >> (31 - i / axes) & 1 == 1 { s } else { -s };
        all += s.abs();
    }
    let sign = |s: f32| if s < 0.0 { -1.0 } else { 1.0 };
    // one axis: both signs are the same one
    let signs = if mode.quad { sums.map(sign) } else { [sign(sums[0]); 2] };
    ((sums[0].abs() + sums[1].abs()) / all, signs)
}

// ---------- the carrier ----------

/// How a carrier moves over a stretch of samples.
#[derive(Clone, Copy, Debug)]
struct Course {
    /// In the middle of the stretch, Hz, and how much that changes in a second.
    hz: f64,
    slope: f64,
    /// How much later than ours the bits come, of the time gone by.
    drift: f64,
}

/// The steepest change of a radio warming up, Hz a second, and the worst clock.
const STEEP: f64 = 8.0;
const WORST_CLOCK: f64 = 120e-6;

/// The carrier within `reach` of `around`, if `x` holds one that sends `baud` bits a second. Squared, it is a pair of lines
/// that far apart, and the phase between the two stays the same from piece to piece, whatever the carrier's own does.
fn course(x: &[Complex32], rate: f64, mode: &Mode, around: f64, reach: f64) -> Option<Course> {
    let piece = if mode.quad { 2048 } else { 512 };
    let n = 2 * piece;
    let count = x.len() / piece;
    if count < 4 {
        return None;
    }
    let fft = FftPlanner::new().plan_fft_forward(n);
    let cell = rate / n as f64;
    let most = (2.0 * reach / cell).ceil() as i64;
    // the lower and the upper line, both brought to the middle
    let lines = |side: f64| -> Vec<Vec<Complex32>> {
        x.chunks_exact(piece)
            .enumerate()
            .map(|(p, c)| {
                let turns = (side * mode.baud / 2.0 + 2.0 * around) / rate;
                let mut u: Vec<Complex32> =
                    c.iter().enumerate().map(|(i, v)| v * v * Complex32::from_polar(1.0, (-TAU * (turns * (p * piece + i) as f64).fract()) as f32)).collect();
                u.resize(n, Complex32::default());
                fft.process(&mut u);
                // room at the ends for a carrier that moves
                (-2 * most - 2..=2 * most + 2).map(|k| u[k.rem_euclid(n as i64) as usize]).collect()
            })
            .collect()
    };
    let (up, low) = (lines(1.0), lines(-1.0));
    let floor = |l: &[Vec<Complex32>]| {
        let mut p: Vec<f32> = l.iter().flatten().map(|v| v.norm_sqr()).collect();
        p.sort_by(f32::total_cmp);
        p[p.len() / 2] as f64 / std::f64::consts::LN_2 + 1e-30
    };
    let noise = (floor(&up) * floor(&low)).sqrt();
    let seconds = count as f64 * piece as f64 / rate;
    let from_middle = |p: usize| (p as f64 + 0.5 - count as f64 / 2.0) * piece as f64 / rate;
    let steps = |most: f64, step: f64| {
        let k = (most / step).round() as i64;
        (-k..=k).map(move |i| i as f64 * step)
    };
    // the pair's strength along a straight course, and what it would be if every piece had the same phase
    let along = |k: i64, slope: f64, drift: f64| -> (f64, f64) {
        let (mut sum, mut a, mut b) = (Complex64::default(), 0.0, 0.0);
        for p in 0..count {
            let t = from_middle(p);
            let at = (k + (2.0 * slope * t / cell).round() as i64 + 2 * most + 2).clamp(0, 4 * most + 4) as usize;
            let (u, l) = (up[p][at], low[p][at]);
            let v = u * l.conj();
            sum += Complex64::new(v.re as f64, v.im as f64) * Complex64::from_polar(1.0, TAU * mode.baud * drift * t);
            a += u.norm_sqr() as f64;
            b += l.norm_sqr() as f64;
        }
        (sum.norm(), (a * b).sqrt() + 1e-30)
    };
    let mut best = (0.0, 0.0, 0, 0.0, 0.0);
    for drift in steps(WORST_CLOCK, 0.4 / (mode.baud * seconds)) {
        for slope in steps(STEEP, cell / (2.0 * seconds)) {
            for k in -most..=most {
                let (s, whole) = along(k, slope, drift);
                if s > best.0 {
                    best = (s, whole, k, slope, drift);
                }
            }
        }
    }
    let (s, whole, k, slope, drift) = best;
    // noise reaches 5 once in e²⁵, and a lone line, beside nothing, never keeps the phase
    if s / (noise * (count as f64).sqrt()) < 5.0 || s < 0.5 * whole {
        return None;
    }
    let (a, c) = (along(k - 1, slope, drift).0, along(k + 1, slope, drift).0);
    let d = a - 2.0 * s + c;
    let part = if d < 0.0 { (0.5 * (a - c) / d).clamp(-0.5, 0.5) } else { 0.0 };
    // the pieces don't fill the stretch to its end
    let off = (x.len() as f64 / rate - seconds) / 2.0;
    Some(Course { hz: around + (k as f64 + part) * cell / 2.0 + slope * off, slope, drift })
}

/// Bits read from a stretch of samples.
struct Bits {
    /// Each as sure as it is far from zero, one above it.
    soft: Vec<f32>,
    /// The sample each was read at.
    at: Vec<f64>,
    /// The energy of a bit over the density of the noise, dB.
    db: f32,
}

/// Follows an angle past whole turns.
fn unwrapped(angles: impl Iterator<Item = f32>) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for a in angles {
        let was = out.last().copied().unwrap_or(a as f64);
        out.push(was + (a as f64 - was + PI).rem_euclid(TAU) - PI);
    }
    out
}

/// The sums of `side` values on both sides of each.
fn smooth(v: &[Complex32], side: usize) -> Vec<Complex32> {
    (0..v.len()).map(|i| v[i.saturating_sub(side)..(i + side + 1).min(v.len())].iter().sum()).collect()
}

fn demodulate(x: &[Complex32], rate: f64, mode: &Mode, c: &Course) -> Bits {
    let middle = x.len() as f64 / 2.0 / rate;
    let y: Vec<Complex32> = x
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let t = i as f64 / rate - middle;
            v * Complex32::from_polar(1.0, (-TAU * (c.hz * t + c.slope * t * t / 2.0).fract()) as f32)
        })
        .collect();
    // the two lines of the square, block by block
    let bits = if mode.quad { 64.0 } else { 16.0 };
    let block = bits * rate / mode.baud;
    let count = (y.len() as f64 / block).ceil() as usize;
    let (mut up, mut low) = (vec![Complex32::default(); count], vec![Complex32::default(); count]);
    for (i, v) in y.iter().enumerate() {
        let turn = Complex32::from_polar(1.0, (-PI * (mode.baud * i as f64 / rate) % TAU) as f32);
        let (b, s) = ((i as f64 / block) as usize, v * v);
        up[b] += s * turn;
        low[b] += s * turn.conj();
    }
    let time = |b: usize| (b as f64 + 0.5) * block / rate;
    // the clock turns the lines apart, the carrier turns them together
    let clock: Vec<Complex32> =
        up.iter().zip(&low).enumerate().map(|(b, (u, l))| u * l.conj() * Complex32::from_polar(1.0, (TAU * (mode.baud * c.drift * time(b)).fract()) as f32)).collect();
    let late: Vec<f64> = unwrapped(smooth(&clock, 8).iter().map(|v| v.arg())).iter().enumerate().map(|(b, a)| c.drift * time(b) - a / (TAU * mode.baud)).collect();
    let both: Vec<Complex32> = up
        .iter()
        .zip(&low)
        .zip(&late)
        .map(|((u, l), late)| {
            let turn = Complex32::from_polar(1.0, (PI * mode.baud * late) as f32);
            u * turn + l * turn.conj()
        })
        .collect();
    let phase: Vec<f64> = unwrapped(smooth(&both, 2).iter().map(|v| v.arg())).iter().map(|a| a / 2.0).collect();
    let between = |v: &[f64], t: f64| {
        let b = (t * rate / block - 0.5).clamp(0.0, (count - 1) as f64);
        let i = (b as usize).min(count.saturating_sub(2));
        v[i] + (v[(i + 1).min(count - 1)] - v[i]) * (b - i as f64)
    };

    let (mut own, mut at) = (Vec::new(), Vec::new());
    let (mut along, mut across, mut fourth) = (0f64, 0f64, 0f64);
    for k in 0..(y.len() as f64 / rate * mode.baud) as usize {
        let t = k as f64 / mode.baud;
        let t = t + between(&late, t);
        let s = t * rate;
        if s < 1.0 || s >= (y.len() - 2) as f64 {
            continue;
        }
        // a cubic through four samples
        let (i, f) = (s as usize, s.fract() as f32);
        let w = [-f * (f - 1.0) * (f - 2.0) / 6.0, (f + 1.0) * (f - 1.0) * (f - 2.0) / 2.0, -(f + 1.0) * f * (f - 2.0) / 2.0, (f + 1.0) * f * (f - 1.0) / 6.0];
        let v: Complex32 = y[i - 1..i + 3].iter().zip(w).map(|(v, w)| v * w).sum();
        // each bit a quarter of a turn from the one before; with two axes they only alternate
        let quarters = k % if mode.quad { 2 } else { 4 };
        let v = v * Complex32::from_polar(1.0, (-between(&phase, t) - PI / 2.0 * quarters as f64) as f32);
        own.push(v.re);
        at.push(s);
        along += (v.re * v.re) as f64;
        across += (v.im * v.im) as f64;
        fourth += (v.re as f64).powi(4);
    }
    // with one axis, the other has only noise; with two, how the bits lie around their two values tells it
    let signal = if mode.quad { ((3.0 * along * along - fourth * own.len() as f64) / 2.0).max(0.0).sqrt() } else { along - across };
    let db = 10.0 * (signal.max(1e-30) / (2.0 * (along - signal)).max(signal * 1e-4).max(1e-30)).log10();
    let scale = (own.len() as f64 / along.max(1e-30)).sqrt() as f32;
    let soft = if mode.quad {
        own.iter().map(|v| v * scale).collect()
    } else {
        // a one leaves the sign as it was
        std::iter::once(0.0).chain(own.windows(2).map(|w| (w[0] * w[1]).signum() * w[0].abs().min(w[1].abs()) * scale)).collect()
    };
    Bits { soft, at, db: db as f32 }
}

/// Where the unique word stands twice, a frame apart, among the first `within` bits, and how well it fits.
fn find(soft: &[f32], within: usize, mode: &Mode) -> Option<(usize, f32)> {
    let last = soft.len().checked_sub(mode.frame + mode.word())?;
    (0..=last.min(within)).map(|o| (o, (fit(soft, o, mode).0 + fit(soft, o + mode.frame, mode).0) / 2.0)).max_by(|a, b| a.1.total_cmp(&b.1))
}

// ---------- the signal units ----------

/// A signal unit without its CRC, if that is right.
fn checked(u: &[u8]) -> Option<&[u8; UNIT - 2]> {
    (crc_x25(u, 0xFFFF) == 0xF0B8).then(|| u[..UNIT - 2].try_into().unwrap())
}

/// What a signal unit says to everybody who listens.
#[derive(Clone, Debug, PartialEq)]
enum Unit {
    /// A station that says which channels it has, by their numbers.
    Station { id: u8, channels: [u16; 3] },
    /// A satellite of the network: its place on the equator, degrees east, and the channels to begin with.
    Satellite { id: u8, deg: f64, channels: [u16; 2] },
    /// An aircraft that has just joined a station.
    LogOn { icao: u32, station: u8 },
    /// The first unit of a message, and those that follow: `key` tells the messages under way apart, `left` counts down.
    First { icao: u32, station: u8, key: u8, left: u8, last: usize, data: [u8; 2] },
    Next { key: u8, left: u8, data: [u8; 8] },
}

/// The frequency of a channel by its number.
fn channel_hz(number: u16) -> f64 {
    1510e6 + 2500.0 * number as f64
}

fn unit(u: &[u8; UNIT - 2]) -> Option<Unit> {
    let icao = u32::from_be_bytes([0, u[1], u[2], u[3]]);
    // the top bit says it is a spot beam's
    let channel = |k: usize| u16::from_be_bytes([u[k], u[k + 1]]) & 0x7FFF;
    Some(match u[0] {
        0x05 => Unit::Station { id: u[3], channels: [channel(4), channel(6), channel(8)] },
        0x0C => {
            let deg = u[5] as f64 * 1.5;
            Unit::Satellite { id: (u[2] & 3) << 4 | u[3] >> 4, deg: if deg > 180.0 { deg - 360.0 } else { deg }, channels: [channel(6), channel(8)] }
        }
        0x11 => Unit::LogOn { icao, station: u[4] },
        0x71 => Unit::First { icao, station: u[4], key: u[5], left: u[6] & 0x3F, last: (u[7] >> 4) as usize, data: [u[8], u[9]] },
        0xC0.. => Unit::Next { key: u[1], left: u[0] & 0x3F, data: u[2..].try_into().unwrap() },
        // nothing to say, or only to one aircraft: channels, acknowledgements, calls
        _ => return None,
    })
}

/// A message under way.
struct Going {
    icao: u32,
    station: u8,
    key: u8,
    left: u8,
    last: usize,
    data: Vec<u8>,
    t: f64,
}

/// So many are under way at once at most, each for so long, s.
const GOING: usize = 64;
const PATIENCE_S: f64 = 60.0;

// ---------- one channel ----------

/// Bits looked at on both sides of where a frame should begin.
const MARGIN: usize = 10;
/// Frames in a row with nothing right in them after which a channel is looked for anew, and the times that is tried.
const LOST: u32 = 3;
const TRIES: u32 = 3;
/// How much is taken to tell whether a hump is a channel, s.
const TRIAL_S: [f64; 3] = [1.8, 1.5, 0.6];

enum Stage {
    /// Is it one?
    Trial,
    /// Where do its frames begin?
    Hunt { tries: u32 },
    /// The next begins at this sample, with the carrier here and moving so.
    Follow { next: f64, hz: f64, slope: f64 },
}

struct Carrier {
    mode: usize,
    /// Where the hump was.
    found_hz: f64,
    /// The middle of what is taken out of the spectrum, from the stream's centre.
    bin: i64,
    /// Samples of it, and the number of the first since the stream began.
    y: Vec<Complex32>,
    first: u64,
    stage: Stage,
    /// The carrier, from the stream's centre.
    hz: f64,
    db: f32,
    frames: u32,
    lost: u32,
    failed: u32,
    /// The last two frames, the right way up, the later one with the time it began: it waits for the next.
    before: Option<Vec<f32>>,
    now: Option<(Vec<f32>, f64)>,
    going: Vec<Going>,
    useless: bool,
}

/// What a frame gave: when it began, how many of its units were right, and what they say.
type Read = (f64, usize, Vec<Unit>);

impl Carrier {
    fn new(mode: usize, hz: f64, bin: f64, first: u64) -> Self {
        Self {
            mode,
            found_hz: hz,
            bin: (hz / bin).round() as i64,
            y: Vec::new(),
            first,
            stage: Stage::Trial,
            hz,
            db: 0.0,
            frames: 0,
            lost: 0,
            failed: 0,
            before: None,
            now: None,
            going: Vec::new(),
            useless: false,
        }
    }

    fn drop_to(&mut self, sample: f64) {
        let n = ((sample - self.first as f64).max(0.0) as usize).min(self.y.len());
        self.y.drain(..n);
        self.first += n as u64;
    }

    /// Takes the channel from around another bin from now on, `m` of them to a block, and turns what there is after it.
    fn retune(&mut self, bin: i64, m: usize) {
        let step = (bin - self.bin) as f64;
        for (i, v) in self.y.iter_mut().enumerate() {
            let t = (self.first + i as u64) as f64 / m as f64 + 0.25;
            *v *= Complex32::from_polar(1.0, (-TAU * (step * t).fract()) as f32);
        }
        self.bin = bin;
    }

    /// Goes on with the samples there are, `rate` a second; `width` is a bin's, `seconds` tells when a sample was.
    fn advance(&mut self, rate: f64, width: f64, m: usize, seconds: impl Fn(f64) -> f64, read: &mut Vec<Read>) {
        let mode = &MODES[self.mode];
        let sps = rate / mode.baud;
        loop {
            let middle = self.bin as f64 * width;
            match self.stage {
                Stage::Trial => {
                    if self.y.len() < (TRIAL_S[self.mode] * rate) as usize {
                        return;
                    }
                    let Some(c) = course(&self.y, rate, mode, self.hz - middle, mode.reach()) else {
                        self.useless = true;
                        return;
                    };
                    // from here on through the matched filter, which has to stand right
                    self.hz = middle + c.hz + c.slope * self.y.len() as f64 / rate / 2.0;
                    self.bin = (self.hz / width).round() as i64;
                    self.first += self.y.len() as u64;
                    self.y.clear();
                    self.stage = Stage::Hunt { tries: 0 };
                }
                Stage::Hunt { tries } => {
                    let long = ((2 * mode.frame + mode.word() + 8) as f64 * sps) as usize;
                    if self.y.len() < long {
                        return;
                    }
                    (self.before, self.now) = (None, None);
                    self.going.clear();
                    let x = &self.y[..long];
                    let found = course(x, rate, mode, self.hz - middle, 25.0).and_then(|c| {
                        let b = demodulate(x, rate, mode, &c);
                        let (o, score) = find(&b.soft, mode.frame, mode)?;
                        (score > 0.6).then_some((c, b, o))
                    });
                    let Some((c, b, o)) = found else {
                        self.useless = tries + 1 >= TRIES;
                        self.stage = Stage::Hunt { tries: tries + 1 };
                        self.drop_to(self.first as f64 + mode.frame as f64 * sps);
                        if self.useless {
                            return;
                        }
                        continue;
                    };
                    self.take(&b, o, seconds(self.first as f64 + b.at[o]), read);
                    self.follow(&c, long, b.at[o + mode.frame], rate, width, m);
                }
                Stage::Follow { next, hz, slope } => {
                    let from = ((next - self.first as f64 - MARGIN as f64 * sps).max(0.0)) as usize;
                    let long = ((mode.frame + mode.word() + 2 * MARGIN) as f64 * sps) as usize;
                    if self.y.len() < from + long {
                        return;
                    }
                    let x = &self.y[from..from + long];
                    let guess = Course { hz: hz - middle + slope * long as f64 / rate / 2.0, slope, drift: 0.0 };
                    let c = course(x, rate, mode, guess.hz, 12.0).unwrap_or(guess);
                    let b = demodulate(x, rate, mode, &c);
                    let Some((o, _)) = find(&b.soft, 2 * MARGIN, mode) else {
                        self.useless = true;
                        return;
                    };
                    self.take(&b, o, seconds((self.first + from as u64) as f64 + b.at[o]), read);
                    self.drop_to((self.first + from as u64) as f64);
                    self.follow(&c, long, b.at[o + mode.frame], rate, width, m);
                    if self.failed >= LOST {
                        self.stage = Stage::Hunt { tries: 0 };
                    }
                }
            }
        }
    }

    /// The next frame begins at `next` of the samples there are, whose first `long` ran along `c`.
    fn follow(&mut self, c: &Course, long: usize, next: f64, rate: f64, width: f64, m: usize) {
        self.hz = self.bin as f64 * width + c.hz + c.slope * (next - long as f64 / 2.0) / rate;
        let next = self.first as f64 + next;
        self.stage = Stage::Follow { next, hz: self.hz, slope: c.slope };
        self.drop_to(next - 2.0 * MARGIN as f64 * rate / MODES[self.mode].baud);
        let bin = (self.hz / width).round() as i64;
        if (self.hz / width - self.bin as f64).abs() > 0.75 {
            self.retune(bin, m);
        }
    }

    /// The frame at `o`; the one before it can be read now.
    fn take(&mut self, b: &Bits, o: usize, t: f64, read: &mut Vec<Read>) {
        let mode = &MODES[self.mode];
        let signs = fit(&b.soft, o, mode).1;
        let frame: Vec<f32> = b.soft[o..o + mode.frame].iter().enumerate().map(|(i, s)| s * signs[i % 2]).collect();
        self.db = b.db;
        if let Some((now, at)) = self.now.take() {
            let octets = decode(self.before.as_deref(), &now, Some(&frame), mode);
            let right: Vec<_> = octets.chunks_exact(UNIT).filter_map(checked).collect();
            if right.is_empty() {
                (self.failed, self.lost) = (self.failed + 1, self.lost + 1);
            } else {
                (self.failed, self.frames) = (0, self.frames + 1);
                read.push((at, right.len(), right.into_iter().filter_map(unit).collect()));
            }
            self.before = Some(now);
        }
        self.now = Some((frame, t));
    }

    /// Puts the units of a message together; the whole one with its last.
    fn assemble(&mut self, t: f64, u: Unit) -> Option<Going> {
        self.going.retain(|g| t - g.t < PATIENCE_S);
        match u {
            Unit::First { icao, station, key, left, last, data } => {
                self.going.retain(|g| g.key != key);
                let g = Going { icao, station, key, left, last, data: data.to_vec(), t };
                if left == 0 {
                    return Some(g);
                }
                if self.going.len() < GOING {
                    self.going.push(g);
                }
                None
            }
            Unit::Next { key, left, data } => {
                let i = self.going.iter().position(|g| g.key == key)?;
                // one is missing, and with it the message
                if self.going[i].left != left + 1 {
                    self.going.remove(i);
                    return None;
                }
                let g = &mut self.going[i];
                g.left = left;
                g.data.extend(&data[..if left == 0 { g.last.min(8) } else { 8 }]);
                (left == 0).then(|| self.going.remove(i))
            }
            _ => None,
        }
    }
}

// ---------- the stream ----------

/// The spectrum is looked over this often, s, and what turned out to be nothing rests this long.
const LOOK_S: f64 = 2.0;
const REST_S: f64 = 60.0;
/// At most so many channels at once.
const MOST: usize = 48;

/// What is taken out of the spectrum for a mode.
struct Cut {
    /// Bins, and with them samples to a block.
    m: usize,
    back: Arc<dyn Fft<f32>>,
    /// Wide enough to look for the carrier in, and matched to it.
    wide: Vec<f32>,
    matched: Vec<f32>,
}

/// Every P channel in a stream, listened to at once.
pub struct Listener {
    fs: f64,
    center_hz: f64,
    n: usize,
    forward: Arc<dyn Fft<f32>>,
    cuts: [Cut; 3],
    pending: Vec<Complex32>,
    samples: u64,
    blocks: u64,
    /// The bins that are looked over, and the power in them since the last look.
    range: (i64, i64),
    power: Vec<f32>,
    summed: u32,
    carriers: Vec<Carrier>,
    /// Where there is none of a mode, and until when, s.
    resting: Vec<(usize, f64, f64)>,
    /// Signal units whose CRC was right.
    pub units: u64,
    pub summary: Summary,
}

/// The next number that an FFT likes.
fn handy(n: usize) -> usize {
    (n.div_ceil(8) * 8..)
        .step_by(8)
        .find(|&m| {
            let mut r = m;
            [2, 3, 5].iter().for_each(|p| while r % p == 0 { r /= p });
            r == 1
        })
        .unwrap()
}

impl Listener {
    pub fn new(fs: f64, center_hz: f64) -> Self {
        let n = ((fs * 0.028) as usize).next_power_of_two();
        let bin = fs / n as f64;
        let mut planner = FftPlanner::new();
        let cuts = std::array::from_fn(|k| {
            let mode = &MODES[k];
            let m = handy((4.0 * mode.baud / bin).ceil() as usize).min(n);
            let filter = |f: &dyn Fn(f64) -> f64| (0..m).map(|k| f(if k < m / 2 { k as f64 } else { k as f64 - m as f64 } * bin) as f32 / n as f32).collect();
            let flat = mode.half_width() + mode.reach();
            Cut {
                m,
                back: planner.plan_fft_inverse(m),
                wide: filter(&|f| (((1.35 * flat - f.abs()) / (0.35 * flat)).clamp(0.0, 1.0) * PI / 2.0).sin()),
                matched: filter(&|f| mode.shape(f)),
            }
        });
        let edge = (0.46 * n as f64) as i64;
        let range = ((((RANGE.0 - center_hz) / bin) as i64).max(-edge), (((RANGE.1 - center_hz) / bin) as i64).min(edge));
        Self {
            fs,
            center_hz,
            n,
            forward: planner.plan_fft_forward(n),
            cuts,
            pending: Vec::new(),
            samples: 0,
            blocks: 0,
            range,
            power: vec![0.0; (range.1 - range.0 + 1).max(0) as usize],
            summed: 0,
            carriers: Vec::new(),
            resting: Vec::new(),
            units: 0,
            summary: Summary::default(),
        }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// New samples; returns how many signal units with something to say came with them.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        if self.power.is_empty() {
            return 0;
        }
        self.pending.extend_from_slice(iq);
        let mut heard = 0;
        let mut at = 0;
        let mut x = vec![Complex32::default(); self.n];
        while at + self.n <= self.pending.len() {
            x.copy_from_slice(&self.pending[at..at + self.n]);
            self.forward.process(&mut x);
            self.look(&x);
            heard += self.advance(&x);
            self.blocks += 1;
            at += self.n / 2;
        }
        self.pending.drain(..at);
        heard
    }

    /// Adds a spectrum to the sum, through Hann's window, which on a spectrum is its neighbours. Every now and then new
    /// channels are looked for in it.
    fn look(&mut self, x: &[Complex32]) {
        let n = self.n as i64;
        let v = |k: i64| x[k.rem_euclid(n) as usize];
        for (i, p) in self.power.iter_mut().enumerate() {
            let k = self.range.0 + i as i64;
            *p += (v(k) * 0.5 - (v(k - 1) + v(k + 1)) * 0.25).norm_sqr();
        }
        self.summed += 1;
        if (self.summed as f64) < LOOK_S * self.fs / (self.n / 2) as f64 {
            return;
        }
        self.summed = 0;
        let now = self.blocks as f64 * (self.n / 2) as f64 / self.fs;
        self.resting.retain(|r| r.2 > now);
        let bin = self.fs / self.n as f64;
        for (mode, hz) in humps(&self.power, self.range.0, bin) {
            let near = |at: f64| (at - hz).abs() < 0.5 * MODES[mode].baud;
            let taken = self.carriers.iter().any(|c| c.mode == mode && (near(c.hz) || near(c.found_hz)) || c.frames > 0 && (c.hz - hz).abs() < MODES[c.mode].half_width())
                || self.resting.iter().any(|r| r.0 == mode && near(r.1));
            if !taken && self.carriers.len() < MOST {
                // from the next block on
                self.carriers.push(Carrier::new(mode, hz, bin, (self.blocks + 1) * (self.cuts[mode].m / 2) as u64));
            }
        }
        self.power.fill(0.0);
    }

    /// Gives every carrier its part of the spectrum, and goes on with those that have enough.
    fn advance(&mut self, x: &[Complex32]) -> usize {
        let n = self.n;
        let bin = self.fs / n as f64;
        let mut heard = 0;
        for i in 0..self.carriers.len() {
            let c = &mut self.carriers[i];
            let cut = &self.cuts[c.mode];
            let m = cut.m;
            // one found just now begins with the next block
            if c.first > self.blocks * (m / 2) as u64 && c.y.is_empty() {
                continue;
            }
            let shape = if matches!(c.stage, Stage::Trial) { &cut.wide } else { &cut.matched };
            let mut y: Vec<Complex32> = (0..m)
                .map(|k| {
                    let f = if k < m / 2 { k as i64 } else { k as i64 - m as i64 };
                    x[(c.bin + f).rem_euclid(n as i64) as usize] * shape[k]
                })
                .collect();
            cut.back.process(&mut y);
            // the middle half, where the filter has not gone round, and half a turn for each odd bin and block, so that the
            // phase counts from the beginning of the stream
            let sign = if c.bin & 1 == 1 && self.blocks & 1 == 1 { -1.0 } else { 1.0 };
            c.y.extend(y[m / 4..m / 4 * 3].iter().map(|v| v * sign));
            let mut read = Vec::new();
            c.advance(self.fs * m as f64 / n as f64, bin, m, |s| (s * n as f64 / m as f64 + n as f64 / 4.0) / self.fs, &mut read);
            let hz = self.center_hz + c.hz;
            for (t, right, units) in read {
                self.units += right as u64;
                heard += units.len();
                for u in units {
                    self.summary.add(t, hz, &u);
                    if let Some(g) = c.assemble(t, u) {
                        self.summary.message(t, hz, g);
                    }
                }
            }
        }
        let now = self.seconds();
        for k in 0..self.carriers.len() {
            // the same one found twice, from two sides
            let c = &self.carriers[k];
            let twice = !matches!(c.stage, Stage::Trial) && self.carriers[..k].iter().any(|o| o.mode == c.mode && !o.useless && (o.hz - c.hz).abs() < 0.3 * MODES[c.mode].baud);
            self.carriers[k].useless |= twice;
        }
        let resting = &mut self.resting;
        self.carriers.retain(|c| {
            // one that had been there may come back any time
            if c.useless && c.frames == 0 {
                resting.push((c.mode, c.found_hz, now + REST_S));
            }
            !c.useless
        });
        self.summary.on_air = self
            .carriers
            .iter()
            .filter(|c| c.frames > 0 && matches!(c.stage, Stage::Follow { .. }))
            .map(|c| OnAir { hz: self.center_hz + c.hz, bits_s: MODES[c.mode].baud, frames: c.frames, lost: c.lost, db: c.db })
            .collect();
        self.summary.on_air.sort_by(|a, b| a.hz.total_cmp(&b.hz));
        heard
    }
}

/// What stands over the noise and is about as wide as a channel of a mode: the mode and the middle, Hz from the stream's
/// centre, the strongest first. `power` begins at bin `first`.
fn humps(power: &[f32], first: i64, bin: f64) -> Vec<(usize, f64)> {
    let mut sums = vec![0f64];
    for p in power {
        sums.push(sums[sums.len() - 1] + *p as f64);
    }
    // the mean from `a` to `b` Hz of bin `k`
    let mean = |k: usize, a: f64, b: f64| -> Option<f64> {
        let lo = usize::try_from(k as i64 + (a / bin).round() as i64).ok()?;
        let hi = (k as i64 + (b / bin).round() as i64 + 1) as usize;
        (hi < sums.len() && hi > lo).then(|| (sums[hi] - sums[lo]) / (hi - lo) as f64)
    };
    // the floor: what the quietest parts of 150 kHz have, for busy as the band is there are gaps between the channels
    let fine: Vec<f64> = (0..power.len()).map(|k| mean(k, -200.0, 200.0).unwrap_or(f64::MAX)).collect();
    let stretch = ((50e3 / bin) as usize).max(1);
    let floors: Vec<f64> = (0..power.len().div_ceil(stretch))
        .map(|c| {
            let mut near: Vec<f64> = fine[c.saturating_sub(1) * stretch..((c + 2) * stretch).min(power.len())].iter().copied().filter(|v| *v < f64::MAX).collect();
            near.sort_by(f64::total_cmp);
            near.get(near.len() / 8).copied().unwrap_or(f64::MAX)
        })
        .collect();
    let mut out: Vec<(usize, f64, f64)> = Vec::new();
    for (m, mode) in MODES.iter().enumerate() {
        // the top, and the feet, which have to be lower on both sides
        let b = mode.baud;
        let (top, feet) = if mode.quad { (0.25 * b, (0.5 * b, 0.68 * b)) } else { (0.4 * b, (0.85 * b, 1.3 * b)) };
        let over: Vec<f64> = (0..power.len())
            .map(|k| {
                let floor = floors[k / stretch];
                let (Some(t), Some(l), Some(r)) = (mean(k, -top, top), mean(k, -feet.1, -feet.0), mean(k, feet.0, feet.1)) else { return 0.0 };
                if t > 1.4 * floor && t - floor > 2.5 * (l.max(r) - floor) { t / floor - 1.0 } else { 0.0 }
            })
            .collect();
        let mut order: Vec<usize> = (0..over.len()).filter(|&k| over[k] > 0.0).collect();
        order.sort_by(|&a, &b| over[b].total_cmp(&over[a]));
        let from = out.len();
        for k in order {
            let hz = (first + k as i64) as f64 * bin;
            if out[from..].iter().all(|o| (o.1 - hz).abs() > b) {
                out.push((m, hz, over[k] * b));
            }
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out.into_iter().map(|(m, hz, _)| (m, hz)).collect()
}

// ---------- what was heard ----------

/// The ground stations by the numbers they send, where two sources agree.
fn station_name(id: u8) -> Option<&'static str> {
    Some(match id {
        0x02 | 0x05 => "Laurentides",
        0x43 | 0x44 => "Burum",
        0x50 | 0xD0 => "Paumalu",
        0x82 | 0x85 => "Perth",
        0x90 => "Fucino",
        _ => return None,
    })
}

/// A channel on the air now.
#[derive(Clone, Debug, Serialize)]
pub struct OnAir {
    pub hz: f64,
    /// Bits of the code a second.
    pub bits_s: f64,
    pub frames: u32,
    /// Frames in which nothing was right.
    pub lost: u32,
    /// The energy of a bit over the density of the noise, dB.
    pub db: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Station {
    pub id: u8,
    pub name: Option<&'static str>,
    pub channels_hz: Vec<f64>,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Aircraft {
    /// Its 24-bit address in hex, as in ADS-B.
    pub icao: String,
    /// Once a message had it.
    pub reg: Option<String>,
    /// The ground station it talks to.
    pub station: u8,
    pub messages: u32,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub on_air: Vec<OnAir>,
    /// Grows with whatever is worth keeping: a station, an aircraft, a message.
    pub news: u32,
    /// Where the satellite stands, degrees east, once it is certain which one it is.
    pub satellite_deg: Option<f64>,
    pub stations: Vec<Station>,
    pub aircraft: Vec<Aircraft>,
    /// The last hundred.
    pub messages: Vec<acars::Message>,
    /// Messages of other kinds than ACARS.
    pub others: u32,
    /// The satellites the network has, each with the channels to begin with and how many times it was named.
    #[serde(skip)]
    satellites: Vec<(u8, f64, [u16; 2], u32)>,
    /// The channels that the stations on this one say they have.
    #[serde(skip)]
    channels: Vec<u16>,
}

/// Two frequencies this close are one channel: the radio's own error moves, and channels are 2.5 kHz apart at least.
const SAME_HZ: f64 = 1200.0;
/// And no radio is off by more than this.
const FAR_HZ: f64 = 60e3;

impl Summary {
    fn add(&mut self, t: f64, hz: f64, u: &Unit) {
        match *u {
            Unit::Station { id, channels } => {
                self.station(t, hz, id);
                channels.iter().filter(|c| **c > 0).for_each(|c| if !self.channels.contains(c) { self.channels.push(*c) });
                self.place(hz);
            }
            Unit::LogOn { icao, station } | Unit::First { icao, station, .. } => {
                self.station(t, hz, station);
                let a = self.aircraft(icao);
                (a.station, a.last_s) = (station, t);
                self.news += 1;
            }
            Unit::Satellite { id, deg, channels } => {
                match self.satellites.iter_mut().find(|s| s.0 == id) {
                    Some(s) => *s = (id, deg, channels, s.3 + 1),
                    None => self.satellites.push((id, deg, channels, 1)),
                }
                self.place(hz);
            }
            Unit::Next { .. } => {}
        }
    }

    /// Which of the satellites is the one that is heard. Each names them all, so it is the one whose channels the stations
    /// here have. That goes by the numbers they send: a radio a little off would take a neighbour's channel for it. The
    /// frequency only tells between two.
    fn place(&mut self, hz: f64) {
        let within = |s: &&(u8, f64, [u16; 2], u32), far: f64| s.2.iter().any(|c| self.channels.contains(c) && (channel_hz(*c) - hz).abs() < far);
        let only = |far: f64| {
            let mut here = self.satellites.iter().filter(|s| within(s, far));
            here.next().filter(|_| here.next().is_none())
        };
        let alone = self.satellites.first().filter(|s| self.satellites.len() == 1 && s.3 > 2);
        let now = only(FAR_HZ).or_else(|| only(SAME_HZ)).or(alone).map(|s| s.1);
        self.news += (now != self.satellite_deg) as u32;
        self.satellite_deg = now;
    }

    fn station(&mut self, t: f64, hz: f64, id: u8) {
        let i = self.stations.iter().position(|s| s.id == id).unwrap_or_else(|| {
            self.stations.push(Station { id, name: station_name(id), ..Default::default() });
            self.stations.len() - 1
        });
        let s = &mut self.stations[i];
        s.last_s = t;
        if !s.channels_hz.iter().any(|c| (c - hz).abs() < SAME_HZ) {
            s.channels_hz.push((hz / 100.0).round() * 100.0);
            s.channels_hz.sort_by(f64::total_cmp);
            self.news += 1;
        }
    }

    fn aircraft(&mut self, icao: u32) -> &mut Aircraft {
        let icao = format!("{icao:06x}");
        // the latest at the end
        let one = match self.aircraft.iter().position(|a| a.icao == icao) {
            Some(i) => self.aircraft.remove(i),
            None => Aircraft { icao, ..Default::default() },
        };
        self.aircraft.push(one);
        self.aircraft.last_mut().unwrap()
    }

    fn message(&mut self, t: f64, hz: f64, g: Going) {
        let text = match &g.data[..] {
            // the DEL at the end is only a tail
            [0xFF, 0xFF, 0x01, d @ ..] => acars::parse(d).or_else(|| acars::parse(&[d, &[0x7F]].concat())),
            _ => None,
        };
        let Some(m) = text else {
            self.others += 1;
            return;
        };
        let reg = m.reg.trim_start_matches('.').trim().to_string();
        let a = self.aircraft(g.icao);
        a.messages += 1;
        (a.station, a.last_s) = (g.station, t);
        if !reg.is_empty() {
            a.reg = Some(reg);
        }
        self.messages.push(acars::Message { t: g.t, channel_hz: hz, down: false, acars: m });
        if self.messages.len() > 100 {
            self.messages.remove(0);
        }
        self.news += 1;
    }
}

// ---------- synthesis (tests and the demo) ----------

type Octets = [u8; UNIT];

fn sealed(u: &[u8]) -> Octets {
    let mut out = [0; UNIT];
    out[..u.len()].copy_from_slice(u);
    let c = !crc_x25(&out[..UNIT - 2], 0xFFFF);
    out[UNIT - 2..].copy_from_slice(&c.to_le_bytes());
    out
}

/// The units of a message to an aircraft. `key`: a number for its queue and one of its own, four bits each.
fn units(icao: u32, station: u8, key: u8, data: &[u8]) -> Vec<Octets> {
    let [_, a, b, c] = icao.to_be_bytes();
    let rest: Vec<&[u8]> = data[2..].chunks(8).collect();
    let last = rest.last().map_or(0, |r| r.len()) as u8;
    let mut out = vec![sealed(&[0x71, a, b, c, station, key, rest.len() as u8, last << 4, data[0], data[1]])];
    out.extend(rest.iter().enumerate().map(|(k, r)| sealed(&[&[0xC0 | (rest.len() - 1 - k) as u8, key][..], r].concat())));
    out
}

/// ACARS as the user data of a message.
fn wrapped(acars: &[u8]) -> Vec<u8> {
    [&[0xFF, 0xFF, 0x01], acars].concat()
}

fn number(hz: f64) -> [u8; 2] {
    (((hz - 1510e6) / 2500.0).round() as u16).to_be_bytes()
}

/// A satellite by its place, in steps of a degree and a half east, and the channels to begin with.
fn satellite(id: u8, steps: u8, channels_hz: [f64; 2]) -> Octets {
    let [a, b] = channels_hz.map(number);
    sealed(&[0x0C, 0, 0x04 | id >> 4, id << 4, 0, steps, a[0], a[1], b[0], b[1]])
}

fn station(id: u8, channel: f64) -> Octets {
    let c = number(channel);
    sealed(&[0x05, 0, 0x04, id, c[0], c[1]])
}

fn log_on(icao: u32, station: u8) -> Octets {
    let [_, a, b, c] = icao.to_be_bytes();
    sealed(&[0x11, a, b, c, station])
}

/// A channel that a synthetic satellite sends.
struct Sending {
    mode: &'static Mode,
    hz: f64,
    level: f32,
    /// What it says, once or over and over, and how much of that is gone.
    units: Vec<Octets>,
    again: bool,
    said: usize,
    /// The coder's last bits, the frames so far, and the sign of the bit before.
    tail: Vec<u8>,
    frames: u32,
    sign: f32,
    /// Bits not yet gone from the air, as signs, and the number of the first.
    signs: Vec<f32>,
    first: i64,
    pulse: Vec<f32>,
}

/// Points of a pulse to a bit, and how many bits it reaches to each side.
const FINE: usize = 32;
const SPAN: usize = 10;

impl Sending {
    /// The next frame's bits.
    fn frame(&mut self) -> Vec<u8> {
        let mode = self.mode;
        let mut octets = Vec::new();
        while octets.len() < mode.coded() / 16 {
            if self.again && self.said == self.units.len() {
                self.said = 0;
            }
            octets.extend(self.units.get(self.said).copied().unwrap_or_else(|| sealed(&[0x01])));
            self.said += 1;
        }
        let own: Vec<u8> = octets.iter().flat_map(|b| (0..8).map(move |i| b >> i & 1)).zip(scrambler()).map(|(b, s)| b ^ s).collect();
        let code = conv_encode(&[&self.tail[..], &own].concat(), POLYS);
        let code = &code[2 * self.tail.len()..];
        self.tail = own[own.len() - 6..].to_vec();
        let mut out = vec![0u8; mode.frame];
        let axes = mode.word() / 32;
        (0..mode.word()).for_each(|i| out[i] = (UNIQUE >> (31 - i / axes) & 1) as u8);
        let head = 0x1000 | (self.frames % 4 == 0) as u32 * 0x0F00 | (self.frames % 16) * 0x11;
        (0..16).for_each(|i| out[mode.word() + i] = (head >> (15 - i) & 1) as u8);
        (0..mode.idle).for_each(|i| out[mode.word() + 16 + i] = (i % 2) as u8);
        code.iter().enumerate().for_each(|(i, &b)| out[mode.place(i)] = b);
        self.frames += 1;
        out
    }

    /// The channel's envelope `t` bits from the beginning.
    fn at(&mut self, t: f64) -> Complex32 {
        let k0 = t.floor() as i64;
        while self.first + (self.signs.len() as i64) <= k0 + SPAN as i64 {
            for b in self.frame() {
                let s = 2.0 * b as f32 - 1.0;
                // a one leaves the sign as it was, where there is one axis
                self.sign = if self.mode.quad { s } else { self.sign * s };
                self.signs.push(self.sign);
            }
            let old = ((k0 - SPAN as i64 - self.first).max(0) as usize).min(self.signs.len());
            self.signs.drain(..old);
            self.first += old as i64;
        }
        (k0 - SPAN as i64 + 1..=k0 + SPAN as i64)
            .filter(|&k| k >= self.first)
            .map(|k| {
                let p = self.pulse[((t - k as f64 + SPAN as f64) * FINE as f64).round() as usize] * self.signs[(k - self.first) as usize];
                match k % if self.mode.quad { 2 } else { 4 } {
                    0 => Complex32::new(p, 0.0),
                    1 => Complex32::new(0.0, p),
                    2 => Complex32::new(-p, 0.0),
                    _ => Complex32::new(0.0, -p),
                }
            })
            .sum()
    }
}

/// What a satellite sends, as a radio with errors of its own hears it.
pub struct Transmitter {
    fs: f64,
    center_hz: f64,
    /// How far the radio is off, how much that changes in a second, and how much faster than its clock the bits come.
    pub off_hz: f64,
    pub slope: f64,
    pub drift_ppm: f64,
    pub noise: f32,
    samples: u64,
    channels: Vec<Sending>,
    random: crate::voice::Lcg,
}

impl Transmitter {
    pub fn new(fs: f64, center_hz: f64, seed: u64) -> Self {
        Self { fs, center_hz, off_hz: 0.0, slope: 0.0, drift_ppm: 0.0, noise: 0.5, samples: 0, channels: Vec::new(), random: crate::voice::Lcg(seed) }
    }

    /// A channel at `hz`, the energy of its bits `db` over the density of the noise. After its units come empty ones,
    /// unless they go out over and over `again`.
    fn channel(&mut self, hz: f64, mode: &'static Mode, db: f64, units: Vec<Octets>, again: bool) {
        // the noise is uniform from -1/2 to 1/2 in each part: a variance of 1/12
        let density = (self.noise as f64).powi(2) / 6.0 / self.fs;
        let (wide, alpha) = if mode.quad { (2.0, 1.0) } else { (1.0, 0.4) };
        let pulse = (0..=2 * SPAN * FINE).map(|i| (crate::atsc::rrc((i as f64 / FINE as f64 - SPAN as f64) / wide, 1.0, alpha) / wide.sqrt()) as f32).collect();
        self.channels.push(Sending {
            mode,
            hz,
            level: (10f64.powf(db / 10.0) * density * mode.baud).sqrt() as f32,
            units,
            again,
            said: 0,
            tail: vec![0; 6],
            frames: 0,
            sign: 1.0,
            signs: Vec::new(),
            first: 0,
            pulse,
        });
    }

    /// The next samples.
    pub fn next(&mut self, count: usize) -> Vec<Complex32> {
        (0..count)
            .map(|_| {
                let t = self.samples as f64 / self.fs;
                self.samples += 1;
                let mut v = Complex32::new(self.noise * self.random.next(), self.noise * self.random.next());
                for c in &mut self.channels {
                    let turns = (c.hz - self.center_hz + self.off_hz) * t + self.slope * t * t / 2.0;
                    v += c.at(t * c.mode.baud * (1.0 + self.drift_ppm * 1e-6)) * Complex32::from_polar(c.level, (TAU * turns.fract()) as f32);
                }
                v
            })
            .collect()
    }
    /// The demo's satellite: made-up flights over the Atlantic, on three channels that fit in a stream of 250 kS/s around
    /// DEMO_HZ, over and over.
    pub fn demo(fs: f64) -> Self {
        let hz = [1545.045e6, 1545.060e6, 1545.180e6];
        let planes = [(0xABC011, "CS-ZZZ"), (0xABC012, "N000ZZ"), (0xABC013, "OO-ZZZ"), (0xABC014, "C-ZZZZ")];
        let says = |plane: usize, station, key, label: &str, text: &str| units(planes[plane].0, station, key, &wrapped(&acars::uplink(planes[plane].1, label, 'A', text)));
        let empty = |count: usize| vec![sealed(&[0x01]); count];
        let satellites = vec![satellite(5, 204, [hz[0], hz[1]]), satellite(9, 17, [1545.105e6, 1545.110e6])];
        let mut t = Self::new(fs, DEMO_HZ, 3);
        (t.off_hz, t.drift_ppm) = (340.0, 0.2);
        let first = [satellites.clone(), vec![station(0x44, hz[0])], empty(15), says(0, 0x44, 0x81, "C1", "GATE 14 ON ARRIVAL. CREW BUS AT STAND."), empty(40)];
        t.channel(hz[0], &MODES[0], 9.0, first.concat(), true);
        let second = [vec![station(0x02, hz[1])], empty(36), vec![log_on(planes[1].0, 0x02)], empty(12), says(1, 0x02, 0x82, "H1", "REQPWI/WQ 310:350:390"), empty(50), satellites, empty(40)];
        t.channel(hz[1], &MODES[1], 10.0, second.concat(), true);
        let texts = [(2, 0x83, "C1", "FINAL LOAD ZFW 162.4 TOW 214.9 PAX 241"), (3, 0x84, "H1", "REQPOS"), (2, 0x85, "C1", "TURBULENCE REPORTED FL350 TO FL370 WEST OF 30W")];
        let third = texts.map(|(plane, key, label, text)| [vec![station(0x44, hz[2])], empty(200), says(plane, 0x44, key, label, text), empty(200)].concat());
        t.channel(hz[2], &MODES[2], 8.0, third.concat(), true);
        t
    }
}

/// Where the demo's receiver is tuned.
pub const DEMO_HZ: f64 = 1545.11e6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acars::uplink;

    const FS: f64 = 250e3;
    const CENTER: f64 = 1545.1e6;
    const TEXT: &str = "REROUTE AVAILABLE VIA 50N030W 51N040W, REPLY WITH FUEL ON BOARD.";

    /// What `t` sends in so many seconds, in pieces as they come from a radio.
    fn heard(t: &mut Transmitter, seconds: f64) -> Listener {
        let mut l = Listener::new(t.fs, t.center_hz);
        for _ in 0..(seconds * 32.0) as usize {
            l.push(&t.next((t.fs / 32.0) as usize));
        }
        l
    }

    fn message(icao: u32, reg: &str, key: u8, text: &str) -> Vec<Octets> {
        units(icao, 0x90, key, &wrapped(&uplink(reg, "C1", 'B', text)))
    }

    /// Empty units for `seconds`, for the listener to find its way.
    fn quiet(seconds: f64, mode: &Mode) -> Vec<Octets> {
        vec![sealed(&[0x01]); (seconds * mode.baud / mode.frame as f64 * (mode.coded() / 192) as f64) as usize]
    }

    #[test]
    fn the_scrambler_the_interleaver_and_the_check() {
        // the first by hand: 1^1, 0^0, 0^0, 0^1, 1^1, 0^0, 0^1, 1^0
        assert_eq!(scrambler().take(8).collect::<Vec<_>>(), [0, 0, 0, 1, 0, 0, 1, 1]);
        for m in &MODES {
            // every bit of a frame has one use
            let mut used = vec![0; m.frame];
            (0..m.units_at()).for_each(|i| used[i] += 1);
            (0..m.coded()).for_each(|i| used[m.place(i)] += 1);
            assert!(used.iter().all(|&u| u == 1), "{m:?}");
            // the first column, down its rows
            assert_eq!([0, 1, 2, 64].map(|i| m.place(i) - m.units_at()), [0, 27 * m.columns, 54 * m.columns, 1]);
        }
        let u = station(0x90, 1545.1e6);
        assert_eq!(checked(&u).and_then(unit), Some(Unit::Station { id: 0x90, channels: [14_040, 0, 0] }));
        assert!(checked(&[&u[..5], &[u[5] ^ 1], &u[6..]].concat()).is_none());
    }

    #[test]
    fn every_rate_with_the_tuning_and_the_clock_off() {
        for (mode, db, seconds) in [(&MODES[0], 4.0, 22.0), (&MODES[1], 4.0, 13.0), (&MODES[2], 3.0, 6.0)] {
            for (off_hz, slope, drift_ppm) in [(0.0, 0.0, 0.0), (1730.0, 3.0, 30.0), (-2215.0, -5.0, -60.0)] {
                let mut t = Transmitter::new(FS, CENTER, 5);
                (t.off_hz, t.slope, t.drift_ppm) = (off_hz, slope, drift_ppm);
                let says = [quiet(seconds * 0.55, mode), message(0xABCDEF, "G-ABCD", 0x51, TEXT)].concat();
                t.channel(1545.125e6, mode, db, says, false);
                let s = heard(&mut t, seconds).summary;
                let what = format!("{} {off_hz}: {:?}", mode.baud, s.on_air);
                let [m] = &s.messages[..] else { panic!("{what} {:?}", s.aircraft) };
                assert_eq!((m.acars.reg.as_str(), m.acars.label.as_str(), m.acars.text.as_str(), m.acars.crc_ok, m.down), (".G-ABCD", "C1", TEXT, true, false), "{what}");
                let [a] = &s.aircraft[..] else { panic!("{what}") };
                assert_eq!((a.icao.as_str(), a.reg.as_deref(), a.station, a.messages), ("abcdef", Some("G-ABCD"), 0x90, 1), "{what}");
                let [on] = &s.on_air[..] else { panic!("{what}") };
                // as it was a frame ago
                let true_hz = 1545.125e6 + off_hz + slope * seconds;
                assert!((on.hz - true_hz).abs() < 15.0 && on.bits_s == mode.baud && on.lost == 0 && on.frames >= 3, "{what} {true_hz}");
                assert!((on.db - db as f32).abs() < 0.7, "{what}");
                assert_eq!((s.stations[0].id, s.stations[0].name), (0x90, Some("Fucino")), "{what}");
            }
        }
    }

    #[test]
    fn a_crowded_band() {
        // as the band is: slow channels 5 kHz apart, fast ones 15 kHz, some much stronger, and voice, which is none of ours
        static VOICE: Mode = Mode { baud: 8400.0, ..MODES[2] };
        let mut t = Transmitter::new(FS, CENTER, 9);
        t.off_hz = -700.0;
        let slow = [(1545.000e6, 0, 5.0), (1545.005e6, 0, 13.0), (1545.010e6, 1, 5.0), (1545.015e6, 0, 6.0)];
        let fast = [(1545.060e6, 2, 5.0), (1545.075e6, 2, 11.0), (1545.090e6, 2, 5.0)];
        for (k, &(hz, mode, db)) in slow.iter().chain(&fast).enumerate() {
            t.channel(hz, &MODES[mode], db, message(0xABC000 + k as u32, "G-ABCD", 0x11, TEXT), true);
        }
        t.channel(1545.150e6, &VOICE, 12.0, message(0xABC0FF, "G-ZZZZ", 0x11, TEXT), true);
        let s = heard(&mut t, 20.0).summary;
        let on: Vec<f64> = s.on_air.iter().map(|o| ((o.hz + 700.0) / 100.0).round() * 100.0).collect();
        assert_eq!(on, slow.iter().chain(&fast).map(|c| c.0).collect::<Vec<_>>(), "{:?}", s.on_air);
        assert!(s.on_air.iter().all(|o| o.lost == 0), "{:?}", s.on_air);
        let mut planes: Vec<&str> = s.aircraft.iter().filter(|a| a.messages > 0).map(|a| a.icao.as_str()).collect();
        planes.sort();
        assert_eq!(planes, ["abc000", "abc001", "abc002", "abc003", "abc004", "abc005", "abc006"]);
    }

    /// A carrier's worth of units, without the air between.
    fn read(all: &[Octets]) -> Summary {
        let (mut c, mut s) = (Carrier::new(0, 0.0, 30.0, 0), Summary::default());
        for (k, u) in all.iter().enumerate() {
            let t = k as f64 / 3.0;
            let Some(u) = checked(u).and_then(unit) else { continue };
            s.add(t, 1545.06e6, &u);
            if let Some(g) = c.assemble(t, u) {
                s.message(t, 1545.06e6, g);
            }
        }
        s
    }

    #[test]
    fn messages_between_one_another_and_one_with_a_hole() {
        let (a, b) = (message(0xABC001, "G-ABCD", 0x51, TEXT), message(0xABC002, "D-ABCD", 0x52, "SHORT"));
        let mixed: Vec<Octets> = (0..a.len()).flat_map(|k| [a.get(k), b.get(k)]).flatten().copied().collect();
        let s = read(&mixed);
        assert_eq!(s.messages.iter().map(|m| m.acars.text.as_str()).collect::<Vec<_>>(), ["SHORT", TEXT]);
        assert_eq!(s.aircraft.iter().map(|a| (a.icao.as_str(), a.reg.as_deref())).collect::<Vec<_>>(), [("abc002", Some("D-ABCD")), ("abc001", Some("G-ABCD"))]);
        // without one unit there is no message, only the aircraft it was for; the next with the same number is whole
        let holed = [&a[..3], &a[4..], &message(0xABC001, "G-ABCD", 0x51, "AGAIN")].concat();
        let s = read(&holed);
        assert_eq!(s.messages.iter().map(|m| m.acars.text.as_str()).collect::<Vec<_>>(), ["AGAIN"]);
        assert_eq!((s.aircraft.len(), s.aircraft[0].messages), (1, 1));
        // data of another kind is only counted
        let s = read(&units(0xABC003, 0x90, 0x53, b"\x02 something else, not for a teleprinter"));
        assert_eq!((s.messages.len(), s.others, s.aircraft.len()), (0, 1, 1));
        // user data of every length ends where it should
        for n in 2..40 {
            let data: Vec<u8> = (0..n).collect();
            let mut c = Carrier::new(0, 0.0, 30.0, 0);
            let got: Vec<Going> = units(1, 2, 3, &data).iter().filter_map(|u| c.assemble(0.0, unit(checked(u)?)?)).collect();
            assert_eq!(got.iter().map(|g| &g.data).collect::<Vec<_>>(), [&data]);
        }
    }

    #[test]
    fn calls_are_passed_over() {
        // announced (0x21), then given a channel (0x31): neither the aircraft nor the station is taken down
        let call = |kind: u8| sealed(&[kind, 0xAB, 0xC0, 0x01, 0x90, 1, 2, 3, 4, 5]);
        let s = read(&[call(0x21), call(0x31), call(0x32), call(0x33), call(0x34)]);
        assert!(s.aircraft.is_empty() && s.stations.is_empty() && s.news == 0, "{s:?}");
    }

    #[test]
    fn which_satellite_it_is() {
        let (ours, theirs) = (satellite(5, 204, [1545.045e6, 1545.06e6]), satellite(9, 17, [1545.105e6, 1545.11e6]));
        let has = |hz: f64| station(0x44, hz);
        assert_eq!(read(&[theirs, has(1545.045e6), ours]).satellite_deg, Some(-54.0));
        // each names them all: until a station says which channels are here, there is no telling, unless there is only one
        assert_eq!(read(&[theirs, ours, theirs, ours]).satellite_deg, None);
        assert_eq!((read(&[theirs]).satellite_deg, read(&[theirs, theirs, theirs]).satellite_deg), (None, Some(25.5)));
        // a radio 5 kHz off, heard at 1545.06 MHz, where another satellite has a channel
        let other = satellite(12, 120, [1545.06e6, 1545.065e6]);
        assert_eq!(read(&[other, satellite(5, 204, [1545.055e6, 1545.05e6]), has(1545.055e6)]).satellite_deg, Some(-54.0));
        // two with a channel in common, one of them on this one
        assert_eq!(read(&[ours, has(1545.045e6), has(1545.06e6), satellite(12, 120, [1545.045e6, 1545.2e6])]).satellite_deg, Some(-54.0));
        assert_eq!(read(&[ours, has(1545.06e6), other]).satellite_deg, None);
    }

    #[test]
    fn samples_that_went_missing_and_a_channel_that_ended() {
        let mode = &MODES[1];
        let mut t = Transmitter::new(FS, CENTER, 5);
        t.channel(1545.125e6, mode, 6.0, message(0xABC001, "G-ABCD", 0x11, TEXT), true);
        let mut l = heard(&mut t, 12.0);
        let before = (l.summary.on_air[0].frames, l.summary.messages.len());
        t.next((0.37 * FS) as usize);
        for _ in 0..12 {
            l.push(&t.next(FS as usize));
        }
        let on = &l.summary.on_air[0];
        assert!(on.frames >= before.0 + 6 && on.lost <= LOST && l.summary.messages.len() > before.1 + 1, "{before:?} {on:?} {}", l.summary.messages.len());
        let mut noise = Transmitter::new(FS, CENTER, 6);
        for _ in 0..12 {
            l.push(&noise.next(FS as usize));
        }
        assert!(l.summary.on_air.is_empty() && l.carriers.is_empty(), "{:?}", l.summary.on_air);
        // what was heard stays
        assert_eq!(l.summary.aircraft.len(), 1);
    }

    #[test]
    fn noise_carriers_and_other_signals_give_nothing() {
        let mut t = Transmitter::new(FS, CENTER, 8);
        let mut l = Listener::new(FS, CENTER);
        let mut n = 0u64;
        for _ in 0..30 {
            let mut iq = t.next(FS as usize);
            for v in &mut iq {
                let s = n as f64 / FS;
                // a carrier, one keyed on and off, and one that wobbles
                *v += Complex32::from_polar(0.1, (TAU * (20e3 * s).fract()) as f32);
                *v += Complex32::from_polar(if (s / 0.25) as u64 % 2 == 0 { 0.1 } else { 0.0 }, (TAU * (50e3 * s).fract()) as f32);
                *v += Complex32::from_polar(0.1, (TAU * (-60e3 * s).fract() + 8.0 * (TAU * 90.0 * s).sin()) as f32);
                n += 1;
            }
            l.push(&iq);
        }
        assert!(l.units == 0 && l.summary.on_air.is_empty(), "{:?}", l.summary);
        // Inmarsat-C from the same satellites: BPSK at 1200 symbols a second, whose square has two such lines too
        let mut l = Listener::new(FS, 1541.45e6);
        for k in 0..20 {
            l.push(&crate::inmarsat::demo(k as f64, 1.0, FS));
        }
        assert!(l.units == 0 && l.summary.on_air.is_empty(), "{:?}", l.summary);
    }

    #[test]
    fn the_demo_is_heard_whole() {
        let mut l = heard(&mut Transmitter::demo(FS), 45.0);
        let s = std::mem::take(&mut l.summary);
        assert_eq!((s.on_air.len(), s.satellite_deg, s.stations.len(), s.aircraft.len()), (3, Some(-54.0), 2, 4), "{s:?}");
        assert!(s.on_air.iter().all(|o| o.lost == 0) && s.aircraft.iter().all(|a| a.reg.is_some()), "{s:?}");
        let mut texts: Vec<&str> = s.messages.iter().map(|m| m.acars.text.as_str()).collect();
        texts.sort();
        texts.dedup();
        assert_eq!(texts.len(), 5);
    }

    /// How many of the units come through, for docs/decoders/aviation.md:
    /// cargo test --profile ci --lib -- aero::tests::how_weak --ignored --nocapture
    #[test]
    #[ignore]
    fn how_weak() {
        for (mode, seconds) in [(&MODES[0], 120.0), (&MODES[1], 60.0), (&MODES[2], 20.0)] {
            for db in [-1.0, 0.0, 1.0, 1.5, 2.0, 3.0] {
                let mut t = Transmitter::new(FS, CENTER, 5);
                (t.off_hz, t.slope, t.drift_ppm) = (830.0, 1.0, 20.0);
                t.channel(1545.125e6, mode, db, vec![station(0x90, 1545.125e6)], true);
                let l = heard(&mut t, seconds);
                let all: u32 = l.summary.on_air.iter().map(|o| (o.frames + o.lost) * (mode.coded() / 192) as u32).sum();
                println!("{} bit/s at {db} dB: {} of {all} units, {:?}", mode.baud, l.units, l.summary.on_air.first().map(|o| o.db));
            }
        }
    }
}
