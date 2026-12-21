//! Radiosondes (400–406 MHz) of every kind the app knows: Vaisala RS41 (rs41.rs), Graw DFM (dfm.rs), Meteomodem M10
//! and M20 (m10.rs). The listener runs all their decoders on one channel, because nothing but the frames themselves
//! says which sonde flies there.
//!
//! The channel is FM-demodulated twice: 15 kHz wide for the RS41 and the DFM, 24 kHz for the M10 and M20, whose
//! 9600 baud at ±5 kHz would lose its edges in the narrow one. Also here: the search for Manchester-coded frames the
//! DFM and the M10 share, and the sondes' state over time.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::receiver::{Mode, Receiver, Squelch};
use crate::{dfm, m10, rs41};

/// Channel width for the M10 and M20, Hz (as rs1729's decoders filter them).
const WIDE_HZ: f64 = 21_000.0;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Frame {
    /// Who sent it, for `Sonde`: "RS41", "DFM", "M10" or "M20", and the finer model.
    #[serde(skip)]
    pub kind: &'static str,
    #[serde(skip)]
    pub model: Option<&'static str>,
    pub serial: String,
    /// The sonde's own counter (8 bits on all but the RS41).
    pub frame: u16,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_m: Option<f64>,
    /// Horizontal speed, km/h, its direction (degrees from north) and the climb rate, m/s.
    pub speed_kmh: Option<f64>,
    pub heading: Option<f64>,
    pub climb_ms: Option<f64>,
    pub satellites: Option<u8>,
    /// UTC, ms since the epoch.
    pub gps_time_ms: Option<f64>,
    /// Blocks whose CRC held, out of all. A DFM's are the nine sub-frames of one second; an M10's or M20's frame is
    /// one block under one checksum.
    pub blocks_ok: u8,
    pub blocks: u8,
    /// An RS41's long frame (extra sensors).
    pub extended: bool,
}

impl Frame {
    pub(crate) fn set_position(&mut self, lat: f64, lon: f64, alt: f64) {
        if position_ok(lat, lon, alt) {
            (self.lat, self.lon, self.alt_m) = (Some(lat), Some(lon), Some(alt));
        }
    }

    /// Velocity towards east, north and up, m/s.
    pub(crate) fn set_velocity(&mut self, east: f64, north: f64, up: f64) {
        self.speed_kmh = Some(north.hypot(east) * 3.6);
        self.heading = Some(east.atan2(north).to_degrees().rem_euclid(360.0));
        self.climb_ms = Some(up);
    }
}

/// Whether a sonde can be there: not without a fix (all zeros), off the globe or higher than any balloon.
pub(crate) fn position_ok(lat: f64, lon: f64, alt: f64) -> bool {
    lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0) && (-500.0..=50_000.0).contains(&alt)
}

/// A sonde over time: its latest frame and where it has been.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Sonde {
    /// "RS41", "DFM", "M10" or "M20".
    pub kind: &'static str,
    /// The finer model ("DFM-17"), when the frames tell it for certain.
    pub model: Option<String>,
    pub serial: String,
    pub last: Frame,
    pub frames: u32,
    pub first_s: f64,
    pub last_s: f64,
    /// (lat, lon, alt) every few frames.
    pub trail: Vec<(f64, f64, f64)>,
    /// The highest point so far (the balloon bursts there and the sonde falls).
    pub max_alt_m: f64,
    /// Where it comes down if it keeps falling as now (only while descending).
    pub landing: Option<(f64, f64)>,
}

/// Rough landing point while falling: the ground (`ground_m`) reached at the current sink rate, drifting with the
/// current horizontal velocity. Wind changes with height, so it is a few kilometres' guess.
fn landing(f: &Frame, ground_m: f64) -> Option<(f64, f64)> {
    let (lat, lon, alt, climb, v, hd) = (f.lat?, f.lon?, f.alt_m?, f.climb_ms?, f.speed_kmh? / 3.6, f.heading?);
    if climb > -2.0 || alt <= ground_m {
        return None;
    }
    let t = (alt - ground_m) / -climb;
    let d = v * t;
    let (dn, de) = (d * hd.to_radians().cos(), d * hd.to_radians().sin());
    Some((lat + dn / 111_132.0, lon + de / (111_320.0 * lat.to_radians().cos())))
}

pub struct Listener {
    rx: Receiver,
    /// The wider channel, from the receiver's samples before its own filter, and its discriminator.
    wide: ComplexDecimator,
    prev: Complex32,
    rs41: rs41::Decoder,
    dfm: dfm::Decoder,
    m10: m10::Decoder,
    fs: f64,
    samples: u64,
    pub sondes: Vec<Sonde>,
    pub frames: u32,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, 15_000.0, Squelch::Off);
        let wide = ComplexDecimator::new(lowpass(127, WIDE_HZ / 2.0, rx.if_rate), 1);
        let (rs41, dfm, m10) = (rs41::Decoder::new(rx.audio_rate), dfm::Decoder::new(rx.audio_rate), m10::Decoder::new(rx.if_rate));
        Self { rx, wide, prev: Complex32::new(1.0, 0.0), rs41, dfm, m10, fs, samples: 0, sondes: Vec::new(), frames: 0 }
    }

    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let audio = self.rx.process(iq);
        let mut channel = Vec::new();
        self.wide.process(self.rx.if_samples(), &mut channel);
        let mut fm = Vec::with_capacity(channel.len());
        for v in channel {
            fm.push((v * self.prev.conj()).arg());
            self.prev = v;
        }
        let mut got = self.rs41.push(&audio);
        got.extend(self.dfm.push(&audio));
        got.extend(self.m10.push(&fm));
        let n = got.len();
        for (t, f) in got {
            self.add(t, f);
        }
        n
    }

    fn add(&mut self, t: f64, f: Frame) {
        self.frames += 1;
        let i = match self.sondes.iter().position(|s| s.kind == f.kind && s.serial == f.serial) {
            Some(i) => i,
            None => {
                self.sondes.push(Sonde { kind: f.kind, serial: f.serial.clone(), first_s: t, ..Default::default() });
                self.sondes.len() - 1
            }
        };
        let s = &mut self.sondes[i];
        s.frames += 1;
        s.last_s = t;
        if let Some(m) = f.model {
            s.model = Some(m.to_string());
        }
        if let (Some(la), Some(lo), Some(al)) = (f.lat, f.lon, f.alt_m) {
            if s.trail.last().is_none_or(|p| (p.2 - al).abs() > 50.0 || (p.0 - la).abs() > 0.002 || (p.1 - lo).abs() > 0.002) {
                s.trail.push((la, lo, al));
                if s.trail.len() > 400 {
                    s.trail.remove(0);
                }
            }
            s.max_alt_m = s.max_alt_m.max(al);
        }
        s.landing = landing(&f, 250.0);
        s.last = f;
    }

    /// The kind of a sonde that is heard but has not said its serial number yet, so it is not in `sondes`: a DFM
    /// spells it out over half a minute.
    pub fn unnamed(&self) -> Option<&'static str> {
        self.dfm.unnamed().then_some("DFM")
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// One capture: a sonde `offset_hz` from the centre. None when no frame came through.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sonde> {
    let mut l = Listener::new(fs, offset_hz);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    l.sondes.into_iter().next()
}

/// ms since the Unix epoch of a UTC date's midnight (days from civil, proleptic Gregorian). None for a date that
/// doesn't exist or is older than these sondes.
pub(crate) fn date_ms(year: i64, month: i64, day: i64) -> Option<f64> {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(2005..2100).contains(&year) || !(1..=12).contains(&month) || !(1..=days[month as usize - 1]).contains(&day) {
        return None;
    }
    // years count from March, so that the leap day comes last
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let era_days = y * 365 + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1;
    Some((era_days - 719_468) as f64 * 86_400_000.0)
}

/// Where a header was found, in the framer's buffer.
pub(crate) struct Hit {
    at: usize,
    /// +1 when a one is the higher frequency.
    pub sign: f32,
    /// The header's first sample, s of stream.
    pub t: f64,
}

/// Finds a header of raw symbols in a discriminator's output and reads the Manchester bits after it.
pub(crate) struct Framer {
    rate: f64,
    sps: f64,
    avg: Vec<f32>,
    ai: usize,
    acc: f32,
    buf: Vec<f32>,
    /// Stream position of `buf[0]`, and where in `buf` the search goes on.
    base: u64,
    pos: usize,
    /// The header, zero mean and unit length.
    header: Vec<f32>,
    threshold: f32,
    /// Clock errors to try (ratio to the nominal symbol rate).
    clocks: Vec<f64>,
}

/// How far past the first good correlation its peak may lie, symbols: a preamble resembles the header a few symbols
/// early.
const PEAK_SYMBOLS: f64 = 8.0;

impl Framer {
    /// `header` as raw symbols ("1001…"), the least correlation with it, and the clock error to allow for: `steps`
    /// each way, `step_ppm` apart.
    pub fn new(rate: f64, baud: f64, header: &str, threshold: f32, steps: i32, step_ppm: f64) -> Self {
        let sps = rate / baud;
        let mut h: Vec<f32> = header.bytes().map(|c| if c == b'1' { 1.0 } else { -1.0 }).collect();
        let m = h.iter().sum::<f32>() / h.len() as f32;
        h.iter_mut().for_each(|v| *v -= m);
        let e = h.iter().map(|v| v * v).sum::<f32>().sqrt();
        h.iter_mut().for_each(|v| *v /= e);
        let clocks = (-steps..=steps).map(|k| 1.0 + k as f64 * step_ppm * 1e-6).collect();
        let n = (sps.round() as usize).max(1);
        Self { rate, sps, avg: vec![0.0; n], ai: 0, acc: 0.0, buf: Vec::new(), base: 0, pos: 0, header: h, threshold, clocks }
    }

    /// Takes in samples, through a one-symbol moving average (the matched filter for square symbols).
    pub fn feed(&mut self, x: &[f32]) {
        let n = self.avg.len();
        for &a in x {
            self.acc += a - self.avg[self.ai];
            self.avg[self.ai] = a;
            self.ai = (self.ai + 1) % n;
            if self.ai == 0 {
                // the running sum collects rounding errors
                self.acc = self.avg.iter().sum();
            }
            self.buf.push(self.acc / n as f32);
        }
    }

    fn correlate(&self, i: usize) -> f32 {
        let at = |k: usize| self.buf[i + (k as f64 * self.sps).round() as usize];
        let n = self.header.len();
        let m = (0..n).map(at).sum::<f32>() / n as f32;
        let (mut dot, mut e) = (0f32, 0f32);
        for (k, h) in self.header.iter().enumerate() {
            let v = at(k) - m;
            dot += v * h;
            e += v * v;
        }
        if e > 0.0 { dot / e.sqrt() } else { 0.0 }
    }

    /// Whether the buffer holds the header and `bits` after it, with room for a slow clock.
    pub fn holds(&self, h: &Hit, bits: usize) -> bool {
        h.at + self.span(bits) < self.buf.len()
    }

    fn span(&self, bits: usize) -> usize {
        ((self.header.len() + 2 * bits) as f64 * self.sps * self.clocks[0].recip()).ceil() as usize + 3
    }

    /// The next header with at least `bits` after it in the buffer.
    pub fn find(&mut self, bits: usize) -> Option<Hit> {
        let look = (PEAK_SYMBOLS * self.sps).ceil() as usize;
        let need = self.span(bits) + look;
        while self.pos + need < self.buf.len() {
            let c = self.correlate(self.pos);
            if c.abs() < self.threshold {
                self.pos += 1;
                continue;
            }
            let (mut at, mut best) = (self.pos, c);
            for j in self.pos + 1..self.pos + look {
                let c = self.correlate(j);
                if c.abs() > best.abs() {
                    (at, best) = (j, c);
                }
            }
            // if nothing comes of it, the search goes on a symbol later
            self.pos = at + self.sps.ceil() as usize;
            return Some(Hit { at, sign: best.signum(), t: (self.base + at as u64) as f64 / self.rate });
        }
        None
    }

    /// The bits after a header, soft: the second symbol less the first, so "01" is positive (after turning an
    /// inverted signal over). The clock and the phase are the ones that open the eye the most.
    pub fn bits(&self, h: &Hit, n: usize) -> Vec<f32> {
        let read = |clock: f64, phase: f64| {
            let at = move |k: usize| {
                let x = h.at as f64 + phase + k as f64 * self.sps / clock;
                let i = x.max(0.0) as usize;
                let u = (x - i as f64) as f32;
                self.buf[i] * (1.0 - u) + self.buf[i + 1] * u
            };
            let first = self.header.len();
            (0..n).map(move |k| at(first + 2 * k + 1) - at(first + 2 * k))
        };
        let (mut best, mut eye) = ((1.0, 0.0), -1f32);
        for &clock in &self.clocks {
            for phase in [-0.5, 0.0, 0.5] {
                let e: f32 = read(clock, phase).map(f32::abs).sum();
                if e > eye {
                    (best, eye) = ((clock, phase), e);
                }
            }
        }
        read(best.0, best.1).map(|v| v * h.sign).collect()
    }

    /// Goes on after a frame of `bits`.
    pub fn skip(&mut self, h: &Hit, bits: usize) {
        // a few symbols early: the clock may run fast
        self.pos = h.at + ((self.header.len() + 2 * bits) as f64 * self.sps - 4.0 * self.sps) as usize;
    }

    /// Comes back to a header when more samples are in.
    pub fn wait(&mut self, h: &Hit) {
        self.pos = h.at;
    }

    /// Drops what has been searched.
    pub fn trim(&mut self) {
        let n = self.pos.min(self.buf.len());
        self.buf.drain(..n);
        self.base += n as u64;
        self.pos -= n;
    }
}

// ---------- synthesis (tests and the demo) ----------

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }
}

/// FSK from a frequency track (±1 for ±`dev_hz`, each symbol `spb` samples), smoothed over half a symbol as GFSK is,
/// `offset_hz` from the centre of complex baseband at `fs`.
pub(crate) fn fsk(freq: &[f32], spb: f64, dev_hz: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    let w = (spb / 2.0).max(1.0) as usize;
    let mut acc = 0f32;
    let mut ph = 0f64;
    (0..freq.len())
        .map(|i| {
            acc += freq[i];
            if i >= w {
                acc -= freq[i - w];
            }
            let sm = acc / w as f32;
            // wrapped, because an f32 loses the phase of a long capture
            ph = (ph + 2.0 * std::f64::consts::PI * (offset_hz + dev_hz * sm as f64) / fs) % (2.0 * std::f64::consts::PI);
            Complex32::from_polar(0.3, ph as f32) + Complex32::new(noise * g.next(), noise * g.next())
        })
        .collect()
}

/// What a synthetic sonde has to say at one moment.
#[derive(Clone, Copy, Debug)]
pub struct Fix {
    pub counter: u8,
    /// Degrees, degrees, m.
    pub lat: f64,
    pub lon: f64,
    pub alt: f64,
    /// Towards east, north and up, m/s.
    pub v_enu: (f64, f64, f64),
    pub unix_ms: f64,
}

/// The demo's flight `t` s after launch from near (lat, lon): rising at 5 m/s, drifting east-north-east at 40 km/h.
pub(crate) fn demo_flight(lat: f64, lon: f64, t: f64) -> Fix {
    let (ve, vn) = (11.1 * 0.93, 11.1 * 0.37);
    Fix {
        counter: t as u64 as u8,
        lat: lat + vn * t / 111_132.0,
        lon: lon + ve * t / (111_320.0 * lat.to_radians().cos()),
        alt: 150.0 + 5.0 * t,
        v_enu: (ve, vn, 5.0),
        unix_ms: 1.8e12 + t * 1000.0,
    }
}
