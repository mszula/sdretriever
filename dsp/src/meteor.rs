//! Meteor-M, Russia's weather satellites, send the pictures of their scanner as LRPT on 137.1 or 137.9 MHz while they
//! pass. The mode used now ("72k"): offset QPSK at 72,000 symbols a second, shaped by a root raised cosine of 0.5. The
//! bits are a convolutional code (K = 7, rate ½, CCSDS's polynomials), under which the frames go differentially
//! (NRZ-M). A frame (CADU) is a sync word, 0x1ACFFC1D, and 1020 octets scrambled by CCSDS's sequence: four interleaved
//! Reed–Solomon words of 255, which carry a VCDU of 892 octets with CCSDS space packets in it.
//!
//! What a capture gives: how many frames passed their code, the spacecraft and virtual channels their headers name, and
//! the applications (APIDs) of the packets in them, which say which channels of the scanner were sent. A pass followed
//! as it goes (`Listener`) gives the pictures too: the stream is demodulated in blocks that overlap, the frames counted
//! twice are told apart by their counter, the packets are put together across frames (CCSDS 732.0's M_PDU), and
//! `msumr.rs` draws the scanner's strips from them.
//!
//! The carrier loop settles on one of four phases. Turned a quarter, offset QPSK comes out as the same stream one bit
//! later with every other bit turned over; half a turn, as the stream turned over, which the code and the differential
//! coding do not mind. So the four ways the code bits may pair are tried, and the one the code fits best is kept.
//!
//! From SatDump's description of the mode and CCSDS 131.0 and 132.0; the code is our own. The older mode, interleaved
//! 80k, is not read. Checked on synthetic signals only: we have no recording of a pass.

use std::collections::{BTreeMap, VecDeque};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::filter::{lowpass, ComplexDecimator};
use crate::fm::Mixer;
use crate::msumr::{self, Scanner};
use crate::psk;
use crate::resample::Resampler;
use crate::rs::ReedSolomon;
use crate::voice::{conv_encode, viterbi};

pub const MODE: &str = "Meteor LRPT";
const SYMBOL_RATE: f64 = 72_000.0;
const SPS: usize = 4;
const RATE: u64 = 288_000;
const POLYS: [u32; 2] = [0x4F, 0x6D];
const MEMORY: u32 = 6;
const ASM: u32 = 0x1ACF_FC1D;
const CADU_BITS: usize = 8192;
const CODED: usize = 1020;
const VCDU: usize = 892;
/// Where the packets start in a VCDU: after its header (6), the insert zone (2) and the M_PDU header (2).
const DATA_ZONE: usize = 10;
/// Soft bits the pairings are tried on.
const TRIAL: usize = 6000;
/// The share of code bits that may disagree with the decoded stream coded again, on the best pairing.
const MOST_WRONG: f32 = 0.12;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// Frames whose four Reed–Solomon words held, and the octets they put right.
    pub frames: u32,
    pub corrected: u32,
    /// The spacecraft identifier the frames carry (the one most of them do).
    pub spacecraft: Option<u8>,
    /// Virtual channels, and the applications of the packets found.
    pub channels: Vec<u8>,
    pub apids: Vec<u16>,
    pub seconds: f64,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// CCSDS's scrambling sequence for `n` octets: 1 + x³ + x⁵ + x⁷ + x⁸, from all ones.
fn scrambler(n: usize) -> Vec<u8> {
    let mut b: Vec<u8> = vec![1; 8];
    while b.len() < 8 * n {
        let k = b.len() - 8;
        b.push(b[k + 7] ^ b[k + 5] ^ b[k + 3] ^ b[k]);
    }
    b.chunks(8).map(|c| c.iter().fold(0, |v, &x| v << 1 | x)).collect()
}

fn code() -> ReedSolomon {
    ReedSolomon::new(0x187, 11, 112, 32)
}

/// The symbols of the channel `offset_hz` from the centre, at their instants and on QPSK's four phases.
fn symbols(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    // the sweep knows the signal by its strongest bin, anywhere in its 120 kHz
    demodulate(psk::to_rate(iq, fs, offset_hz, RATE, 110e3))
}

/// The same from the channel at `RATE`, near its middle.
fn demodulate(mut y: Vec<Complex32>) -> Vec<Complex32> {
    // its middle first
    Mixer::new(psk::centre(&y, RATE as f64, 90e3), RATE as f64).process(&mut y);
    // then the carrier, from its fourth power: the four phases are one there
    let y4: Vec<Complex32> = y.iter().map(|v| (v * v) * (v * v)).collect();
    let f = psk::line(&y4, RATE as f64, 24e3, 32_768) / 4.0;
    Mixer::new(f, RATE as f64).process(&mut y);
    let mut y = psk::filtered(&y, &crate::tetra::rrc(0.5, SPS, 8));
    psk::normalise(&mut y);
    psk::costas4(&mut y, 0.01);
    // the real parts half a symbol later, and the pairs are QPSK's
    let half = SPS / 2;
    let z: Vec<Complex32> = (half..y.len()).map(|n| Complex32::new(y[n - half].re, y[n].im)).collect();
    psk::symbols(&z, SPS, 1000)
}

fn soft_bits(s: &[Complex32]) -> Vec<f32> {
    let scale = s.iter().map(|v| v.re.abs() + v.im.abs()).sum::<f32>() / (2 * s.len()).max(1) as f32;
    s.iter().flat_map(|v| [v.re / scale.max(1e-12), v.im / scale.max(1e-12)]).map(|v| v.clamp(-2.0, 2.0)).collect()
}

/// The soft bits paired from `offset` on, every other one turned over when `turned`.
fn paired(soft: &[f32], offset: usize, turned: bool) -> Vec<f32> {
    soft[offset..].iter().enumerate().map(|(k, &v)| if turned && k % 2 == 1 { -v } else { v }).collect()
}

/// How much of `soft` disagrees with what its decoding gives coded again.
fn wrong(soft: &[f32]) -> f32 {
    let bits = viterbi(soft, POLYS, MEMORY);
    let again = conv_encode(&bits, POLYS);
    // the end is the decoder's guess at a tail that was never sent
    let n = again.len().saturating_sub(200);
    again[..n].iter().zip(soft).filter(|(b, v)| (**b == 1) != (**v > 0.0)).count() as f32 / n.max(1) as f32
}

/// The decoded stream after the differential coding: the frames' own bits.
fn stream(soft: &[f32]) -> Option<Vec<u8>> {
    if soft.len() < 2 * CADU_BITS {
        return None;
    }
    let tries = [(0, false), (1, true), (0, true), (1, false)];
    let (best, err) = tries
        .iter()
        .map(|&(o, t)| ((o, t), wrong(&paired(&soft[..TRIAL + o], o, t))))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    if err > MOST_WRONG {
        return None;
    }
    let bits = viterbi(&paired(soft, best.0, best.1), POLYS, MEMORY);
    Some((1..bits.len()).map(|k| bits[k] ^ bits[k - 1]).collect())
}

fn word_at(bits: &[u8], at: usize) -> u32 {
    (0..32).fold(0, |v, i| v << 1 | bits[at + i] as u32)
}

fn octets(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0, |v, &b| v << 1 | b)).collect()
}

/// The packets of a VCDU that begin in it: their applications.
fn apids(vcdu: &[u8]) -> Vec<u16> {
    let first = ((vcdu[8] as usize & 7) << 8) | vcdu[9] as usize;
    let mut out = Vec::new();
    if first == 0x7FF {
        return out;
    }
    let mut at = DATA_ZONE + first;
    while at + 6 <= vcdu.len() {
        let h = &vcdu[at..at + 6];
        // version 0 and a length that a scanner's packet can have, or this is no packet
        if h[0] >> 5 != 0 {
            break;
        }
        out.push(((h[0] as u16 & 7) << 8) | h[1] as u16);
        at += 6 + (((h[4] as usize) << 8) | h[5] as usize) + 1;
    }
    out
}

/// The VCDUs of the frames in `bits` whose four code words held, and the octets each needed put right.
fn frames(bits: &[u8]) -> Vec<(Vec<u8>, usize)> {
    let code = code();
    let pn = scrambler(CODED);
    let mut out = Vec::new();
    let mut at = 0;
    while at + CADU_BITS <= bits.len() {
        if (word_at(bits, at) ^ ASM).count_ones() > 3 {
            at += 1;
            continue;
        }
        let mut block: Vec<u8> = octets(&bits[at + 32..at + CADU_BITS]).iter().zip(&pn).map(|(b, p)| b ^ p).collect();
        let mut fixed = Some(0);
        for j in 0..4 {
            let mut w: Vec<u8> = (0..255).map(|i| block[4 * i + j]).collect();
            fixed = fixed.zip(code.correct(&mut w)).map(|(a, b)| a + b);
            for (i, &v) in w.iter().enumerate() {
                block[4 * i + j] = v;
            }
        }
        if let Some(n) = fixed {
            block.truncate(VCDU);
            out.push((block, n));
            at += CADU_BITS;
        } else {
            at += 1;
        }
    }
    out
}

fn spacecraft_of(v: &[u8]) -> u8 {
    v[0] << 2 | v[1] >> 6
}

fn counter_of(v: &[u8]) -> u32 {
    u32::from_be_bytes([0, v[2], v[3], v[4]])
}

/// One capture. None without a frame whose code held.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let s = symbols(iq, fs, offset_hz);
    let bits = stream(&soft_bits(&s))?;
    let qpsk = constellation::phases(4, std::f32::consts::FRAC_PI_4);
    let constellation = constellation::measure("oqpsk", 2, &constellation::onto_phases(&s, 4, std::f32::consts::FRAC_PI_4), &qpsk);
    let mut r = Report { seconds: iq.len() as f64 / fs, constellation, ..Report::default() };
    let (mut spacecraft, mut channels, mut apps) = (BTreeMap::<u8, u32>::new(), BTreeMap::<u8, u32>::new(), BTreeMap::<u16, u32>::new());
    for (v, n) in frames(&bits) {
        r.frames += 1;
        r.corrected += n as u32;
        *spacecraft.entry(spacecraft_of(&v)).or_default() += 1;
        *channels.entry(v[1] & 0x3F).or_default() += 1;
        for a in apids(&v) {
            *apps.entry(a).or_default() += 1;
        }
    }
    r.spacecraft = spacecraft.into_iter().max_by_key(|&(_, n)| n).map(|(s, _)| s);
    r.channels = channels.into_keys().collect();
    // an application named once may be a slip; two packets of it are a channel
    r.apids = apps.into_iter().filter(|&(_, n)| n >= 2).map(|(a, _)| a).collect();
    (r.frames > 0).then_some(r)
}

// ---------- a pass as it comes ----------

/// The packets of one virtual channel, put together from its frames in the order of their counter. A packet runs on
/// from one frame into the next; after a frame that was lost, the packets start again where a frame says the first
/// one in it begins.
#[derive(Default)]
struct Demux {
    last: Option<u32>,
    /// Octets of packets not yet whole, from the start of one; empty while out of step.
    pending: Vec<u8>,
    synced: bool,
}

impl Demux {
    /// Whether a frame with `counter` comes after the last one taken (and was not taken in the block before).
    fn newer(&self, counter: u32) -> bool {
        self.last.is_none_or(|l| (1..1 << 23).contains(&(counter.wrapping_sub(l) & 0xFF_FFFF)))
    }

    fn take(&mut self, v: &[u8], out: &mut impl FnMut(&[u8])) {
        let counter = counter_of(v);
        if self.last.is_none_or(|l| counter.wrapping_sub(l) & 0xFF_FFFF != 1) {
            (self.pending, self.synced) = (Vec::new(), false);
        }
        self.last = Some(counter);
        let zone = &v[DATA_ZONE..VCDU];
        let first = ((v[8] as usize & 7) << 8) | v[9] as usize;
        let begins = first < zone.len();
        if self.synced && begins && self.pending.len() >= 6 {
            // where the packet under way ends has to be where the frame says the next begins
            let len = 7 + ((self.pending[4] as usize) << 8 | self.pending[5] as usize);
            if len.checked_sub(self.pending.len()) != Some(first) {
                self.synced = false;
            }
        }
        if self.synced {
            self.pending.extend_from_slice(zone);
        } else if begins {
            (self.pending, self.synced) = (zone[first..].to_vec(), true);
        } else {
            return;
        }
        let mut at = 0;
        while at + 6 <= self.pending.len() {
            // version 0, or this is no packet
            if self.pending[at] >> 5 != 0 {
                (self.pending, self.synced) = (Vec::new(), false);
                return;
            }
            let len = 7 + ((self.pending[at + 4] as usize) << 8 | self.pending[at + 5] as usize);
            if at + len > self.pending.len() {
                break;
            }
            out(&self.pending[at..at + len]);
            at += len;
        }
        self.pending.drain(..at);
    }
}

/// Seconds of the stream demodulated at a time, and how much of each the next takes again: more than a frame (0.11 s)
/// and what the filters and loops need to settle.
const BLOCK_S: f64 = 1.5;
const OVERLAP_S: f64 = 0.4;

/// What a pass gave so far.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    /// Frames whose code held (each once), and the octets they needed put right.
    pub frames: u32,
    pub corrected: u32,
    pub spacecraft: Option<u8>,
    /// The scanner's channels heard (1 to 6), those the picture draws as red, green and blue, and its lines.
    pub channels: Vec<u8>,
    pub drawn: Vec<u8>,
    pub lines: usize,
    /// The scanner's packets drawn, and those that did not read.
    pub packets: u32,
    pub broken: u32,
    pub seconds: f64,
}

/// A pass followed as it comes, `offset_hz` from the centre of a stream at `fs`.
pub struct Listener {
    fs: f64,
    mixer: Mixer,
    decimator: ComplexDecimator,
    resampler: Resampler,
    /// The channel at `RATE`, not yet demodulated.
    buf: Vec<Complex32>,
    samples: u64,
    demux: BTreeMap<u8, Demux>,
    pub scanner: Scanner,
    frames: u32,
    corrected: u32,
    spacecraft: BTreeMap<u8, u32>,
    pub constellation: Option<Constellation>,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        // to about 300 kHz by a whole factor, then to `RATE` exactly
        let d = ((fs / 300e3).floor() as usize).max(1);
        Self {
            fs,
            mixer: Mixer::new(offset_hz, fs),
            decimator: ComplexDecimator::new(lowpass(21 * d + 1, 130e3, fs), d),
            resampler: Resampler::new(fs / d as f64, RATE as f64),
            buf: Vec::new(),
            samples: 0,
            demux: BTreeMap::new(),
            scanner: Scanner::default(),
            frames: 0,
            corrected: 0,
            spacecraft: BTreeMap::new(),
            constellation: None,
        }
    }

    /// Takes samples; returns the frames that were new in them.
    pub fn push(&mut self, iq: &[Complex32]) -> u32 {
        self.samples += iq.len() as u64;
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        let mut d = Vec::with_capacity(x.len());
        self.decimator.process(&x, &mut d);
        let flat: Vec<f32> = d.iter().flat_map(|v| [v.re, v.im]).collect();
        let mut out = Vec::with_capacity(flat.len());
        self.resampler.push(&flat, &mut out);
        self.buf.extend(out.chunks_exact(2).map(|p| Complex32::new(p[0], p[1])));
        let (block, keep) = ((BLOCK_S * RATE as f64) as usize, (OVERLAP_S * RATE as f64) as usize);
        let before = self.frames;
        while self.buf.len() >= block {
            let y = self.buf[..block].to_vec();
            self.block(y);
            self.buf.drain(..block - keep);
        }
        self.frames - before
    }

    fn block(&mut self, y: Vec<Complex32>) {
        let s = demodulate(y);
        let Some(bits) = stream(&soft_bits(&s)) else { return };
        let found = frames(&bits);
        if !found.is_empty() {
            let qpsk = constellation::phases(4, std::f32::consts::FRAC_PI_4);
            self.constellation = constellation::measure("oqpsk", 2, &constellation::onto_phases(&s, 4, std::f32::consts::FRAC_PI_4), &qpsk);
        }
        let Self { demux, scanner, .. } = self;
        for (v, n) in found {
            let d = demux.entry(v[1] & 0x3F).or_default();
            if !d.newer(counter_of(&v)) {
                continue;
            }
            self.frames += 1;
            self.corrected += n as u32;
            *self.spacecraft.entry(spacecraft_of(&v)).or_default() += 1;
            d.take(&v, &mut |p| scanner.packet(p));
        }
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    pub fn summary(&self) -> Summary {
        Summary {
            frames: self.frames,
            corrected: self.corrected,
            spacecraft: self.spacecraft.iter().max_by_key(|&(_, n)| n).map(|(&s, _)| s),
            channels: self.scanner.channels().iter().map(|a| (a - 63) as u8).collect(),
            drawn: self.scanner.drawn().map_or(Vec::new(), |d| d.iter().map(|a| (a - 63) as u8).collect()),
            lines: self.scanner.lines(),
            packets: self.scanner.packets,
            broken: self.scanner.broken,
            seconds: self.seconds(),
        }
    }
}

// ---------- synthesis (tests and the demo) ----------

/// Packets into frames, as the satellite puts them: one after another through the frames' packet zones, each frame
/// saying where the first packet that begins in it starts.
struct Framer {
    spacecraft: u8,
    channel: u8,
    counter: u32,
    queue: VecDeque<u8>,
    /// Where packets begin in `queue`.
    starts: VecDeque<usize>,
    code: ReedSolomon,
    pn: Vec<u8>,
}

impl Framer {
    fn new(spacecraft: u8, channel: u8) -> Self {
        Self { spacecraft, channel, counter: 0, queue: VecDeque::new(), starts: VecDeque::new(), code: code(), pn: scrambler(CODED) }
    }

    fn push(&mut self, packet: &[u8]) {
        self.starts.push_back(self.queue.len());
        self.queue.extend(packet);
    }

    /// The next frame as sent, the sync word and the scrambled code words, once enough is queued for one.
    fn frame(&mut self) -> Option<Vec<u8>> {
        let room = VCDU - DATA_ZONE;
        if self.queue.len() < room {
            return None;
        }
        let first = self.starts.front().filter(|&&s| s < room).map_or(0x7FF, |&s| s);
        let (sc, c) = (self.spacecraft, self.counter);
        let mut v = vec![0x40 | sc >> 2, (sc & 3) << 6 | self.channel, (c >> 16) as u8, (c >> 8) as u8, c as u8, 0, 0, 0, (first >> 8) as u8, first as u8];
        v.extend(self.queue.drain(..room));
        self.starts = self.starts.iter().filter_map(|&s| s.checked_sub(room)).collect();
        self.counter = (c + 1) & 0xFF_FFFF;
        let mut block = vec![0u8; CODED];
        for j in 0..4 {
            let data: Vec<u8> = (0..223).map(|i| v[4 * i + j]).collect();
            let parity = self.code.parity(&data);
            for (i, &o) in data.iter().chain(&parity).enumerate() {
                block[4 * i + j] = o;
            }
        }
        let mut out = ASM.to_be_bytes().to_vec();
        out.extend(block.iter().zip(&self.pn).map(|(b, p)| b ^ p));
        Some(out)
    }
}

/// Frames of a made-up spacecraft, with packets of `apids` running through them.
fn cadus(spacecraft: u8, channel: u8, apids: &[u16], frames: usize, seed: u64) -> Vec<u8> {
    let mut g = crate::voice::Lcg(seed);
    let mut byte = || ((g.next() + 0.5) * 255.99) as u8;
    let mut f = Framer::new(spacecraft, channel);
    let mut k = 0u16;
    while f.queue.len() < frames * (VCDU - DATA_ZONE) {
        let len = 60 + byte() as usize;
        let apid = apids[k as usize % apids.len()];
        let mut p = vec![(apid >> 8) as u8 & 7 | 0x08, apid as u8, 0xC0 | (k >> 8) as u8 & 0x3F, k as u8, ((len - 1) >> 8) as u8, (len - 1) as u8];
        p.extend((0..len).map(|_| byte()));
        f.push(&p);
        k += 1;
    }
    (0..frames).flat_map(|_| f.frame().unwrap()).collect()
}

/// Steps of the transmitter's pulse in a symbol, and symbols it reaches on each side.
const PHASES: usize = 32;
const SPAN: usize = 6;

/// A made-up Meteor that keeps sending, a stretch at a time, for the demo and the tests of `Listener`: the scene of
/// `msumr::scene` on channels 1 to 3 in frames, coded, and on air without a break between stretches.
pub struct Transmitter {
    fs: f64,
    offset_hz: f64,
    noise: f32,
    /// Doppler's change of the carrier, Hz a second, and how far the satellite's clock is off.
    pub doppler_hz_s: f64,
    pub drift_ppm: f64,
    quality: u8,
    framer: Framer,
    strip: usize,
    count: u16,
    /// The convolutional coder's register, and the level of the differential coding.
    reg: u32,
    level: u8,
    /// Symbols made, the first of them the `first`-th of the pass.
    symbols: VecDeque<Complex32>,
    first: u64,
    sample: u64,
    rng: crate::voice::Lcg,
    /// The root raised cosine at `PHASES` a symbol, its peak 1.
    pulse: Vec<f32>,
}

impl Transmitter {
    /// `noise`: the spread of the noise in each part, the signal's level being 0.3.
    pub fn new(fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Self {
        let h = crate::tetra::rrc(0.5, PHASES, SPAN);
        let peak = h[h.len() / 2];
        Self {
            fs,
            offset_hz,
            noise,
            doppler_hz_s: 0.0,
            drift_ppm: 0.0,
            quality: 80,
            framer: Framer::new(57, 5),
            strip: 0,
            count: (seed * 4099 % 16_384) as u16,
            reg: 0,
            level: 0,
            symbols: VecDeque::new(),
            first: 0,
            sample: 0,
            rng: crate::voice::Lcg(seed),
            pulse: h.iter().map(|v| v / peak).collect(),
        }
    }

    /// The strips of the scene sent so far, whole or in part.
    pub fn strips(&self) -> usize {
        self.strip
    }

    fn more(&mut self) {
        let frame = loop {
            if let Some(f) = self.framer.frame() {
                break f;
            }
            for p in msumr::strip_packets(self.strip, &[64, 65, 66], &mut self.count, self.quality) {
                self.framer.push(&p);
            }
            self.strip += 1;
        };
        let s = std::f32::consts::FRAC_1_SQRT_2;
        let level = |b: u32| if b == 1 { s } else { -s };
        for o in frame {
            for i in (0..8).rev() {
                self.level ^= o >> i & 1;
                self.reg = (self.reg << 1 | self.level as u32) & 0x7F;
                let [a, b] = POLYS.map(|p| (self.reg & p).count_ones() & 1);
                self.symbols.push_back(Complex32::new(level(a), level(b)));
            }
        }
    }

    /// The pulse `x` symbols from its peak.
    fn at(&self, x: f64) -> f32 {
        let k = (x + SPAN as f64) * PHASES as f64;
        let i = k.floor();
        let f = (k - i) as f32;
        let i = i as usize;
        match (self.pulse.get(i), self.pulse.get(i + 1)) {
            (Some(&a), Some(&b)) => a + (b - a) * f,
            _ => 0.0,
        }
    }

    /// The next `n` samples, as cs8 would carry them.
    pub fn next(&mut self, n: usize) -> Vec<Complex32> {
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            let t = self.sample as f64 / self.fs;
            let u = t * SYMBOL_RATE * (1.0 + self.drift_ppm * 1e-6);
            while self.first + (self.symbols.len() as u64) < u as u64 + SPAN as u64 + 2 {
                self.more();
            }
            // the in-phase part on the symbols' instants, the quadrature half a symbol later
            let (mut re, mut im) = (0f32, 0f32);
            let lo = (u - SPAN as f64 - 1.0).max(0.0) as u64;
            for k in lo..=u as u64 + SPAN as u64 + 1 {
                let s = self.symbols[(k - self.first) as usize];
                re += s.re * self.at(u - k as f64);
                im += s.im * self.at(u - 0.5 - k as f64);
            }
            let phase = (std::f64::consts::TAU * (self.offset_hz + 0.5 * self.doppler_hz_s * t) * t) % std::f64::consts::TAU;
            let v = Complex32::new(re, im) * Complex32::from_polar(0.3, phase as f32);
            out.push(v + Complex32::new(self.noise * self.rng.next(), self.noise * self.rng.next()));
            self.sample += 1;
        }
        // what no later sample reaches
        let used = ((self.sample as f64 / self.fs * SYMBOL_RATE * (1.0 + self.drift_ppm * 1e-6)) as u64).saturating_sub(SPAN as u64 + 2);
        while self.first < used {
            self.symbols.pop_front();
            self.first += 1;
        }
        out
    }
}

/// A pass: frames of a made-up spacecraft with its scanner's channels 64-66 and the telemetry (70).
pub(crate) fn synth(pass: &psk::Pass, seed: u64) -> Vec<Complex32> {
    let symbols = (pass.seconds * SYMBOL_RATE) as usize + 64;
    let frames = symbols * 2 / 2 / CADU_BITS + 2;
    let data = cadus(57, 5, &[64, 65, 66, 70], frames, seed);
    let mut e = 0u8;
    let nrzm: Vec<u8> = data.iter().flat_map(|&o| (0..8).rev().map(move |i| o >> i & 1)).map(|d| {
        e ^= d;
        e
    }).collect();
    let coded = conv_encode(&nrzm, POLYS);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let level = |b: u8| if b == 1 { s } else { -s };
    let symbols: Vec<Complex32> = coded.chunks_exact(2).take(symbols).map(|c| Complex32::new(level(c[0]), level(c[1]))).collect();
    psk::place(&symbols, SYMBOL_RATE, 0.5, true, pass, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrambling_sequence() {
        assert_eq!(scrambler(8), [0xFF, 0x48, 0x0E, 0xC0, 0x9A, 0x0D, 0x70, 0xBC]);
    }

    #[test]
    fn a_pass_with_noise_doppler_and_drift() {
        // the power of the shaped symbols at 0.3, in a channel of 108 kHz
        let noise = |fs: f64| crate::voice::noise_for(9.0, 0.09 / 8.0, 108e3, fs);
        for (fs, channel, shift, doppler, drift, seed) in [(2_280_000.0, 400e3, 2300.0, 30.0, 40.0, 1), (4_560_000.0, -650e3, -3100.0, -30.0, -40.0, 2)] {
            let pass = psk::Pass { seconds: 0.6, fs, offset_hz: channel + shift, doppler_hz_s: doppler, drift_ppm: drift, noise: noise(fs), start_s: 0.02 };
            let x = synth(&pass, seed);
            // where the sweep saw it: a bin 30 kHz from the middle
            let r = report(&x, fs, channel + 30e3).expect("frames");
            // 0.58 s of 72,000 symbols: five frames of 8192 code bits pairs, the first and last cut
            assert!(r.frames >= 3, "{fs} {r:?}");
            assert_eq!((r.spacecraft, r.channels.as_slice(), r.apids.as_slice()), (Some(57), [5].as_slice(), [64, 65, 66, 70].as_slice()), "{fs} {r:?}");
            // 9 dB in 108 kHz, which is more than the 72,000 symbols take
            let c = r.constellation.expect("constellation");
            assert_eq!((c.modulation, c.ideal.len()), ("oqpsk", 8));
            assert!((8.0..15.0).contains(&c.mer_db), "{fs} {}", c.mer_db);
        }
    }

    #[test]
    fn every_carrier_phase() {
        let fs = 576_000.0;
        for turn in 0..4 {
            let pass = psk::Pass { seconds: 0.45, fs, offset_hz: 0.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.01, start_s: 0.01 };
            let rot = Complex32::from_polar(1.0, turn as f32 * std::f32::consts::FRAC_PI_2);
            let x: Vec<Complex32> = synth(&pass, 3).iter().map(|v| v * rot).collect();
            assert!(report(&x, fs, 0.0).is_some_and(|r| r.frames >= 2), "{turn}");
        }
    }

    /// The packets of `n` strips, put in frames and taken out again, but for the frames in `lost`.
    fn through_frames(n: usize, lost: &[usize]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
        let mut count = 16_000;
        let sent: Vec<Vec<u8>> = (0..n).flat_map(|s| msumr::strip_packets(s, &[64, 65, 66], &mut count, 80)).collect();
        let mut f = Framer::new(57, 5);
        sent.iter().for_each(|p| f.push(p));
        let mut d = Demux::default();
        let mut got = Vec::new();
        let pn = scrambler(CODED);
        let mut k = 0;
        while let Some(cadu) = f.frame() {
            // the frame as `frames` gives it: descrambled, its code words as they were
            let block: Vec<u8> = cadu[4..].iter().zip(&pn).map(|(b, p)| b ^ p).collect();
            if !lost.contains(&k) {
                d.take(&block[..VCDU], &mut |p| got.push(p.to_vec()));
            }
            k += 1;
        }
        (sent, got)
    }

    #[test]
    fn packets_run_on_from_frame_to_frame() {
        let (sent, got) = through_frames(4, &[]);
        // in order, all but those still in the queue when the frames ran out: less than a frame's packet zone of them
        assert_eq!(got, sent[..got.len()]);
        let left: usize = sent[got.len()..].iter().map(Vec::len).sum();
        assert!(left < 2 * (VCDU - DATA_ZONE), "{left} octets of {} packets left", sent.len() - got.len());
        // a frame lost: the packets in it and those running across its edges are gone, the rest come whole
        let (sent, got) = through_frames(4, &[3]);
        assert!(got.iter().all(|p| sent.contains(p)));
        let missing = sent.iter().filter(|p| !got.contains(p)).count();
        assert!((1..=40).contains(&missing), "{missing} of {}", sent.len());
        assert!(got.len() > sent.len() - 45);
    }

    #[test]
    fn a_pass_followed_as_it_comes() {
        // 2 MS/s and 2.4 MS/s, 250 kHz from the centre and the sweep 30 kHz off, Doppler and the clock off, in pieces of
        // any size: 12 s, about 20 strips
        for (fs, channel, doppler, drift, piece) in [(2_000_000.0, 250e3, 30.0, 40.0, 370_001), (2_400_000.0, -400e3, -25.0, -35.0, 131_072)] {
            let mut tx = Transmitter::new(fs, channel + 1800.0, crate::voice::noise_for(14.0, 0.09 / 8.0, 108e3, fs), 7);
            (tx.doppler_hz_s, tx.drift_ppm) = (doppler, drift);
            let mut rx = Listener::new(fs, channel + 30e3);
            let mut left = (12.0 * fs) as usize;
            while left > 0 {
                let n = left.min(piece);
                rx.push(&tx.next(n));
                left -= n;
            }
            let s = rx.summary();
            assert_eq!((s.spacecraft, s.channels.as_slice(), s.broken), (Some(57), [1, 2, 3].as_slice(), 0), "{fs} {s:?}");
            // all but the strips still on their way, and the frames demodulated twice counted once
            let sent = tx.strips();
            assert!(s.lines >= 8 * (sent - 3) && s.lines <= 8 * sent, "{fs}: {} lines of {sent} strips", s.lines);
            assert!(s.frames as f64 <= 12.0 * 72_000.0 / 8192.0 + 1.0 && s.frames as f64 >= 0.85 * 12.0 * 72_000.0 / 8192.0, "{fs} {s:?}");
            // the picture is the scene, each channel where it belongs
            let c = rx.scanner.composite(1).unwrap();
            let (mut err, mut n, mut black) = (0f64, 0, 0);
            for y in (0..s.lines).step_by(3) {
                for x in (0..msumr::WIDTH).step_by(7) {
                    let at = (y * c.width + x) * 4;
                    if c.rgba[at..at + 3] == [0, 0, 0] {
                        black += 1;
                        continue;
                    }
                    err += (c.rgba[at] as f64 - msumr::scene(65, x, y) as f64).abs() + (c.rgba[at + 2] as f64 - msumr::scene(64, x, y) as f64).abs();
                    n += 2;
                }
            }
            assert!(err / n as f64 <= 4.0 && black * 50 < n, "{fs}: {} levels off, {black} black of {}", err / n as f64, n / 2);
        }
    }

    #[test]
    fn noise_and_orbcomm_are_no_meteor() {
        let fs = 576_000.0;
        let mut g = crate::voice::Lcg(9);
        let x: Vec<Complex32> = (0..(0.5 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&x, fs, 0.0).is_none());
        let pass = psk::Pass { seconds: 0.5, fs, offset_hz: 2000.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.01, start_s: 0.0 };
        assert!(report(&crate::orbcomm::synth(12, &pass, 1), fs, 0.0).is_none());
    }
}
