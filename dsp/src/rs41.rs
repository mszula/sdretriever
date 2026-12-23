//! Vaisala RS41 radiosondes (400–406 MHz): the weather balloons national services launch twice a day. GFSK at
//! 4800 bit/s (±2.4 kHz), one 320-byte frame a second (518 with extra sensors): an 8-byte header, Reed–Solomon
//! parity, then blocks of [id, length, data, CRC-16] (status with the serial number, measurements, GPS time,
//! GPS position and velocity in ECEF). Everything after the header's first bytes is XOR-ed with a 64-byte mask.
//! Constants as rs1729's rs41mod (radiosonde_auto_rx) uses them; the mask's start reproduces the header.
//!
//! The FM discriminator's output through a one-bit average, the 64-bit header found by correlation (either
//! polarity), bits read at the header's pace, bytes LSB first, the mask removed, each block's CRC checked.

use rustfft::num_complex::Complex32;

use crate::sonde::{Fix, Frame, air_temperature, demo_flight, fm};

pub const BAUD: f64 = 4800.0;
/// The header as it goes on air (before the mask is removed).
const HEADER_AIR: [u8; 8] = [0x10, 0xB6, 0xCA, 0x11, 0x22, 0x96, 0x12, 0xF8];
const MASK: [u8; 64] = [
    0x96, 0x83, 0x3E, 0x51, 0xB1, 0x49, 0x08, 0x98, 0x32, 0x05, 0x59, 0x0E, 0xF9, 0x44, 0xC6, 0x26, 0x21, 0x60, 0xC2, 0xEA, 0x79, 0x5D,
    0x6D, 0xA1, 0x54, 0x69, 0x47, 0x0C, 0xDC, 0xE8, 0x5C, 0xF1, 0xF7, 0x76, 0x82, 0x7F, 0x07, 0x99, 0xA2, 0x2C, 0x93, 0x7C, 0x30, 0x63,
    0xF5, 0x10, 0x2E, 0x61, 0xD0, 0xBC, 0xB4, 0xB6, 0x06, 0xAA, 0xF4, 0x23, 0x78, 0x6E, 0x3B, 0xAE, 0xBF, 0x7B, 0x4C, 0xC1,
];
const FRAME_STD: usize = 320;
const FRAME_EXT: usize = 518;
const FRAME_TYPE_AT: usize = 0x38;
const BLOCKS_AT: usize = 0x39;

fn header_bits() -> Vec<f32> {
    HEADER_AIR.iter().flat_map(|&b| (0..8).map(move |i| if (b >> i) & 1 == 1 { 1.0 } else { -1.0 })).collect()
}

/// CRC-CCITT (0x1021) starting at 0xFFFF, as the RS41's blocks use.
fn crc16(d: &[u8]) -> u16 {
    let mut c = 0xFFFFu16;
    for &b in d {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
        }
    }
    c
}

/// WGS-84 latitude, longitude (degrees) and height (m) of an ECEF position (m), Bowring's method.
pub fn ecef_to_geodetic(x: f64, y: f64, z: f64) -> (f64, f64, f64) {
    let a = 6_378_137.0;
    let f = 1.0 / 298.257_223_563;
    let b = a * (1.0 - f);
    let e2 = f * (2.0 - f);
    let ep2 = (a * a - b * b) / (b * b);
    let p = x.hypot(y);
    let th = (z * a).atan2(p * b);
    let lat = (z + ep2 * b * th.sin().powi(3)).atan2(p - e2 * a * th.cos().powi(3));
    let lon = y.atan2(x);
    let n = a / (1.0 - e2 * lat.sin().powi(2)).sqrt();
    let h = p / lat.cos() - n;
    (lat.to_degrees(), lon.to_degrees(), h)
}

/// The factory's measurements of one sonde, which its frames carry in turns: 51 pieces of 16 octets. The layout and
/// the formulas are those rs1729's rs41mod.c found (RS, radiosonde_auto_rx); the code is our own.
struct Calibration {
    serial: String,
    /// A bit for each piece received.
    have: u64,
    data: [u8; PIECES * 16],
}

const PIECES: usize = 51;

impl Default for Calibration {
    fn default() -> Self {
        Self { serial: String::new(), have: 0, data: [0; PIECES * 16] }
    }
}

impl Calibration {
    fn piece(&mut self, serial: &str, n: usize, octets: &[u8]) {
        if self.serial != serial {
            *self = Self { serial: serial.to_string(), ..Default::default() };
        }
        if n < PIECES {
            self.data[16 * n..16 * n + 16].copy_from_slice(octets);
            self.have |= 1 << n;
        }
    }

    /// Whether the octets `at` are there.
    fn has(&self, at: std::ops::Range<usize>) -> bool {
        (at.start / 16..=(at.end - 1) / 16).all(|n| self.have >> n & 1 == 1)
    }

    /// The `i`th number of a row that starts at octet `at`.
    fn number(&self, at: usize, i: usize) -> f64 {
        let b = &self.data[at + 4 * i..];
        f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64
    }

    /// °C from a platinum resistor's count, between the counts of two resistors known (at octets 61 and 65).
    /// `curve`: where its polynomial starts; its own three corrections follow.
    fn temperature(&self, m: &[f64], curve: usize) -> Option<f64> {
        if !self.has(61..69) || !self.has(curve..curve + 24) {
            return None;
        }
        let (r1, r2) = (self.number(61, 0), self.number(61, 1));
        let ohms = r1 + (m[0] - m[1]) / (m[2] - m[1]) * (r2 - r1);
        let r = ohms * self.number(curve, 3);
        let c = self.number(curve, 0) + r * (self.number(curve, 1) + r * self.number(curve, 2));
        air_temperature((c + self.number(curve, 4)) * (1.0 + self.number(curve, 5)))
    }

    /// The air's temperature and relative humidity from the counts of a measurement block. The humidity sensor is a
    /// heated capacitor with a thermometer of its own, so its reading is brought to the air's temperature.
    fn air(&self, m: &[f64; 9], alt_m: Option<f64>) -> (Option<f64>, Option<f64>) {
        let Some(air) = self.temperature(&m[..3], CURVE) else { return (None, None) };
        let humidity = || {
            let sensor = self.temperature(&m[6..], CURVE_HUMIDITY)?;
            if !self.has(69..77) || !self.has(117..293) || !self.has(678..746) {
                return None;
            }
            let (c1, c2) = (self.number(69, 0), self.number(69, 1));
            let farads = c1 + (m[3] - m[4]) / (m[5] - m[4]) * (c2 - c1);
            let mut c = (farads / self.number(117, 0) - 1.0) * self.number(117, 1);
            let warmth = (sensor - 20.0) / 180.0;
            let row = |at: usize, n: usize| (0..n).rev().fold(0.0, |s, i| s * warmth + self.number(at, i));
            if let Some(alt) = alt_m {
                let bar = pressure_hpa(alt) / 1000.0;
                let off: f64 = (0..3)
                    .map(|j| {
                        let k = self.number(678, j);
                        k * (bar / (1.0 + k * bar) - c.powi(j as i32) / (1.0 + k)) * row(698 + 16 * j, 4)
                    })
                    .sum();
                c -= off;
            }
            let mut h = (0..7).rev().fold(0.0, |s, j| s * c + row(125 + 24 * j, 6));
            if alt_m.is_none() && air < -40.0 {
                h += (air + 40.0) / 12.0;
            }
            let h = h * saturation_pa(sensor) / saturation_pa(air);
            // a little over or under is the sensor's error, far out is no reading
            (-20.0..=130.0).contains(&h).then_some(h.clamp(0.0, 100.0))
        };
        (Some(air), humidity())
    }
}

/// Where the two thermometers' numbers start.
const CURVE: usize = 77;
const CURVE_HUMIDITY: usize = 293;

/// The pressure of water vapour that saturates air at `c` °C, Pa (Hyland and Wexler).
fn saturation_pa(c: f64) -> f64 {
    let t = c + 273.15;
    (-5800.2206 / t + 1.3914993 + 6.5459673 * t.ln() + t * (-4.8640239e-2 + t * (4.1764768e-5 - t * 1.4452093e-8))).exp()
}

/// The standard atmosphere's pressure at a height.
fn pressure_hpa(alt: f64) -> f64 {
    match alt {
        ..11_000.0 => 1013.25 * (1.0 - 2.25577e-5 * alt).powf(5.25588),
        ..20_000.0 => 226.32 * (-(alt - 11_000.0) / 6341.6).exp(),
        ..32_000.0 => 54.749 * (1.0 + (alt - 20_000.0) / 216_650.0).powf(-34.1632),
        _ => 8.68 * (1.0 + 0.0028 * (alt - 32_000.0) / 228.65).powf(-12.2011),
    }
}

/// Reads a descrambled frame's blocks; what it says of the sonde's calibration goes to `cal`.
fn parse(f: &[u8], cal: &mut Calibration) -> Option<Frame> {
    let mut out = Frame { kind: "RS41", extended: f.get(FRAME_TYPE_AT) == Some(&0xF0), ..Default::default() };
    let mut pos = BLOCKS_AT;
    let mut have_status = false;
    let mut counts = None;
    while pos + 4 <= f.len() {
        let (id, len) = (f[pos], f[pos + 1] as usize);
        let end = pos + 2 + len;
        if end + 2 > f.len() || len == 0 {
            break;
        }
        out.blocks += 1;
        let d = &f[pos + 2..end];
        if crc16(d) == u16::from_le_bytes([f[end], f[end + 1]]) {
            out.blocks_ok += 1;
            match id {
                0x79 if len >= 10 => {
                    out.frame = u16::from_le_bytes([d[0], d[1]]);
                    out.serial = d[2..10].iter().map(|&c| if c.is_ascii_alphanumeric() { c as char } else { '?' }).collect();
                    have_status = true;
                    if len >= 40 {
                        cal.piece(&out.serial, d[23] as usize, &d[24..40]);
                    }
                }
                0x7A if len >= 27 => {
                    counts = Some(std::array::from_fn(|i| u32::from_le_bytes([d[3 * i], d[3 * i + 1], d[3 * i + 2], 0]) as f64));
                }
                0x7C if len >= 6 => {
                    let week = u16::from_le_bytes([d[0], d[1]]) as f64;
                    let tow = u32::from_le_bytes([d[2], d[3], d[4], d[5]]) as f64;
                    // GPS epoch 1980-01-06, 18 leap seconds behind UTC since 2017
                    out.gps_time_ms = Some(315_964_800_000.0 + week * 604_800_000.0 + tow - 18_000.0);
                }
                0x7B if len >= 21 => {
                    let i32le = |o: usize| i32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) as f64 / 100.0;
                    let i16le = |o: usize| i16::from_le_bytes([d[o], d[o + 1]]) as f64 / 100.0;
                    let (x, y, z) = (i32le(0), i32le(4), i32le(8));
                    if x.hypot(y).hypot(z) > 6.0e6 {
                        let (lat, lon, alt) = ecef_to_geodetic(x, y, z);
                        let (vx, vy, vz) = (i16le(12), i16le(14), i16le(16));
                        // velocity into north, east, up at this place
                        let (la, lo) = (lat.to_radians(), lon.to_radians());
                        let ve = -lo.sin() * vx + lo.cos() * vy;
                        let vn = -la.sin() * lo.cos() * vx - la.sin() * lo.sin() * vy + la.cos() * vz;
                        let vu = la.cos() * lo.cos() * vx + la.cos() * lo.sin() * vy + la.sin() * vz;
                        out.lat = Some(lat);
                        out.lon = Some(lon);
                        out.alt_m = Some(alt);
                        out.speed_kmh = Some(vn.hypot(ve) * 3.6);
                        out.heading = Some(ve.atan2(vn).to_degrees().rem_euclid(360.0));
                        out.climb_ms = Some(vu);
                        out.satellites = Some(d[18]);
                    }
                }
                _ => {}
            }
        }
        pos = end + 2;
    }
    if let Some(m) = counts.filter(|_| have_status) {
        (out.temperature_c, out.humidity) = cal.air(&m, out.alt_m);
    }
    have_status.then_some(out)
}

/// Frames from FM-demodulated audio at `rate`.
pub struct Decoder {
    rate: f64,
    spb: f64,
    avg: Vec<f32>,
    ai: usize,
    acc: f32,
    buf: Vec<f32>,
    /// The audio as it came, beside `buf`; and its stretches over the first frames that parsed, for the eye.
    raw: Vec<f32>,
    seen: Vec<Vec<f32>>,
    base: u64,
    last: Option<u64>,
    header: Vec<f32>,
    cal: Calibration,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let spb = rate / BAUD;
        let n = (spb.round() as usize).max(1);
        Self { rate, spb, avg: vec![0.0; n], ai: 0, acc: 0.0, buf: Vec::new(), raw: Vec::new(), seen: Vec::new(), base: 0, last: None, header: header_bits(), cal: Calibration::default() }
    }

    /// The eye of the frames that parsed, `hz` the Hz of 1 in the audio.
    pub fn eye(&self, hz: f64) -> Option<crate::constellation::Eye> {
        let seen: Vec<&[f32]> = self.seen.iter().map(Vec::as_slice).collect();
        crate::constellation::eye("gfsk", &seen, self.spb, 0.5, Some(hz))
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<(f64, Frame)> {
        // a one-bit moving average: the matched filter for NRZ, near enough for GFSK
        let n = self.avg.len();
        for &a in audio {
            self.acc += a - self.avg[self.ai];
            self.avg[self.ai] = a;
            self.ai = (self.ai + 1) % n;
            self.buf.push(self.acc / n as f32);
            self.raw.push(a);
        }
        let spb = self.spb;
        let at = |k: f64| (k * spb).round() as usize;
        let need = at((FRAME_EXT * 8) as f64) + 4;
        let mut out = Vec::new();
        let mut i = 0;
        while i + need < self.buf.len() {
            let abs = self.base + i as u64;
            if self.last.is_some_and(|l| abs < l + at(2000.0) as u64) {
                i += 1;
                continue;
            }
            let mut pts: Vec<f32> = (0..64).map(|k| self.buf[i + at(k as f64)]).collect();
            let m = pts.iter().sum::<f32>() / 64.0;
            pts.iter_mut().for_each(|v| *v -= m);
            let e = pts.iter().map(|v| v * v).sum::<f32>().sqrt();
            let c = if e > 0.0 { pts.iter().zip(&self.header).map(|(a, b)| a * b).sum::<f32>() / (e * 8.0) } else { 0.0 };
            if c.abs() < 0.8 {
                i += 1;
                continue;
            }
            // the best sample within a bit
            let (mut best, mut score) = (i, c);
            for j in i + 1..(i + at(1.0)).min(self.buf.len() - need) {
                let mut p: Vec<f32> = (0..64).map(|k| self.buf[j + at(k as f64)]).collect();
                let m = p.iter().sum::<f32>() / 64.0;
                p.iter_mut().for_each(|v| *v -= m);
                let e = p.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
                let cj = p.iter().zip(&self.header).map(|(a, b)| a * b).sum::<f32>() / (e * 8.0);
                if cj.abs() > score.abs() {
                    (best, score) = (j, cj);
                }
            }
            let sign = score.signum();
            let bit = |k: usize| ((self.buf[best + at(k as f64)] - m) * sign > 0.0) as u8;
            let byte = |n: usize| (0..8).fold(0u8, |a, b| a | (bit(n * 8 + b) << b));
            let len = if byte(FRAME_TYPE_AT) ^ MASK[FRAME_TYPE_AT % 64] == 0xF0 { FRAME_EXT } else { FRAME_STD };
            let frame: Vec<u8> = (0..len).map(|n| byte(n) ^ MASK[n % 64]).collect();
            let abs = self.base + best as u64;
            self.last = Some(abs);
            if let Some(f) = parse(&frame, &mut self.cal) {
                if self.seen.len() < 6 {
                    // the average lags the audio by half its length; the first 800 bits are plenty
                    let from = best.saturating_sub(n / 2);
                    self.seen.push(self.raw[from..(from + at(800f64.min((len * 8) as f64))).min(self.raw.len())].to_vec());
                }
                out.push((abs as f64 / self.rate, f));
            }
            i = best + at(2000.0);
        }
        let keep = need + at(2.0);
        if self.buf.len() > keep {
            let drop = self.buf.len() - keep;
            self.buf.drain(..drop);
            self.raw.drain(..drop);
            self.base += drop as u64;
        }
        out
    }
}

// ---------- synthesis (tests and the demo) ----------

/// The synthetic sondes' calibration, made up around what real ones have.
fn factory() -> Calibration {
    let mut c = Calibration { have: (1 << PIECES) - 1, ..Default::default() };
    let mut put = |at: usize, v: &[f32]| v.iter().enumerate().for_each(|(i, x)| c.data[at + 4 * i..at + 4 * i + 4].copy_from_slice(&x.to_le_bytes()));
    // two resistors, two capacitors
    put(61, &[750.0, 1100.0, 0.0, 47.0]);
    put(CURVE, &[-243.911, 0.187654, 8.2e-6, 1.28, -0.06, 0.0014]);
    put(CURVE_HUMIDITY, &[-243.911, 0.187654, 8.2e-6, 1.3, 0.05, -0.0012]);
    put(117, &[45.9, 4.93]);
    // humidity by the capacitor, a little by its temperature as well, and what the pressure adds
    put(125 + 24, &[80.0, -9.0]);
    put(125 + 48, &[4.0]);
    put(678, &[0.05, 0.1, 0.2]);
    put(698, &[0.3, 0.1, 0.0, 0.0, 0.2]);
    c
}

/// The counts a sonde with this calibration sends in this air, its humidity sensor heated to 5 °C more.
fn measured(cal: &Calibration, air: (f64, f64), alt: f64) -> [u32; 9] {
    let refs = [130_000.0, 190_000.0];
    // both sensors' counts rise with what they measure
    let search = |target: f64, read: &dyn Fn(f64) -> Option<f64>| {
        let (mut low, mut high) = (60_000.0, 400_000.0);
        for _ in 0..40 {
            let m = (low + high) / 2.0;
            if read(m).unwrap_or(if m > 190_000.0 { 1e9 } else { -1e9 }) < target { low = m } else { high = m }
        }
        f64::round(low)
    };
    let own = |c: f64, curve: usize| search(c, &|m| cal.temperature(&[m, refs[0], refs[1]], curve));
    let (t, th) = (own(air.0, CURVE), own(air.0 + 5.0, CURVE_HUMIDITY));
    let all = |h: f64| [t, refs[0], refs[1], h, refs[0], refs[1], th, refs[0], refs[1]];
    let h = search(air.1, &|m| cal.air(&all(m), Some(alt)).1);
    all(h).map(|v| v as u32)
}

/// A descrambled standard frame: status (frame number, serial, a piece of the calibration), measurement, GPS time,
/// GPS position and velocity, padding; RS parity left as zeros.
pub fn build_frame(serial: &str, frame: u16, x: &Fix) -> Vec<u8> {
    let &Fix { lat, lon, alt, v_enu, unix_ms, air, .. } = x;
    let cal = factory();
    let mut f = vec![0u8; FRAME_STD];
    // the header's descrambled form: the air bytes with the mask applied
    for i in 0..8 {
        f[i] = HEADER_AIR[i] ^ MASK[i];
    }
    f[FRAME_TYPE_AT] = 0x0F;
    let mut pos = BLOCKS_AT;
    fn block(f: &mut [u8], pos: &mut usize, id: u8, data: &[u8]) {
        let p = *pos;
        f[p] = id;
        f[p + 1] = data.len() as u8;
        f[p + 2..p + 2 + data.len()].copy_from_slice(data);
        let c = crc16(data).to_le_bytes();
        f[p + 2 + data.len()] = c[0];
        f[p + 3 + data.len()] = c[1];
        *pos += 4 + data.len();
    }
    let mut status = vec![0u8; 0x28];
    status[..2].copy_from_slice(&frame.to_le_bytes());
    status[2..10].copy_from_slice(&serial.as_bytes()[..8]);
    let piece = frame as usize % PIECES;
    status[23] = piece as u8;
    status[24..40].copy_from_slice(&cal.data[16 * piece..16 * piece + 16]);
    block(&mut f, &mut pos, 0x79, &status);
    let mut counts = [0u8; 0x2A];
    for (i, v) in measured(&cal, air, alt).into_iter().enumerate() {
        counts[3 * i..3 * i + 3].copy_from_slice(&v.to_le_bytes()[..3]);
    }
    block(&mut f, &mut pos, 0x7A, &counts);
    let gps = unix_ms - 315_964_800_000.0 + 18_000.0;
    let week = (gps / 604_800_000.0).floor();
    let tow = gps - week * 604_800_000.0;
    let mut info = vec![0u8; 0x1E];
    info[..2].copy_from_slice(&(week as u16).to_le_bytes());
    info[2..6].copy_from_slice(&(tow as u32).to_le_bytes());
    block(&mut f, &mut pos, 0x7C, &info);
    block(&mut f, &mut pos, 0x7D, &[0u8; 0x59]);
    // geodetic to ECEF
    let (a, fl) = (6_378_137.0f64, 1.0 / 298.257_223_563);
    let e2 = fl * (2.0 - fl);
    let (la, lo) = (lat.to_radians(), lon.to_radians());
    let n = a / (1.0 - e2 * la.sin().powi(2)).sqrt();
    let (x, y, z) = ((n + alt) * la.cos() * lo.cos(), (n + alt) * la.cos() * lo.sin(), (n * (1.0 - e2) + alt) * la.sin());
    let (ve, vn, vu) = v_enu;
    let vx = -lo.sin() * ve - la.sin() * lo.cos() * vn + la.cos() * lo.cos() * vu;
    let vy = lo.cos() * ve - la.sin() * lo.sin() * vn + la.cos() * lo.sin() * vu;
    let vz = la.cos() * vn + la.sin() * vu;
    let mut p = Vec::with_capacity(0x15);
    for c in [x, y, z] {
        p.extend(((c * 100.0).round() as i32).to_le_bytes());
    }
    for v in [vx, vy, vz] {
        p.extend(((v * 100.0).round() as i16).to_le_bytes());
    }
    p.extend([9, 3, 12]);
    block(&mut f, &mut pos, 0x7B, &p);
    let rest = FRAME_STD - pos - 4;
    block(&mut f, &mut pos, 0x76, &vec![0u8; rest]);
    f
}

/// The demo sonde: rising from near (lat, lon) at 5 m/s, drifting east-north-east at 40 km/h, `t0` s after launch;
/// a frame each second, GFSK at `offset_hz` in complex baseband at `fs`.
pub fn synth_capture(lat: f64, lon: f64, t0: f64, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let n = (seconds * fs) as usize;
    // each frame starts on a whole second; the carrier stays on between them (as the real sonde's does)
    let mut freq = vec![0f32; n];
    let spb = fs / BAUD;
    // GFSK with BT 0.5: each bit's swing, a table of 64 steps a bit over three bits either side
    const STEPS: usize = 64;
    let pulse: Vec<f32> = (0..=6 * STEPS).map(|i| crate::constellation::gaussian_pulse(0.5, i as f64 / STEPS as f64 - 3.0) as f32).collect();
    let first = t0.ceil() as i64;
    for k in first..=(t0 + seconds).floor() as i64 {
        let t = k as f64;
        let x = demo_flight(lat, lon, t);
        let f = build_frame("T1234567", (t as u32 % 65536) as u16, &x);
        let bits: Vec<f32> = f.iter().enumerate().flat_map(|(i, &b)| {
            let air = if i < 8 { HEADER_AIR[i] } else { b ^ MASK[i % 64] };
            (0..8).map(move |j| if (air >> j) & 1 == 1 { 1.0 } else { -1.0 })
        }).collect();
        let start = (t - t0) * fs;
        for (bi, &v) in bits.iter().enumerate() {
            // bit bi is centred half a bit after it starts
            let centre = start + (bi as f64 + 0.5) * spb;
            for s in ((centre - 3.0 * spb).ceil().max(0.0) as usize)..((centre + 3.0 * spb).floor().max(0.0) as usize).min(n) {
                let x = ((s as f64 - centre) / spb + 3.0) * STEPS as f64;
                let k = (x as usize).min(6 * STEPS - 1);
                let f = (x - k as f64) as f32;
                freq[s] += v * (pulse[k] * (1.0 - f) + pulse[k + 1] * f);
            }
        }
    }
    fm(&freq, 2400.0, fs, offset_hz, noise, seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sonde::Listener;

    #[test]
    fn mask_reproduces_the_header() {
        // rs41mod's descrambled header bytes
        let want = [0x86, 0x35, 0xF4, 0x40, 0x93, 0xDF, 0x1A, 0x60];
        for i in 0..8 {
            assert_eq!(HEADER_AIR[i] ^ MASK[i], want[i]);
        }
    }

    #[test]
    fn frames_parse_and_geodesy_round_trips() {
        let x = Fix { counter: 0, lat: 50.1, lon: 18.5, alt: 12_345.0, v_enu: (10.0, 5.0, -8.0), unix_ms: 1.8e12, air: (-50.0, 20.0) };
        let f = build_frame("S2830467", 1234, &x);
        assert_eq!(f.len(), FRAME_STD);
        let parse = |f: &[u8]| parse(f, &mut Calibration::default());
        let p = parse(&f).unwrap();
        assert_eq!((p.serial.as_str(), p.frame, p.blocks_ok, p.blocks), ("S2830467", 1234, 6, 6));
        assert!((p.lat.unwrap() - 50.1).abs() < 1e-6 && (p.lon.unwrap() - 18.5).abs() < 1e-6, "{p:?}");
        assert!((p.alt_m.unwrap() - 12_345.0).abs() < 0.05);
        assert!((p.climb_ms.unwrap() + 8.0).abs() < 0.02);
        assert!((p.speed_kmh.unwrap() - 125f64.sqrt() * 3.6).abs() < 0.1);
        assert!((p.heading.unwrap() - 10f64.atan2(5.0).to_degrees()).abs() < 0.2);
        assert!((p.gps_time_ms.unwrap() - 1.8e12).abs() < 1.0);
        // a corrupted block fails its CRC
        let mut g = f.clone();
        g[0x120] ^= 1;
        let q = parse(&g).unwrap();
        assert_eq!(q.blocks_ok, 5);
        assert_eq!(q.lat, None);
    }

    #[test]
    fn the_air_once_the_calibration_is_there() {
        let mut cal = Calibration::default();
        let at = |alt: f64, air: (f64, f64)| Fix { counter: 0, lat: 50.1, lon: 18.5, alt, v_enu: (0.0, 0.0, 5.0), unix_ms: 1.8e12, air };
        let mut seen = Vec::new();
        for n in 0..51u16 {
            let p = parse(&build_frame("S2830467", n, &at(3000.0, (-4.5, 62.0))), &mut cal).unwrap();
            seen.push((p.temperature_c.is_some(), p.humidity.is_some()));
        }
        // the thermometer's numbers come in pieces 3 to 6, the last the humidity needs in 46
        assert_eq!((seen.iter().position(|s| s.0), seen.iter().position(|s| s.1)), (Some(6), Some(46)));
        for (n, alt, air) in [(51u16, 200.0, (31.0, 88.0)), (52, 9000.0, (-43.5, 35.0)), (53, 28_000.0, (-49.0, 3.0)), (54, 12_000.0, (-71.0, 97.0))] {
            let p = parse(&build_frame("S2830467", n, &at(alt, air)), &mut cal).unwrap();
            let (t, h) = (p.temperature_c.unwrap(), p.humidity.unwrap());
            assert!((t - air.0).abs() < 0.05 && (h - air.1).abs() < 0.3, "{air:?}: {t} {h}");
        }
        // another sonde has its own
        let p = parse(&build_frame("S9990001", 0, &at(3000.0, (-4.5, 62.0))), &mut cal).unwrap();
        assert_eq!((p.temperature_c, p.humidity), (None, None));
    }

    #[test]
    fn constants_of_the_air() {
        // steam tables: 611.2 Pa at 0 °C, 2339 at 20; the standard atmosphere at 5, 15, 25 and 40 km
        assert!((saturation_pa(0.0) - 611.2).abs() < 1.0 && (saturation_pa(20.0) - 2339.0).abs() < 3.0);
        for (h, p) in [(0.0, 1013.25), (5000.0, 540.2), (15_000.0, 120.4), (25_000.0, 25.11), (40_000.0, 2.775)] {
            assert!((pressure_hpa(h) / p - 1.0).abs() < 0.005, "{h}: {}", pressure_hpa(h));
        }
    }

    #[test]
    fn a_rising_sonde() {
        let fs = 2_000_000.0;
        for noise in [0.02, 0.2] {
            let x = synth_capture(50.1, 18.5, 600.3, 3.0, fs, 300e3, noise, 3);
            let mut l = Listener::new(fs, 300e3);
            for c in x.chunks(1 << 18) {
                l.push(c);
            }
            assert!(l.frames >= 2, "noise {noise}: {} frames", l.frames);
            let s = &l.sondes[0];
            assert_eq!(s.serial, "T1234567");
            let f = &s.last;
            assert!((f.alt_m.unwrap() - (150.0 + 5.0 * 603.0)).abs() < 6.0, "{f:?}");
            assert!((f.climb_ms.unwrap() - 5.0).abs() < 0.1 && (f.speed_kmh.unwrap() - 40.0).abs() < 1.0, "{f:?}");
            assert!(s.landing.is_none(), "rising: no landing yet");
            // RS41's GFSK swings 2.4 kHz
            let e = s.eye.as_ref().expect("eye");
            assert!((e.deviation_hz.unwrap() / 2400.0 - 1.0).abs() < 0.03, "noise {noise}: {e:?}");
            assert!(e.error < if noise < 0.1 { 0.05 } else { 0.15 }, "noise {noise}: {}", e.error);
        }
    }
}
