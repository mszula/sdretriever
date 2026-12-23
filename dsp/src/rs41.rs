//! Vaisala RS41 radiosondes (400–406 MHz): the weather balloons national services launch twice a day. GFSK at
//! 4800 bit/s (±2.4 kHz), one 320-byte frame a second (518 with extra sensors): an 8-byte header, Reed–Solomon
//! parity, then blocks of [id, length, data, CRC-16] (status with the serial number, measurements, GPS time,
//! GPS position and velocity in ECEF). Everything after the header's first bytes is XOR-ed with a 64-byte mask.
//! Constants as rs1729's rs41mod (radiosonde_auto_rx) uses them; the mask's start reproduces the header.
//!
//! The FM discriminator's output through a one-bit average, the 64-bit header found by correlation (either
//! polarity), bits read at the header's pace, bytes LSB first, the mask removed, each block's CRC checked.

use rustfft::num_complex::Complex32;

use crate::sonde::{Frame, demo_flight, fm};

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

/// Reads a descrambled frame's blocks.
fn parse(f: &[u8]) -> Option<Frame> {
    let mut out = Frame { kind: "RS41", extended: f.get(FRAME_TYPE_AT) == Some(&0xF0), ..Default::default() };
    let mut pos = BLOCKS_AT;
    let mut have_status = false;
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
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        let spb = rate / BAUD;
        let n = (spb.round() as usize).max(1);
        Self { rate, spb, avg: vec![0.0; n], ai: 0, acc: 0.0, buf: Vec::new(), raw: Vec::new(), seen: Vec::new(), base: 0, last: None, header: header_bits() }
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
            if let Some(f) = parse(&frame) {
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

/// A descrambled standard frame: status (frame number, serial), measurement (zeros), GPS time, GPS position and
/// velocity, padding; RS parity left as zeros.
pub fn build_frame(serial: &str, frame: u16, lat: f64, lon: f64, alt: f64, v_enu: (f64, f64, f64), unix_ms: f64) -> Vec<u8> {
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
    block(&mut f, &mut pos, 0x79, &status);
    block(&mut f, &mut pos, 0x7A, &[0u8; 0x2A]);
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
        let f = build_frame("T1234567", (t as u32 % 65536) as u16, x.lat, x.lon, x.alt, x.v_enu, x.unix_ms);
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
        let f = build_frame("S2830467", 1234, 50.1, 18.5, 12_345.0, (10.0, 5.0, -8.0), 1.8e12);
        assert_eq!(f.len(), FRAME_STD);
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
