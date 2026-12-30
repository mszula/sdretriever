//! APRS on 144.800 MHz: AX.25 UI frames sent as AFSK 1200 (Bell 202: mark 1200 Hz, space 2200 Hz) over narrow FM.
//! The channel is FM-demodulated by the hand-listening receiver; the two tones are told apart by correlating with
//! each over one bit; a few slicers with a different mark/space balance (transmitters with and without
//! pre-emphasis tilt the tones by ~5 dB either way) each recover the bit clock with a nudged phase accumulator and
//! cut HDLC frames (NRZI, bit stuffing, flags). Frames with a good FCS are read as APRS (aprs101.pdf): positions
//! (plain, compressed, Mic-E), objects and items, status, messages and weather.

use std::collections::VecDeque;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::lowpass;
use crate::fm::Mixer;
use crate::receiver::{Mode, Receiver, Squelch};

/// The APRS frequency across Europe (Region 1).
pub const FREQ_HZ: f64 = 144_800_000.0;
const BAUD: f64 = 1200.0;
const MARK_HZ: f64 = 1200.0;
const SPACE_HZ: f64 = 2200.0;
/// The FM channel: ±3–5 kHz deviation with tones up to 2.2 kHz.
const CHANNEL_HZ: f64 = 16_000.0;
/// Shortest frame worth checking: two addresses, control, PID and FCS.
const MIN_FRAME: usize = 18;
const MAX_FRAME: usize = 340;
/// Space-tone weights of the slicers, around a balanced 1.
const SLICER_GAINS: [f32; 5] = [0.5, 0.7, 1.0, 1.4, 2.0];

// ---------- AX.25 ----------

/// CRC-16/X-25, AX.25's frame check: reflected 0x1021, starting at all ones, inverted at the end; sent low byte first.
pub fn fcs(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &b in data {
        crc ^= b as u16;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0x8408 } else { crc >> 1 };
        }
    }
    !crc
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Frame {
    pub dest: String,
    pub source: String,
    /// Digipeaters and aliases (WIDE1-1...), each with whether it has already been through (the H bit).
    pub path: Vec<(String, bool)>,
    pub info: Vec<u8>,
}

/// One 7-byte address: the callsign (with "-SSID" when not 0), bit 7 of the SSID byte, and whether it is the last.
pub(crate) fn address(b: &[u8]) -> Option<(String, bool, bool)> {
    let mut call = String::new();
    for &c in &b[..6] {
        if c & 1 != 0 {
            return None;
        }
        let ch = (c >> 1) as char;
        if ch == ' ' {
            continue;
        }
        if !ch.is_ascii_alphanumeric() {
            return None;
        }
        call.push(ch);
    }
    if call.is_empty() {
        return None;
    }
    let ssid = (b[6] >> 1) & 0x0F;
    if ssid > 0 {
        call.push_str(&format!("-{ssid}"));
    }
    Some((call, b[6] & 0x80 != 0, b[6] & 1 != 0))
}

/// A frame without its FCS; only UI frames with no layer 3 (what APRS uses).
pub fn parse_frame(f: &[u8]) -> Option<Frame> {
    let mut addrs = Vec::new();
    let mut i = 0;
    loop {
        if i + 7 > f.len() || addrs.len() == 10 {
            return None;
        }
        let (call, bit7, last) = address(&f[i..i + 7])?;
        addrs.push((call, bit7));
        i += 7;
        if last {
            break;
        }
    }
    if addrs.len() < 2 || i + 2 > f.len() || f[i] & !0x10 != 0x03 || f[i + 1] != 0xF0 {
        return None;
    }
    Some(Frame { dest: addrs[0].0.clone(), source: addrs[1].0.clone(), path: addrs[2..].to_vec(), info: f[i + 2..].to_vec() })
}

/// The frame's bytes with the FCS appended.
pub fn encode_frame(f: &Frame) -> Vec<u8> {
    let mut all = vec![(f.dest.as_str(), true), (f.source.as_str(), false)];
    all.extend(f.path.iter().map(|(c, h)| (c.as_str(), *h)));
    let mut out = Vec::new();
    for (k, (call, bit7)) in all.iter().enumerate() {
        let (base, ssid) = match call.split_once('-') {
            Some((b, s)) => (b, s.parse::<u8>().unwrap_or(0)),
            None => (*call, 0),
        };
        for j in 0..6 {
            out.push(base.as_bytes().get(j).copied().unwrap_or(b' ') << 1);
        }
        let mut s = 0x60 | ((ssid & 0x0F) << 1);
        if *bit7 {
            s |= 0x80;
        }
        if k == all.len() - 1 {
            s |= 1;
        }
        out.push(s);
    }
    out.extend_from_slice(&[0x03, 0xF0]);
    out.extend_from_slice(&f.info);
    let c = fcs(&out);
    out.extend_from_slice(&[c as u8, (c >> 8) as u8]);
    out
}

// ---------- AFSK demodulator ----------

/// Correlation with one tone over the last bit: x·e^(-jωn) summed over a sliding window.
struct Tone {
    osc: Complex32,
    step: Complex32,
    ring: Vec<Complex32>,
    sum: (f64, f64),
    i: usize,
    n: u32,
}

impl Tone {
    fn new(f: f64, rate: f64, len: usize) -> Self {
        let w = -2.0 * std::f64::consts::PI * f / rate;
        Self {
            osc: Complex32::new(1.0, 0.0),
            step: Complex32::new(w.cos() as f32, w.sin() as f32),
            ring: vec![Complex32::new(0.0, 0.0); len],
            sum: (0.0, 0.0),
            i: 0,
            n: 0,
        }
    }

    fn push(&mut self, x: f32) -> f32 {
        let v = self.osc * x;
        self.osc *= self.step;
        self.n += 1;
        if self.n % 1024 == 0 {
            self.osc /= self.osc.norm();
        }
        let old = self.ring[self.i];
        self.ring[self.i] = v;
        self.i = (self.i + 1) % self.ring.len();
        self.sum.0 += (v.re - old.re) as f64;
        self.sum.1 += (v.im - old.im) as f64;
        (self.sum.0.hypot(self.sum.1)) as f32
    }
}

/// HDLC receiver: bits in (after NRZI), frames with a good FCS out (FCS removed).
#[derive(Default)]
pub(crate) struct Hdlc {
    /// The last 8 bits, newest in bit 7.
    pattern: u8,
    acc: u8,
    /// Bits in `acc`; None while not inside a frame (after an abort, before the first flag).
    bits: Option<u32>,
    frame: Vec<u8>,
}

impl Hdlc {
    pub(crate) fn push(&mut self, bit: bool) -> Option<Vec<u8>> {
        self.pattern = (self.pattern >> 1) | if bit { 0x80 } else { 0 };
        if self.pattern == 0x7E {
            // a flag: its first seven bits went into `acc`, so a frame ending on a byte boundary leaves exactly 7
            let done = self.bits == Some(7) && self.frame.len() >= MIN_FRAME;
            let frame = std::mem::take(&mut self.frame);
            self.bits = Some(0);
            self.acc = 0;
            if done {
                let n = frame.len();
                if fcs(&frame[..n - 2]) == u16::from_le_bytes([frame[n - 2], frame[n - 1]]) {
                    return Some(frame[..n - 2].to_vec());
                }
            }
            return None;
        }
        if self.pattern == 0xFE {
            // seven ones: an abort, or noise
            self.bits = None;
            self.frame.clear();
            return None;
        }
        if self.pattern & 0xFC == 0x7C {
            // a zero after five ones: stuffed by the sender
            return None;
        }
        if let Some(n) = self.bits {
            self.acc = (self.acc >> 1) | if bit { 0x80 } else { 0 };
            if n + 1 == 8 {
                self.frame.push(self.acc);
                self.bits = Some(0);
                if self.frame.len() > MAX_FRAME {
                    self.bits = None;
                    self.frame.clear();
                }
            } else {
                self.bits = Some(n + 1);
            }
        }
        None
    }
}

/// One mark/space balance with its own bit clock and HDLC.
struct Slicer {
    space_gain: f32,
    /// Phase accumulator: wraps once a bit; tone changes pull it towards 0 (a bit edge), the bit is read at the wrap.
    pll: i32,
    level: bool,
    last_bit_level: bool,
    hdlc: Hdlc,
}

pub struct Demodulator {
    bandpass: Vec<f32>,
    hist: Vec<f32>,
    hi: usize,
    mark: Tone,
    space: Tone,
    step: i32,
    slicers: Vec<Slicer>,
    sample: u64,
    rate: f64,
    /// Recently delivered frames (several slicers usually catch the same one).
    recent: VecDeque<(Vec<u8>, u64)>,
}

impl Demodulator {
    /// Audio at `rate` (any rate from ~9.6 kHz up).
    pub fn new(rate: f64) -> Self {
        let taps = ((rate / 300.0).round() as usize) | 1;
        let (hi, lo) = (lowpass(taps, 2600.0, rate), lowpass(taps, 900.0, rate));
        let bandpass: Vec<f32> = hi.iter().zip(&lo).map(|(a, b)| a - b).collect();
        let len = (rate / BAUD).round() as usize;
        Self {
            hist: vec![0.0; bandpass.len()],
            hi: 0,
            bandpass,
            mark: Tone::new(MARK_HZ, rate, len),
            space: Tone::new(SPACE_HZ, rate, len),
            step: ((BAUD / rate) * 4_294_967_296.0).round() as u32 as i32,
            slicers: SLICER_GAINS
                .iter()
                .map(|&g| Slicer { space_gain: g, pll: 0, level: false, last_bit_level: false, hdlc: Hdlc::default() })
                .collect(),
            sample: 0,
            rate,
            recent: VecDeque::new(),
        }
    }

    /// Audio in; frames with a good FCS out (without it), each once.
    pub fn push(&mut self, audio: &[f32]) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let n = self.hist.len();
        for &a in audio {
            self.hist[self.hi] = a;
            self.hi = (self.hi + 1) % n;
            let mut x = 0.0;
            for (k, &h) in self.bandpass.iter().enumerate() {
                x += h * self.hist[(self.hi + k) % n];
            }
            let m = self.mark.push(x);
            let s = self.space.push(x);
            self.sample += 1;
            for sl in self.slicers.iter_mut() {
                let level = m > sl.space_gain * s;
                let prev = sl.pll;
                sl.pll = sl.pll.wrapping_add(self.step);
                if prev > 0 && sl.pll < 0 {
                    // the middle of a bit: NRZI, the same tone as the last bit is a 1
                    let bit = level == sl.last_bit_level;
                    sl.last_bit_level = level;
                    if let Some(f) = sl.hdlc.push(bit) {
                        out.push(f);
                    }
                }
                if level != sl.level {
                    sl.level = level;
                    // a tone change belongs on a bit edge: pull harder while searching than inside a frame
                    let inertia = if sl.hdlc.bits.is_some() && !sl.hdlc.frame.is_empty() { 0.74 } else { 0.5 };
                    sl.pll = (sl.pll as f64 * inertia) as i32;
                }
            }
        }
        // the same frame from several slicers: once
        let window = self.rate as u64;
        while self.recent.front().is_some_and(|(_, t)| self.sample - t > window) {
            self.recent.pop_front();
        }
        let mut fresh = Vec::new();
        for f in out {
            if self.recent.iter().any(|(r, _)| *r == f) {
                continue;
            }
            self.recent.push_back((f.clone(), self.sample));
            fresh.push(f);
        }
        fresh
    }
}

// ---------- APRS ----------

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Weather {
    pub temp_c: Option<f64>,
    pub humidity: Option<f64>,
    pub pressure_hpa: Option<f64>,
    pub wind_dir: Option<f64>,
    pub wind_kmh: Option<f64>,
    pub gust_kmh: Option<f64>,
    pub rain_1h_mm: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Message {
    pub to: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Packet {
    pub source: String,
    pub dest: String,
    /// "SR9DIG*" for a digipeater the packet has been through.
    pub path: Vec<String>,
    /// position, object, item, status, message, weather, telemetry, other
    pub kind: &'static str,
    /// An object's or item's name (the source is who reports it).
    pub name: Option<String>,
    /// An object or item reported gone.
    pub killed: bool,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// The position was given only roughly (digits blanked): about this far either way, m.
    pub ambiguity_m: Option<f64>,
    /// Symbol table (or overlay) and code, e.g. "/>".
    pub symbol: Option<String>,
    pub course: Option<f64>,
    pub speed_kmh: Option<f64>,
    pub altitude_m: Option<f64>,
    pub comment: String,
    pub message: Option<Message>,
    pub weather: Option<Weather>,
    /// The position came in Mic-E (from a radio with a built-in TNC, e.g. Kenwood or Yaesu).
    pub mic_e: bool,
    /// The radio, when Mic-E names it (a type byte before the comment, a suffix after it).
    pub device: Option<&'static str>,
    /// The information field as text.
    pub raw: String,
}

pub(crate) fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

fn digits(s: &[u8]) -> Option<f64> {
    std::str::from_utf8(s).ok()?.trim().parse().ok()
}

/// "4903.50N/07201.75W-": latitude, symbol table, longitude, symbol code; blanked digits make it approximate.
fn plain_position(s: &[u8]) -> Option<(f64, f64, String, Option<f64>)> {
    if s.len() < 19 {
        return None;
    }
    let (la, table, lo, code) = (&s[0..8], s[8], &s[9..18], s[18]);
    if la[4] != b'.' || lo[5] != b'.' || !matches!(la[7], b'N' | b'S') || !matches!(lo[8], b'E' | b'W') {
        return None;
    }
    // blanked digits (from the right): hundredths, tenths, minutes, tens of minutes
    let blanks = la[..7].iter().filter(|&&c| c == b' ').count();
    let fill = |b: &[u8]| -> Vec<u8> { b.iter().map(|&c| if c == b' ' { b'0' } else { c }).collect() };
    let (la, lo) = (fill(la), fill(lo));
    let unit_min = [0.0, 0.01, 0.1, 1.0, 10.0].get(blanks).copied()?;
    let lat_deg = digits(&la[0..2])?;
    let lat_min = digits(&la[2..7])? + unit_min / 2.0;
    let lon_deg = digits(&lo[0..3])?;
    let lon_min = digits(&lo[3..8])? + unit_min / 2.0;
    if lat_deg > 90.0 || lon_deg > 180.0 || lat_min >= 60.0 || lon_min >= 60.0 {
        return None;
    }
    let lat = (lat_deg + lat_min / 60.0) * if la[7] == b'S' { -1.0 } else { 1.0 };
    let lon = (lon_deg + lon_min / 60.0) * if lo[8] == b'W' { -1.0 } else { 1.0 };
    let amb = (blanks > 0).then(|| unit_min / 2.0 * 1852.0);
    Some((lat, lon, format!("{}{}", table as char, code as char), amb))
}

fn base91(s: &[u8]) -> Option<f64> {
    s.iter().try_fold(0f64, |a, &c| (33..=123).contains(&c).then(|| a * 91.0 + (c - 33) as f64))
}

/// "/5L!!<*e7>7P[": symbol table, base-91 latitude and longitude, symbol code, course/speed or altitude, type.
fn compressed_position(s: &[u8], p: &mut Packet) -> bool {
    if s.len() < 13 {
        return false;
    }
    let (Some(y), Some(x)) = (base91(&s[1..5]), base91(&s[5..9])) else { return false };
    p.lat = Some(90.0 - y / 380_926.0);
    p.lon = Some(-180.0 + x / 190_463.0);
    p.symbol = Some(format!("{}{}", s[0] as char, s[9] as char));
    let (c, sp, t) = (s[10], s[11], s[12]);
    if c != b' ' && (33..=123).contains(&t) {
        if (t - 33) & 0x18 == 0x10 && (33..=123).contains(&sp) {
            // the receiver's GGA altitude, in feet
            p.altitude_m = Some(1.002f64.powi((c as i32 - 33) * 91 + sp as i32 - 33) * 0.3048);
        } else if (33..=122).contains(&c) && (33..=123).contains(&sp) {
            p.course = Some(((c - 33) as f64 * 4.0) % 360.0);
            p.speed_kmh = Some((1.08f64.powi(sp as i32 - 33) - 1.0) * 1.852);
        }
    }
    true
}

/// A position after the data type (and timestamp): plain or compressed. Returns how many bytes it took.
fn position(s: &[u8], p: &mut Packet) -> Option<usize> {
    if s.first().is_some_and(|c| c.is_ascii_digit() || *c == b' ') {
        let (lat, lon, symbol, amb) = plain_position(s)?;
        (p.lat, p.lon, p.symbol, p.ambiguity_m) = (Some(lat), Some(lon), Some(symbol), amb);
        Some(19)
    } else if compressed_position(s, p) {
        Some(13)
    } else {
        None
    }
}

/// What follows a plain position: "ccc/sss" course and speed (or wind, for a weather station), "/A=aaaaaa" altitude.
fn comment_extras(c: &str, p: &mut Packet) -> String {
    let mut c = c.to_string();
    let b = c.as_bytes();
    if b.len() >= 7 && b[3] == b'/' && b[..3].iter().chain(&b[4..7]).all(|x| x.is_ascii_digit()) && p.course.is_none() {
        let (course, speed) = (digits(&b[..3]).unwrap_or(0.0), digits(&b[4..7]).unwrap_or(0.0));
        if p.symbol.as_deref().is_some_and(|s| s.ends_with('_')) {
            // a weather station: wind direction and speed (mph), then the weather fields
            let mut w = weather(&b[7..]);
            w.wind_dir = Some(course);
            w.wind_kmh = Some(speed * 1.609_344);
            let used = 7 + weather_len(&b[7..]);
            p.weather = Some(w);
            p.kind = "weather";
            c = c[used..].to_string();
        } else {
            if course > 0.0 {
                p.course = Some(course % 360.0);
            }
            p.speed_kmh = Some(speed * 1.852);
            c = c[7..].to_string();
        }
    }
    if let Some(i) = c.find("/A=") {
        if let Some(ft) = c.get(i + 3..i + 9).and_then(|s| s.parse::<f64>().ok()) {
            p.altitude_m = Some(ft * 0.3048);
            c.replace_range(i..i + 9, "");
        }
    }
    c.trim().to_string()
}

const WEATHER_FIELDS: [(u8, usize); 12] =
    [(b'c', 3), (b's', 3), (b'g', 3), (b't', 3), (b'r', 3), (b'p', 3), (b'P', 3), (b'h', 2), (b'b', 5), (b'L', 3), (b'l', 3), (b'#', 3)];

/// How many bytes of `s` are weather fields ("g012t041r000p000P000h85b10132").
fn weather_len(s: &[u8]) -> usize {
    let mut i = 0;
    while let Some(&(_, n)) = s.get(i).and_then(|c| WEATHER_FIELDS.iter().find(|(k, _)| k == c)) {
        if i + 1 + n > s.len() {
            break;
        }
        i += 1 + n;
    }
    i
}

fn weather(s: &[u8]) -> Weather {
    let mut w = Weather::default();
    let mut i = 0;
    let end = weather_len(s);
    while i < end {
        let (k, n) = *WEATHER_FIELDS.iter().find(|(k, _)| *k == s[i]).unwrap();
        let v = digits(&s[i + 1..i + 1 + n]);
        match (k, v) {
            (b'c', Some(v)) => w.wind_dir = Some(v),
            (b's', Some(v)) => w.wind_kmh = Some(v * 1.609_344),
            (b'g', Some(v)) => w.gust_kmh = Some(v * 1.609_344),
            (b't', Some(v)) => w.temp_c = Some(((v - 32.0) * 5.0 / 9.0 * 10.0).round() / 10.0),
            (b'r', Some(v)) => w.rain_1h_mm = Some(v * 0.254),
            (b'h', Some(v)) => w.humidity = Some(if v == 0.0 { 100.0 } else { v }),
            (b'b', Some(v)) => w.pressure_hpa = Some(v / 10.0),
            _ => {}
        }
        i += 1 + n;
    }
    w
}

/// Mic-E: the latitude (and N/S, W/E, longitude offset) hides in the destination address, the longitude, speed
/// and course in the first bytes of the information field.
fn mic_e(dest: &str, info: &[u8], p: &mut Packet) -> bool {
    let d = dest.split('-').next().unwrap_or("").as_bytes();
    if d.len() != 6 || info.len() < 9 {
        return false;
    }
    let mut lat_digits = [0u8; 6];
    for (k, &c) in d.iter().enumerate() {
        lat_digits[k] = match c {
            b'0'..=b'9' => c - b'0',
            b'A'..=b'J' => c - b'A',
            b'P'..=b'Y' => c - b'P',
            b'K' | b'L' | b'Z' => 0,
            _ => return false,
        };
    }
    let upper = |c: u8| (b'P'..=b'Z').contains(&c);
    let lat_deg = (lat_digits[0] * 10 + lat_digits[1]) as f64;
    let lat_min = (lat_digits[2] * 10 + lat_digits[3]) as f64 + (lat_digits[4] * 10 + lat_digits[5]) as f64 / 100.0;
    if lat_deg > 90.0 || lat_min >= 60.0 {
        return false;
    }
    let north = upper(d[3]);
    let plus100 = upper(d[4]);
    let west = upper(d[5]);
    let b = |i: usize| info[i] as i32 - 28;
    let mut lon_deg = b(1);
    if plus100 {
        lon_deg += 100;
    }
    if (180..=189).contains(&lon_deg) {
        lon_deg -= 80;
    } else if (190..=199).contains(&lon_deg) {
        lon_deg -= 190;
    }
    let mut lon_min = b(2);
    if lon_min >= 60 {
        lon_min -= 60;
    }
    let lon_hun = b(3);
    if !(0..=180).contains(&lon_deg) || !(0..60).contains(&lon_min) || !(0..100).contains(&lon_hun) {
        return false;
    }
    let (sp, dc, se) = (b(4), b(5), b(6));
    let mut speed = sp * 10 + dc / 10;
    let mut course = (dc % 10) * 100 + se;
    if speed >= 800 {
        speed -= 800;
    }
    if course >= 400 {
        course -= 400;
    }
    p.lat = Some((lat_deg + lat_min / 60.0) * if north { 1.0 } else { -1.0 });
    p.lon = Some((lon_deg as f64 + (lon_min as f64 + lon_hun as f64 / 100.0) / 60.0) * if west { -1.0 } else { 1.0 });
    if speed > 0 {
        p.speed_kmh = Some(speed as f64 * 1.852);
    }
    if (1..=360).contains(&course) {
        p.course = Some(course as f64 % 360.0);
    }
    p.symbol = Some(format!("{}{}", info[8] as char, info[7] as char));
    p.mic_e = true;
    // the rest: an optional radio type byte, a base-91 altitude ("xxx}", metres over -10 km), the comment and
    // the radio's suffix (aprs.org/aprs12/mic-e-types.txt)
    let mut rest = &info[9..];
    let kind = rest.first().copied().filter(|c| matches!(c, b'>' | b']' | b'`' | b'\''));
    if kind.is_some() {
        rest = &rest[1..];
    }
    if rest.len() >= 4 && rest[3] == b'}' {
        if let Some(v) = base91(&rest[..3]) {
            p.altitude_m = Some(v - 10_000.0);
            rest = &rest[4..];
        }
    }
    let n = rest.len();
    let (device, cut) = match (kind, rest.last(), n.checked_sub(2).map(|i| rest[i])) {
        (Some(b']'), Some(b'='), _) => (Some("Kenwood TM-D710"), 1),
        (Some(b']'), _, _) => (Some("Kenwood TM-D700"), 0),
        (Some(b'>'), Some(b'='), _) => (Some("Kenwood TH-D72"), 1),
        (Some(b'>'), Some(b'^'), _) => (Some("Kenwood TH-D74"), 1),
        (Some(b'>'), _, _) => (Some("Kenwood TH-D7A"), 0),
        (Some(b'`') | Some(b'\''), Some(_), Some(b'_')) => (Some("Yaesu"), 2),
        _ => (None, 0),
    };
    p.device = device;
    p.comment = text(&rest[..n - cut]);
    true
}

/// Reads an AX.25 frame as APRS.
pub fn parse(f: &Frame) -> Packet {
    let path = f.path.iter().map(|(c, h)| if *h { format!("{c}*") } else { c.clone() }).collect();
    let mut p = Packet { source: f.source.clone(), dest: f.dest.clone(), path, kind: "other", raw: text(&f.info), ..Default::default() };
    let info = &f.info[..];
    let Some(&dti) = info.first() else { return p };
    let body = &info[1..];
    match dti {
        b'!' | b'=' | b'/' | b'@' => {
            let s = if matches!(dti, b'/' | b'@') { body.get(7..).unwrap_or(&[]) } else { body };
            if let Some(n) = position(s, &mut p) {
                p.kind = "position";
                let c = text(&s[n..]);
                p.comment = comment_extras(&c, &mut p);
            }
        }
        b'`' | b'\'' => {
            if mic_e(&f.dest, info, &mut p) {
                p.kind = "position";
            }
        }
        b';' if body.len() >= 17 => {
            p.name = Some(text(&body[..9]));
            p.killed = body[9] == b'_';
            if let Some(n) = position(&body[17..], &mut p) {
                p.kind = "object";
                let c = text(&body[17 + n..]);
                p.comment = comment_extras(&c, &mut p);
            }
        }
        b')' => {
            if let Some(end) = body.iter().take(10).position(|&c| c == b'!' || c == b'_') {
                p.name = Some(text(&body[..end]));
                p.killed = body[end] == b'_';
                if let Some(n) = position(&body[end + 1..], &mut p) {
                    p.kind = "item";
                    let c = text(&body[end + 1 + n..]);
                    p.comment = comment_extras(&c, &mut p);
                }
            }
        }
        b'>' => {
            p.kind = "status";
            p.comment = text(body);
        }
        b':' if body.len() >= 10 && body[9] == b':' => {
            let to = text(&body[..9]);
            let mut msg = text(&body[10..]);
            if to.starts_with("BLN") || !msg.starts_with("ack") && !msg.starts_with("rej") {
                if let Some(i) = msg.rfind('{') {
                    msg.truncate(i);
                }
            }
            p.kind = if msg.starts_with("PARM.") || msg.starts_with("UNIT.") || msg.starts_with("EQNS.") || msg.starts_with("BITS.") { "telemetry" } else { "message" };
            p.message = Some(Message { to, text: msg.trim().to_string() });
        }
        b'_' => {
            // positionless weather: "_MMDDhhmm" then the fields
            let s = body.get(8..).unwrap_or(&[]);
            p.weather = Some(weather(s));
            p.kind = "weather";
            p.comment = text(&s[weather_len(s)..]);
        }
        b'T' if body.first() == Some(&b'#') => {
            p.kind = "telemetry";
            p.comment = text(body);
        }
        b'}' => {
            // third-party traffic (from the internet, or another network): the inner packet as text
            if let Some(inner) = from_text(body) {
                let mut q = parse(&inner);
                q.path.insert(0, format!("{}*", f.source));
                return q;
            }
        }
        _ => {}
    }
    p
}

/// A packet as text, "SRC>DEST,PATH:info": inside a third-party packet, and what LoRa APRS sends.
pub fn from_text(b: &[u8]) -> Option<Frame> {
    let colon = b.iter().position(|&c| c == b':')?;
    let head = std::str::from_utf8(&b[..colon]).ok()?;
    let (source, rest) = head.split_once('>')?;
    let mut parts = rest.split(',');
    let dest = parts.next()?.to_string();
    let path = parts.map(|s| (s.trim_end_matches('*').to_string(), s.ends_with('*'))).collect();
    Some(Frame { dest, source: source.to_string(), path, info: b[colon + 1..].to_vec() })
}

/// A short English name for common APRS symbols (the app names them itself, in its language, from the code).
pub fn symbol_label(symbol: &str) -> Option<&'static str> {
    let b = symbol.as_bytes();
    if b.len() != 2 {
        return None;
    }
    let primary = b[0] == b'/';
    Some(match (primary, b[1]) {
        (_, b'#') => "digipeater",
        (false, b'&') => "internet gateway (I-gate)",
        (true, b'&') => "HF gateway",
        (_, b'_') => "weather station",
        (_, b'-') => "home",
        (_, b'>') => "car",
        (true, b'[') => "pedestrian",
        (true, b'b') => "bicycle",
        (true, b'<') => "motorcycle",
        (true, b'k') | (true, b'u') => "truck",
        (true, b'v') => "van",
        (true, b'j') => "off-road vehicle",
        (true, b'R') => "camper",
        (true, b'U') => "bus",
        (true, b'a') => "ambulance",
        (true, b'f') => "fire engine",
        (true, b'O') => "balloon",
        (true, b'\'') => "light aircraft",
        (true, b'^') => "aircraft",
        (true, b'X') => "helicopter",
        (true, b's') => "boat",
        (true, b'Y') => "yacht",
        (true, b'y') => "directional antenna",
        (true, b'l') => "laptop",
        (true, b'$') => "phone",
        _ => return None,
    })
}

// ---------- stations ----------

#[derive(Clone, Debug, Serialize)]
pub struct Station {
    /// The callsign, or an object's or item's name.
    pub call: String,
    /// Who reports an object or item.
    pub by: Option<String>,
    pub kind: &'static str,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub ambiguity_m: Option<f64>,
    pub symbol: Option<String>,
    pub symbol_label: Option<&'static str>,
    pub course: Option<f64>,
    pub speed_kmh: Option<f64>,
    pub altitude_m: Option<f64>,
    pub comment: String,
    pub status: Option<String>,
    pub weather: Option<Weather>,
    /// The last path it came by.
    pub path: Vec<String>,
    /// Some copy came straight from it, not through a digipeater.
    pub direct: bool,
    pub packets: u32,
    pub first_s: f64,
    pub last_s: f64,
    pub trail: Vec<(f64, f64)>,
    pub killed: bool,
    pub device: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Heard {
    pub t: f64,
    pub packet: Packet,
}

#[derive(Default)]
pub struct Stations {
    pub list: Vec<Station>,
    pub log: VecDeque<Heard>,
    pub packets: u64,
}

const LOG_KEEP: usize = 80;
const TRAIL_KEEP: usize = 50;

impl Stations {
    pub fn add(&mut self, p: Packet, t: f64) {
        self.packets += 1;
        // no digipeater marked as passed: heard straight from the sender
        let direct = !p.path.iter().any(|h| h.ends_with('*'));
        let (call, by) = match &p.name {
            Some(n) if matches!(p.kind, "object" | "item") => (n.clone(), Some(p.source.clone())),
            _ => (p.source.clone(), None),
        };
        let i = match self.list.iter().position(|s| s.call == call) {
            Some(i) => i,
            None => {
                self.list.push(Station {
                    call,
                    by,
                    kind: "other",
                    lat: None,
                    lon: None,
                    ambiguity_m: None,
                    symbol: None,
                    symbol_label: None,
                    course: None,
                    speed_kmh: None,
                    altitude_m: None,
                    comment: String::new(),
                    status: None,
                    weather: None,
                    path: Vec::new(),
                    direct: false,
                    packets: 0,
                    first_s: t,
                    last_s: t,
                    trail: Vec::new(),
                    killed: false,
                    device: None,
                });
                self.list.len() - 1
            }
        };
        let s = &mut self.list[i];
        s.packets += 1;
        s.last_s = t;
        s.direct |= direct;
        s.path = p.path.clone();
        if p.kind != "other" && p.kind != "message" && p.kind != "telemetry" || s.kind == "other" {
            if !(p.kind == "status" && s.kind != "other") {
                s.kind = p.kind;
            }
        }
        if let (Some(lat), Some(lon)) = (p.lat, p.lon) {
            if s.trail.last() != Some(&(lat, lon)) {
                s.trail.push((lat, lon));
                if s.trail.len() > TRAIL_KEEP {
                    s.trail.remove(0);
                }
            }
            (s.lat, s.lon, s.ambiguity_m) = (Some(lat), Some(lon), p.ambiguity_m);
            (s.course, s.speed_kmh) = (p.course, p.speed_kmh);
            if p.altitude_m.is_some() {
                s.altitude_m = p.altitude_m;
            }
            if let Some(sym) = &p.symbol {
                s.symbol_label = symbol_label(sym);
                s.symbol = Some(sym.clone());
            }
            s.killed = p.killed;
        }
        if p.weather.is_some() {
            s.weather = p.weather.clone();
        }
        if p.device.is_some() {
            s.device = p.device;
        }
        if p.kind == "status" {
            s.status = Some(p.comment.clone());
        } else if !p.comment.is_empty() && p.kind != "telemetry" {
            s.comment = p.comment.clone();
        }
        self.log.push_back(Heard { t, packet: p });
        if self.log.len() > LOG_KEEP {
            self.log.pop_front();
        }
    }

    /// Stations heard within `max_age_s`, most recent first.
    pub fn recent(&self, now: f64, max_age_s: f64) -> Vec<Station> {
        let mut v: Vec<Station> = self.list.iter().filter(|s| now - s.last_s <= max_age_s).cloned().collect();
        v.sort_by(|a, b| b.last_s.total_cmp(&a.last_s));
        v
    }
}

/// The whole chain: IQ around the APRS channel in, stations out.
pub struct Listener {
    rx: Receiver,
    demod: Demodulator,
    fs: f64,
    samples: u64,
    pub stations: Stations,
}

impl Listener {
    /// IQ at `fs`, the channel `offset_hz` from the tuned frequency.
    pub fn new(fs: f64, offset_hz: f64) -> Self {
        let rx = Receiver::new(fs, offset_hz, Mode::Nfm, CHANNEL_HZ, Squelch::Off);
        let demod = Demodulator::new(rx.audio_rate);
        Self { rx, demod, fs, samples: 0, stations: Stations::default() }
    }

    /// Returns how many frames this block completed.
    pub fn push(&mut self, iq: &[Complex32]) -> usize {
        self.samples += iq.len() as u64;
        let audio = self.rx.process(iq);
        let frames = self.demod.push(&audio);
        let t = self.seconds();
        let mut n = 0;
        for f in frames {
            if let Some(fr) = parse_frame(&f) {
                self.stations.add(parse(&fr), t);
                n += 1;
            }
        }
        n
    }

    pub fn seconds(&self) -> f64 {
        self.samples as f64 / self.fs
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The levels (true = mark) a frame goes out as: flags, the bytes LSB first with stuffing, flags, all in NRZI.
pub fn nrzi_levels(frame_with_fcs: &[u8], lead_flags: usize, tail_flags: usize) -> Vec<bool> {
    let mut bits = Vec::new();
    let flag = |bits: &mut Vec<bool>| (0..8).for_each(|k| bits.push((0x7E >> k) & 1 != 0));
    (0..lead_flags).for_each(|_| flag(&mut bits));
    let mut ones = 0;
    for &b in frame_with_fcs {
        for k in 0..8 {
            let bit = (b >> k) & 1 != 0;
            bits.push(bit);
            ones = if bit { ones + 1 } else { 0 };
            if ones == 5 {
                bits.push(false);
                ones = 0;
            }
        }
    }
    (0..tail_flags).for_each(|_| flag(&mut bits));
    let mut level = true;
    bits.iter()
        .map(|&b| {
            if !b {
                level = !level;
            }
            level
        })
        .collect()
}

/// Bell 202 audio for the levels at `rate`, phase-continuous, with the space tone `space_gain` times the mark's.
pub fn afsk(levels: &[bool], rate: f64, space_gain: f32) -> Vec<f32> {
    let n = (levels.len() as f64 * rate / BAUD).ceil() as usize;
    let mut phase = 0f64;
    (0..n)
        .map(|i| {
            let mark = levels[((i as f64 * BAUD / rate) as usize).min(levels.len() - 1)];
            phase += 2.0 * std::f64::consts::PI * if mark { MARK_HZ } else { SPACE_HZ } / rate;
            phase.sin() as f32 * if mark { 1.0 } else { space_gain }
        })
        .collect()
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) - 0.5
    }

    fn gauss(&mut self) -> f32 {
        (0..4).map(|_| self.next()).sum::<f32>() * 1.7
    }
}

/// A transmission as complex baseband at `fs`: carrier keyed for the packet (with a short lead), FM with
/// `deviation_hz` per unit of audio, at `offset_hz`.
pub fn fm_burst(audio_rate: f64, audio: &[f32], fs: f64, offset_hz: f64, deviation_hz: f64, amplitude: f32) -> Vec<Complex32> {
    let n = (audio.len() as f64 * fs / audio_rate) as usize;
    let mut phase = 0f64;
    (0..n)
        .map(|i| {
            let a = audio[((i as f64 * audio_rate / fs) as usize).min(audio.len() - 1)] as f64;
            phase += 2.0 * std::f64::consts::PI * (offset_hz + deviation_hz * a) / fs;
            Complex32::from_polar(amplitude, phase as f32)
        })
        .collect()
}

/// A packet on the air: `lead_s` of carrier with flags, the frame, a couple of flags.
pub fn synth_packet(f: &Frame, fs: f64, offset_hz: f64, amplitude: f32, space_gain: f32) -> Vec<Complex32> {
    let levels = nrzi_levels(&encode_frame(f), 40, 3);
    let rate = 48_000.0;
    fm_burst(rate, &afsk(&levels, rate, space_gain), fs, offset_hz, 3_000.0, amplitude)
}

/// Mic-E for (lat, lon), speed in knots and course: the destination address and the first 9 info bytes.
pub fn mic_e_encode(lat: f64, lon: f64, speed_kn: u32, course: u32, symbol: (u8, u8)) -> (String, Vec<u8>) {
    let la = lat.abs();
    let deg = la.floor() as u32;
    let min = ((la - deg as f64) * 60.0 * 100.0).round() as u32;
    let d = [deg / 10, deg % 10, min / 1000, min / 100 % 10, min / 10 % 10, min % 10];
    let lo = lon.abs();
    let lon_deg = lo.floor() as u32;
    let lon_min = ((lo - lon_deg as f64) * 60.0 * 100.0).round() as u32;
    let plus100 = lon_deg >= 100 || lon_deg < 10;
    let dest: String = (0..6)
        .map(|k| {
            // message bits standard (1,1,1) in A,B,C positions: P-Y; the rest by N/S, +100, W/E
            let upper = match k {
                0..=2 => true,
                3 => lat >= 0.0,
                4 => plus100,
                _ => lon < 0.0,
            };
            (if upper { b'P' } else { b'0' } + d[k] as u8) as char
        })
        .collect();
    let deg_byte = if lon_deg < 10 {
        lon_deg + 90
    } else if lon_deg < 100 {
        lon_deg
    } else if lon_deg < 110 {
        lon_deg + 80 - 100
    } else {
        lon_deg - 100
    };
    let mm = lon_min / 100;
    let mm = if mm < 10 { mm + 60 } else { mm };
    let info = vec![
        b'`',
        (deg_byte + 28) as u8,
        (mm + 28) as u8,
        (lon_min % 100 + 28) as u8,
        (speed_kn / 10 + 28) as u8,
        ((speed_kn % 10) * 10 + course / 100 + 28) as u8,
        (course % 100 + 28) as u8,
        symbol.1,
        symbol.0,
    ];
    (dest, info)
}

/// The demo's stations around (lat, lon): a digipeater, a home station, a weather station, a car in Mic-E and an
/// object.
pub fn demo_frames(lat: f64, lon: f64, t: f64) -> Vec<Frame> {
    let fmt = |lat: f64, lon: f64, table: char, code: char| {
        let (la, lo) = (lat.abs(), lon.abs());
        let (lad, lod) = (la.floor(), lo.floor());
        format!(
            "{:02}{:05.2}{}{table}{:03}{:05.2}{}{code}",
            lad as u32,
            (la - lad) * 60.0,
            if lat >= 0.0 { 'N' } else { 'S' },
            lod as u32,
            (lo - lod) * 60.0,
            if lon >= 0.0 { 'E' } else { 'W' }
        )
    };
    let frame = |src: &str, dest: &str, path: &[(&str, bool)], info: String| Frame {
        dest: dest.into(),
        source: src.into(),
        path: path.iter().map(|(c, h)| (c.to_string(), *h)).collect(),
        info: info.into_bytes(),
    };
    // the car drives east at ~50 km/h
    let car = (lat - 0.025, lon - 0.06 + (t % 600.0) * 0.000_19);
    let (dest, mut info) = mic_e_encode(car.0, car.1, 27, 90, (b'/', b'>'));
    info.extend_from_slice(b"]Mobile demo=");
    vec![
        frame("DEMODG-10", "APDW16", &[("WIDE2-1", false)], format!("!{}PHG5130 Digi demo", fmt(lat + 0.081, lon + 0.052, 'S', '#'))),
        frame("DEMO-1", "APRS", &[("DEMODG-10", true), ("WIDE2", false)], format!("={}Home station demo", fmt(lat + 0.012, lon - 0.025, '/', '-'))),
        frame(
            "DEMOWX",
            "APRS",
            &[("WIDE1-1", false)],
            format!("@031200z{}090/005g012t041r000p000P000h85b10132 Weather demo", fmt(lat - 0.035, lon + 0.04, '/', '_')),
        ),
        Frame { dest, source: "DEMO-9".into(), path: vec![("DEMODG-10".into(), true), ("WIDE2-1".into(), false)], info },
        frame("DEMO-1", "APRS", &[], format!(";DEMOMEET *031200z{}Demo meeting, Saturday 10:00", fmt(lat + 0.03, lon + 0.035, '/', 'E'))),
        frame("DEMO-1", "APRS", &[], ">Listening on 144.800 MHz".into()),
    ]
}

/// `seconds` of the demo channel starting `t0` seconds in, as cs8 at `fs` with the channel `offset_hz` from the
/// centre: one packet every 5 s, cycling through the demo stations, in light noise.
pub fn synth_capture(lat: f64, lon: f64, t0: f64, seconds: f64, fs: f64, offset_hz: f64, seed: u64) -> Vec<u8> {
    const EVERY: f64 = 5.0;
    let n = (seconds * fs) as usize;
    let mut y = vec![Complex32::new(0.0, 0.0); n];
    let first = ((t0 - 2.0) / EVERY).floor().max(0.0) as u64;
    let last = ((t0 + seconds) / EVERY).floor() as u64;
    for k in first..=last {
        let start = k as f64 * EVERY;
        let frames = demo_frames(lat, lon, start);
        let f = &frames[k as usize % frames.len()];
        let gain = [0.7, 1.0, 1.4][k as usize % 3];
        let burst = synth_packet(f, fs, offset_hz, 0.3, gain);
        let at = ((start - t0) * fs).round() as i64;
        for (i, v) in burst.iter().enumerate() {
            let j = at + i as i64;
            if j >= 0 && (j as usize) < n {
                y[j as usize] += *v;
            }
        }
    }
    let mut g = Lcg(seed ^ 0xA9);
    y.iter()
        .flat_map(|v| {
            let (re, im) = (v.re + 0.02 * g.gauss(), v.im + 0.02 * g.gauss());
            [(re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]
        })
        .collect()
}

/// Moves complex samples by `offset_hz` (for tests that build a capture by hand).
pub fn shift(x: &mut [Complex32], offset_hz: f64, fs: f64) {
    Mixer::new(-offset_hz, fs).process(x);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(src: &str, dest: &str, path: &[(&str, bool)], info: &[u8]) -> Frame {
        Frame { dest: dest.into(), source: src.into(), path: path.iter().map(|(c, h)| (c.to_string(), *h)).collect(), info: info.to_vec() }
    }

    #[test]
    fn fcs_is_crc16_x25() {
        assert_eq!(fcs(b"123456789"), 0x906E);
    }

    #[test]
    fn frames_round_trip() {
        let f = frame("SP9ABC-9", "APRS", &[("SR9DIG-2", true), ("WIDE2-1", false)], b"!4903.50N/07201.75W-Test");
        let bytes = encode_frame(&f);
        let n = bytes.len();
        assert_eq!(fcs(&bytes[..n - 2]), u16::from_le_bytes([bytes[n - 2], bytes[n - 1]]));
        assert_eq!(parse_frame(&bytes[..n - 2]), Some(f));
    }

    #[test]
    fn hdlc_takes_back_what_was_sent() {
        // a frame full of 0x7E and 0xFF bytes needs a lot of stuffing
        let f = frame("TEST", "APZ", &[], &[0x7E, 0xFF, 0xFF, 0x7C, 0x3F, b'x']);
        let levels = nrzi_levels(&encode_frame(&f), 3, 2);
        let mut h = Hdlc::default();
        let mut last = true;
        let mut got = Vec::new();
        for l in levels {
            let bit = l == last;
            last = l;
            got.extend(h.push(bit));
        }
        assert_eq!(got.len(), 1);
        assert_eq!(parse_frame(&got[0]), Some(f));
    }

    #[test]
    fn plain_compressed_and_mic_e_positions() {
        // aprs101.pdf's examples
        let p = parse(&frame("A", "APRS", &[], b"!4903.50N/07201.75W-Test 001234"));
        assert_eq!(p.kind, "position");
        assert!((p.lat.unwrap() - (49.0 + 3.5 / 60.0)).abs() < 1e-9 && (p.lon.unwrap() + 72.0 + 1.75 / 60.0).abs() < 1e-9);
        assert_eq!((p.symbol.as_deref(), p.comment.as_str()), (Some("/-"), "Test 001234"));
        let c = parse(&frame("A", "APRS", &[], b"=/5L!!<*e7>7P["));
        assert!((c.lat.unwrap() - 49.5).abs() < 1e-5 && (c.lon.unwrap() + 72.75).abs() < 1e-5, "{c:?}");
        assert_eq!(c.course, Some(88.0));
        assert!((c.speed_kmh.unwrap() / 1.852 - 36.2).abs() < 0.1);
        // Mic-E: "S32U6T" is 33°25.64' N, west, no longitude offset
        let mut m = Packet::default();
        assert!(mic_e("S32U6T", b"`(_fn\"Oj/", &mut m));
        assert!((m.lat.unwrap() - (33.0 + 25.64 / 60.0)).abs() < 1e-9);
        assert!(m.lon.unwrap() < 0.0);
        // our encoder and decoder agree, both hemispheres and longitudes under 10 and over 100
        for (lat, lon) in [(52.2297, 21.0122), (-33.8688, 151.2093), (51.5072, -0.1276), (40.7128, -74.006)] {
            let (dest, info) = mic_e_encode(lat, lon, 54, 271, (b'/', b'>'));
            let p = parse(&frame("A", &dest, &[], &info));
            assert_eq!(p.kind, "position", "{dest}");
            assert!((p.lat.unwrap() - lat).abs() < 2e-4 && (p.lon.unwrap() - lon).abs() < 2e-4, "{lat} {lon}: {p:?}");
            assert_eq!(p.course, Some(271.0));
            assert!((p.speed_kmh.unwrap() - 54.0 * 1.852).abs() < 1e-9);
            assert_eq!(p.symbol.as_deref(), Some("/>"));
        }
    }

    #[test]
    fn ambiguity_weather_objects_messages() {
        let p = parse(&frame("A", "APRS", &[], b"!49  .  N/072  .  W-"));
        assert!((p.lat.unwrap() - (49.0 + 5.0 / 60.0)).abs() < 1e-9, "{p:?}");
        assert_eq!(p.ambiguity_m, Some(5.0 * 1852.0));
        let w = parse(&frame("A", "APRS", &[], b"@092345z4903.50N/07201.75W_220/004g005t077r000p000P000h50b09900wRSW"));
        assert_eq!(w.kind, "weather");
        let wx = w.weather.unwrap();
        assert_eq!((wx.wind_dir, wx.temp_c, wx.humidity, wx.pressure_hpa), (Some(220.0), Some(25.0), Some(50.0), Some(990.0)));
        assert_eq!(w.comment, "wRSW");
        let o = parse(&frame("A", "APRS", &[], b";LEADER   *092345z4903.50N/07201.75W>088/036"));
        assert_eq!((o.kind, o.name.as_deref(), o.course), ("object", Some("LEADER"), Some(88.0)));
        let m = parse(&frame("A", "APRS", &[], b":SP9ABC-9 :Czesc{042"));
        assert_eq!(m.message, Some(Message { to: "SP9ABC-9".into(), text: "Czesc".into() }));
        let s = parse(&frame("A", "APRS", &[], b">Net Control Center"));
        assert_eq!((s.kind, s.comment.as_str()), ("status", "Net Control Center"));
        let t = parse(&frame("IGATE", "APRS", &[], b"}SP9X>APRS,TCPIP,IGATE*:!4903.50N/07201.75W-"));
        assert_eq!((t.source.as_str(), t.kind), ("SP9X", "position"));
        let alt = parse(&frame("A", "APRS", &[], b"!4903.50N/07201.75WO/A=001234 balon"));
        assert!((alt.altitude_m.unwrap() - 1234.0 * 0.3048).abs() < 1e-9 && alt.comment == "balon");
    }

    #[test]
    fn afsk_from_audio_with_either_tilt() {
        let f = frame("SP9ABC-9", "APRS", &[("WIDE1-1", false)], b"!4903.50N/07201.75W-Test pakietu");
        for gain in [0.5, 1.0, 1.9] {
            let rate = 24_000.0;
            let audio = afsk(&nrzi_levels(&encode_frame(&f), 30, 3), rate, gain);
            let mut d = Demodulator::new(rate);
            let got = d.push(&audio);
            assert_eq!(got.len(), 1, "space gain {gain}");
            assert_eq!(parse_frame(&got[0]).as_ref(), Some(&f));
        }
    }

    #[test]
    fn packets_through_the_radio_chain() {
        let fs = 2_000_000.0;
        let offset = 300e3;
        let mut x = vec![Complex32::new(0.0, 0.0); (fs * 0.3) as usize];
        let frames = demo_frames(50.1, 18.5, 0.0);
        for (k, f) in frames.iter().enumerate() {
            x.extend(synth_packet(f, fs, offset, 0.2, [0.6, 1.0, 1.6][k % 3]));
            x.extend(vec![Complex32::new(0.0, 0.0); (fs * 0.2) as usize]);
        }
        let mut g = Lcg(5);
        for v in x.iter_mut() {
            *v += Complex32::new(0.03 * g.gauss(), 0.03 * g.gauss());
        }
        let mut l = Listener::new(fs, offset);
        for chunk in x.chunks(262_144) {
            l.push(chunk);
        }
        let st = &l.stations;
        assert_eq!(st.packets as usize, frames.len());
        let calls: Vec<&str> = st.list.iter().map(|s| s.call.as_str()).collect();
        assert_eq!(calls, ["DEMODG-10", "DEMO-1", "DEMOWX", "DEMO-9", "DEMOMEET"]);
        let car = st.list.iter().find(|s| s.call == "DEMO-9").unwrap();
        assert!((car.lat.unwrap() - (50.1 - 0.025)).abs() < 1e-3 && (car.lon.unwrap() - (18.5 - 0.06)).abs() < 1e-3);
        assert_eq!(car.symbol_label, Some("car"));
        assert_eq!((car.comment.as_str(), car.device), ("Mobile demo", Some("Kenwood TM-D710")));
        assert!(!car.direct);
        let home = st.list.iter().find(|s| s.call == "DEMO-1").unwrap();
        assert_eq!(home.status.as_deref(), Some("Listening on 144.800 MHz"));
        assert!(home.direct, "the status came straight");
        let wx = st.list.iter().find(|s| s.call == "DEMOWX").unwrap();
        assert_eq!(wx.weather.as_ref().unwrap().temp_c, Some(5.0));
        let obj = st.list.iter().find(|s| s.call == "DEMOMEET").unwrap();
        assert_eq!((obj.kind, obj.by.as_deref()), ("object", Some("DEMO-1")));
    }

    #[test]
    fn demo_capture_decodes_across_chunks() {
        let (fs, offset) = (2_000_000.0, 300e3);
        let mut l = Listener::new(fs, offset);
        let mut t = 0.0;
        while t < 31.0 {
            let cs8 = synth_capture(50.1, 18.5, t, 0.5, fs, offset, t as u64);
            l.push(&crate::filter::cs8_to_complex(&cs8));
            t += 0.5;
        }
        // packets start at 0, 5, ..., 30 s and each is over within a second: seven
        assert_eq!(l.stations.packets, 7);
    }
}

#[cfg(test)]
mod probe {
    use super::*;

    #[test]
    #[ignore]
    fn sensitivity() {
        let fs = 2_000_000.0;
        let offset = 300e3;
        let frames = demo_frames(50.1, 18.5, 0.0);
        for snr_db in [20.0, 15.0, 12.0, 10.0, 8.0, 6.0] {
            let a = 0.2f32;
            // channel SNR over 16 kHz from the noise spread over fs
            let sigma = (a * a / (10f32.powf(snr_db / 10.0) * 2.0 * 16e3 / fs as f32)).sqrt() / 0.98;
            let mut ok = 0;
            let mut total = 0;
            for rep in 0..4 {
                let mut x = vec![Complex32::new(0.0, 0.0); (fs * 0.2) as usize];
                for (k, f) in frames.iter().enumerate() {
                    x.extend(synth_packet(f, fs, offset, a, [0.6, 1.0, 1.6][(k + rep) % 3]));
                    x.extend(vec![Complex32::new(0.0, 0.0); (fs * 0.1) as usize]);
                    total += 1;
                }
                let mut g = Lcg(rep as u64 + 11);
                for v in x.iter_mut() {
                    *v = Complex32::new(v.re + sigma * g.gauss(), v.im + sigma * g.gauss()) * 0.5;
                }
                let mut l = Listener::new(fs, offset);
                for chunk in x.chunks(262_144) {
                    l.push(chunk);
                }
                ok += l.stations.packets;
            }
            println!("SNR {snr_db:>4} dB: {ok}/{total}");
        }
    }
}
