//! Radiosondes (400–406 MHz) of every kind the app knows: Vaisala RS41 (rs41.rs), Graw DFM (dfm.rs), Meteomodem M10
//! and M20 (m10.rs), and radio amateurs' balloons with Horus Binary (horus.rs), mostly around 434 MHz, or with Wenet
//! (wenet.rs), which brings their pictures. The listener runs all their decoders on one channel, because nothing but the
//! frames themselves says which sonde flies there.
//!
//! The channel is FM-demodulated twice: 15 kHz wide for the RS41 and the DFM, 20 kHz for the M10 and M20, whose
//! 9600 baud at ±5 kHz would lose its edges in the narrow one and in its audio at 24 kS/s. Horus is slow and weak, and
//! is read from the samples themselves. Also here: the search for Manchester-coded frames the DFM and the M10 share,
//! and the sondes' state over time.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::receiver::{Mode, Receiver, Squelch};
use crate::{dfm, horus, m10, rs41, wenet};

/// Channel width for the M10 and M20, Hz. rs1729's decoders take 24 kHz; in noise 18 to 20 gives the most frames.
const WIDE_HZ: f64 = 20_000.0;
/// What an RS41 frame with extra sensors takes beyond a plain one, and a little more, s.
const TAIL_S: f64 = 0.4;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Frame {
    /// Who sent it, for `Sonde`: "RS41", "DFM", "M10", "M20", "Horus" or "Wenet", and the finer model.
    #[serde(skip)]
    pub kind: &'static str,
    #[serde(skip)]
    pub model: Option<&'static str>,
    pub serial: String,
    /// The sonde's own counter (8 bits on the DFM, M10 and M20).
    pub frame: u16,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub alt_m: Option<f64>,
    /// Horizontal speed, km/h, its direction (degrees from north) and the climb rate, m/s.
    pub speed_kmh: Option<f64>,
    pub heading: Option<f64>,
    pub climb_ms: Option<f64>,
    pub satellites: Option<u8>,
    /// The air around it: °C, and relative humidity in %. A Horus of version 1 or 2 doesn't say where it is measured.
    pub temperature_c: Option<f64>,
    pub humidity: Option<f64>,
    pub pressure_hpa: Option<f64>,
    pub battery_v: Option<f64>,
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

    /// The climb and the direction of one that doesn't send them, from where it was `seconds` before.
    fn fill_velocity(&mut self, before: &Frame, seconds: f64) {
        let (Some(lat), Some(lon), Some(alt)) = (self.lat, self.lon, self.alt_m) else { return };
        let (Some(lat0), Some(lon0), Some(alt0)) = (before.lat, before.lon, before.alt_m) else { return };
        // heights come in whole metres
        if !(1.0..=120.0).contains(&seconds) {
            return;
        }
        self.climb_ms = self.climb_ms.or(Some((alt - alt0) / seconds));
        let (north, east) = ((lat - lat0) * 111_132.0, (lon - lon0) * 111_320.0 * lat.to_radians().cos());
        if self.heading.is_none() && north.hypot(east) > 20.0 {
            self.heading = Some(east.atan2(north).to_degrees().rem_euclid(360.0));
            self.speed_kmh = self.speed_kmh.or(Some(north.hypot(east) / seconds * 3.6));
        }
    }
}

/// °C from a thermistor's resistance, Ω: 1/T as a polynomial of ln R (Steinhart and Hart).
pub(crate) fn thermistor(r: f64, p: [f64; 4]) -> Option<f64> {
    let l = r.ln();
    air_temperature(1.0 / (p[0] + l * (p[1] + l * (p[2] + l * p[3]))) - 273.15)
}

/// A temperature the air can have between the ground and a balloon's height.
pub(crate) fn air_temperature(c: f64) -> Option<f64> {
    (-100.0..=60.0).contains(&c).then_some(c)
}

/// The resistance `thermistor` reads as `c`, for the synthetic sondes.
pub(crate) fn resistance(c: f64, p: [f64; 4]) -> f64 {
    let (mut low, mut high) = (10f64, 1e8f64);
    for _ in 0..200 {
        let r = (low * high).sqrt();
        // the colder, the more ohms
        if thermistor(r, p).unwrap_or(if r < 1e4 { 100.0 } else { -200.0 }) > c { low = r } else { high = r }
    }
    low
}

/// Whether a sonde can be there: not without a fix (all zeros), off the globe or higher than any balloon.
pub(crate) fn position_ok(lat: f64, lon: f64, alt: f64) -> bool {
    lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0) && (-500.0..=50_000.0).contains(&alt)
}

/// A sonde over time: its latest frame and where it has been.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Sonde {
    /// "RS41", "DFM", "M10", "M20", "Horus" or "Wenet".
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
    /// What the crew has written, the latest last (Wenet).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<String>,
    /// The GFSK of its first frames (RS41), for the card.
    #[serde(skip)]
    pub eye: Option<crate::constellation::Eye>,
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
    horus: horus::Decoder,
    pub wenet: wenet::Decoder,
    fs: f64,
    samples: u64,
    pub sondes: Vec<Sonde>,
    pub frames: u32,
}

impl Listener {
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, 15_000.0, Squelch::Off);
        let wide = ComplexDecimator::new(lowpass(127, WIDE_HZ / 2.0, rx.if_rate), 1);
        Self {
            rs41: rs41::Decoder::new(rx.audio_rate),
            dfm: dfm::Decoder::new(rx.audio_rate),
            m10: m10::Decoder::new(rx.if_rate),
            horus: horus::Decoder::new(rx.if_rate),
            wenet: wenet::Decoder::new(fs, offset_hz),
            rx,
            wide,
            prev: Complex32::new(1.0, 0.0),
            fs,
            samples: 0,
            sondes: Vec::new(),
            frames: 0,
        }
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
        got.extend(self.horus.push(self.rx.if_samples()));
        // far wider than a sonde's channel, so from the stream itself
        got.extend(self.wenet.push(iq));
        let n = got.len();
        for (t, f) in got {
            self.add(t, f);
        }
        if let Some(s) = self.sondes.iter_mut().rfind(|s| s.kind == "Wenet") {
            s.texts.clone_from(&self.wenet.texts);
        }
        n
    }

    fn add(&mut self, t: f64, mut f: Frame) {
        self.frames += 1;
        let i = match self.sondes.iter().position(|s| s.kind == f.kind && s.serial == f.serial) {
            Some(i) => i,
            None => {
                self.sondes.push(Sonde { kind: f.kind, serial: f.serial.clone(), first_s: t, ..Default::default() });
                self.sondes.len() - 1
            }
        };
        let s = &mut self.sondes[i];
        if s.frames > 0 {
            f.fill_velocity(&s.last, t - s.last_s);
        }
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
        if s.kind == "RS41" && s.frames <= 8 {
            s.eye = self.rs41.eye(self.rx.nfm_hz());
        }
        s.last = f;
    }

    /// The kind of a sonde that is heard but has not said its serial number yet, so it is not in `sondes`: a DFM
    /// spells it out over half a minute, but shows itself within a second. A Horus shows itself at the beginning of a
    /// packet, which then takes seconds, and a Wenet says who it is in its pictures only.
    pub fn unnamed(&self) -> Option<&'static str> {
        let who = [(self.dfm.unnamed(), "DFM"), (self.horus.unnamed(), "Horus"), (self.wenet.unnamed(), "Wenet")];
        who.iter().find(|w| w.0).map(|w| w.1)
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

/// Everything heard `offset_hz` from the centre of one capture. The RS41's decoder waits for as much as its longest
/// frame takes, so some silence after the end lets through a short one that came whole.
pub fn heard(iq: &[Complex32], fs: f64, offset_hz: f64) -> Listener {
    let mut l = Listener::new(fs, offset_hz);
    for chunk in iq.chunks(1 << 18) {
        l.push(chunk);
    }
    l.push(&vec![Complex32::default(); (TAIL_S * fs) as usize]);
    l
}

/// One capture: a sonde `offset_hz` from the centre. None when no frame came through.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sonde> {
    heard(iq, fs, offset_hz).sondes.into_iter().next()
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
    let w = (spb / 2.0).max(1.0) as usize;
    let mut acc = 0f32;
    let smooth: Vec<f32> = (0..freq.len())
        .map(|i| {
            acc += freq[i];
            if i >= w {
                acc -= freq[i - w];
            }
            acc / w as f32
        })
        .collect();
    fm(&smooth, dev_hz, fs, offset_hz, noise, seed)
}

/// The carrier swung by `freq` (1 for `dev_hz`), with noise.
pub(crate) fn fm(freq: &[f32], dev_hz: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut g = Lcg(seed);
    let mut ph = 0f64;
    freq.iter()
        .map(|&f| {
            // wrapped, because an f32 loses the phase of a long capture
            ph = (ph + 2.0 * std::f64::consts::PI * (offset_hz + dev_hz * f as f64) / fs) % (2.0 * std::f64::consts::PI);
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
    /// °C and %.
    pub air: (f64, f64),
}

/// The demo's flight `t` s after launch from near (lat, lon): rising at 5 m/s, drifting east-north-east at 40 km/h.
pub(crate) fn demo_flight(lat: f64, lon: f64, t: f64) -> Fix {
    let (ve, vn) = (11.1 * 0.93, 11.1 * 0.37);
    let alt = 150.0 + 5.0 * t;
    Fix {
        counter: t as u64 as u8,
        lat: lat + vn * t / 111_132.0,
        lon: lon + ve * t / (111_320.0 * lat.to_radians().cos()),
        alt,
        v_enu: (ve, vn, 5.0),
        unix_ms: 1.8e12 + t * 1000.0,
        // the standard atmosphere's, and air that dries out with height
        air: ((15.0 - 0.0065 * alt).max(-56.5), 70.0 * (-alt / 6000.0).exp()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 100_000.0;

    fn listen(x: &[Complex32], offset_hz: f64) -> Listener {
        let mut l = Listener::new(FS, offset_hz);
        for c in x.chunks(1 << 16) {
            l.push(c);
        }
        l
    }

    /// Whichever flies there, the one listener names it, and none of the other decoders finds anything in it.
    #[test]
    fn one_listener_hears_them_all_and_mistakes_none() {
        let (lat, lon, t0, off) = (50.1, 18.5, 600.3, 20_000.0);
        let m10 = m10::Sender { kind: 0x9F, len: 0x64, serial: [0x02, 0x01, 0x83, 0xD2, 0x24], baud: 9600.0, inverted: false };
        let m20 = m10::Sender { kind: 0x20, len: 0x45, serial: [0x01, 0x01, 0x81, 0, 0], ..m10 };
        let flights = [
            ("RS41", "T1234567", 6.0, 5, rs41::synth_capture(lat, lon, t0, 6.0, FS, off, 0.35, 1)),
            ("DFM", "19012345", 32.0, 28, dfm::synth_capture(lat, lon, t0, 32.0, FS, off, 0.35, 2)),
            ("M10", "803-2-11234", 6.0, 6, m10::synth(&m10, lat, lon, t0, 6.0, FS, off, 0.35, 3)),
            ("M20", "002-3-10064", 6.0, 6, m10::synth(&m20, lat, lon, t0, 6.0, FS, off, 0.35, 4)),
            ("Horus", "DEMO-1", 16.0, 2, horus::synth_capture(lat, lon, t0, 16.0, FS, off, 0.35, 5)),
        ];
        for (kind, serial, secs, least, x) in flights {
            let l = listen(&x, off);
            assert_eq!(l.sondes.iter().map(|s| (s.kind, s.serial.as_str())).collect::<Vec<_>>(), [(kind, serial)]);
            let s = &l.sondes[0];
            assert!(s.frames >= least && s.frames == l.frames && l.unnamed().is_none(), "{kind}: {} frames", s.frames);
            let late = if kind == "Horus" { 25.0 } else { 0.0 };
            assert!((s.max_alt_m - (150.0 + 5.0 * (t0 + secs))).abs() < 10.0 + late && s.landing.is_none(), "{s:?}");
            assert!((s.last.climb_ms.unwrap() - 5.0).abs() < 0.3 && (s.last.heading.unwrap() - 68.3).abs() < 1.0, "{s:?}");
            assert!((l.seconds() - secs).abs() < 0.01 && s.last_s < secs);
        }
    }

    #[test]
    fn a_short_capture_names_an_rs41_whenever_it_starts() {
        // a frame a second, 0.53 s long: 1.5 s hold a whole one except for a few percent of the starts
        let capture = |i: u64| rs41::synth_capture(50.1, 18.5, 600.0 + i as f64 / 30.0, 1.5, FS, 20_000.0, 0.3, i);
        let named = (0..30).filter(|&i| report(&capture(i), FS, 20_000.0).is_some_and(|s| s.serial == "T1234567")).count();
        assert!(named >= 27, "{named} of 30");
    }

    #[test]
    fn noise_and_other_radio_are_no_sondes() {
        // noise alone, a bare carrier in it, and DMR
        let silent = vec![0f32; (40.0 * FS) as usize];
        let mut carrier = fsk(&silent, 50.0, 0.0, FS, 0.0, 0.3, 7);
        let noise: Vec<Complex32> = fsk(&silent, 50.0, 0.0, FS, 0.0, 1.0, 8).iter().map(|v| v - 0.3).collect();
        carrier.truncate((5.0 * FS) as usize);
        let dmr = crate::dmr::synth_capture(5.0, FS, 0.0, 0.05, 9);
        for (what, x) in [("noise", noise), ("a carrier", carrier), ("DMR", dmr)] {
            let l = listen(&x, 0.0);
            assert!(l.sondes.is_empty() && l.frames == 0 && l.unnamed().is_none(), "{what}: {:?}", l.sondes);
        }
    }

    #[test]
    fn landing_ahead_while_falling() {
        let mut f = Frame { lat: Some(50.0), lon: Some(18.0), alt_m: Some(5250.0), climb_ms: Some(-10.0), speed_kmh: Some(36.0), heading: Some(90.0), ..Default::default() };
        let (la, lo) = landing(&f, 250.0).unwrap();
        // 500 s at 10 m/s eastwards: 5 km east
        assert!((la - 50.0).abs() < 1e-6 && ((lo - 18.0) * 111_320.0 * 50f64.to_radians().cos() - 5000.0).abs() < 1.0);
        f.climb_ms = Some(5.0);
        assert!(landing(&f, 250.0).is_none());
    }

    #[test]
    fn dates() {
        assert_eq!(date_ms(2027, 1, 15), Some(20_833.0 * 86_400_000.0));
        assert_eq!(date_ms(2024, 2, 29).map(|a| date_ms(2024, 3, 1).unwrap() - a), Some(86_400_000.0));
        assert_eq!([date_ms(2026, 2, 29), date_ms(2026, 13, 1), date_ms(2026, 0, 1), date_ms(1980, 1, 6)], [None; 4]);
    }
}
