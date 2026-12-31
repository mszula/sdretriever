//! Weather satellites that stay over one place send their pictures on 1.69 GHz, all day and to everybody with a dish:
//! GOES-R's HRIT over the Americas and the Pacific, Elektro-L's LRIT and HRIT from Africa to Japan, GK-2A's LRIT over
//! East Asia and Australia. They share a way of sending, CGMS's LRIT/HRIT: CCSDS's convolutional code and frames
//! (ccsds.rs) with packets of files (xrit.rs), on two phases, shaped by a root raised cosine. What differs is how fast,
//! how rounded, and whether the frames go differentially:
//!
//!   GOES-R HRIT     927,000 symbols/s   0.3   two phases    NRZ-M
//!   Elektro-L LRIT  294,000             0.5   two phases    NRZ-L
//!   Elektro-L HRIT  1,150,000           0.5   offset QPSK   NRZ-L
//!   GK-2A LRIT      128,000             0.5   two phases    NRZ-L
//!
//! The rate is found first, for it is a line in the power of the signal whatever is sent, and the carrier is a line in its
//! square. Offset QPSK has neither: its square has two lines, a symbol rate either side of twice the carrier. Two loops
//! follow the clock and the carrier from there; they work on what the matched filter gives at the two places in a symbol
//! where it is wanted, straight from the radio's samples, which is what keeps up with the stream in a browser. The
//! satellite's name comes from the files it sends, and its number from the frames.
//!
//! From NOAA's HRIT/EMWIN downlink description, the Electro-L and GK-2A mission specifications and CCSDS 131.0; the code is
//! our own. Checked on synthetic signals only: we have no recording of any of them.

use std::collections::{BTreeMap, VecDeque};

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::ccsds::{Deframer, Demux, Framer, POLYS, channel_of, counter_of, spacecraft_of};
use crate::constellation::{self, Constellation};
use crate::fm::Mixer;
use crate::xrit::{self, Files, Picture, Product, Received, Text};

/// Where these satellites send, the world over (the space-to-Earth allocation of meteorological satellites).
pub const BAND_HZ: (f64, f64) = (1670e6, 1710e6);

/// A way of sending.
struct Mode {
    /// "goes_hrit", "elektro_lrit"…, and as people write it.
    id: &'static str,
    name: &'static str,
    rate: f64,
    alpha: f64,
    /// Offset QPSK, two bits a symbol; else two phases.
    offset_q: bool,
    /// The frames go differentially.
    marks: bool,
}

const MODES: [Mode; 4] = [
    Mode { id: "goes_hrit", name: "GOES HRIT", rate: 927e3, alpha: 0.3, offset_q: false, marks: true },
    Mode { id: "elektro_lrit", name: "Elektro-L LRIT", rate: 294e3, alpha: 0.5, offset_q: false, marks: false },
    Mode { id: "elektro_hrit", name: "Elektro-L HRIT", rate: 1150e3, alpha: 0.5, offset_q: true, marks: false },
    Mode { id: "gk2a_lrit", name: "GK-2A LRIT", rate: 128e3, alpha: 0.5, offset_q: false, marks: false },
];

/// Where the packets start in a VCDU: after its header (6 octets) and the M_PDU header (2).
const DATA_ZONE: usize = 8;
/// The virtual channel of the frames that fill the time.
const FILL: u8 = 63;

/// Samples a look for the mode and the carrier takes: 60 to 130 ms.
const LOOK: usize = 1 << 18;
/// Seconds between looks that found nothing.
const REST_S: f64 = 1.0;
/// Seconds without a frame after which the signal is looked for again.
const SILENT_S: f64 = 3.0;
/// How far from where the sweep saw it the carrier may be, in symbol rates: its strongest bin is anywhere in it.
const REACH: f64 = 0.42;
/// What a line has to stand over the bins around it, as a ratio of powers.
const STANDS: f32 = 20.0;

/// The mode of the signal near zero in `x`, and its carrier.
fn find(x: &[Complex32], fs: f64) -> Option<(usize, f64)> {
    let n = x.len();
    let mut plan = FftPlanner::<f32>::new();
    let (there, back) = (plan.plan_fft_forward(n), plan.plan_fft_inverse(n));
    let bin = |hz: f64| (hz / fs * n as f64).round() as i64;
    let at = |k: i64| k.rem_euclid(n as i64) as usize;
    let mut spec = x.to_vec();
    there.process(&mut spec);
    let mut best: Option<(f32, usize, f64)> = None;
    for (i, m) in MODES.iter().enumerate().filter(|(_, m)| m.rate * 1.2 < fs) {
        // the signal alone, wherever it lies
        let half = bin(m.rate * (0.5 + m.alpha / 2.0 + REACH)).min(n as i64 / 2 - 1);
        let mut y = vec![Complex32::default(); n];
        for k in -half..=half {
            y[at(k)] = spec[at(k)];
        }
        back.process(&mut y);
        let mut square: Vec<Complex32> = y.iter().map(|v| v * v).collect();
        there.process(&mut square);
        let reach = 2 * bin(m.rate * REACH).min(n as i64 / 4 - 2);
        // around a line, the mean power of the bins but the nearest
        let around = |p: &[Complex32], k: i64| (-300..=300i64).filter(|d| d.abs() > 4).map(|d| p[at(k + d)].norm_sqr()).sum::<f32>() / 592.0;
        let (stands, twice) = if m.offset_q {
            let r = bin(m.rate);
            // both lines at once, with a bin of leeway for the clocks
            let pair = |k: i64| {
                let near = |k: i64| (-1..=1).map(|d| square[at(k + d)].norm_sqr()).fold(0.0, f32::max);
                near(k - r).min(near(k + r))
            };
            let k = (-reach..=reach).max_by(|&a, &b| pair(a).total_cmp(&pair(b)))?;
            (pair(k) / around(&square, k - r).max(around(&square, k + r)).max(1e-30), k)
        } else {
            let mut power: Vec<Complex32> = y.iter().map(|v| Complex32::new(v.norm_sqr(), 0.0)).collect();
            there.process(&mut power);
            // 100 ppm of the rate either way
            let (r, off) = (bin(m.rate), bin(m.rate * 1e-4) + 1);
            let clock = (r - off..=r + off).map(|k| power[at(k)].norm_sqr()).fold(0.0, f32::max) / around(&power, r).max(1e-30);
            let k = (-reach..=reach).max_by(|&a, &b| square[at(a)].norm_sqr().total_cmp(&square[at(b)].norm_sqr()))?;
            (clock.min(square[at(k)].norm_sqr() / around(&square, k).max(1e-30)), k)
        };
        if stands > STANDS && best.is_none_or(|b| stands > b.0) {
            best = Some((stands, i, twice as f64 / 2.0 * fs / n as f64));
        }
    }
    best.map(|(_, i, hz)| (i, hz))
}

/// Symbols the pulse reaches each way, and the places between two samples it is worked out for.
const SPAN: usize = 6;
const PHASES: usize = 64;

/// A root raised cosine as it lies on samples `per` a symbol apart, for each of `PHASES` places of its peak between two of
/// them.
struct Pulse {
    /// A row for each place.
    rows: Vec<f32>,
    taps: usize,
}

impl Pulse {
    fn new(alpha: f64, per: f64) -> Self {
        let fine = 64;
        let h = crate::tetra::rrc(alpha, fine, SPAN);
        let at = |x: f64| {
            let k = (x + SPAN as f64) * fine as f64;
            let (i, f) = (k.floor(), (k - k.floor()) as f32);
            if i < 0.0 { 0.0 } else { h.get(i as usize).zip(h.get(i as usize + 1)).map_or(0.0, |(a, b)| a + (b - a) * f) }
        };
        // a multiple of four, for `through`
        let half = ((SPAN as f64 * per / 2.0).ceil() as usize * 2).max(2);
        let taps = 2 * half;
        let mut rows: Vec<f32> = (0..PHASES * taps).map(|i| at(((i % taps) as f64 - half as f64 + 1.0 - (i / taps) as f64 / PHASES as f64) / per)).collect();
        // of one energy, whatever the rate
        let gain = (PHASES as f32 / rows.iter().map(|v| v * v).sum::<f32>()).sqrt();
        rows.iter_mut().for_each(|v| *v *= gain);
        Self { rows, taps }
    }

    /// The row for a place in samples, and the first sample it lies on.
    #[inline]
    fn row(&self, place: f64) -> (&[f32], usize) {
        let k = (place * PHASES as f64).round() as usize;
        let p = k % PHASES;
        (&self.rows[p * self.taps..(p + 1) * self.taps], k / PHASES + 1 - self.taps / 2)
    }

    /// `x` through the filter, with its peak at `place`.
    #[inline]
    fn through(&self, x: &[Complex32], place: f64) -> Complex32 {
        let (row, from) = self.row(place);
        let (mut re, mut im) = ([0f32; 4], [0f32; 4]);
        for (x, h) in x[from..from + self.taps].chunks_exact(4).zip(row.chunks_exact(4)) {
            for i in 0..4 {
                re[i] += x[i].re * h[i];
                im[i] += x[i].im * h[i];
            }
        }
        Complex32::new(re.iter().sum(), im.iter().sum())
    }
}

/// How fast the loops follow, for a symbol: the clock's and the carrier's, in proportion to the error and to its sum.
const CLOCK: (f64, f64) = (0.012, 2e-5);
const CARRIER: (f32, f32) = (0.02, 1e-4);
/// Symbols the constellation is measured on.
const POINTS: usize = 6000;

/// Samples into soft bits.
struct Demodulator {
    mode: usize,
    mixer: Mixer,
    pulse: Pulse,
    /// Samples not used up yet, the place of the next symbol in them, and samples in a symbol as the clock has it.
    buf: Vec<Complex32>,
    at: f64,
    nominal: f64,
    per: f64,
    phase: f32,
    turn: f32,
    /// The usual size of a bit.
    level: f32,
    /// The symbol before, at its instant and half a symbol later.
    before: [Complex32; 2],
    points: Vec<Complex32>,
}

impl Demodulator {
    fn new(mode: usize, hz: f64, fs: f64) -> Self {
        let per = fs / MODES[mode].rate;
        let pulse = Pulse::new(MODES[mode].alpha, per);
        Self {
            mode,
            mixer: Mixer::new(hz, fs),
            at: pulse.taps as f64,
            pulse,
            buf: Vec::new(),
            nominal: per,
            per,
            phase: 0.0,
            turn: 0.0,
            level: 0.0,
            before: Default::default(),
            points: Vec::new(),
        }
    }

    /// Soft bits (positive for 1, about 1 in size) of the symbols that these samples complete.
    fn push(&mut self, x: &[Complex32], soft: &mut Vec<f32>) {
        let from = self.buf.len();
        self.buf.extend_from_slice(x);
        self.mixer.process(&mut self.buf[from..]);
        let end = self.buf.len() as f64 - self.pulse.taps as f64 / 2.0 - 2.0 * self.per - 2.0;
        let offset_q = MODES[self.mode].offset_q;
        if self.level == 0.0 {
            // near enough for the loops to start with: the filter gathers what a symbol has over its samples
            self.level = (x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len().max(1) as f32 * self.per as f32).sqrt().max(1e-9);
        }
        while self.at < end {
            let turned = Complex32::from_polar(1.0, -self.phase);
            let on = self.pulse.through(&self.buf, self.at) * turned;
            let half = self.pulse.through(&self.buf, self.at + self.per / 2.0) * turned * Complex32::from_polar(1.0, -self.turn / 2.0);
            let [last, middle] = self.before;
            let size = self.level * self.level;
            // the clock's error: how far from zero the signal is halfway between two different symbols; the carrier's: what
            // a symbol has where it should have nothing
            let (clock, carrier) = if offset_q {
                soft.extend([on.re / self.level, half.im / self.level]);
                self.points.push(Complex32::new(on.re, half.im));
                self.level += 1e-3 * ((on.re.abs() + half.im.abs()) / 2.0 - self.level);
                // the quadrature's symbol before is half a symbol after the in-phase one before
                let clock = (on.re - last.re) * middle.re + (half.im - middle.im) * on.im;
                (clock / 2.0, (on.re.signum() * on.im - half.im.signum() * half.re) / 2.0)
            } else {
                soft.push(on.re / self.level);
                self.points.push(on);
                self.level += 1e-3 * (on.re.abs() - self.level);
                ((on.re - last.re) * middle.re, on.re.signum() * on.im)
            };
            let clock = (clock / size.max(1e-20)).clamp(-1.0, 1.0) as f64;
            self.per = (self.per - CLOCK.1 * clock * self.nominal).clamp(self.nominal * 0.9995, self.nominal * 1.0005);
            self.at += self.per - CLOCK.0 * clock * self.nominal;
            let carrier = (carrier / self.level.max(1e-9)).clamp(-1.0, 1.0);
            self.turn += CARRIER.1 * carrier;
            self.phase = (self.phase + self.turn + CARRIER.0 * carrier) % std::f32::consts::TAU;
            self.before = [on, half];
        }
        let used = (self.at as usize).saturating_sub(self.pulse.taps);
        self.buf.drain(..used);
        self.at -= used as f64;
        let more = self.points.len().saturating_sub(POINTS);
        self.points.drain(..more);
    }

    fn constellation(&self) -> Option<Constellation> {
        if MODES[self.mode].offset_q {
            constellation::measure("oqpsk", 2, &self.points, &constellation::phases(4, std::f32::consts::FRAC_PI_4))
        } else {
            constellation::measure("bpsk", 1, &self.points, &constellation::phases(2, 0.0))
        }
    }
}

/// What one capture gave.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// How it is sent: "goes_hrit", "elektro_lrit", "elektro_hrit", "gk2a_lrit", and that in words.
    pub mode: &'static str,
    pub name: &'static str,
    /// Named by the files that began in the capture; one may not.
    pub satellite: Option<String>,
    /// Its number in the frames.
    pub spacecraft: Option<u8>,
    /// Frames whose code held, those of them that only filled the time, and the octets put right.
    pub frames: u32,
    pub fill: u32,
    pub corrected: u32,
    pub products: Vec<Product>,
    /// The carrier, from the capture's centre.
    pub offset_hz: f64,
    pub seconds: f64,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// What a stream gave so far.
#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub mode: Option<&'static str>,
    pub satellite: Option<String>,
    pub spacecraft: Option<u8>,
    pub frames: u32,
    pub fill: u32,
    pub corrected: u32,
    /// Packets of files whose CRC held, and those whose did not.
    pub packets: u32,
    pub broken: u32,
    /// Whether frames come now.
    pub live: bool,
    pub mer_db: Option<f32>,
    pub products: Vec<Received>,
    pub pictures: Vec<Picture>,
    pub texts: Vec<Text>,
    pub seconds: f64,
}

/// A satellite followed as it comes, `offset_hz` or not far from the centre of a stream at `fs`.
pub struct Listener {
    fs: f64,
    offset_hz: f64,
    mixer: Mixer,
    /// The radio's own spike in its middle, taken off before anything else.
    dc: Complex32,
    /// Samples until there are enough for a look, and those to pass over before.
    look: Vec<Complex32>,
    skip: usize,
    demodulator: Option<Demodulator>,
    deframer: Deframer,
    demux: BTreeMap<u8, Demux>,
    pub files: Files,
    /// The mode that gave frames, and the carrier.
    mode: Option<usize>,
    carrier_hz: f64,
    spacecraft: BTreeMap<u8, u32>,
    frames: u32,
    fill: u32,
    corrected: u32,
    samples: u64,
    heard: u64,
    soft: Vec<f32>,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        Self {
            fs,
            offset_hz,
            mixer: Mixer::new(offset_hz, fs),
            dc: Complex32::default(),
            look: Vec::new(),
            skip: 0,
            demodulator: None,
            deframer: Deframer::new(true),
            demux: BTreeMap::new(),
            files: Files::default(),
            mode: None,
            carrier_hz: 0.0,
            spacecraft: BTreeMap::new(),
            frames: 0,
            fill: 0,
            corrected: 0,
            samples: 0,
            heard: 0,
            soft: Vec::new(),
        }
    }

    /// Takes samples; returns the frames in them.
    pub fn push(&mut self, iq: &[Complex32]) -> u32 {
        let before = self.frames;
        for part in iq.chunks(8192) {
            let mut x = part.to_vec();
            // nothing of these signals stays at one place for long, so what does is the radio's
            let mean = x.iter().sum::<Complex32>() / x.len() as f32;
            self.dc += (mean - self.dc) * if self.samples == 0 { 1.0 } else { 0.05 };
            x.iter_mut().for_each(|v| *v -= self.dc);
            self.mixer.process(&mut x);
            self.samples += x.len() as u64;
            self.take(x);
        }
        self.frames - before
    }

    fn take(&mut self, x: Vec<Complex32>) {
        if self.demodulator.is_none() {
            if self.skip > 0 {
                self.skip = self.skip.saturating_sub(x.len());
                return;
            }
            self.look.extend(x);
            if self.look.len() < LOOK {
                return;
            }
            let look = std::mem::take(&mut self.look);
            let Some((mode, hz)) = find(&look[..LOOK], self.fs) else {
                self.skip = (REST_S * self.fs) as usize;
                return;
            };
            self.demodulator = Some(Demodulator::new(mode, hz, self.fs));
            self.deframer = Deframer::new(true);
            (self.carrier_hz, self.heard) = (self.offset_hz + hz, self.samples);
            return self.demodulate(&look);
        }
        self.demodulate(&x);
        if (self.samples - self.heard) as f64 > SILENT_S * self.fs {
            self.demodulator = None;
        }
    }

    fn demodulate(&mut self, x: &[Complex32]) {
        let Some(d) = &mut self.demodulator else { return };
        self.soft.clear();
        d.push(x, &mut self.soft);
        let mut found = Vec::new();
        self.deframer.push(&self.soft, &mut found);
        let now = self.samples as f64 / self.fs;
        for (v, fixed) in found {
            (self.heard, self.mode) = (self.samples, Some(d.mode));
            self.frames += 1;
            self.corrected += fixed as u32;
            *self.spacecraft.entry(spacecraft_of(&v)).or_default() += 1;
            let channel = channel_of(&v);
            if channel == FILL {
                self.fill += 1;
                continue;
            }
            let demux = self.demux.entry(channel).or_insert_with(|| Demux::new(DATA_ZONE));
            if demux.newer(counter_of(&v)) {
                demux.take(&v, &mut |p| self.files.packet(channel, p, now));
            }
        }
        self.files.tidy(now);
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }

    /// Frames came within the last second.
    fn live(&self) -> bool {
        self.frames > 0 && self.demodulator.is_some() && ((self.samples - self.heard) as f64) < self.fs
    }

    pub fn constellation(&self) -> Option<Constellation> {
        self.demodulator.as_ref().filter(|_| self.frames > 0)?.constellation()
    }

    fn spacecraft(&self) -> Option<u8> {
        self.spacecraft.iter().max_by_key(|&(_, n)| n).map(|(&s, _)| s)
    }

    pub fn summary(&self) -> Summary {
        Summary {
            mode: self.mode.map(|m| MODES[m].id),
            satellite: self.files.satellite(),
            spacecraft: self.spacecraft(),
            frames: self.frames,
            fill: self.fill,
            corrected: self.corrected,
            packets: self.files.packets,
            broken: self.files.broken,
            live: self.live(),
            mer_db: self.constellation().filter(|_| self.live()).map(|c| c.mer_db),
            products: self.files.products.clone(),
            pictures: self.files.pictures.iter().map(Picture::about).collect(),
            texts: self.files.texts.clone(),
            seconds: self.seconds(),
        }
    }
}

/// One capture. None without a frame whose code held.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let mut l = Listener::new(fs, offset_hz);
    l.push(iq);
    let m = &MODES[l.mode?];
    Some(Report {
        mode: m.id,
        name: m.name,
        satellite: l.files.satellite(),
        spacecraft: l.spacecraft(),
        frames: l.frames,
        fill: l.fill,
        corrected: l.corrected,
        products: l.files.products.iter().map(|r| r.product.clone()).collect(),
        offset_hz: l.carrier_hz,
        seconds: l.seconds(),
        constellation: l.constellation(),
    })
}

// ---------- synthesis (tests and the demo) ----------

/// Which made-up satellite sends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sender {
    Goes,
    ElektroLrit,
    ElektroHrit,
    Gk2a,
}

/// A made-up satellite that keeps sending, a stretch at a time, for the demo and the tests: pictures of an Earth that is in
/// no real place, and texts, in files and frames, coded and on air without a break between stretches.
pub struct Transmitter {
    sender: Sender,
    fs: f64,
    offset_hz: f64,
    noise: f32,
    pub drift_ppm: f64,
    /// How fast the carrier moves, Hz a second.
    pub creep_hz_s: f64,
    /// The channels' frames: of pictures, of texts, and the fill.
    pictures: Framer,
    texts: Framer,
    idle: Framer,
    counts: [u16; 2],
    /// Files sent, and pixels a side of a picture of the whole disk and of a sector.
    turn: usize,
    pub disk: usize,
    pub sector: usize,
    sent: u64,
    reg: u32,
    level: u8,
    symbols: VecDeque<Complex32>,
    /// The number of the first of `symbols`.
    first: u64,
    sample: u64,
    rng: crate::voice::Lcg,
    pulse: Pulse,
}

/// Symbols the transmitter's pulse is worked out over: `Pulse` counted in symbols instead of samples.
const TX_TAPS: usize = 2 * SPAN;

impl Transmitter {
    /// `noise`: the spread of the noise in each part, the signal's level being 0.3.
    pub fn new(sender: Sender, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Self {
        // made-up numbers of spacecraft
        let craft = match sender {
            Sender::Goes => 201,
            Sender::Gk2a => 203,
            _ => 202,
        };
        let framer = |channel| Framer::new(craft, channel, DATA_ZONE, true);
        let mode = &MODES[Self::mode(sender)];
        let mut pulse = Pulse::new(mode.alpha, 1.0);
        // as strong whatever the rate: its peak 1
        let peak = pulse.rows.iter().copied().fold(0.0, f32::max);
        pulse.rows.iter_mut().for_each(|v| *v /= peak);
        assert_eq!(pulse.taps, TX_TAPS);
        Self {
            sender,
            fs,
            offset_hz,
            noise,
            drift_ppm: 0.0,
            creep_hz_s: 0.0,
            pictures: framer(if sender == Sender::ElektroHrit { 1 } else { 0 }),
            texts: framer(20),
            idle: framer(FILL),
            counts: [0; 2],
            turn: 0,
            disk: 2712,
            sector: 1000,
            sent: 0,
            reg: 0,
            level: 0,
            symbols: VecDeque::new(),
            first: 0,
            sample: 0,
            rng: crate::voice::Lcg(seed),
            pulse,
        }
    }

    fn mode(sender: Sender) -> usize {
        match sender {
            Sender::Goes => 0,
            Sender::ElektroLrit => 1,
            Sender::ElektroHrit => 2,
            Sender::Gk2a => 3,
        }
    }

    /// The next file into its channel's frames.
    fn file(&mut self) {
        let (k, [count, texts]) = (self.turn, &mut self.counts);
        self.turn += 1;
        let packets = match self.sender {
            // a disk in the ground's own light, a segment at a time, and between them a sector in the sun's
            Sender::Goes => {
                let number = (k / 9) as u16;
                self.texts.push(&xrit::emwin_text(k as u16, "A MADE-UP FORECAST FOR NOWHERE\r\nWIND NORTH 10 KT, SEAS 2 M.", texts).concat());
                if k % 9 == 4 {
                    xrit::goes_picture(xrit::Shot { channel: 2, number, size: self.sector, segment: 0, of: 1, sector: Some(1) }, count)
                } else {
                    let segment = if k % 9 > 4 { k % 9 - 1 } else { k % 9 };
                    xrit::goes_picture(xrit::Shot { channel: 13, number, size: self.disk, segment, of: 8, sector: None }, count)
                }
            }
            Sender::Gk2a => xrit::locked_picture(count),
            _ => xrit::elektro_picture(self.disk / 6 * 6, k % 6, 6, count),
        };
        packets.iter().for_each(|p| self.pictures.push(p));
    }

    fn more(&mut self) {
        self.sent += 1;
        // a frame of text now and then, and one to fill the time
        let frame = if self.sent % 40 == 5 { Some(self.idle.idle()) } else if self.sent % 7 == 3 { self.texts.frame() } else { None };
        let frame = frame.unwrap_or_else(|| loop {
            if let Some(f) = self.pictures.frame() {
                break f;
            }
            self.file();
        });
        let mode = &MODES[Self::mode(self.sender)];
        let level = |b: u32| if b == 1 { 1.0 } else { -1.0 };
        for o in frame {
            for i in (0..8).rev() {
                let bit = o >> i & 1;
                self.level = if mode.marks { self.level ^ bit } else { bit };
                self.reg = (self.reg << 1 | self.level as u32) & 0x7F;
                let [a, b] = POLYS.map(|p| level((self.reg & p).count_ones() & 1));
                if mode.offset_q {
                    self.symbols.push_back(Complex32::new(a, b) * std::f32::consts::FRAC_1_SQRT_2);
                } else {
                    self.symbols.extend([Complex32::new(a, 0.0), Complex32::new(b, 0.0)]);
                }
            }
        }
    }

    /// The next `n` samples.
    pub fn next(&mut self, n: usize) -> Vec<Complex32> {
        let mode = &MODES[Self::mode(self.sender)];
        let per_sample = mode.rate * (1.0 + self.drift_ppm * 1e-6) / self.fs;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            // in symbols, with room for the pulse before the first
            let u = self.sample as f64 * per_sample + TX_TAPS as f64;
            while self.first + (self.symbols.len() as u64) < u as u64 + TX_TAPS as u64 {
                self.more();
            }
            let at = |place: f64| {
                let (row, from) = self.pulse.row(place);
                let from = from - self.first as usize;
                row.iter().enumerate().fold(Complex32::default(), |s, (k, &h)| s + self.symbols[from + k] * h)
            };
            let mut v = at(u);
            if mode.offset_q {
                v.im = at(u - 0.5).im;
            }
            let t = self.sample as f64 / self.fs;
            let phase = (std::f64::consts::TAU * (self.offset_hz + 0.5 * self.creep_hz_s * t) * t) % std::f64::consts::TAU;
            out.push(v * Complex32::from_polar(0.3, phase as f32) + Complex32::new(self.noise * self.rng.next(), self.noise * self.rng.next()));
            self.sample += 1;
        }
        let used = ((self.sample as f64 * per_sample) as u64).saturating_sub(self.first);
        self.symbols.drain(..used as usize);
        self.first += used;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::noise_for;

    /// The noise that leaves the transmitter's symbols `db` over it.
    fn noise(sender: Sender, db: f64, fs: f64) -> f32 {
        let m = &MODES[Transmitter::mode(sender)];
        // the energy of a pulse whose peak is 1
        let peak = 1.0 - m.alpha + 4.0 * m.alpha / std::f64::consts::PI;
        noise_for(db, 0.09 / peak.powi(2), m.rate, fs)
    }

    #[test]
    fn every_satellite_at_every_rate() {
        // the code needs about 0 dB for two phases, 3 dB for four
        for (sender, fs, offset, drift, db, seconds) in [
            (Sender::Goes, 2_000_000.0, 41_300.0, 40.0, 3.0, 1.2),
            (Sender::Goes, 2_400_000.0, -230_000.0, -60.0, 2.0, 1.2),
            (Sender::Goes, 4_560_000.0, 312_345.0, 25.0, 3.0, 1.0),
            (Sender::ElektroLrit, 2_000_000.0, -71_000.0, 60.0, 3.0, 1.5),
            (Sender::ElektroLrit, 4_560_000.0, 100_000.0, -40.0, 2.0, 1.5),
            (Sender::ElektroHrit, 4_560_000.0, -200_000.0, 30.0, 6.0, 1.0),
            (Sender::ElektroHrit, 2_400_000.0, 31_000.0, -30.0, 7.0, 1.0),
            (Sender::Gk2a, 2_000_000.0, 33_000.0, -50.0, 3.0, 1.5),
        ] {
            let m = &MODES[Transmitter::mode(sender)];
            let mut tx = Transmitter::new(sender, fs, 250e3 + offset, noise(sender, db, fs), 3);
            (tx.drift_ppm, tx.creep_hz_s, tx.disk) = (drift, 300.0, 1000);
            let r = report(&tx.next((seconds * fs) as usize), fs, 250e3).unwrap_or_else(|| panic!("{sender:?} at {fs}: nothing"));
            assert_eq!(r.mode, m.id, "{sender:?} at {fs}");
            // a frame is 8192 bits, each two code bits
            let sent = seconds * m.rate * if m.offset_q { 1.0 } else { 0.5 } / 8192.0;
            assert!(r.frames as f64 > 0.8 * sent - 2.0 && r.frames as f64 <= sent + 1.0, "{sender:?} at {fs}: {} frames of {sent}", r.frames);
            assert!((r.offset_hz - 250e3 - offset).abs() < 250.0, "{sender:?} at {fs}: {}", r.offset_hz);
            assert!((201..=203).contains(&r.spacecraft.unwrap()));
            let mer = r.constellation.unwrap().mer_db as f64;
            assert!((mer - db - if m.offset_q { 0.0 } else { 3.0 }).abs() < 2.0, "{sender:?} at {fs}: {mer} dB");
        }
    }

    #[test]
    fn pictures_come_in_line_by_line() {
        let fs = 2_000_000.0;
        let mut tx = Transmitter::new(Sender::Goes, fs, 20_000.0, noise(Sender::Goes, 3.0, fs), 9);
        (tx.disk, tx.sector) = (800, 300);
        let mut rx = Listener::new(fs, 0.0);
        let mut lines = Vec::new();
        for _ in 0..24 {
            rx.push(&tx.next(500_000));
            lines.push(rx.files.pictures.first().map_or(0, |p| p.lines));
        }
        let s = rx.summary();
        assert_eq!((s.mode, s.satellite.as_deref(), s.spacecraft, s.live), (Some("goes_hrit"), Some("GOES-19"), Some(201), true));
        assert!(s.frames as f64 > 0.9 * 6.0 * 56.6 && s.fill > 3 && s.broken == 0, "{} {}", s.frames, s.fill);
        // the first segment may have begun before the signal was found
        let disk = &s.pictures[0];
        assert!(disk.lines >= 700 && !disk.open, "{disk:?}");
        assert!(s.pictures.len() >= 2 && s.pictures.iter().any(|p| p.product.region == Some("mesoscale") && p.whole), "{:?}", s.pictures);
        assert!(lines.windows(2).filter(|w| w[0] < w[1]).count() > 3, "{lines:?}");
        assert!(s.texts.last().is_some_and(|t| t.text.starts_with("A MADE-UP FORECAST")));
        assert!(s.products.iter().any(|p| p.product.code == "EMWIN" && p.files > 3));
    }

    #[test]
    fn a_signal_that_goes_and_comes_back() {
        let fs = 2_000_000.0;
        let level = noise(Sender::ElektroLrit, 4.0, fs);
        let mut rx = Listener::new(fs, 0.0);
        let mut g = crate::voice::Lcg(5);
        let mut quiet = |n: usize| (0..n).map(|_| Complex32::new(level * g.next(), level * g.next())).collect::<Vec<_>>();
        rx.push(&quiet(700_000));
        assert!(rx.summary().mode.is_none());
        let mut tx = Transmitter::new(Sender::ElektroLrit, fs, -9_000.0, level, 2);
        tx.disk = 600;
        rx.push(&tx.next(5_000_000));
        let first = rx.summary();
        assert!(first.live && first.frames > 15, "{}", first.frames);
        rx.push(&quiet(8_000_000));
        assert!(!rx.summary().live);
        // back, a little lower
        tx.offset_hz = -14_000.0;
        rx.push(&tx.next(5_000_000));
        let s = rx.summary();
        assert!(s.live && s.frames > first.frames + 15 && s.satellite.as_deref() == Some("Elektro-L No. 9"), "{} after {}", s.frames, first.frames);
    }

    #[test]
    fn noise_and_other_signals_are_no_satellite() {
        let fs = 2_000_000.0;
        let mut g = crate::voice::Lcg(9);
        let hiss: Vec<Complex32> = (0..2_000_000).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&hiss, fs, 0.0).is_none());
        // the same rate and pulse, but bits that no code made
        let mut tx = Transmitter::new(Sender::Goes, fs, 0.0, 0.05, 1);
        let x: Vec<Complex32> = {
            tx.symbols = (0..940_000).map(|_| Complex32::new(if g.next() > 0.0 { 1.0 } else { -1.0 }, 0.0)).collect();
            tx.next(2_000_000)
        };
        assert!(find(&x[..LOOK], fs).is_some_and(|(m, hz)| m == 0 && hz.abs() < 20.0));
        assert!(report(&x, fs, 0.0).is_none());
        let pass = crate::psk::Pass { seconds: 0.8, fs, offset_hz: 2000.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.02, start_s: 0.0 };
        assert!(report(&crate::meteor::synth(&pass, 1), fs, 0.0).is_none());
        // a steady carrier, and the radio's own spike
        let tone: Vec<Complex32> = hiss.iter().enumerate().map(|(i, n)| n + Complex32::from_polar(0.5, i as f32 * 0.31) + Complex32::new(0.4, 0.1)).collect();
        assert!(report(&tone, fs, 0.0).is_none());
    }
}
