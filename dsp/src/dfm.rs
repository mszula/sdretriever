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

use crate::sonde::{Fix, Frame, Framer, date_ms, demo_flight, fsk, position_ok};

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
    /// The reference on channel 6: a DFM-09P has 220 kΩ there, by which it differs from a DFM-17.
    ref6: Option<f64>,
    serial: Option<String>,
}

impl Config {
    /// One configuration block; `clean` when no bit of it was wrong.
    fn read(&mut self, c: &[u8], clean: bool) {
        let ch = c[0];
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
    /// The last frame's time and polarity.
    heard: Option<(f64, f32)>,
    /// Fixes waiting for the serial number.
    held: Vec<(f64, Frame)>,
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
            held: Vec::new(),
            fix: None,
            odd: None,
        }
    }

    /// Whether a sonde is heard whose serial number is not known yet.
    pub fn unnamed(&self) -> bool {
        self.config.serial.is_none() && !self.held.is_empty()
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
            if self.heard.is_some_and(|(t, _)| h.t - t > SILENCE_S) {
                self.forget();
            }
            self.heard = Some((h.t, h.sign));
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
                out.extend(self.held.drain(..).map(|(t, f)| (t, Frame { serial: serial.clone(), model, ..f })));
            }
        }
        self.framer.trim();
        out
    }

    /// Starts over, as for another sonde.
    fn forget(&mut self) {
        (self.config, self.layout, self.fix, self.odd) = (Config::default(), None, None, None);
        (self.set, self.last) = ([None; 9], None);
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
        self.held.push((t, f));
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
fn date_of(day: i64) -> (u64, u64, u64) {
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
/// DFM-09 has them up to `top`, with the serial number's halves on the last one.
pub fn build_config(n: u64, top: u8, serial: u32) -> [u8; 7] {
    let (round, slot) = (n / 4, n % 4);
    let others = top as u64 - 2;
    let ch = if slot < 3 { slot as u8 } else { 3 + (round % others) as u8 };
    let v: u32 = if ch == top {
        let half = (round / others % 2) as u32;
        0xC0_0000 | (if half == 0 { serial >> 16 } else { serial & 0xFFFF }) << 4 | half
    } else if ch == top - 1 {
        0
    } else {
        // a measurement: exponent 2, some mantissa
        0x23_1000 + ch as u32 * 0x111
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
            symbols = build_frame(build_config(now, who.top, who.serial), [sub(2 * now), sub(2 * now + 1)]);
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
