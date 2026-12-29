//! Graw DFM radiosondes (DFM-06, DFM-09, DFM-17; 400–406 MHz). FSK at 2500 baud (±3 kHz), Manchester-coded, so
//! 1250 bit/s, in back-to-back frames of 280 bits: a 16-bit header (0x45CF), a configuration block (7 nibbles) and
//! two data blocks (13 nibbles each). Every nibble is a word of the extended Hamming code [8,4], and each block is
//! interleaved. There is no checksum beyond that code.
//!
//! A data block is 48 bits and a number, 0 to 8: nine of them, a second's worth, make one GPS fix (counter, seconds,
//! latitude, longitude, height, date). A configuration block is a channel and 24 bits; the channels take turns, and
//! the highest one carries the serial number: whole on the DFM-06, in halves that alternate on the later ones, so
//! that it takes several rounds of about 7 s to read. Facts as rs1729's dfm09mod.c and dfm06.txt give them (RS,
//! radiosonde_auto_rx), compared with rdz_ttgo_sonde and sondedump; the code is our own.
//!
//! The words are decoded softly, by the nearest of the 16 code words, and a word that is almost as near to another
//! one spoils its block. With so weak a code a wrong digit can still slip through: a position the sonde could not have
//! reached is left out, and the serial number counts once it has been read twice alike.

use rustfft::num_complex::Complex32;

use crate::sonde::{Fix, Frame, Framer, date_ms, demo_flight, fsk, position_ok, resistance, thermistor};

/// Raw symbols; a bit is two of them.
pub const BAUD: f64 = 2500.0;
/// The header 0x45CF as raw symbols, "01" for a one, as the DFM-09 sends it. The DFM-06 and the DFM-17 are inverted.
const HEADER: &str = "10011010100110010101101001010101";
/// Bits after the header: the configuration block and two data blocks.
const BITS: usize = 56 + 104 + 104;
/// A frame and the half of it from one data block to the next, s.
const FRAME_S: f64 = 280.0 * 2.0 / BAUD;
const SUB_S: f64 = FRAME_S / 2.0;
/// Times each half of the serial number has to be read alike.
const SERIAL_READS: u8 = 2;
/// After this long without a frame another sonde may have taken over the frequency, s.
const SILENCE_S: f64 = 120.0;
/// Fixes kept while the serial number is not known yet.
const HELD: usize = 90;
/// Frames on one 280-bit grid that make it a DFM, whatever they say: 1.5 s holds five or six. Noise passes for a data
/// block less than once in a hundred thousand, and then the header and the grid have to fit too.
const GRID_FRAMES: u32 = 3;

/// The 16 code words, first bit highest: the data, then the parity of the other three bits for each.
fn code_word(d: u8) -> u8 {
    let p = |mask: u8| ((d & mask).count_ones() as u8) & 1;
    (d << 4) | (p(0b0111) << 3) | (p(0b1011) << 2) | (p(0b1101) << 1) | p(0b1110)
}

/// Nibbles of an interleaved block of soft bits, and whether every bit agreed with them. None when a word is in doubt
/// or the block fits the code no better than noise does.
fn block(soft: &[f32]) -> Option<(Vec<u8>, bool)> {
    let words = soft.len() / 8;
    let total: f32 = soft.iter().map(|v| v.abs()).sum();
    if total <= 0.0 {
        return None;
    }
    let mean = total / soft.len() as f32;
    let (mut out, mut fit, mut clean) = (Vec::with_capacity(words), 0f32, true);
    for i in 0..words {
        let (mut best, mut second, mut nibble) = (f32::MIN, f32::MIN, 0u8);
        for d in 0..16u8 {
            let w = code_word(d);
            let m: f32 = (0..8).map(|j| if (w >> (7 - j)) & 1 == 1 { soft[words * j + i] } else { -soft[words * j + i] }).sum();
            if m > best {
                (second, best, nibble) = (best, m, d);
            } else if m > second {
                second = m;
            }
        }
        // words differ in four bits at least: 8 apart when clean, 0 when it could be either
        if best - second < mean {
            return None;
        }
        let w = code_word(nibble);
        clean &= (0..8).all(|j| (soft[words * j + i] > 0.0) == ((w >> (7 - j)) & 1 == 1));
        fit += best;
        out.push(nibble);
    }
    // noise reaches 0.78 here, a signal with one bit in twelve wrong 0.95
    (fit > 0.92 * total).then_some((out, clean))
}

fn number(nibbles: &[u8]) -> u64 {
    nibbles.iter().fold(0, |a, &n| (a << 4) | n as u64)
}

/// Bits `at..at + n` of a data block's 48, first bit highest.
fn field(d: u64, at: u32, n: u32) -> u64 {
    (d >> (48 - at - n)) & ((1 << n) - 1)
}

fn signed(d: u64, at: u32, n: u32) -> f64 {
    let v = field(d, at, n) as i64;
    (if v >> (n - 1) == 1 { v - (1 << n) } else { v }) as f64
}

/// Counts readings of a value that came out alike. True when a value already trusted turns out to be another one, which
/// takes a block without a wrong bit.
fn count(have: &mut (u32, u8), v: u32, clean: bool) -> bool {
    if have.0 == v {
        have.1 = have.1.saturating_add(1);
        return false;
    }
    let trusted = have.1 >= SERIAL_READS;
    if !trusted || clean {
        *have = (v, 1);
    }
    trusted && clean
}

/// What the configuration channels say about the sonde itself.
#[derive(Default)]
struct Config {
    /// The first byte of the last channel that carried zeros: the serial number is on the one after it.
    empty: u8,
    /// The highest channel whose format is a serial number's.
    top: u8,
    /// The channel the halves below come from, and the halves (high, low) with how often each was read alike.
    channel: u8,
    halves: [(u32, u8); 2],
    /// The DFM-06's whole number.
    whole: (u32, u8),
    /// The latest measurements, channels 0 to 6.
    meas: Measured,
    /// The reference on channel 6: a DFM-09P has 220 kΩ there, by which it differs from a DFM-17.
    ref6: Option<f64>,
    serial: Option<String>,
}

type Measured = [Option<f64>; 7];

/// Its thermistor's curve (EPCOS B57540G0502, 5 kΩ at 25 °C).
const NTC: [f64; 4] = [1.09698417e-3, 2.39564629e-4, 2.48821437e-6, 5.84354921e-8];

/// The channels of the thermistor's count and its two references (zero, and the resistor known), and that resistor.
/// The models with a pressure sensor have them elsewhere.
fn thermometer(model: &str) -> Option<([usize; 3], f64)> {
    Some(match model {
        "DFM-06" | "DFM-09" => ([0, 3, 4], 220e3),
        "DFM-17" => ([0, 3, 4], 332e3),
        "DFM-06P" | "DFM-09P" => ([1, 5, 6], 220e3),
        "DFM-17P" => ([1, 5, 6], 332e3),
        _ => return None,
    })
}

fn temperature(m: &Measured, model: Option<&str>) -> Option<f64> {
    let ([f, zero, known], ohms) = thermometer(model?)?;
    let r = ohms * (m[f]? - m[zero]?) / m[known]?;
    if r > 0.0 { thermistor(r, NTC) } else { None }
}

impl Config {
    /// One configuration block; `clean` when no bit of it was wrong.
    fn read(&mut self, c: &[u8], clean: bool) {
        let ch = c[0];
        if ch <= 6 && clean {
            self.meas[ch as usize] = Some(number(&c[2..7]) as f64 / (1u32 << c[1]) as f64);
        }
        if ch == 6 {
            // a 20-bit mantissa under a 4-bit exponent
            self.ref6 = Some(number(&c[2..7]) as f64 / (1u32 << c[1]) as f64);
        }
        if ch > 4 && number(&c[2..7]) == 0 {
            self.empty = (ch << 4) | c[1];
        }
        if ch <= 5 {
            return;
        }
        if ch > self.top && c[1] == 0xC && clean {
            self.top = ch;
        }
        let after_empty = ch == (self.empty >> 4) + 1;
        if after_empty && self.empty & 0x58 == 0x58 {
            let n = number(&c[1..7]) as u32;
            if n == 0 {
                return;
            }
            self.channel = ch;
            if count(&mut self.whole, n, clean) {
                self.serial = None;
            }
            if self.whole.1 >= SERIAL_READS {
                self.serial = Some(format!("{:06X}", self.whole.0));
            }
        } else if (after_empty || ch == self.top) && (c[1] == 0xC || c[1] == 0) && c[6] <= 1 {
            if ch != self.channel {
                (self.channel, self.halves) = (ch, Default::default());
            }
            let half = c[6] as usize;
            if count(&mut self.halves[half], number(&c[2..6]) as u32, clean) {
                // another sonde: the other half is not its own either
                (self.serial, self.halves[1 - half]) = (None, (0, 0));
            }
            let n = self.halves[0].0 << 16 | self.halves[1].0;
            if self.halves.iter().all(|h| h.1 >= SERIAL_READS) && (1..100_000_000).contains(&n) {
                self.serial = Some(n.to_string());
            }
        }
    }

    /// The model, where the serial number's channel tells it. Channel 10 is the DFM-09's, but some DFM-17 use it too:
    /// those are inverted and have an eight-digit number from 23 on. The first DFM-09 were inverted as well.
    fn model(&self, sign: f32) -> Option<&'static str> {
        let serial = self.serial.as_ref()?;
        Some(match self.channel {
            6 if self.whole.1 > 0 => "DFM-06",
            7 | 8 if self.whole.1 > 0 => "DFM-06P",
            10 if sign > 0.0 => "DFM-09",
            10 if serial.parse::<u32>().is_ok_and(|n| n >= 23_000_000) => "DFM-17",
            11 => "DFM-17",
            12 if self.ref6? < 220e3 => "DFM-09P",
            12 => "DFM-17",
            13 => "DFM-17P",
            _ => return None,
        })
    }
}

/// Frames (one for each second's GPS data) from FM-demodulated audio at a rate given in `new`.
pub struct Decoder {
    framer: Framer,
    /// The second being put together: its sub-frames by number, and the last one that came with its time.
    set: [Option<u64>; 9],
    last: Option<(usize, f64)>,
    /// The order of the fields: 3 and 4 differ from the older ones.
    layout: Option<u8>,
    config: Config,
    /// When the last frame came, and how many have come on its grid.
    heard: Option<f64>,
    on_grid: u32,
    /// Fixes waiting for the serial number.
    held: Vec<(f64, Frame, Measured)>,
    /// The last position let through and the last one left out: time, latitude, longitude, height.
    fix: Option<(f64, f64, f64, f64)>,
    odd: Option<(f64, f64, f64, f64)>,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        Self {
            framer: Framer::new(rate, BAUD, HEADER, 0.62, 4, 300.0),
            set: [None; 9],
            last: None,
            layout: None,
            config: Config::default(),
            heard: None,
            on_grid: 0,
            held: Vec::new(),
            fix: None,
            odd: None,
        }
    }

    /// Whether a sonde is heard whose serial number is not known yet: from a few frames, or from a whole second.
    pub fn unnamed(&self) -> bool {
        self.config.serial.is_none() && (self.on_grid >= GRID_FRAMES || !self.held.is_empty())
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<(f64, Frame)> {
        self.framer.feed(audio);
        let mut out = Vec::new();
        while let Some(h) = self.framer.find(BITS) {
            let soft = self.framer.bits(&h, BITS);
            let (conf, dat1, dat2) = (block(&soft[..56]), block(&soft[56..160]), block(&soft[160..]));
            if dat1.is_none() && dat2.is_none() {
                continue;
            }
            self.framer.skip(&h, BITS);
            let since = self.heard.map_or(f64::MAX, |t| h.t - t);
            if since > SILENCE_S {
                self.forget();
            }
            // a few lost frames in between are fine, more would let the clocks' difference blur the grid
            let slots = (since / FRAME_S).round();
            let fits = (1.0..=5.0).contains(&slots) && (since - slots * FRAME_S).abs() < 2.0 / BAUD;
            self.on_grid = if fits || self.on_grid >= GRID_FRAMES { self.on_grid.saturating_add(1) } else { 1 };
            self.heard = Some(h.t);
            if let Some((c, clean)) = conf {
                self.config.read(&c, clean);
            }
            for (k, d) in [dat1, dat2].into_iter().enumerate() {
                if let Some((d, _)) = d {
                    self.sub_frame(d[12] as usize, number(&d[..12]), h.t + k as f64 * SUB_S);
                }
            }
            if let Some(serial) = &self.config.serial {
                let model = self.config.model(h.sign);
                out.extend(self.held.drain(..).map(|(t, f, m)| (t, Frame { serial: serial.clone(), model, temperature_c: temperature(&m, model), ..f })));
            }
        }
        self.framer.trim();
        out
    }

    /// Starts over, as for another sonde.
    fn forget(&mut self) {
        (self.config, self.layout, self.fix, self.odd) = (Config::default(), None, None, None);
        (self.set, self.last, self.on_grid) = ([None; 9], None, 0);
        self.held.clear();
    }

    fn sub_frame(&mut self, id: usize, d: u64, t: f64) {
        if id > 8 {
            return;
        }
        // the same second: a later number, as much later as it should be
        if self.last.is_some_and(|(i, t0)| id <= i || (t - t0 - (id - i) as f64 * SUB_S).abs() > 0.4) {
            self.finish();
        }
        self.set[id] = Some(d);
        self.last = Some((id, t));
        if id == 8 {
            self.finish();
        }
    }

    /// Reads the second that has been put together and starts the next one.
    fn finish(&mut self) {
        let s = std::mem::replace(&mut self.set, [None; 9]);
        let Some((id, t)) = self.last.take() else { return };
        // the time of its first sub-frame, received or not
        let t = t - id as f64 * SUB_S;
        if let Some(d) = s[0] {
            self.layout = Some(field(d, 16, 8) as u8);
        }
        let mut f = Frame { kind: "DFM", blocks: 9, blocks_ok: s.iter().flatten().count() as u8, ..Default::default() };
        f.frame = s[0].map_or(0, |d| field(d, 24, 8) as u16);
        let Some(layout) = self.layout else { return };
        // where the fields are: speed, position with direction and climb beside it, and the seconds
        let new = matches!(layout, 3 | 4);
        let (speed, lat, lon, alt, secs) = if new { (s[0], s[1], s[2], s[3], s[0]) } else { (s[2], s[2], s[3], s[4], s[1]) };
        let (dir, climb) = if new { (lat, lon) } else { (lon, alt) };
        if let (Some(la), Some(lo), Some(al)) = (lat, lon, alt) {
            let p = (t, signed(la, 0, 32) / 1e7, signed(lo, 0, 32) / 1e7, signed(al, 0, 32) / 100.0);
            if position_ok(p.1, p.2, p.3) {
                let near = self.fix.is_none_or(|q| reachable(q, p));
                if near || self.odd.is_some_and(|q| reachable(q, p)) {
                    if !near {
                        // it stays where it could not have got to: another sonde, with another serial number
                        self.config = Config::default();
                    }
                    f.set_position(p.1, p.2, p.3);
                    (self.fix, self.odd) = (Some(p), None);
                } else {
                    self.odd = Some(p);
                }
            }
        }
        if f.lat.is_some() {
            f.speed_kmh = speed.map(|d| signed(d, 32, 16) / 100.0 * 3.6).filter(|v| (0.0..1000.0).contains(v));
            f.heading = dir.map(|d| field(d, 32, 16) as f64 / 100.0).filter(|v| *v <= 360.0);
            f.climb_ms = climb.map(|d| signed(d, 32, 16) / 100.0);
        }
        if let Some(d) = s[8] {
            let (h, min) = (field(d, 21, 5) as f64, field(d, 26, 6) as f64);
            let ms = secs.map(|d| field(d, if new { 0 } else { 32 }, 16) as f64);
            let day = date_ms(field(d, 0, 12) as i64, field(d, 12, 4) as i64, field(d, 16, 5) as i64);
            if let (Some(day), Some(ms)) = (day, ms.filter(|ms| *ms < 61_000.0 && h < 24.0 && min < 60.0)) {
                f.gps_time_ms = Some(day + h * 3_600_000.0 + min * 60_000.0 + ms);
            }
            f.satellites = Some(field(d, 32, 8) as u8).filter(|n| (1..=64).contains(n));
        }
        if f.lat.is_none() && f.gps_time_ms.is_none() {
            return;
        }
        if self.held.len() == HELD {
            self.held.remove(0);
        }
        self.held.push((t, f, self.config.meas));
    }
}

/// Whether a sonde can get from one point (s, degrees, degrees, m) to the other: no jet stream is faster than
/// 150 m/s and no fall than 150 m/s, with room for the GPS's own errors.
fn reachable(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> bool {
    let dt = (b.0 - a.0).abs();
    let north = (b.1 - a.1) * 111_132.0;
    let east = ((b.2 - a.2 + 540.0).rem_euclid(360.0) - 180.0) * 111_320.0 * a.1.to_radians().cos();
    north.hypot(east) < 500.0 + 150.0 * dt && (b.3 - a.3).abs() < 500.0 + 150.0 * dt
}

// ---------- synthesis (tests and the demo) ----------

/// The nine data blocks of a second (48 bits each), in the older layout (2) or the newer one (3).
pub fn build_data(x: &Fix, layout: u8) -> [u64; 9] {
    let (ve, vn, vu) = x.v_enu;
    let u16of = |v: f64| (v.round() as i64 & 0xFFFF) as u64;
    let i32of = |v: f64| (v.round() as i64 & 0xFFFF_FFFF) as u64;
    let speed = u16of(ve.hypot(vn) * 100.0);
    let dir = u16of(ve.atan2(vn).to_degrees().rem_euclid(360.0) * 100.0);
    let climb = u16of(vu * 100.0);
    let (lat, lon, alt) = (i32of(x.lat * 1e7), i32of(x.lon * 1e7), i32of(x.alt * 100.0));
    let day = (x.unix_ms / 86_400_000.0).floor();
    let ms = x.unix_ms - day * 86_400_000.0;
    let (year, month, date) = date_of(day as i64);
    let (h, min, secs) = ((ms / 3_600_000.0) as u64, (ms / 60_000.0) as u64 % 60, u16of(ms % 60_000.0));
    let head = (layout as u64) << 24 | (x.counter as u64) << 16;
    let mut d = if layout >= 3 {
        [head | secs << 32 | speed, lat << 16 | dir, lon << 16 | climb, alt << 16, 0, 0, 0, 0, 0]
    } else {
        // nine satellites in the mask
        [head, 0x0112_5A81 << 16 | secs, lat << 16 | speed, lon << 16 | dir, alt << 16 | climb, 0, 0, 0, 0]
    };
    d[8] = year << 36 | month << 32 | date << 27 | h << 22 | min << 16 | 9 << 8;
    d
}

/// Year, month and day of a day since the Unix epoch, by looking for it.
pub(crate) fn date_of(day: i64) -> (u64, u64, u64) {
    let at = |y: i64, m: i64, d: i64| date_ms(y, m, d).map(|ms| (ms / 86_400_000.0) as i64);
    let mut y = 2005;
    while at(y + 1, 1, 1).is_some_and(|n| n <= day) {
        y += 1;
    }
    let m = (1..=12).rev().find(|&m| at(y, m, 1).is_some_and(|n| n <= day)).unwrap_or(1);
    (y as u64, m as u64, (day - at(y, m, 1).unwrap_or(day) + 1) as u64)
}

/// A frame's raw symbols from the configuration's 7 nibbles and two data blocks with their numbers.
pub fn build_frame(conf: [u8; 7], data: [(u64, u8); 2]) -> Vec<bool> {
    let mut bits: Vec<bool> = (0..16).map(|i| (0x45CF >> (15 - i)) & 1 == 1).collect();
    let mut interleave = |nibbles: &[u8]| {
        for j in 0..8 {
            bits.extend(nibbles.iter().map(|&n| (code_word(n) >> (7 - j)) & 1 == 1));
        }
    };
    interleave(&conf);
    for (d, id) in data {
        let mut n: Vec<u8> = (0..12).map(|i| (d >> (44 - 4 * i)) as u8 & 15).collect();
        n.push(id);
        interleave(&n);
    }
    bits.into_iter().flat_map(|b| [!b, b]).collect()
}

/// The configuration block of frame `n` since the start: channels 0, 1, 2 and then one of the others in turn, as the
/// DFM-09 has them up to `top`, with the serial number's halves on the last one. The measurements are those of
/// air at `c` °C.
pub fn build_config(n: u64, top: u8, serial: u32, c: f64) -> [u8; 7] {
    let (round, slot) = (n / 4, n % 4);
    let others = top as u64 - 2;
    let ch = if slot < 3 { slot as u8 } else { 3 + (round % others) as u8 };
    let v: u32 = if ch == top {
        let half = (round / others % 2) as u32;
        0xC0_0000 | (if half == 0 { serial >> 16 } else { serial & 0xFFFF }) << 4 | half
    } else if ch == top - 1 {
        0
    } else {
        // a measurement: the thermistor's, its references', or anything
        let ([f, zero, known], ohms) = thermometer(if top == 10 && serial < 23_000_000 { "DFM-09" } else { "DFM-17" }).unwrap();
        let v = match ch as usize {
            x if x == f => 5000.0 + 200e3 * resistance(c, NTC) / ohms,
            x if x == zero => 5000.0,
            x if x == known => 200e3,
            _ => 250e3 + ch as f64 * 1e3,
        };
        // as many steps as fit in twenty bits
        let e = (0..16).rev().find(|e| v * f64::from(1 << e) < 1_048_575.0).unwrap_or(0);
        e << 20 | (v * f64::from(1 << e)) as u32
    };
    let mut c = [ch; 7];
    for (i, x) in c[1..].iter_mut().enumerate() {
        *x = (v >> (20 - 4 * i)) as u8 & 15;
    }
    c
}

/// How a synthetic DFM differs from the demo's.
#[derive(Clone, Copy, Debug)]
pub struct Sender {
    pub serial: u32,
    /// The serial number's channel: 10 a DFM-09, 11 or 12 a DFM-17.
    pub top: u8,
    pub layout: u8,
    pub inverted: bool,
    /// Clock error, millionths.
    pub ppm: f64,
}

/// `seconds` of a sonde `t0` s after launch near (lat, lon), see `demo_flight`.
pub fn synth(who: &Sender, lat: f64, lon: f64, t0: f64, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let len = (seconds * fs) as usize;
    let baud = BAUD * (1.0 + who.ppm * 1e-6);
    let mut freq = vec![0f32; len];
    // symbols and frames are counted from the launch, so that consecutive captures follow on from each other
    let (mut now, mut symbols) = (u64::MAX, Vec::new());
    for (i, v) in freq.iter_mut().enumerate() {
        let k = ((t0 + i as f64 / fs) * baud) as u64;
        if k / 560 != now {
            now = k / 560;
            let sub = |slot: u64| {
                // each second's data goes out in nine blocks, which take a little longer than a second
                let t = ((slot / 9 * 9 * 280) as f64 / baud).floor();
                (build_data(&demo_flight(lat, lon, t), who.layout)[(slot % 9) as usize], (slot % 9) as u8)
            };
            symbols = build_frame(build_config(now, who.top, who.serial, demo_flight(lat, lon, (now * 560) as f64 / baud).air.0), [sub(2 * now), sub(2 * now + 1)]);
        }
        *v = if symbols[(k % 560) as usize] != who.inverted { 1.0 } else { -1.0 };
    }
    fsk(&freq, fs / baud, 3000.0, fs, offset_hz, noise, seed)
}

/// The demo's DFM-09, `t0` s after launch from near (lat, lon), like the RS41's `synth_capture`. Its serial number
/// comes out after two readings of both halves: 22 to 29 s.
pub fn synth_capture(lat: f64, lon: f64, t0: f64, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let who = Sender { serial: 19_012_345, top: 10, layout: 2, inverted: false, ppm: 0.0 };
    synth(&who, lat, lon, t0, seconds, fs, offset_hz, noise, seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sonde::{Listener, report};

    const FS: f64 = 100_000.0;

    fn sender() -> Sender {
        Sender { serial: 19_012_345, top: 10, layout: 2, inverted: false, ppm: 0.0 }
    }

    fn listen(x: &[Complex32], offset_hz: f64) -> Listener {
        let mut l = Listener::new(FS, offset_hz);
        for c in x.chunks(1 << 16) {
            l.push(c);
        }
        l
    }

    /// Soft bits of a block, as the framer gives them.
    fn soft(nibbles: &[u8]) -> Vec<f32> {
        (0..8).flat_map(|j| nibbles.iter().map(move |&n| if (code_word(n) >> (7 - j)) & 1 == 1 { 1.0 } else { -1.0 })).collect()
    }

    #[test]
    fn words_of_the_code() {
        // the generator's parity rows from dfm09mod: 0111, 1011, 1101, 1110
        assert_eq!([1u8, 2, 4, 8, 15].map(code_word), [0b0001_1110, 0b0010_1101, 0b0100_1011, 0b1000_0111, 0xFF]);
        for a in 0..16u8 {
            for b in 0..a {
                assert!((code_word(a) ^ code_word(b)).count_ones() >= 4);
            }
        }
    }

    #[test]
    fn a_block_survives_wrong_bits_and_knows_its_limits() {
        let want = [6, 3, 2, 4, 6, 9, 5];
        let s = soft(&want);
        assert_eq!(block(&s), Some((want.to_vec(), true)));
        // one weak wrong bit in every other word, and two in one of them
        let mut a = s.clone();
        for i in [0, 2, 4, 6, 7 + 2] {
            a[i] *= -0.3;
        }
        assert_eq!(block(&a), Some((want.to_vec(), false)));
        // two strong ones in a word: it could be another
        let mut b = s.clone();
        b[0] = -s[0];
        b[7] = -s[7];
        assert_eq!(block(&b), None);
        assert_eq!(block(&vec![0.0; 56]), None);
    }

    /// The app's captures for recognition are 1.5 s long and start anywhere in a second.
    #[test]
    fn a_short_capture_is_enough_to_know_it() {
        for i in 0..12 {
            let who = Sender { inverted: i % 2 == 1, ppm: 100.0, ..sender() };
            let x = synth(&who, 50.1, 18.5, 600.0 + 0.09 * i as f64, 1.5, FS, 21_000.0, 0.9, i);
            let l = listen(&x, 20_000.0);
            assert_eq!((l.unnamed(), l.sondes.len(), l.frames), (Some("DFM"), 0, 0), "piece {i}");
        }
    }

    /// A sonde of each model flying by, in noise, off the frequency and with a clock that runs fast or slow.
    #[test]
    fn every_model_with_its_position_and_serial() {
        let cases = [
            (sender(), "19012345", "DFM-09"),
            (Sender { ppm: 150.0, serial: 514_835, ..sender() }, "514835", "DFM-09"),
            (Sender { inverted: true, serial: 23_012_345, layout: 3, ppm: -150.0, ..sender() }, "23012345", "DFM-17"),
            (Sender { inverted: true, serial: 21_054_321, top: 11, layout: 4, ppm: 600.0 }, "21054321", "DFM-17"),
        ];
        for (i, (who, serial, model)) in cases.into_iter().enumerate() {
            let x = synth(&who, 50.1, -18.5, 600.3, 40.0, FS, 21_500.0, 0.9, 3 + i as u64);
            let l = listen(&x, 20_000.0);
            assert_eq!(l.sondes.len(), 1, "{who:?}: {:?}", l.sondes);
            let s = &l.sondes[0];
            assert_eq!((s.kind, s.model.as_deref(), s.serial.as_str()), ("DFM", Some(model), serial), "{who:?}");
            assert!((36..=40).contains(&s.frames), "{who:?}: {} frames", s.frames);
            assert!(s.first_s < 2.0, "the seconds before the serial number are kept: {}", s.first_s);
            let f = &s.last;
            let t = (f.gps_time_ms.unwrap() - 1.8e12) / 1000.0;
            let want = demo_flight(50.1, -18.5, t);
            assert!((600.0..642.0).contains(&t) && t.fract() == 0.0 && f.frame == want.counter as u16, "{f:?}");
            assert!((f.lat.unwrap() - want.lat).abs() < 1e-6 && (f.lon.unwrap() - want.lon).abs() < 1e-6, "{f:?}");
            assert!((f.alt_m.unwrap() - want.alt).abs() < 0.02 && f.climb_ms == Some(5.0), "{f:?}");
            assert!((f.speed_kmh.unwrap() - 40.0).abs() < 0.1 && (f.heading.unwrap() - 68.3).abs() < 0.1, "{f:?}");
            assert_eq!((f.satellites, f.blocks_ok, f.blocks), (Some(9), 9, 9));
            assert!((f.temperature_c.unwrap() - want.air.0).abs() < 0.1 && f.humidity.is_none(), "{f:?}");
        }
    }

    #[test]
    fn no_temperature_before_the_model_is_known() {
        // the thermistor's 5 kΩ at 25 °C, as its data sheet has it; the same counts are colder on a DFM-17
        let mut m: Measured = [None; 7];
        (m[0], m[3], m[4]) = (Some(5000.0 + 200e3 * 5.0 / 220.0), Some(5000.0), Some(200e3));
        assert!((temperature(&m, Some("DFM-09")).unwrap() - 25.0).abs() < 0.05, "{m:?}");
        assert!(temperature(&m, Some("DFM-17")).unwrap() < 17.0);
        assert_eq!((temperature(&m, None), temperature(&m, Some("DFM-17P"))), (None, None));
    }

    #[test]
    fn no_sonde_before_its_serial_number() {
        let x = synth_capture(50.1, 18.5, 600.0, 14.0, FS, 0.0, 0.3, 1);
        let l = listen(&x, 0.0);
        assert!(l.sondes.is_empty() && l.frames == 0, "{:?}", l.sondes);
        assert_eq!(l.unnamed(), Some("DFM"));
        assert!(report(&x, FS, 0.0).is_none());
    }

    #[test]
    fn a_dfm06_gives_its_number_whole() {
        let mut c = Config::default();
        // channel 5 empty, channel 6 with the hexadecimal number
        let (empty, number) = ([5, 10, 0, 0, 0, 0, 0], [6, 3, 10, 4, 6, 9, 5]);
        c.read(&empty, true);
        c.read(&number, true);
        assert_eq!(c.serial, None);
        // one wrong reading in between starts the count again
        c.read(&[6, 3, 10, 4, 6, 9, 4], false);
        c.read(&number, true);
        assert_eq!(c.serial, None);
        c.read(&number, true);
        assert_eq!((c.serial.as_deref(), c.model(-1.0)), (Some("3A4695"), Some("DFM-06")));
        // a doubtful block doesn't take it back, a clean one does
        c.read(&[6, 3, 10, 4, 6, 9, 4], false);
        assert_eq!(c.serial.as_deref(), Some("3A4695"));
        c.read(&[6, 1, 10, 4, 6, 9, 4], true);
        assert_eq!(c.serial, None);
    }

    #[test]
    fn halves_of_two_serial_numbers_never_mix() {
        let mut c = Config::default();
        let half = |serial: u32, k: u64| build_config(31 + 32 * k, 10, serial, 0.0);
        assert_eq!(half(19_012_345, 0)[..2], [10, 0xC]);
        for k in 0..4 {
            assert_eq!(c.serial, None, "after {k}");
            c.read(&half(19_012_345, k), true);
        }
        assert_eq!(c.serial.as_deref(), Some("19012345"));
        // the next sonde, whose high half is lost every time
        for k in [1, 3, 5] {
            c.read(&half(20_054_321, k), true);
            assert_eq!(c.serial, None);
        }
        for k in [6, 8] {
            c.read(&half(20_054_321, k), true);
        }
        assert_eq!(c.serial.as_deref(), Some("20054321"));
    }

    /// Runs sub-frames through a decoder whose serial number is known, and returns what came out.
    fn seconds(subs: &[(u64, usize, f64)]) -> Vec<Frame> {
        let mut d = Decoder::new(24_000.0);
        for &(x, id, t) in subs {
            d.sub_frame(id, x, t);
        }
        d.held.into_iter().map(|(_, f, _)| f).collect()
    }

    fn second(t: f64) -> [u64; 9] {
        build_data(&demo_flight(50.0, 18.0, t), 2)
    }

    #[test]
    fn a_fix_comes_from_one_second() {
        let (a, b) = (second(100.0), second(101.0));
        let all = |d: &[u64; 9], t: f64| -> Vec<(u64, usize, f64)> { (0..9).map(|i| (d[i], i, t + i as f64 * SUB_S)).collect() };
        let got = seconds(&[all(&a, 0.0), all(&b, 1.008)].concat());
        assert_eq!(got.iter().map(|f| f.frame).collect::<Vec<_>>(), [100, 101]);
        // the latitude of one second and the longitude of the next: no position in either
        let (x, y) = (all(&a, 0.0), all(&b, 1.008));
        let got = seconds(&[&x[..3], &y[3..]].concat());
        assert!(got.iter().all(|f| f.lat.is_none()), "{got:?}");
        // one sub-frame lost: that second has its time, and the next one is whole
        let got = seconds(&[&x[..3], &x[4..], &y[..]].concat());
        let have: Vec<_> = got.iter().map(|f| (f.lat.is_some(), f.gps_time_ms.is_some(), f.blocks_ok)).collect();
        assert_eq!(have, [(false, true, 8), (true, true, 9)]);
    }

    #[test]
    fn impossible_values_are_left_out() {
        let at = |lat: f64, alt: f64, t: f64| {
            let d = build_data(&Fix { lat, alt, ..demo_flight(50.0, 18.0, t) }, 2);
            (0..9).map(|i| (d[i], i, t + i as f64 * SUB_S)).collect::<Vec<_>>()
        };
        let lats = |subs: Vec<Vec<(u64, usize, f64)>>| seconds(&subs.concat()).iter().map(|f| f.lat).collect::<Vec<_>>();
        // off the globe, too high, a jump of a degree for one second
        assert_eq!(lats(vec![at(95.0, 900.0, 0.0), at(50.0, 90_000.0, 1.0)]), [None, None]);
        assert_eq!(lats(vec![at(50.0, 900.0, 0.0), at(51.0, 900.0, 1.0), at(50.0, 910.0, 2.0)]), [Some(50.0), None, Some(50.0)]);
        // a jump that stays: another sonde
        assert_eq!(lats(vec![at(50.0, 900.0, 0.0), at(51.0, 900.0, 1.0), at(51.0, 905.0, 2.0)]), [Some(50.0), None, Some(51.0)]);
        // no fix yet
        let none = build_data(&Fix { lat: 0.0, lon: 0.0, alt: 0.0, ..demo_flight(0.0, 0.0, 0.0) }, 2);
        let got = seconds(&(0..9).map(|i| (none[i], i, i as f64 * SUB_S)).collect::<Vec<_>>());
        assert_eq!((got[0].lat, got[0].speed_kmh, got[0].gps_time_ms), (None, None, Some(1.8e12)));
    }
}
