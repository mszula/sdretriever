//! Meteomodem radiosondes M10 and M20 (400–406 MHz). FSK at 9600 baud (9615 on many an M10; about ±5 kHz) in one
//! frame a second. Two symbols make a bit, "01" or "10", and a one is a bit like the one before it, so polarity
//! doesn't matter. After a 32-symbol header the frame is [length, type, data, 16-bit checksum], bits and most fields
//! highest first. Types: 0x9F is the M10 with a Trimble receiver (position in 2^32 parts of a circle, GPS time),
//! 0xAF the later M10+ with a Gtop one (millionths of a degree, UTC as decimal digits), 0x20 the M20.
//!
//! Facts and the checksum as rs1729's m10mod.c and m10m20mod.c give them (RS, radiosonde_auto_rx), compared with
//! rdz_ttgo_sonde and sondedump; the code is our own. The checksum is the whole frame's. An M20 with firmware before 7
//! has one more over its first 22 bytes, which says nothing new once the frame's holds and is a sensor's reading
//! later on, so it is not used.

use rustfft::num_complex::Complex32;

use crate::sonde::{Fix, Frame, Framer, date_ms, demo_flight, fsk};

/// Raw symbols; the M20's 9600 and the M10's 9615 are both within the clock errors tried.
pub const BAUD: f64 = 9608.0;
/// The end of the preamble and the sync, as raw symbols.
const HEADER: &str = "10011001100110010100110010011001";
const M10: u8 = 0x9F;
const M10_PLUS: u8 = 0xAF;
const M20: u8 = 0x20;
/// The length byte of a plain frame. More is auxiliary data after the known fields; some M20 send 0x43.
const M10_LEN: usize = 0x64;
const M10_LEN_MAX: usize = 0x78;
const M20_LEN_MIN: usize = 0x43;
const M20_LEN_MAX: usize = 0x85;

/// One step of the frames' checksum: the old low byte moves up, and the new one mixes the byte with all of the old.
fn check_step(c: u16, b: u8) -> u16 {
    let b = b.rotate_right(1);
    let b = b ^ (b >> 2);
    let bit = |n: u32| (c >> n) & 1;
    let low = (c & 0x3F) | (bit(0) ^ bit(2) ^ bit(4)) << 6 | (bit(1) ^ bit(3) ^ bit(5)) << 7;
    let high = (c >> 7) & 0xFF;
    (c & 0xFF) << 8 | (b as u16 ^ low ^ high ^ (high >> 2))
}

fn checksum(d: &[u8]) -> u16 {
    d.iter().fold(0, |c, &b| check_step(c, b))
}

/// `n` bytes at `at`, highest first.
fn be(f: &[u8], at: usize, n: usize) -> i64 {
    f[at..at + n].iter().fold(0, |a, &b| (a << 8) | b as i64)
}

fn signed(f: &[u8], at: usize, n: usize) -> f64 {
    let v = be(f, at, n);
    (if v >> (8 * n - 1) == 1 { v - (1 << (8 * n)) } else { v }) as f64
}

/// UTC from a GPS week and second. Some receivers count weeks modulo 1024, and theirs are moved on to the time these
/// sondes have been flying (since week 1600, September 2010; right until 2030).
fn gps_ms(week: i64, second: f64, leap: f64) -> Option<f64> {
    if week <= 0 || week > 4000 || !(0.0..604_800.0).contains(&second) {
        return None;
    }
    let week = if week < 1600 { week + 1024 * ((1600 - week + 1023) / 1024) } else { week };
    Some(315_964_800_000.0 + (week as f64 * 604_800.0 + second - leap) * 1000.0)
}

/// Reads a frame whose length, type and checksum are right. None too for a sonde without a serial number.
fn parse(f: &[u8]) -> Option<Frame> {
    let (len, kind) = (*f.first()? as usize, *f.get(1)?);
    if !length_ok(len, kind) || f.len() < len + 1 || be(f, len - 1, 2) != checksum(&f[..len - 1]) as i64 {
        return None;
    }
    let mut out = Frame { kind: if kind == M20 { "M20" } else { "M10" }, blocks: 1, blocks_ok: 1, ..Default::default() };
    if kind == M20 {
        let sn = u32::from_le_bytes([f[0x12], f[0x13], f[0x14], 0]);
        if sn == 0 {
            return None;
        }
        // as printed on the sonde: the year's last digit and the month, a digit, five digits
        let ym = sn & 0x7F;
        out.serial = format!("{}{:02}-{}-{}{:04}", ym / 12, ym % 12 + 1, ((sn >> 7) & 7) + 1, sn >> 23, (sn >> 10) & 0x1FFF);
        out.frame = f[0x15] as u16;
        out.set_position(signed(f, 0x1C, 4) / 1e6, signed(f, 0x20, 4) / 1e6, signed(f, 0x08, 3) / 100.0);
        if out.lat.is_some() {
            out.set_velocity(signed(f, 0x0B, 2) / 100.0, signed(f, 0x0D, 2) / 100.0, signed(f, 0x18, 2) / 100.0);
        }
        out.gps_time_ms = gps_ms(be(f, 0x1A, 2), be(f, 0x0F, 3) as f64, 18.0);
        return Some(out);
    }
    let sn = &f[0x5D..0x62];
    if sn.iter().all(|&b| b == 0) {
        return None;
    }
    let low = u16::from_le_bytes([sn[3], sn[4]]);
    out.serial = format!("{:X}{:02}-{:X}-{}{:04}", sn[2] >> 4, sn[2] & 15, sn[0] & 15, low >> 13, low & 0x1FFF);
    out.frame = f[0x62] as u16;
    if kind == M10_PLUS {
        out.model = Some("M10+");
        out.set_position(signed(f, 0x04, 4) / 1e6, signed(f, 0x08, 4) / 1e6, signed(f, 0x0C, 3) / 100.0);
        if out.lat.is_some() {
            out.set_velocity(signed(f, 0x0F, 2) / 100.0, signed(f, 0x11, 2) / 100.0, signed(f, 0x13, 2) / 100.0);
        }
        // HHMMSS and DDMMYY as numbers
        let (t, d) = (be(f, 0x15, 3), be(f, 0x18, 3));
        let (h, m, s) = (t / 10_000, t / 100 % 100, t % 100);
        if h < 24 && m < 60 && s <= 60 {
            out.gps_time_ms = date_ms(2000 + d % 100, d / 100 % 100, d / 10_000).map(|day| day + ((h * 60 + m) * 60 + s) as f64 * 1000.0);
        }
        return Some(out);
    }
    let circle = 360.0 / (1u64 << 32) as f64;
    out.set_position(signed(f, 0x0E, 4) * circle, signed(f, 0x12, 4) * circle, signed(f, 0x16, 4) / 1000.0);
    if out.lat.is_some() {
        out.set_velocity(signed(f, 0x04, 2) / 200.0, signed(f, 0x06, 2) / 200.0, signed(f, 0x08, 2) / 200.0);
        out.satellites = Some(f[0x1E]).filter(|n| (1..=64).contains(n));
    }
    // the receiver knows the leap seconds only once it has the almanac
    let leap = if (15..40).contains(&f[0x1F]) { f[0x1F] as f64 } else { 18.0 };
    out.gps_time_ms = gps_ms(be(f, 0x20, 2), be(f, 0x0A, 4) as f64 / 1000.0, leap);
    Some(out)
}

fn length_ok(len: usize, kind: u8) -> bool {
    match kind {
        M10 | M10_PLUS => (M10_LEN..=M10_LEN_MAX).contains(&len),
        M20 => (M20_LEN_MIN..=M20_LEN_MAX).contains(&len),
        _ => false,
    }
}

/// Bytes from soft bits: a one is a bit like the one before it. The header ends in one.
fn to_bytes(soft: &[f32]) -> Vec<u8> {
    let mut before = true;
    let ones: Vec<bool> = soft
        .iter()
        .map(|&v| {
            let now = v > 0.0;
            let one = now == before;
            before = now;
            one
        })
        .collect();
    ones.chunks_exact(8).map(|c| c.iter().fold(0, |a, &b| (a << 1) | b as u8)).collect()
}

/// Frames of both sondes from FM-demodulated audio at a rate given in `new` (the 9600 baud want 40 kS/s or more).
pub struct Decoder {
    framer: Framer,
}

impl Decoder {
    pub fn new(rate: f64) -> Self {
        // ±2000 ppm: 9600 to 9615 baud and some for the crystals
        Self { framer: Framer::new(rate, BAUD, HEADER, 0.72, 8, 250.0) }
    }

    pub fn push(&mut self, audio: &[f32]) -> Vec<(f64, Frame)> {
        self.framer.feed(audio);
        let mut out = Vec::new();
        while let Some(h) = self.framer.find(8 * (M20_LEN_MIN + 1)) {
            // the clock's error doesn't show in two bytes yet
            let head = to_bytes(&self.framer.bits(&h, 16));
            let len = head[0] as usize;
            if !length_ok(len, head[1]) {
                continue;
            }
            let bits = 8 * (len + 1);
            if !self.framer.holds(&h, bits) {
                self.framer.wait(&h);
                break;
            }
            if let Some(f) = parse(&to_bytes(&self.framer.bits(&h, bits))) {
                out.push((h.t, f));
                self.framer.skip(&h, bits);
            }
        }
        self.framer.trim();
        out
    }
}

// ---------- synthesis (tests) ----------

fn put(f: &mut [u8], at: usize, n: usize, v: f64) {
    let v = v.round() as i64;
    for (i, b) in f[at..at + n].iter_mut().enumerate() {
        *b = (v >> (8 * (n - 1 - i))) as u8;
    }
}

/// A frame of the given type and length byte, checksum included. `serial` is the raw bytes: 5 on an M10, 3 on an M20.
pub fn build_frame(kind: u8, len: usize, serial: &[u8], x: &Fix) -> Vec<u8> {
    let mut f = vec![0u8; len + 1];
    (f[0], f[1]) = (len as u8, kind);
    let (ve, vn, vu) = x.v_enu;
    let gps_s = x.unix_ms / 1000.0 - 315_964_800.0 + 18.0;
    let week = (gps_s / 604_800.0).floor();
    let tow = gps_s - week * 604_800.0;
    match kind {
        M20 => {
            put(&mut f, 0x08, 3, x.alt * 100.0);
            for (at, v) in [(0x0B, ve), (0x0D, vn), (0x18, vu)] {
                put(&mut f, at, 2, v * 100.0);
            }
            put(&mut f, 0x0F, 3, tow.floor());
            f[0x12..0x15].copy_from_slice(serial);
            f[0x15] = x.counter;
            put(&mut f, 0x1A, 2, week);
            put(&mut f, 0x1C, 4, x.lat * 1e6);
            put(&mut f, 0x20, 4, x.lon * 1e6);
        }
        M10_PLUS => {
            put(&mut f, 0x04, 4, x.lat * 1e6);
            put(&mut f, 0x08, 4, x.lon * 1e6);
            put(&mut f, 0x0C, 3, x.alt * 100.0);
            for (at, v) in [(0x0F, ve), (0x11, vn), (0x13, vu)] {
                put(&mut f, at, 2, v * 100.0);
            }
            // the tests fly on 15 January 2027
            let s = (x.unix_ms / 1000.0) as u64 % 86_400;
            put(&mut f, 0x15, 3, (s / 3600 * 10_000 + s / 60 % 60 * 100 + s % 60) as f64);
            put(&mut f, 0x18, 3, 150_127.0);
        }
        _ => {
            for (at, v) in [(0x04, ve), (0x06, vn), (0x08, vu)] {
                put(&mut f, at, 2, v * 200.0);
            }
            put(&mut f, 0x0A, 4, tow * 1000.0);
            let circle = (1u64 << 32) as f64 / 360.0;
            put(&mut f, 0x0E, 4, x.lat * circle);
            put(&mut f, 0x12, 4, x.lon * circle);
            put(&mut f, 0x16, 4, x.alt * 1000.0);
            (f[0x1E], f[0x1F]) = (9, 18);
            put(&mut f, 0x20, 2, week);
        }
    }
    if kind != M20 {
        f[0x5D..0x62].copy_from_slice(serial);
        f[0x62] = x.counter;
    }
    let c = checksum(&f[..len - 1]);
    f[len - 1..].copy_from_slice(&c.to_be_bytes());
    f
}

/// A frame's raw symbols: some more of the preamble, the header, the bits.
pub fn symbols(frame: &[u8]) -> Vec<bool> {
    let mut s: Vec<bool> = "10011001".bytes().chain(HEADER.bytes()).map(|c| c == b'1').collect();
    let mut now = true;
    for b in frame.iter().flat_map(|b| (0..8).rev().map(move |i| (b >> i) & 1 == 1)) {
        now = now == b;
        s.extend([!now, now]);
    }
    s
}

/// How a synthetic sonde differs from the plain M10.
#[derive(Clone, Copy, Debug)]
pub struct Sender {
    /// 0x9F, 0xAF or 0x20.
    pub kind: u8,
    pub len: usize,
    pub serial: [u8; 5],
    pub baud: f64,
    pub inverted: bool,
}

/// `seconds` of a sonde `t0` s after launch near (lat, lon), see `demo_flight`: a frame on each whole second, the
/// carrier on between them.
pub fn synth(who: &Sender, lat: f64, lon: f64, t0: f64, seconds: f64, fs: f64, offset_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let len = (seconds * fs) as usize;
    let mut freq = vec![0f32; len];
    for k in t0.ceil() as i64..=(t0 + seconds).floor() as i64 {
        let t = k as f64;
        let x = demo_flight(lat, lon, t);
        let serial = if who.kind == M20 { &who.serial[..3] } else { &who.serial[..] };
        let s = symbols(&build_frame(who.kind, who.len, serial, &x));
        let start = ((t - t0) * fs) as usize;
        for (i, v) in freq.iter_mut().enumerate().skip(start) {
            let Some(&one) = s.get(((i - start) as f64 / fs * who.baud) as usize) else { break };
            *v = if one != who.inverted { 1.0 } else { -1.0 };
        }
    }
    fsk(&freq, fs / who.baud, 5000.0, fs, offset_hz, noise, seed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sonde::Listener;

    const FS: f64 = 100_000.0;
    /// 803-2-11234 as an M10 packs it.
    const SERIAL: [u8; 5] = [0x02, 0x01, 0x83, 0xD2, 0x24];

    fn fix() -> Fix {
        Fix { counter: 77, lat: -33.25, lon: 151.5, alt: 21_345.5, v_enu: (10.0, -5.0, -8.0), unix_ms: 1.8e12 + 5000.0 }
    }

    #[test]
    fn every_type_reads_back() {
        for (kind, len, serial, name, model) in [
            (M10, 0x64, &SERIAL[..], "803-2-11234", None),
            (M10, 0x76, &SERIAL[..], "803-2-11234", None),
            (M10_PLUS, 0x64, &SERIAL[..], "803-2-11234", Some("M10+")),
            // March of a year that ends in 2, 4, 1 and 0321
            (M20, 0x45, &[0x9A, 0x05, 0x85][..], "203-4-10321", None),
            (M20, 0x43, &[0x9A, 0x05, 0x85][..], "203-4-10321", None),
        ] {
            let f = build_frame(kind, len, serial, &fix());
            let p = parse(&f).unwrap();
            assert_eq!((p.serial.as_str(), p.model, p.frame), (name, model, 77), "type {kind:x}");
            assert_eq!(p.kind, if kind == M20 { "M20" } else { "M10" });
            assert!((p.lat.unwrap() + 33.25).abs() < 1e-6 && (p.lon.unwrap() - 151.5).abs() < 1e-6, "{p:?}");
            assert!((p.alt_m.unwrap() - 21_345.5).abs() < 0.01 && (p.climb_ms.unwrap() + 8.0).abs() < 1e-9, "{p:?}");
            assert!((p.speed_kmh.unwrap() - 125f64.sqrt() * 3.6).abs() < 1e-6, "{p:?}");
            assert!((p.heading.unwrap() - 116.565).abs() < 0.01, "{p:?}");
            assert_eq!(p.gps_time_ms, Some(1.8e12 + 5000.0), "type {kind:x}");
            // any single wrong bit fails the checksum
            for i in 0..8 * f.len() {
                let mut g = f.clone();
                g[i / 8] ^= 1 << (i % 8);
                assert_eq!(parse(&g), None, "bit {i}");
            }
        }
    }

    #[test]
    fn weeks_that_rolled_over() {
        let now = gps_ms(2450, 1000.0, 18.0);
        assert_eq!([gps_ms(2450 - 1024, 1000.0, 18.0), gps_ms(2450 - 2048, 1000.0, 18.0)], [now, now]);
        assert_eq!([gps_ms(0, 1000.0, 18.0), gps_ms(4001, 1000.0, 18.0), gps_ms(2450, 604_800.0, 18.0)], [None; 3]);
    }

    #[test]
    fn no_position_without_a_fix() {
        for (kind, len, serial) in [(M10, 0x64, &SERIAL[..]), (M10_PLUS, 0x64, &SERIAL[..]), (M20, 0x45, &SERIAL[..3])] {
            let p = parse(&build_frame(kind, len, serial, &Fix { lat: 0.0, lon: 0.0, alt: 0.0, ..fix() })).unwrap();
            assert_eq!((p.lat, p.lon, p.alt_m, p.speed_kmh, p.climb_ms), (None, None, None, None, None));
            let p = parse(&build_frame(kind, len, serial, &Fix { alt: 60_000.0, ..fix() })).unwrap();
            assert_eq!(p.lat, None, "higher than any balloon");
            // nothing to call it by
            assert_eq!(parse(&build_frame(kind, len, &[0; 5][..serial.len()], &fix())), None);
        }
    }

    /// In noise, off the frequency, at the rates these sondes have been seen at, upside down, and with the carrier
    /// off between the frames.
    #[test]
    fn frames_in_noise() {
        let m10 = Sender { kind: M10, len: 0x64, serial: SERIAL, baud: 9616.0, inverted: false };
        for (i, (who, off, bursts)) in [
            (m10, 1500.0, false),
            (Sender { inverted: true, baud: 9600.0, ..m10 }, -1500.0, true),
            (Sender { kind: M10_PLUS, len: 0x70, baud: 9614.0, ..m10 }, 0.0, true),
            (Sender { kind: M20, len: 0x45, baud: 9604.0, ..m10 }, -1000.0, false),
            (Sender { kind: M20, len: 0x43, baud: 9595.0, inverted: true, ..m10 }, 1000.0, true),
        ]
        .into_iter()
        .enumerate()
        {
            let mut x = synth(&who, 50.1, 18.5, 600.3, 10.0, FS, 20_000.0 + off, 0.0, 1);
            if bursts {
                // a frame starts at each whole second: 0.7 s into the capture, and so on
                let on = (symbols(&vec![0; who.len + 1]).len() as f64 / who.baud + 0.002) * FS;
                for (k, v) in x.iter_mut().enumerate() {
                    if (k as f64 + 0.3 * FS) % FS > on {
                        *v = Complex32::default();
                    }
                }
            }
            let hiss = fsk(&vec![0.0; x.len()], 50.0, 0.0, FS, 0.0, 0.45, i as u64);
            let quiet = fsk(&vec![0.0; x.len()], 50.0, 0.0, FS, 0.0, 0.0, i as u64);
            x.iter_mut().zip(hiss.iter().zip(&quiet)).for_each(|(v, (a, b))| *v += a - b);
            let mut l = Listener::new(FS, 20_000.0);
            x.chunks(1 << 16).for_each(|c| {
                l.push(c);
            });
            assert_eq!((l.sondes.len(), l.frames), (1, 10), "{who:?}: {:?}", l.sondes);
            let f = &l.sondes[0].last;
            assert!((f.alt_m.unwrap() - (150.0 + 5.0 * 610.0)).abs() < 0.01 && f.gps_time_ms == Some(1.8e12 + 610_000.0), "{f:?}");
        }
    }
}
