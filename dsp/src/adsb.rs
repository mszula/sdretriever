//! ADS-B / Mode S at 1090 MHz. Magnitude at 2 MS/s, the dump1090 preamble test
//! (pulses at 0, 1, 3.5 and 4.5 µs = samples 0, 2, 7, 9), PPM bits from 8 µs, Mode S CRC-24 (0xFFF409). Two
//! sampling phases (as is and half a sample later, by windowed sinc), because at 2 MS/s a 0.5 µs pulse that
//! straddles two samples loses its shape; frames that fail the CRC get a second chance with dump1090's phase
//! correction.
//!
//! DF17/18: callsign, altitude, speed and track, position from an even/odd CPR pair of the same aircraft (no
//! receiver position needed), then locally from the aircraft's last position. DF11 with its interrogator code.
//! DF0/4/5/16/20/21, the answers to radars and to other aircraft, carry the address in their parity instead of a check
//! of their own, so they are read only when it is an aircraft already known: the altitude (DF0/4/16/20), the squawk
//! (DF5/21) and what the radar asked the aircraft's computer for (Comm-B, in DF20/21): the call sign (register 2,0),
//! the altitude set in the autopilot (4,0), track and true air speed (5,0), heading, indicated air speed and Mach (6,0).
//! Nothing in a Comm-B message says which register it is; that comes from its status bits, the bits that must be zero
//! and values an aircraft can have, and a message that fits two registers is left out. The layouts were checked on the
//! sample frames of pyModeS (Junzi Sun), whose way of telling the registers apart this follows; the code is our own.
//!
//! Replies in modes A and C, which every transponder sends to the older secondary radars: two framing pulses
//! 20.3 µs apart and twelve code positions on a 1.45 µs grid between them, the same twelve bits a squawk code
//! (mode A) or a Gillham-coded altitude (mode C). A reply does not say which it is; a code heard three times is
//! kept, with the altitude its bits would mean.

use std::collections::{BTreeMap, HashMap};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{kaiser, lowpass, resample_poly, ComplexDecimator};
use crate::fm::Mixer;

pub const FS: f64 = 2e6;
/// Transponders all over the world reply on this one frequency.
pub const CHANNEL_HZ: f64 = 1090e6;
const OVERLAP: usize = 400; // a long frame is 16 + 224 samples
const CHARS: &[u8; 64] = b"#ABCDEFGHIJKLMNOPQRSTUVWXYZ##### ###############0123456789######";
/// DFs whose parity is overlaid with the address.
const DF_AP: [u8; 6] = [0, 4, 5, 16, 20, 21];
const CPR_PAIR_S: f64 = 10.0;

// ---------------------------------------------------------------- CRC

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = (i as u32) << 16;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x80_0000 != 0 { (c << 1) ^ 0xFF_F409 } else { c << 1 };
            k += 1;
        }
        t[i] = c & 0xFF_FFFF;
        i += 1;
    }
    t
}

const CRC_TABLE: [u32; 256] = crc_table();

/// Remainder of data·x^24 divided by the Mode S generator.
pub fn crc24(data: &[u8]) -> u32 {
    data.iter().fold(0u32, |c, &b| ((c << 8) ^ CRC_TABLE[((c >> 16) as u8 ^ b) as usize]) & 0xFF_FFFF)
}

/// CRC of the frame's data part XOR its parity field: 0 for an intact DF17, the address for DF4/5/20/21…
pub fn syndrome(frame: &[u8]) -> u32 {
    let n = frame.len();
    let parity = (frame[n - 3] as u32) << 16 | (frame[n - 2] as u32) << 8 | frame[n - 1] as u32;
    crc24(&frame[..n - 3]) ^ parity
}

/// Bits `start..start+len` of the frame, most significant first.
pub fn field(b: &[u8], start: usize, len: usize) -> u64 {
    (start..start + len).fold(0u64, |v, i| v << 1 | (b[i / 8] >> (7 - i % 8) & 1) as u64)
}

/// A field of the 56-bit ME message (bits 32–87 of a long frame).
fn me(b: &[u8], start: usize, len: usize) -> u64 {
    field(b, 32 + start, len)
}

// ---------------------------------------------------------------- demodulation

/// One frame with a good CRC (DF11/17/18).
#[derive(Clone, Debug, Serialize)]
pub struct Frame {
    /// Sample index at 2 MS/s from the start of the stream.
    pub at: u64,
    pub bytes: Vec<u8>,
    /// Mean of the four preamble pulses over the median magnitude, dB.
    pub level_db: f32,
}

/// A frame whose parity carries an address (DF0/4/5/16/20/21): read only for aircraft already known.
#[derive(Clone, Copy, Debug)]
pub struct AddressParity {
    pub at: u64,
    pub df: u8,
    pub address: u32,
    /// The frame; a short one (DF0/4/5) fills the first seven.
    pub bytes: [u8; 14],
}

fn preamble(m: &[f32], j: usize) -> bool {
    let s = |k: usize| m[j + k];
    if !(s(0) > s(1) && s(1) < s(2) && s(2) > s(3) && s(3) < s(0) && s(4) < s(0) && s(5) < s(0) && s(6) < s(0)
        && s(7) > s(8) && s(8) < s(9) && s(9) > s(6))
    {
        return false;
    }
    let high = (s(0) + s(2) + s(7) + s(9)) / 6.0; // 2/3 of a mean pulse
    [4, 5, 11, 12, 13, 14].iter().all(|&k| s(k) < high)
}

/// dump1090's detectOutOfPhase: pulse energy spilled into the neighbouring sample.
fn out_of_phase(m: &[f32], j: usize) -> bool {
    m[j + 3] > m[j + 2] / 3.0 || m[j + 10] > m[j + 9] / 3.0 || m[j + 6] > m[j + 7] / 3.0 || m[j - 1] > m[j + 1] / 3.0
}

/// 112 bits from the 224 samples after the preamble; `corrected`: dump1090's applyPhaseCorrection (the sample
/// after a pulse ×5/4, after a gap ×4/5).
fn bits(m: &[f32], j: usize, corrected: bool) -> [u8; 14] {
    let mut w: [f32; 224] = std::array::from_fn(|k| m[j + 16 + k]);
    if corrected {
        for k in (0..222).step_by(2) {
            w[k + 2] *= if w[k] > w[k + 1] { 1.25 } else { 0.8 };
        }
    }
    let mut out = [0u8; 14];
    for i in 0..112 {
        if w[2 * i] > w[2 * i + 1] {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }
    out
}

/// Windowed sinc for x(n + ½), 16 taps (d = −7…8).
fn half_sample_kernel() -> [f32; 16] {
    let win = kaiser(16, 6.0);
    let sinc = |x: f64| if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
    let mut k: [f32; 16] = std::array::from_fn(|i| (sinc(i as f64 - 7.0 - 0.5) * win[i]) as f32);
    let s: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= s);
    k
}

/// Streaming demodulator for 2 MS/s IQ.
pub struct Demodulator {
    tail: Vec<Complex32>,
    /// Stream index of `tail[0]`.
    pos: u64,
    kernel: [f32; 16],
    pub candidates: u64,
    /// The latest chunk's median magnitude (noise).
    pub noise: f32,
    recent: Vec<(u64, Vec<u8>)>,
}

impl Default for Demodulator {
    fn default() -> Self {
        Self::new()
    }
}

impl Demodulator {
    pub fn new() -> Self {
        Self { tail: Vec::new(), pos: 0, kernel: half_sample_kernel(), candidates: 0, noise: 0.0, recent: Vec::new() }
    }

    /// Frames with a good CRC and address/parity hits in the new samples (the last 400 wait for the next call).
    pub fn push(&mut self, iq: &[Complex32]) -> (Vec<Frame>, Vec<AddressParity>) {
        let mut x = std::mem::take(&mut self.tail);
        x.extend_from_slice(iq);
        if x.len() <= OVERLAP + 16 {
            self.tail = x;
            return (Vec::new(), Vec::new());
        }
        let valid = x.len() - OVERLAP;
        let mean = x.iter().sum::<Complex32>() / x.len() as f32;
        x.iter_mut().for_each(|v| *v -= mean);
        let half: Vec<Complex32> = (0..x.len())
            .map(|n| {
                let mut acc = Complex32::default();
                for (i, &k) in self.kernel.iter().enumerate() {
                    let idx = n as i64 + i as i64 - 7;
                    if idx >= 0 && (idx as usize) < x.len() {
                        acc += x[idx as usize] * k;
                    }
                }
                acc
            })
            .collect();
        let mut frames = Vec::new();
        let mut ap = Vec::new();
        for y in [&x, &half] {
            let m: Vec<f32> = y.iter().map(|v| v.norm()).collect();
            let mut s: Vec<f32> = m.iter().step_by(7).copied().collect();
            let mid = s.len() / 2;
            let noise = *s.select_nth_unstable_by(mid, f32::total_cmp).1;
            self.noise = noise;
            let last = valid.min(m.len().saturating_sub(16 + 224 + 1));
            for j in 1..last {
                if !preamble(&m, j) {
                    continue;
                }
                self.candidates += 1;
                let level = 20.0 * ((m[j] + m[j + 2] + m[j + 7] + m[j + 9]) / 4.0 / noise.max(1e-9)).log10();
                for corrected in [false, true] {
                    if corrected && !out_of_phase(&m, j) {
                        break;
                    }
                    let b = bits(&m, j, corrected);
                    let df = b[0] >> 3;
                    let n = if df >= 16 { 14 } else { 7 };
                    let syn = syndrome(&b[..n]);
                    let ok = ((df == 17 || df == 18) && syn == 0) || (df == 11 && syn < 0x80);
                    let at = self.pos + j as u64;
                    if ok {
                        frames.push(Frame { at, bytes: b[..n].to_vec(), level_db: level });
                        break;
                    }
                    if DF_AP.contains(&df) {
                        ap.push(AddressParity { at, df, address: syn, bytes: b });
                    }
                }
            }
        }
        // the same frame seen from neighbouring samples or both phases counts once
        frames.sort_by_key(|f| f.at);
        let mut out: Vec<Frame> = Vec::new();
        for f in frames {
            if self.recent.iter().chain(out.iter().map(|o| (o.at, o.bytes.clone())).collect::<Vec<_>>().iter()).any(|(at, b)| *b == f.bytes && f.at.abs_diff(*at) <= 4) {
                continue;
            }
            out.push(f);
        }
        ap.sort_by_key(|a| a.at);
        ap.dedup_by(|a, b| a.address == b.address && a.df == b.df && a.at.abs_diff(b.at) <= 4);
        self.recent = out.iter().rev().take(16).map(|f| (f.at, f.bytes.clone())).collect();
        self.tail = x[valid..].to_vec();
        // the tail was DC-corrected with this chunk's mean; close enough for the next one
        self.pos += valid as u64;
        (out, ap)
    }
}

// ---------------------------------------------------------------- fields

/// The altitude of a position message: 12 bits, those of a reply without the one for metres.
fn altitude_ac12(ac: u64) -> Option<i32> {
    altitude_ac13((ac & 0xFC0) << 1 | ac & 0x3F)
}

/// The altitude of a reply (DF0/4/16/20): 13 bits in the order of a mode C reply's pulses. With the Q bit, where D1
/// would be, the rest counts 25 ft steps; without it, it is Gillham's code. Metres (the M bit) are not used.
fn altitude_ac13(ac: u64) -> Option<i32> {
    if ac == 0 || ac & 0x40 != 0 {
        return None;
    }
    if ac & 0x10 != 0 {
        return Some((((ac & 0x1F80) >> 2 | (ac & 0x20) >> 1 | ac & 0x0F) as i32) * 25 - 1000);
    }
    gillham_ft(code13(ac)).filter(|&ft| ft <= CEILING_FT)
}

/// Thirteen bits in the order of a mode A reply's pulses as its code, 0xABCD.
fn code13(id: u64) -> u16 {
    AC_ORDER.iter().enumerate().filter(|&(k, _)| id >> (12 - k) & 1 == 1).fold(0, |c, (_, &bit)| c | bit)
}

fn nl(lat: f64) -> u32 {
    if lat == 0.0 {
        return 59;
    }
    let a = lat.abs();
    if a == 87.0 {
        return 2;
    }
    if a > 87.0 {
        return 1;
    }
    let k = 1.0 - (std::f64::consts::PI / 30.0).cos();
    (2.0 * std::f64::consts::PI / (1.0 - k / (a.to_radians().cos().powi(2))).acos()).floor() as u32
}

/// Position from an even and an odd CPR message (17-bit values); `newest` = 0 (even) or 1. None when the two
/// fall in different longitude zones.
pub fn cpr_global(even: (u32, u32), odd: (u32, u32), newest: u8) -> Option<(f64, f64)> {
    let (la0, lo0) = (even.0 as f64 / 131072.0, even.1 as f64 / 131072.0);
    let (la1, lo1) = (odd.0 as f64 / 131072.0, odd.1 as f64 / 131072.0);
    let j = (59.0 * la0 - 60.0 * la1 + 0.5).floor();
    let mut lat0 = 360.0 / 60.0 * (j.rem_euclid(60.0) + la0);
    let mut lat1 = 360.0 / 59.0 * (j.rem_euclid(59.0) + la1);
    if lat0 >= 270.0 {
        lat0 -= 360.0;
    }
    if lat1 >= 270.0 {
        lat1 -= 360.0;
    }
    if nl(lat0) != nl(lat1) {
        return None;
    }
    let lat = if newest == 1 { lat1 } else { lat0 };
    let n = nl(lat) as f64;
    let ni = (n - newest as f64).max(1.0);
    let m = (lo0 * (n - 1.0) - lo1 * n + 0.5).floor();
    let mut lon = 360.0 / ni * (m.rem_euclid(ni) + if newest == 1 { lo1 } else { lo0 });
    if lon >= 180.0 {
        lon -= 360.0;
    }
    Some((lat, lon))
}

/// Position from one CPR message, relative to a reference within ~180 NM (the aircraft's last position).
pub fn cpr_local(cpr: (u32, u32), f: u8, reference: (f64, f64)) -> (f64, f64) {
    let (yz, xz) = (cpr.0 as f64 / 131072.0, cpr.1 as f64 / 131072.0);
    let dlat = 360.0 / (60.0 - f as f64);
    let j = (reference.0 / dlat).floor() + (0.5 + reference.0.rem_euclid(dlat) / dlat - yz).floor();
    let lat = dlat * (j + yz);
    let dlon = 360.0 / (nl(lat) as f64 - f as f64).max(1.0);
    let m = (reference.1 / dlon).floor() + (0.5 + reference.1.rem_euclid(dlon) / dlon - xz).floor();
    (lat, dlon * (m + xz))
}

/// TC 19: (speed kt, track °, kind, vertical rate ft/min).
fn velocity(b: &[u8]) -> (Option<f32>, Option<f32>, &'static str, Option<i32>) {
    let st = me(b, 5, 3);
    let vr = me(b, 37, 9) as i32;
    let vertical = (vr != 0).then(|| (vr - 1) * 64 * if me(b, 36, 1) == 1 { -1 } else { 1 });
    match st {
        1 | 2 => {
            let (vew, vns) = (me(b, 14, 10) as f32, me(b, 25, 10) as f32);
            if vew == 0.0 || vns == 0.0 {
                return (None, None, "GS", vertical);
            }
            let k = if st == 2 { 4.0 } else { 1.0 };
            let vx = (vew - 1.0) * k * if me(b, 13, 1) == 1 { -1.0 } else { 1.0 };
            let vy = (vns - 1.0) * k * if me(b, 24, 1) == 1 { -1.0 } else { 1.0 };
            (Some(vx.hypot(vy)), Some(vx.atan2(vy).to_degrees().rem_euclid(360.0)), "GS", vertical)
        }
        3 | 4 => {
            let track = (me(b, 13, 1) == 1).then(|| me(b, 14, 10) as f32 * 360.0 / 1024.0);
            let a = me(b, 25, 10) as f32;
            let speed = (a != 0.0).then(|| (a - 1.0) * if st == 4 { 4.0 } else { 1.0 });
            (speed, track, if me(b, 24, 1) == 1 { "TAS" } else { "IAS" }, vertical)
        }
        _ => (None, None, "", vertical),
    }
}

fn callsign(b: &[u8]) -> String {
    (0..8).map(|k| CHARS[me(b, 8 + 6 * k, 6) as usize] as char).collect::<String>().trim_matches([' ', '#']).to_string()
}

/// The emitter category an identification message (TC 1–4) announces, from the category set (the TC) and the code
/// within it (CA, the three bits after the TC). None when the message carries no category (CA 0, or a reserved code).
fn category(tc: u8, ca: u8) -> Option<&'static str> {
    Some(match (tc, ca) {
        (4, 1) => "light",
        (4, 2) => "small",
        (4, 3) => "large",
        (4, 4) => "high-vortex",
        (4, 5) => "heavy",
        (4, 6) => "high-performance",
        (4, 7) => "rotorcraft",
        (3, 1) => "glider",
        (3, 2) => "balloon",
        (3, 3) => "skydiver",
        (3, 4) => "ultralight",
        (3, 6) => "drone",
        (3, 7) => "spacecraft",
        (2, 1) => "emergency vehicle",
        (2, 3) => "service vehicle",
        (2, 4..=7) => "obstruction",
        _ => return None,
    })
}

// ---------------------------------------------------------------- Comm-B

/// What the message field of a DF20 or DF21 reply turned out to be.
#[derive(Clone, Debug, PartialEq)]
enum Register {
    /// 2,0
    Callsign(String),
    /// 4,0: the altitude set in the autopilot (or the flight computer's) and the pressure setting.
    Selected { altitude_ft: Option<i32>, qnh_hpa: Option<f32> },
    /// 5,0
    Track { roll_deg: Option<f32>, track_deg: f32, ground_kt: f32, true_kt: f32 },
    /// 6,0: the heading is magnetic; the vertical rate the barometric one, or else the inertial.
    Heading { heading_deg: f32, indicated_kt: f32, mach: f32, vertical_fpm: Option<i32> },
}

/// A field of a register with its status bit in front: None when it breaks the rule that a field without a value is
/// all zeros, Some(None) without a value.
fn stated(b: &[u8], status: usize, len: usize) -> Option<Option<u64>> {
    let v = me(b, status + 1, len);
    match me(b, status, 1) {
        1 => Some(Some(v)),
        _ => (v == 0).then_some(None),
    }
}

/// The same for a field whose first bit is its sign (two's complement).
fn signed(b: &[u8], status: usize, len: usize) -> Option<Option<i32>> {
    Some(stated(b, status, len)?.map(|v| if v >> (len - 1) == 1 { v as i32 - (1 << len) } else { v as i32 }))
}

fn register_40(b: &[u8]) -> Option<Register> {
    if me(b, 39, 8) != 0 || me(b, 51, 2) != 0 {
        return None;
    }
    let (mcp, fms, qnh) = (stated(b, 0, 12)?, stated(b, 13, 12)?, stated(b, 26, 12)?);
    let altitude_ft = mcp.or(fms).map(|v| v as i32 * 16);
    let qnh_hpa = qnh.map(|v| 800.0 + v as f32 * 0.1);
    let fits = (altitude_ft.is_some() || qnh_hpa.is_some())
        && [mcp, fms].iter().flatten().all(|&v| v * 16 <= 50_000)
        && qnh_hpa.is_none_or(|q| (900.0..=1080.0).contains(&q));
    fits.then_some(Register::Selected { altitude_ft, qnh_hpa })
}

fn register_50(b: &[u8]) -> Option<Register> {
    let roll_deg = signed(b, 0, 10)?.map(|v| v as f32 * 45.0 / 256.0);
    let (track, ground, rate, air) = (signed(b, 11, 11)?, stated(b, 23, 10)?, signed(b, 34, 10)?, stated(b, 45, 10)?);
    let (track_deg, ground_kt, true_kt) = ((track? as f32 * 90.0 / 512.0).rem_euclid(360.0), ground? as f32 * 2.0, air? as f32 * 2.0);
    let fits = roll_deg.is_none_or(|r| r.abs() <= 50.0)
        && rate.is_none_or(|r| (r as f32 * 8.0 / 256.0).abs() <= 8.0)
        && (40.0..=700.0).contains(&ground_kt)
        && (40.0..=600.0).contains(&true_kt)
        && (ground_kt - true_kt).abs() <= 200.0;
    fits.then_some(Register::Track { roll_deg, track_deg, ground_kt, true_kt })
}

/// The calibrated air speed of a Mach number at a pressure altitude in the standard atmosphere, kt.
fn calibrated_kt(mach: f32, altitude_ft: i32) -> f32 {
    let h = altitude_ft as f32 * 0.3048;
    let p = if h < 11_000.0 { (1.0 - 2.25577e-5 * h).powf(5.25588) } else { 0.22336 * (-(h - 11_000.0) / 6341.6).exp() };
    let ram = p * ((1.0 + 0.2 * mach * mach).powf(3.5) - 1.0);
    661.47 * (5.0 * ((ram + 1.0).powf(2.0 / 7.0) - 1.0)).sqrt()
}

fn register_60(b: &[u8], altitude_ft: Option<i32>) -> Option<Register> {
    let (heading, ias, mach) = (signed(b, 0, 11)?, stated(b, 12, 10)?, stated(b, 23, 10)?);
    let rate = |status: usize| Some(signed(b, status, 10)?.map(|v| v * 32));
    let (baro, inertial) = (rate(34)?, rate(45)?);
    let (heading_deg, indicated_kt, mach) = ((heading? as f32 * 90.0 / 512.0).rem_euclid(360.0), ias? as f32, mach? as f32 * 2.048 / 512.0);
    let fits = (40.0..=500.0).contains(&indicated_kt)
        && (0.05..=1.0).contains(&mach)
        && [baro, inertial].iter().flatten().all(|v| v.abs() <= 6000)
        // both speeds are the same air's, so with the altitude one gives the other
        && altitude_ft.is_none_or(|alt| (calibrated_kt(mach, alt) - indicated_kt).abs() <= 30.0);
    fits.then_some(Register::Heading { heading_deg, indicated_kt, mach, vertical_fpm: baro.or(inertial) })
}

/// Which register a DF20 or DF21 reply carries, when exactly one fits.
fn register(b: &[u8], altitude_ft: Option<i32>) -> Option<Register> {
    // 1,0 and 3,0 say so themselves; an empty register, or 1,7 (what the aircraft can send), ends in zeros
    if [0x10, 0x30].contains(&b[4]) || me(b, 28, 28) == 0 {
        return None;
    }
    if b[4] == 0x20 {
        let good = |c: u8| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b' ';
        let name: Vec<u8> = (0..8).map(|k| CHARS[me(b, 8 + 6 * k, 6) as usize]).collect();
        // letters and digits, then spaces to the end
        let len = name.iter().rposition(|&c| c != b' ').map_or(0, |i| i + 1);
        if len >= 2 && name.iter().all(|&c| good(c)) && !name[..len].contains(&b' ') {
            return Some(Register::Callsign(String::from_utf8_lossy(&name[..len]).into_owned()));
        }
    }
    let mut fits = [register_40(b), register_50(b), register_60(b, altitude_ft)].into_iter().flatten();
    fits.next().filter(|_| fits.next().is_none())
}

// ---------------------------------------------------------------- aircraft

#[derive(Clone, Debug, Serialize, Default)]
pub struct Aircraft {
    /// ICAO address as six hex digits; "~" in front for a DF18 non-ICAO address.
    pub icao: String,
    pub callsign: Option<String>,
    pub altitude_ft: Option<i32>,
    pub gnss_altitude_ft: Option<i32>,
    pub speed_kt: Option<f32>,
    /// "GS" ground speed, "IAS"/"TAS" air speed.
    pub speed_kind: &'static str,
    pub track_deg: Option<f32>,
    pub vertical_rate_fpm: Option<i32>,
    /// Emitter category (light, heavy, rotorcraft, glider…) from an identification message; None when it carries none.
    pub category: Option<&'static str>,
    /// How tight the aircraft says its own position is (NACp, 0–11; higher is better), from an operational-status or
    /// target-state message.
    pub nav_accuracy: Option<u8>,
    /// The ADS-B version the aircraft announces (0, 1 or 2).
    pub adsb_version: Option<u8>,
    /// The altitude set in the autopilot/FMS, feet, from a target-state message or register 4,0.
    pub selected_altitude_ft: Option<i32>,
    /// The barometric pressure setting (QNH), hPa, from a target-state message.
    pub qnh_hpa: Option<f32>,
    /// The heading set in the autopilot, magnetic, from a target-state message.
    pub selected_heading_deg: Option<f32>,
    /// Four octal digits, from replies to radars (heard twice alike) or an emergency message.
    pub squawk: Option<String>,
    /// "general", "medical", "fuel", "radio", "unlawful" or "downed", from an emergency message; None when it says
    /// that there is none.
    pub emergency: Option<&'static str>,
    /// Where the nose points, magnetic; `track_deg` is where it goes.
    pub heading_deg: Option<f32>,
    pub indicated_kt: Option<f32>,
    pub true_kt: Option<f32>,
    pub mach: Option<f32>,
    /// Positive to the right.
    pub roll_deg: Option<f32>,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Seconds (stream time) of the last position.
    pub position_s: f64,
    pub positions: u32,
    /// Frames by DF, as "17": 12.
    pub frames: BTreeMap<String, u32>,
    /// DF0/4/5/16/20/21 frames carrying this address in their parity.
    pub address_parity: u32,
    pub first_s: f64,
    pub last_s: f64,
    pub level_db: f32,
    /// Recent positions, oldest first: [lat, lon, seconds].
    pub trail: Vec<[f64; 3]>,
    #[serde(skip)]
    cpr: [Option<(f64, u32, u32)>; 2],
    /// When `altitude_ft` and the ADS-B velocity were last said, s.
    #[serde(skip)]
    altitude_s: Option<f64>,
    #[serde(skip)]
    velocity_s: Option<f64>,
    /// The latest squawk and altitude from replies, and their sample, until another reply agrees.
    #[serde(skip)]
    heard_code: Option<(u64, u16)>,
    #[serde(skip)]
    heard_altitude: Option<(u64, i32)>,
}

/// What an aircraft last said itself holds against replies for so long, s.
const FRESH_S: f64 = 30.0;

impl Aircraft {
    /// A new record, for the decoders of other links (UAT) that fill it themselves.
    pub(crate) fn heard(icao: String, first_s: f64, level_db: f32) -> Self {
        Self { icao, first_s, last_s: first_s, level_db, ..Default::default() }
    }

    /// A reply with this aircraft's address in its parity. Of the many tries a second that are only noise, one now and
    /// then comes to a known address, so a value counts when something else speaks for it: a second reply, or what is
    /// known of the aircraft.
    fn reply(&mut self, a: &AddressParity, fs: f64) {
        let (b, t) = (&a.bytes, a.at as f64 / fs);
        // the same transmission is often found at two neighbouring samples
        let another = |at: u64| a.at.abs_diff(at) > 100;
        let mut altitude = None;
        if [5, 21].contains(&a.df) {
            let code = code13(field(b, 19, 13));
            if self.heard_code.is_some_and(|(at, c)| c == code && another(at)) {
                self.squawk = Some(format!("{code:04x}"));
            }
            if self.heard_code.is_none_or(|(at, _)| another(at)) {
                self.heard_code = Some((a.at, code));
            }
        } else if let Some(alt) = altitude_ac13(field(b, 19, 13)) {
            // no aircraft climbs faster than 150 ft/s
            let near = |was: i32, since: f64| (alt - was).abs() as f64 <= 300.0 + 150.0 * since.abs();
            let known = self.altitude_ft.zip(self.altitude_s).is_some_and(|(was, at)| t - at < FRESH_S && near(was, t - at));
            if known || self.heard_altitude.is_some_and(|(at, was)| another(at) && near(was, (a.at.abs_diff(at)) as f64 / fs)) {
                (self.altitude_ft, self.altitude_s) = (Some(alt), Some(t));
                altitude = Some(alt);
            }
            if self.heard_altitude.is_none_or(|(at, _)| another(at)) {
                self.heard_altitude = Some((a.at, alt));
            }
        }
        if ![20, 21].contains(&a.df) || (a.df == 20 && altitude.is_none()) {
            return;
        }
        let said = |at: Option<f64>| at.is_some_and(|at| t - at < FRESH_S);
        let altitude = altitude.or(self.altitude_ft.filter(|_| said(self.altitude_s)));
        match register(b, altitude) {
            Some(Register::Callsign(name)) => self.callsign = Some(name),
            Some(Register::Selected { altitude_ft, qnh_hpa }) => {
                self.selected_altitude_ft = altitude_ft.or(self.selected_altitude_ft);
                self.qnh_hpa = qnh_hpa.or(self.qnh_hpa);
            }
            Some(Register::Track { roll_deg, track_deg, ground_kt, true_kt }) => {
                // it has to go with the velocity the aircraft sends by itself, if it does
                if said(self.velocity_s) {
                    if self.speed_kind == "GS" && self.speed_kt.is_some_and(|v| (v - ground_kt).abs() > 60.0) {
                        return;
                    }
                } else {
                    (self.speed_kt, self.speed_kind, self.track_deg) = (Some(ground_kt), "GS", Some(track_deg));
                }
                (self.true_kt, self.roll_deg) = (Some(true_kt), roll_deg);
            }
            Some(Register::Heading { heading_deg, indicated_kt, mach, vertical_fpm }) => {
                (self.heading_deg, self.indicated_kt, self.mach) = (Some(heading_deg), Some(indicated_kt), Some(mach));
                if !said(self.velocity_s) {
                    self.vertical_rate_fpm = vertical_fpm.or(self.vertical_rate_fpm);
                }
            }
            None => {}
        }
    }
}

/// Aircraft built from frames as they come.
#[derive(Default)]
pub struct Tracker {
    aircraft: HashMap<String, Aircraft>,
    pub frames: u64,
}

const TRAIL: usize = 120;

fn distance_km(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (la1, la2) = (a.0.to_radians(), b.0.to_radians());
    let h = ((la2 - la1) / 2.0).sin().powi(2) + la1.cos() * la2.cos() * ((b.1 - a.1).to_radians() / 2.0).sin().powi(2);
    12742.0 * h.sqrt().asin()
}

impl Tracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, frames: &[Frame], ap: &[AddressParity], fs: f64) {
        for f in frames {
            self.frame(f, fs);
        }
        for a in ap {
            let key = format!("{:06X}", a.address);
            if let Some(ac) = self.aircraft.get_mut(&key) {
                ac.address_parity += 1;
                ac.reply(a, fs);
            }
        }
    }

    fn frame(&mut self, f: &Frame, fs: f64) {
        let b = &f.bytes;
        let n = b.len() * 8;
        let df = field(b, 0, 5) as u8;
        let addr = field(b, 8, 24) as u32;
        let cf = field(b, 5, 3);
        if df == 18 && ![0, 1, 2, 5, 6].contains(&cf) {
            return;
        }
        let key = if df == 18 && cf != 0 { format!("~{addr:06X}") } else { format!("{addr:06X}") };
        let t = f.at as f64 / fs;
        self.frames += 1;
        let ac = self.aircraft.entry(key.clone()).or_insert_with(|| Aircraft { icao: key, first_s: t, level_db: f.level_db, ..Default::default() });
        *ac.frames.entry(df.to_string()).or_default() += 1;
        ac.last_s = t;
        ac.level_db = 0.8 * ac.level_db + 0.2 * f.level_db;
        if df == 11 || n < 112 {
            return;
        }
        let tc = me(b, 0, 5);
        match tc {
            1..=4 => {
                ac.callsign = Some(callsign(b)).filter(|s| !s.is_empty());
                ac.category = category(tc as u8, me(b, 5, 3) as u8).or(ac.category);
            }
            9..=18 | 20..=22 => {
                let alt = altitude_ac12(me(b, 8, 12));
                if tc <= 18 {
                    if alt.is_some() {
                        (ac.altitude_ft, ac.altitude_s) = (alt, Some(t));
                    }
                } else {
                    ac.gnss_altitude_ft = alt.or(ac.gnss_altitude_ft);
                }
                let odd = me(b, 21, 1) as u8;
                let cpr = (me(b, 22, 17) as u32, me(b, 39, 17) as u32);
                ac.cpr[odd as usize] = Some((t, cpr.0, cpr.1));
                let other = ac.cpr[1 - odd as usize];
                let fresh = ac.lat.is_some() && t - ac.position_s < 30.0;
                let pos = if fresh {
                    // after a global fix, every single message places the aircraft relative to its last position
                    Some(cpr_local(cpr, odd, (ac.lat.unwrap(), ac.lon.unwrap())))
                } else if let Some((t2, la, lo)) = other.filter(|o| (t - o.0).abs() <= CPR_PAIR_S) {
                    let _ = t2;
                    let (even, oddv) = if odd == 1 { ((la, lo), cpr) } else { (cpr, (la, lo)) };
                    cpr_global(even, oddv, odd)
                } else {
                    None
                };
                if let Some(p) = pos {
                    // a jump no aircraft can make is a decoding slip, not a position
                    let plausible = match (ac.lat, ac.lon) {
                        (Some(la), Some(lo)) if t > ac.position_s => {
                            distance_km((la, lo), p) / (t - ac.position_s).max(1.0) < 0.6 || t - ac.position_s > 120.0
                        }
                        _ => true,
                    };
                    if plausible {
                        ac.lat = Some(p.0);
                        ac.lon = Some(p.1);
                        ac.position_s = t;
                        ac.positions += 1;
                        if ac.trail.last().is_none_or(|l| t - l[2] >= 1.0) {
                            ac.trail.push([p.0, p.1, t]);
                            if ac.trail.len() > TRAIL {
                                ac.trail.remove(0);
                            }
                        }
                    }
                }
            }
            19 => {
                let (speed, track, kind, vertical) = velocity(b);
                if speed.is_some() || track.is_some() {
                    ac.speed_kt = speed;
                    ac.track_deg = track;
                    ac.speed_kind = kind;
                    ac.velocity_s = Some(t);
                }
                ac.vertical_rate_fpm = vertical.or(ac.vertical_rate_fpm);
            }
            28 => {
                // aircraft status, subtype 1: an emergency and the squawk
                if me(b, 5, 3) == 1 {
                    ac.emergency = [None, Some("general"), Some("medical"), Some("fuel"), Some("radio"), Some("unlawful"), Some("downed"), None][me(b, 8, 3) as usize];
                    ac.squawk = Some(code13(me(b, 11, 13))).filter(|&c| c != 0).map(|c| format!("{c:04x}")).or(ac.squawk.take());
                }
            }
            29 => {
                // target state and status, subtype 1 (airborne): selected altitude and heading, pressure setting,
                // position quality
                if me(b, 5, 2) == 1 {
                    let sel = me(b, 9, 11);
                    if sel != 0 {
                        ac.selected_altitude_ft = Some((sel as i32 - 1) * 32);
                    }
                    let qnh = me(b, 20, 9);
                    if qnh != 0 {
                        ac.qnh_hpa = Some(800.0 + (qnh as f32 - 1.0) * 0.8);
                    }
                    if me(b, 29, 1) == 1 {
                        ac.selected_heading_deg = Some(me(b, 30, 9) as f32 * 180.0 / 256.0);
                    }
                    let nacp = me(b, 39, 4) as u8;
                    if nacp != 0 {
                        ac.nav_accuracy = Some(nacp);
                    }
                }
            }
            31 => {
                // operational status: the ADS-B version and how tight the position is (NACp)
                if me(b, 5, 3) <= 1 {
                    ac.adsb_version = Some(me(b, 40, 3) as u8);
                    let nacp = me(b, 44, 4) as u8;
                    if nacp != 0 {
                        ac.nav_accuracy = Some(nacp);
                    }
                }
            }
            _ => {}
        }
    }

    /// Aircraft heard in the last `max_age_s` before `now_s`, most frames first. One heard only through DF11 and
    /// only once is left out (a lone DF11 is the likeliest false hit).
    pub fn aircraft(&self, now_s: f64, max_age_s: f64) -> Vec<Aircraft> {
        let mut v: Vec<Aircraft> = self
            .aircraft
            .values()
            .filter(|a| now_s - a.last_s <= max_age_s)
            .filter(|a| a.frames.keys().any(|k| k != "11") || a.frames.get("11").copied().unwrap_or(0) >= 2)
            .cloned()
            .collect();
        v.sort_by(|a, b| b.frames.values().sum::<u32>().cmp(&a.frames.values().sum::<u32>()).then(a.icao.cmp(&b.icao)));
        v
    }

    pub fn forget_older(&mut self, now_s: f64, max_age_s: f64) {
        self.aircraft.retain(|_, a| now_s - a.last_s <= max_age_s);
    }
}

// ---------------------------------------------------------------- from a recognition capture

/// What one capture showed.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub frames: u64,
    pub seconds: f32,
    pub aircraft: Vec<Aircraft>,
    /// Codes in replies to modes A and C, the most heard first.
    pub mode_ac: Vec<ModeAc>,
}

/// A code that came back in replies to modes A and C at least three times.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModeAc {
    /// Four octal digits, as a squawk is set: 7500, 7600 and 7700 are a hijacking, a radio failure and an
    /// emergency, and none of them is an altitude.
    pub code: String,
    pub replies: u32,
    /// What the same bits say in a reply to mode C, when they say an altitude aircraft fly at (up to `CEILING_FT`).
    pub altitude_ft: Option<i32>,
    /// The pulses over the median magnitude.
    pub level_db: f32,
}

/// Gillham's code reaches 126,700 ft, but above 60,000 ft nothing with a transponder flies: a squawk that reads as
/// such an altitude is no altitude.
const CEILING_FT: i32 = 60_000;

/// The altitude of a mode C reply, from its code as 0xABCD (each digit 0–7): Gillham's Gray code, the 500 ft
/// steps in D2 D4 A1 A2 A4 B1 B2 B4 and the 100 ft steps in C1 C2 C4. None for a code no altitude has.
pub fn gillham_ft(code: u16) -> Option<i32> {
    // D1 is never used for altitude, and C cannot be all zeros
    if code & 0x8889 != 0 || code & 0x70 == 0 {
        return None;
    }
    let mut hundreds = 0i32;
    for (bit, x) in [(0x10, 7), (0x20, 3), (0x40, 1)] {
        if code & bit != 0 {
            hundreds ^= x;
        }
    }
    if hundreds & 5 == 5 {
        hundreds ^= 2;
    }
    if hundreds > 5 {
        return None;
    }
    let mut fives = 0i32;
    for (bit, x) in [(0x2, 0xFF), (0x4, 0x7F), (0x1000, 0x3F), (0x2000, 0x1F), (0x4000, 0x0F), (0x100, 7), (0x200, 3), (0x400, 1)] {
        if code & bit != 0 {
            fives ^= x;
        }
    }
    if fives & 1 == 1 {
        hundreds = 6 - hundreds;
    }
    Some((fives * 5 + hundreds - 13) * 100)
}

/// The order of the code positions on the air, after the first framing pulse: C1 A1 C2 A2 C4 A4 X B1 D1 B2 D2 B4 D4,
/// as bits of 0xABCD (X, the middle one, is never sent).
const AC_ORDER: [u16; 13] = [0x10, 0x1000, 0x20, 0x2000, 0x40, 0x4000, 0, 0x100, 0x1, 0x200, 0x2, 0x400, 0x4];

/// Replies in modes A and C in a 2 MS/s stream, outside the Mode S frames `frames` found in it.
fn mode_ac(y: &[Complex32], frames: &[Frame]) -> Vec<ModeAc> {
    let m: Vec<f32> = y.iter().map(|v| v.norm()).collect();
    if m.len() < 200 {
        return Vec::new();
    }
    let mut sorted: Vec<f32> = m.iter().step_by(37).copied().collect();
    sorted.sort_by(f32::total_cmp);
    let noise = sorted[sorted.len() / 2].max(1e-9);
    // a sample's power without the noise's, on average
    let noise_power = noise * noise / std::f32::consts::LN_2;
    let at = |t: f64| -> f32 {
        let i = t.floor() as usize;
        if t < 0.0 || i + 1 >= m.len() {
            return 0.0;
        }
        let f = (t - t.floor()) as f32;
        m[i] * (1.0 - f) + m[i + 1] * f
    };
    // a pulse centred at `t`: the two samples around it hold most of its power, wherever it falls between them
    let pulse = |t: f64| -> f32 {
        let i = t.floor() as usize;
        if t < 0.0 || i + 1 >= m.len() {
            return 0.0;
        }
        (m[i] * m[i] + m[i + 1] * m[i + 1] - 2.0 * noise_power).max(0.0).sqrt()
    };
    // where a pulse whose strongest sample is `i` is centred
    let centre = |i: usize| -> f64 {
        let w = [m[i - 1] * m[i - 1], m[i] * m[i], m[i + 1] * m[i + 1]];
        i as f64 + ((w[2] - w[0]) / (w[0] + w[1] + w[2]).max(1e-12)) as f64
    };
    let busy: Vec<(usize, usize)> = frames.iter().map(|f| (f.at as usize, f.at as usize + 16 + 16 * f.bytes.len())).collect();
    let span = 20.3 * FS / 1e6;
    let mut heard: HashMap<u16, (u32, f32)> = HashMap::new();
    let mut i = 2;
    while (i as f64) + span + 8.0 < m.len() as f64 {
        let v = m[i];
        if v < 4.0 * noise || v < m[i - 1] || v <= m[i + 1] || busy.iter().any(|&(a, b)| i + 46 > a && i < b) {
            i += 1;
            continue;
        }
        let c1 = centre(i);
        // the second framing pulse 20.3 µs later (±0.4 µs, as noise moves where a pulse seems to be), the grid between
        let near = (c1 + span).round() as usize;
        let j = (near - 1..=near + 1).max_by(|&a, &b| m[a].total_cmp(&m[b])).unwrap_or(near);
        let c2 = centre(j);
        let (f1, f2) = (pulse(c1), pulse(c2));
        let lvl = (f1 + f2) / 2.0;
        let step = (c2 - c1) / 14.0;
        // noise peaks that happen to fall into place stay under five times the median; a reply heard is stronger
        let mut ok = lvl > 6.0 * noise && (c2 - c1 - span).abs() < 0.8 && f2 > 0.5 * f1 && f2 < 2.0 * f1;
        let mut code = 0u16;
        for (k, &bit) in AC_ORDER.iter().enumerate() {
            if !ok {
                break;
            }
            let p = pulse(c1 + (k + 1) as f64 * step);
            let on = p > 0.5 * lvl;
            // a pulse much stronger than the frame, a half one, or one in the X position: not a clean reply
            ok = p < 2.0 * lvl && (on || p < 0.4 * lvl) && !(on && bit == 0);
            if on {
                code |= bit;
            }
        }
        // nothing between the positions (Mode S sends a pulse every microsecond), nor just before the first framing
        // pulse and after the second
        ok = ok
            && (0..=14).all(|k| at(c1 + (k as f64 - 0.5) * step) < 0.6 * lvl)
            && pulse(c1 - step) < 0.4 * lvl
            && pulse(c2 + step) < 0.4 * lvl;
        // A reply stands out of what is around it (20 µs on both sides), not only out of the recording: in a burst of
        // something else, with silence for the rest of the time, every peak is strong. The reply's own pulses are among
        // these samples and raise their median by a fifth.
        ok = ok && {
            let mut around = m[(c1 as usize).saturating_sub(40)..(c2 as usize + 40).min(m.len())].to_vec();
            let mid = around.len() / 2;
            lvl > 5.0 * *around.select_nth_unstable_by(mid, f32::total_cmp).1
        };
        if ok && code != 0 {
            let e = heard.entry(code).or_default();
            e.0 += 1;
            e.1 += lvl;
            i = j + 2;
        } else {
            i += 1;
        }
    }
    let mut out: Vec<ModeAc> = heard
        .into_iter()
        .filter(|&(_, (n, _))| n >= 3)
        .map(|(code, (n, sum))| ModeAc {
            code: format!("{:04x}", code),
            replies: n,
            altitude_ft: gillham_ft(code).filter(|&ft| ft <= CEILING_FT),
            level_db: 20.0 * (sum / n as f32 / noise).log10(),
        })
        .collect();
    out.sort_by(|a, b| b.replies.cmp(&a.replies).then(a.code.cmp(&b.code)));
    out
}

/// Brings the signal at `offset_hz` to 2 MS/s (Mode S pulses need about 2 MHz).
pub fn to_mode_s_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    if (fs - FS).abs() < 1.0 {
        return x;
    }
    let d = (fs / FS).floor() as usize;
    let (x, fs1) = if d >= 2 {
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, 1.0e6, fs), d).process(&x, &mut y);
        (y, fs / d as f64)
    } else {
        (x, fs)
    };
    if (fs1 - FS).abs() < 1.0 { x } else { resample_poly(&x, 2000, (fs1 / 1e3).round() as usize) }
}

/// Mode S frames near `offset_hz` in a capture around `center_hz`; None without a single aircraft (see
/// `Tracker::aircraft`) or reply. A CRC tells Mode S anywhere, also in a receiver's image. Replies to modes A and C have
/// nothing to check them by, so they count only where transponders reply.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64) -> Option<Report> {
    let y = to_mode_s_rate(iq, fs, offset_hz);
    let mut d = Demodulator::new();
    let (mut frames, mut ap) = d.push(&y);
    let (f2, a2) = d.push(&vec![Complex32::default(); OVERLAP + 16]);
    frames.extend(f2);
    ap.extend(a2);
    let mut t = Tracker::new();
    t.add(&frames, &ap, FS);
    let seconds = y.len() as f64 / FS;
    let aircraft = t.aircraft(seconds, f64::INFINITY);
    let on_channel = (center_hz + offset_hz - CHANNEL_HZ).abs() <= 5e6;
    let mode_ac = if on_channel { mode_ac(&y, &frames) } else { Vec::new() };
    if aircraft.is_empty() && mode_ac.is_empty() {
        return None;
    }
    Some(Report { frames: t.frames, seconds: seconds as f32, aircraft, mode_ac })
}

// ---------------------------------------------------------------- synthetic frames (tests and the demo)

/// One simulated aircraft, flying straight.
#[derive(Clone, Debug)]
pub struct SynthAircraft {
    pub icao: u32,
    pub callsign: String,
    pub lat: f64,
    pub lon: f64,
    pub altitude_ft: i32,
    pub speed_kt: f64,
    pub track_deg: f64,
    pub vertical_rate_fpm: i32,
    /// Pulse amplitude in int8 levels.
    pub amplitude: f32,
    /// Its squawk as 0xABCD, what it answers to mode A; 0 for an aircraft that replies only in Mode S.
    pub squawk: u16,
    /// Emitter category: the set (TC 1–4) and the code within it (CA); (4, 0) sends an identification with no category.
    pub category: (u8, u8),
    /// What its target-state and operational-status messages announce.
    pub selected_altitude_ft: i32,
    pub qnh_hpa: f32,
    pub nacp: u8,
    pub adsb_version: u8,
}

impl SynthAircraft {
    /// Where it is `t` seconds later.
    pub fn at(&self, t: f64) -> (f64, f64, i32) {
        let km = self.speed_kt * 1.852 * t / 3600.0;
        let tr = self.track_deg.to_radians();
        let lat = self.lat + km * tr.cos() / 111.32;
        let lon = self.lon + km * tr.sin() / (111.32 * self.lat.to_radians().cos());
        (lat, lon, self.altitude_ft + (self.vertical_rate_fpm as f64 * t / 60.0) as i32)
    }
}

/// Bits into bytes, most significant first.
fn pack(fields: &[(u64, usize)]) -> Vec<u8> {
    let n: usize = fields.iter().map(|f| f.1).sum();
    let mut out = vec![0u8; n.div_ceil(8)];
    let mut pos = 0;
    for &(v, len) in fields {
        for i in 0..len {
            if v >> (len - 1 - i) & 1 == 1 {
                out[(pos + i) / 8] |= 0x80 >> ((pos + i) % 8);
            }
        }
        pos += len;
    }
    out
}

/// A frame with its parity; `overlay` is XORed in (interrogator code for DF11, address for DF4…).
fn with_parity(mut data: Vec<u8>, overlay: u32) -> Vec<u8> {
    let p = crc24(&data) ^ overlay;
    data.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8]);
    data
}

pub fn cpr_encode(lat: f64, lon: f64, f: u8) -> (u32, u32) {
    let dlat = 360.0 / (60.0 - f as f64);
    let yz = (131072.0 * lat.rem_euclid(dlat) / dlat + 0.5).floor();
    let rlat = dlat * (yz / 131072.0 + (lat / dlat).floor());
    let dlon = 360.0 / (nl(rlat) as f64 - f as f64).max(1.0);
    let xz = (131072.0 * lon.rem_euclid(dlon) / dlon + 0.5).floor();
    (yz as u32 & 0x1FFFF, xz as u32 & 0x1FFFF)
}

fn ac12(alt: i32) -> u64 {
    let n = ((alt + 1000) / 25) as u64;
    (n & 0x7F0) << 1 | 0x10 | n & 0xF
}

/// The frames an aircraft sends: identification, even and odd airborne position, velocity, GNSS altitude,
/// DF11 all-call replies (interrogator codes 0 and 3), a DF4 with the address in its parity, a target state, an
/// operational status, and replies with the squawk (DF5) and registers 4,0, 5,0 and 6,0 (DF20/21).
pub fn frames_of(a: &SynthAircraft, t: f64) -> Vec<Vec<u8>> {
    let (lat, lon, alt) = a.at(t);
    let head = |df: u64| vec![(df, 5), (5, 3), (a.icao as u64, 24)];
    let es = |me: Vec<(u64, usize)>| {
        let mut f = head(17);
        f.extend(me);
        with_parity(pack(&f), 0)
    };
    let mut id = vec![(a.category.0 as u64, 5), (a.category.1 as u64, 3)];
    let cs: Vec<u8> = format!("{:<8}", a.callsign).bytes().collect();
    for c in cs.iter().take(8) {
        id.push((CHARS.iter().position(|x| x == c).unwrap_or(32) as u64, 6));
    }
    let pos = |f: u8, tc: u64, alt: i32| {
        let (y, x) = cpr_encode(lat, lon, f);
        es(vec![(tc, 5), (0, 2), (0, 1), (ac12(alt), 12), (0, 1), (f as u64, 1), (y as u64, 17), (x as u64, 17)])
    };
    let tr = a.track_deg.to_radians();
    let (vx, vy) = (a.speed_kt * tr.sin(), a.speed_kt * tr.cos());
    let vr = a.vertical_rate_fpm;
    let vel = es(vec![
        (19, 5),
        (1, 3),
        (0, 1),
        (0, 1),
        (1, 3),
        ((vx < 0.0) as u64, 1),
        (vx.abs().round() as u64 + 1, 10),
        ((vy < 0.0) as u64, 1),
        (vy.abs().round() as u64 + 1, 10),
        (1, 1),
        ((vr < 0) as u64, 1),
        ((vr.unsigned_abs() / 64 + 1) as u64, 9),
        (0, 2),
        (0, 1),
        (0, 7),
    ]);
    let df11 = |ic: u32| with_parity(pack(&head(11)), ic);
    let reply = |df: u64, said: u64, register: &[(u64, usize)]| {
        with_parity(pack(&[&[(df, 5), (0, 3), (0, 5), (0, 6), (said, 13)][..], register].concat()), a.icao)
    };
    let ac13 = (ac12(alt) & 0xFC0) << 1 | ac12(alt) & 0x3F;
    // without a squawk of its own an aircraft in Mode S airspace has 1000
    let squawk = if a.squawk == 0 { 0x1000 } else { a.squawk };
    let id13 = AC_ORDER.iter().fold(0u64, |v, &bit| v << 1 | (squawk & bit != 0) as u64);
    let qnh = ((a.qnh_hpa - 800.0) / 0.8).round() as u64 + 1;
    let heading = (a.track_deg.rem_euclid(360.0) * 256.0 / 180.0) as u64;
    let state = es(vec![
        (29, 5), (1, 2), (0, 1), (0, 1), ((a.selected_altitude_ft / 32 + 1) as u64, 11), (qnh, 9), (1, 1), (heading, 9), (a.nacp as u64, 4), (0, 13),
    ]);
    let ops = es(vec![(31, 5), (0, 3), (0, 32), (a.adsb_version as u64, 3), (0, 1), (a.nacp as u64, 4), (0, 8)]);
    // still air: the true air speed is the ground speed, and the nose points along the track
    let sound_kt = 38.967854 * (288.15 - 0.0019812 * (alt as f64).min(36_089.0)).sqrt();
    let mach = a.speed_kt / sound_kt;
    let angle = |bits: u32| (a.track_deg.rem_euclid(360.0) * 512.0 / 90.0) as u64 & ((1 << bits) - 1);
    let r40 = [(1, 1), (a.selected_altitude_ft as u64 / 16, 12), (0, 13), (1, 1), (((a.qnh_hpa - 800.0) * 10.0).round() as u64, 12), (0, 17)];
    let kt2 = (a.speed_kt / 2.0) as u64;
    let r50 = [(1, 1), (0, 10), (1, 1), (angle(11), 11), (1, 1), (kt2, 10), (1, 1), (0, 10), (1, 1), (kt2, 10)];
    let rate = (vr / 32) as u64 & 0x3FF;
    let r60 = [
        (1, 1), (angle(11), 11), (1, 1), (calibrated_kt(mach as f32, alt).round() as u64, 10), (1, 1), ((mach * 250.0).round() as u64, 10), (1, 1), (rate, 10), (1, 1), (rate, 10),
    ];
    vec![
        es(id), pos(0, 11, alt), pos(1, 11, alt), vel, pos(0, 20, alt + 500), df11(0), df11(3), reply(4, ac13, &[]),
        state, ops, reply(5, id13, &[]), reply(20, ac13, &r40), reply(21, id13, &r50), reply(20, ac13, &r60),
    ]
}

/// PPM at 20 MS/s (a 0.5 µs pulse = 10 samples), a carrier offset, low-passed like HackRF's front end and taken
/// every 10th sample: 2 MS/s. `tau`: start within a 2 MS/s sample (0…1).
pub fn modulate(frame: &[u8], amplitude: f32, tau: f64, f_hz: f64, phase: f64) -> Vec<Complex32> {
    const OS: usize = 10;
    let n = frame.len() * 8;
    let mut e = vec![0f32; (16 + 2 * n + 8) * OS];
    let st = (tau * OS as f64).round() as usize + 2 * OS;
    for p in [0, 2, 7, 9] {
        e[st + p * OS..st + (p + 1) * OS].iter_mut().for_each(|v| *v = 1.0);
    }
    for k in 0..n {
        let bit = frame[k / 8] >> (7 - k % 8) & 1;
        let a = st + (16 + 2 * k + if bit == 1 { 0 } else { 1 }) * OS;
        e[a..a + OS].iter_mut().for_each(|v| *v = 1.0);
    }
    let fs = FS * OS as f64;
    let x: Vec<Complex32> = e
        .iter()
        .enumerate()
        .map(|(i, &v)| Complex32::from_polar(amplitude * v, (2.0 * std::f64::consts::PI * f_hz * i as f64 / fs + phase) as f32))
        .collect();
    let mut y = Vec::with_capacity(x.len() / OS + 1);
    ComplexDecimator::new(lowpass(81, 1.2e6, fs), OS).process(&x, &mut y);
    y
}

/// A reply in modes A or C with the code 0xABCD, as `modulate` makes a Mode S frame: 0.45 µs pulses at 20 MS/s,
/// low-passed and taken at 2 MS/s.
pub fn modulate_ac(code: u16, amplitude: f32, tau: f64, f_hz: f64, phase: f64) -> Vec<Complex32> {
    const OS: usize = 10;
    let fs = FS * OS as f64;
    let mut e = vec![0f32; 50 * OS];
    let st = (tau * OS as f64).round() as usize + 2 * OS;
    let pulse = |e: &mut Vec<f32>, us: f64| {
        let a = st + (us * fs / 1e6).round() as usize;
        e[a..a + 9].iter_mut().for_each(|v| *v = 1.0);
    };
    pulse(&mut e, 0.0);
    pulse(&mut e, 20.3);
    for (k, &bit) in AC_ORDER.iter().enumerate() {
        if bit != 0 && code & bit != 0 {
            pulse(&mut e, 1.45 * (k + 1) as f64);
        }
    }
    let x: Vec<Complex32> = e
        .iter()
        .enumerate()
        .map(|(i, &v)| Complex32::from_polar(amplitude * v, (2.0 * std::f64::consts::PI * f_hz * i as f64 / fs + phase) as f32))
        .collect();
    let mut y = Vec::with_capacity(x.len() / OS + 1);
    ComplexDecimator::new(lowpass(81, 1.2e6, fs), OS).process(&x, &mut y);
    y
}

/// The mode C code of an altitude, to the nearest 100 ft.
pub fn gillham_code(altitude_ft: i32) -> Option<u16> {
    let want = (altitude_ft as f64 / 100.0).round() as i32 * 100;
    (0..0x8000u16).find(|&c| gillham_ft(c) == Some(want))
}

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    fn gauss(&mut self) -> f32 {
        let (u, v) = (self.next().max(1e-12), self.next());
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    }
}

/// `seconds` of 2 MS/s cs8 from `t0` (seconds of flight): each aircraft sends its frames about six times a
/// second at random moments and answers radars as often, over Gaussian noise of `noise` int8 levels.
pub fn synth_cs8(aircraft: &[SynthAircraft], t0: f64, seconds: f64, noise: f32, seed: u64) -> Vec<u8> {
    let n = (FS * seconds) as usize;
    let mut rng = Lcg(seed ^ 0x1090);
    let mut x: Vec<Complex32> = (0..n).map(|_| Complex32::new(noise * rng.gauss(), noise * rng.gauss())).collect();
    for a in aircraft {
        let per_s = 6.0;
        let count = (per_s * seconds + rng.next()).floor() as usize;
        for k in 0..2 * count {
            let start = (rng.next() * n.saturating_sub(300) as f64) as usize;
            let t = t0 + start as f64 / FS;
            let frames = frames_of(a, t);
            // position and velocity more often than identification and the rest, as real transponders do
            let own = [1, 2, 3, 1, 2, 3, 0, 4, 8, 9];
            let answers = [5, 7, 7, 10, 10, 11, 11, 12, 13, 13];
            let pick = if k < count { own } else { answers }[(rng.next() * 10.0) as usize % 10];
            let y = modulate(&frames[pick], a.amplitude, rng.next(), (rng.next() - 0.5) * 100e3, rng.next() * 6.28);
            for (i, v) in y.iter().enumerate() {
                if start + i < n {
                    x[start + i] += *v;
                }
            }
        }
        if a.squawk == 0 {
            continue;
        }
        // the older radars around ask in modes A and C in turn, about twenty times a second all told
        let alt = gillham_code(a.at(t0).2);
        let count = (20.0 * seconds + rng.next()).floor() as usize;
        for k in 0..count {
            let start = (rng.next() * n.saturating_sub(100) as f64) as usize;
            let Some(code) = (if k % 2 == 0 { Some(a.squawk) } else { alt }) else { continue };
            let y = modulate_ac(code, a.amplitude, rng.next(), (rng.next() - 0.5) * 100e3, rng.next() * 6.28);
            for (i, v) in y.iter().enumerate() {
                if start + i < n {
                    x[start + i] += *v;
                }
            }
        }
    }
    x.iter().flat_map(|v| [v.re.round().clamp(-127.0, 127.0) as i8 as u8, v.im.round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// Five aircraft crossing the sky around a point, for the demo.
pub fn demo_fleet(lat: f64, lon: f64) -> Vec<SynthAircraft> {
    let place = |dn_km: f64, de_km: f64| (lat + dn_km / 111.32, lon + de_km / (111.32 * lat.to_radians().cos()));
    let mk = |icao: u32, cs: &str, (la, lo): (f64, f64), alt: i32, kt: f64, tr: f64, vr: i32, amp: f32, squawk: u16, cat: (u8, u8)| SynthAircraft {
        icao,
        callsign: cs.into(),
        lat: la,
        lon: lo,
        altitude_ft: alt,
        speed_kt: kt,
        track_deg: tr,
        vertical_rate_fpm: vr,
        amplitude: amp,
        squawk,
        category: cat,
        selected_altitude_ft: alt,
        qnh_hpa: 1013.6,
        nacp: 9,
        adsb_version: 2,
    };
    vec![
        mk(0x48AB12, "LOT3KM", place(-30.0, -60.0), 36000, 450.0, 70.0, 0, 60.0, 0x2615, (4, 3)),
        mk(0x4CA7E2, "RYR82LA", place(40.0, 25.0), 14000, 300.0, 210.0, -1280, 45.0, 0x4231, (4, 3)),
        mk(0x3C6589, "DLH1626", place(10.0, 70.0), 38000, 470.0, 275.0, 0, 30.0, 0, (4, 5)),
        mk(0x471F2A, "WZZ1WR", place(-50.0, 20.0), 23000, 380.0, 340.0, 1600, 25.0, 0, (4, 3)),
        mk(0x48C1B4, "SPLKA", place(8.0, -12.0), 2500, 95.0, 120.0, 0, 70.0, 0x3412, (4, 7)),
    ]
}

/// A synthetic capture at any rate: the 2 MS/s stream resampled to `fs` and moved to `offset_hz`.
pub fn synth_capture(fleet: &[SynthAircraft], t0: f64, seconds: f64, fs: f64, offset_hz: f64, seed: u64) -> Vec<u8> {
    let x = crate::filter::cs8_to_complex(&synth_cs8(fleet, t0, seconds, 3.0, seed));
    let k = 1000.0;
    let mut y = if (fs - FS).abs() < 1.0 { x } else { resample_poly(&x, (fs / k).round() as usize, (FS / k) as usize) };
    Mixer::new(-offset_hz, fs).process(&mut y);
    y.iter().flat_map(|v| [(v.re * 128.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 128.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn known_frames_decode() {
        for h in ["8D4840D6202CC371C32CE0576098", "8D40621D58C382D690C8AC2863A7", "8D40621D58C386435CC412692AD6", "8D485020994409940838175B284F"] {
            assert_eq!(syndrome(&hex(h)), 0, "{h}");
        }
        assert_eq!(callsign(&hex("8D4840D6202CC371C32CE0576098")), "KLM1023");
        let (e, o) = (hex("8D40621D58C382D690C8AC2863A7"), hex("8D40621D58C386435CC412692AD6"));
        assert_eq!(altitude_ac12(me(&e, 8, 12)), Some(38000));
        let (s, tr, _, vr) = velocity(&hex("8D485020994409940838175B284F"));
        assert_eq!((s.unwrap().round(), tr.unwrap().round(), vr), (159.0, 183.0, Some(-832)));
        let cpr = |b: &[u8]| (me(b, 22, 17) as u32, me(b, 39, 17) as u32);
        let (lat, lon) = cpr_global(cpr(&e), cpr(&o), 0).unwrap();
        assert!((lat - 52.2572).abs() < 1e-3 && (lon - 3.91937).abs() < 1e-3, "{lat} {lon}");
        // a single message relative to a nearby reference lands in the same place
        let (la2, lo2) = cpr_local(cpr(&e), 0, (52.0, 4.0));
        assert!((la2 - lat).abs() < 1e-4 && (lo2 - lon).abs() < 1e-4, "{la2} {lo2}");
    }

    fn test_aircraft(amplitude: f32) -> SynthAircraft {
        SynthAircraft {
            icao: 0x48AB12,
            callsign: "TEST123".into(),
            lat: 51.4321,
            lon: 19.8765,
            altitude_ft: 35000,
            speed_kt: 452.0,
            track_deg: 123.0,
            vertical_rate_fpm: 1024,
            amplitude,
            squawk: 0,
            category: (4, 0),
            selected_altitude_ft: 36000,
            qnh_hpa: 1013.6,
            nacp: 9,
            adsb_version: 2,
        }
    }

    #[test]
    fn synthetic_frames_round_trip() {
        let a = test_aircraft(1.0);
        for f in frames_of(&a, 0.0) {
            let df = f[0] >> 3;
            assert!([4, 5, 11, 17, 20, 21].contains(&df));
            if df == 17 {
                assert_eq!(syndrome(&f), 0);
            }
        }
    }

    /// Frames of one aircraft in noise at a given SNR (pulse amplitude over noise RMS).
    fn run(snr_db: f32, seed: u64) -> (usize, usize, Option<Aircraft>, usize) {
        let noise = 4.0;
        let amp = noise * std::f32::consts::SQRT_2 * 10f32.powf(snr_db / 20.0);
        let a = test_aircraft(amp); // frames_of(_, 0.0): always the starting position
        let n = 2_000_000usize;
        let mut rng = Lcg(seed);
        let mut x: Vec<Complex32> = (0..n).map(|_| Complex32::new(noise * rng.gauss(), noise * rng.gauss())).collect();
        let frames = frames_of(&a, 0.0);
        let mut sent = 0;
        let mut pos = 1000;
        while pos + 400 < n && sent < 160 {
            let f = &frames[sent % frames.len()];
            let y = modulate(f, amp, rng.next(), (rng.next() - 0.5) * 300e3, rng.next() * 6.28);
            for (i, v) in y.iter().enumerate() {
                x[pos + i] += *v;
            }
            sent += 1;
            pos += 600 + (rng.next() * 5000.0) as usize;
        }
        let cs8: Vec<u8> = x.iter().flat_map(|v| [v.re.round().clamp(-128.0, 127.0) as i8 as u8, v.im.round().clamp(-128.0, 127.0) as i8 as u8]).collect();
        let iq = cs8_to_complex(&cs8);
        let mut d = Demodulator::new();
        let (f, ap) = d.push(&iq);
        let mut t = Tracker::new();
        t.add(&f, &ap, FS);
        let list = t.aircraft(1.0, f64::INFINITY);
        let good = f.len() + ap.iter().filter(|h| h.address == a.icao).count();
        let foreign = list.iter().filter(|x| x.icao != "48AB12").count();
        (good, sent, list.into_iter().find(|x| x.icao == "48AB12"), foreign)
    }

    #[test]
    fn decodes_synthetic_frames_in_noise() {
        let (good, sent, ac, foreign) = run(20.0, 1);
        assert!(good as f32 >= 0.95 * sent as f32, "{good}/{sent}");
        assert_eq!(foreign, 0);
        let ac = ac.expect("aircraft");
        assert_eq!(ac.callsign.as_deref(), Some("TEST123"));
        assert_eq!((ac.altitude_ft, ac.gnss_altitude_ft), (Some(35000), Some(35500)));
        assert!((ac.lat.unwrap() - 51.4321).abs() < 1e-4 && (ac.lon.unwrap() - 19.8765).abs() < 2e-4, "{ac:?}");
        assert!((ac.speed_kt.unwrap() - 452.0).abs() < 1.5 && (ac.track_deg.unwrap() - 123.0).abs() < 0.5);
        assert!(ac.address_parity > 0);
        // still the whole picture at 11 dB, never a made-up address
        let (_, _, ac, foreign) = run(11.0, 2);
        assert_eq!(foreign, 0);
        let ac = ac.expect("aircraft at 11 dB");
        assert!(ac.callsign.is_some() && ac.lat.is_some() && ac.speed_kt.is_some(), "{ac:?}");
    }

    #[test]
    fn target_state_and_operational_status_fill_the_quality_fields() {
        let icao = 0x48AB12u32;
        let mk17 = |m: Vec<(u64, usize)>| {
            let mut f = vec![(17u64, 5), (5, 3), (icao as u64, 24)];
            f.extend(m);
            with_parity(pack(&f), 0)
        };
        // identification (TC4, CA5 = heavy) with the callsign
        let id = {
            let mut m = vec![(4u64, 5), (5, 3)];
            for c in b"ABCD1234" {
                m.push((CHARS.iter().position(|x| x == c).unwrap() as u64, 6));
            }
            mk17(m)
        };
        // target state (TC29 subtype 1): selected altitude 36000 ft (N=1126), QNH 1013.6 (N=268), heading 66.8° (95),
        // NACp 9
        let ts = mk17(vec![(29, 5), (1, 2), (0, 1), (0, 1), (1126, 11), (268, 9), (1, 1), (95, 9), (9, 4), (0, 1), (0, 2), (0, 10)]);
        // operational status (TC31 subtype 0): ADS-B version 2, NACp 9
        let ops = mk17(vec![(31, 5), (0, 3), (0, 16), (0, 16), (2, 3), (0, 1), (9, 4), (0, 2), (0, 2), (0, 1), (0, 1), (0, 1), (0, 1)]);
        // through the full chain: modulation, a frequency offset, noise, demodulation
        let mut rng = Lcg(5);
        let n = 500_000usize;
        let mut x: Vec<Complex32> = (0..n).map(|_| Complex32::new(4.0 * rng.gauss(), 4.0 * rng.gauss())).collect();
        let mut at = 2000;
        for f in [&id, &ts, &ops, &id, &ts, &ops] {
            let y = modulate(f, 60.0, rng.next(), (rng.next() - 0.5) * 200e3, rng.next() * 6.28);
            for (i, v) in y.iter().enumerate() {
                x[at + i] += *v;
            }
            at += 3000;
        }
        let (frames, ap) = Demodulator::new().push(&x);
        let mut t = Tracker::new();
        t.add(&frames, &ap, FS);
        let list = t.aircraft(1.0, f64::INFINITY);
        let ac = list.iter().find(|a| a.icao == "48AB12").expect("aircraft");
        assert_eq!((ac.category, ac.adsb_version, ac.nav_accuracy), (Some("heavy"), Some(2), Some(9)), "{ac:?}");
        assert_eq!((ac.selected_altitude_ft, ac.selected_heading_deg), (Some(36000), Some(66.796875)), "{ac:?}");
        assert!((ac.qnh_hpa.unwrap() - 1013.6).abs() < 0.5, "{:?}", ac.qnh_hpa);
    }

    #[test]
    fn known_replies_decode() {
        // sample frames of pyModeS, one for each register
        let read = |h: &str, alt: Option<i32>| {
            let b = hex(h);
            assert!(DF_AP.contains(&(field(&b, 0, 5) as u8)), "{h}");
            register(&b, alt)
        };
        assert_eq!(read("A000083E202CC371C31DE0AA1CCF", None), Some(Register::Callsign("KLM1017".into())));
        assert_eq!(read("A000029C85E42F313000007047D3", None), Some(Register::Selected { altitude_ft: Some(3008), qnh_hpa: Some(1020.0) }));
        let Some(Register::Track { roll_deg, track_deg, ground_kt, true_kt }) = read("A000139381951536E024D4CCF6B5", None) else { panic!("5,0") };
        assert_eq!((roll_deg, track_deg, ground_kt, true_kt), (Some(2.109375), 114.2578125, 438.0, 424.0));
        let Some(Register::Heading { heading_deg, indicated_kt, mach, vertical_fpm }) = read("A00004128F39F91A7E27C46ADC21", None) else { panic!("6,0") };
        assert_eq!((heading_deg, indicated_kt, vertical_fpm), (42.71484375, 252.0, Some(-1920)));
        assert!((mach - 0.42).abs() < 1e-3);
        // altitude and squawk of a reply
        let b = hex("A02014B400000000000000F9D514");
        assert_eq!(altitude_ac13(field(&b, 19, 13)), Some(32300));
        assert_eq!(format!("{:04x}", code13(field(&hex("A800292DFFBBA9383FFCEB903D01"), 19, 13))), "1346");
        // Gillham's code in a reply says what it says in mode C; metres are left out
        let code = gillham_code(12_300).unwrap();
        let ac = AC_ORDER.iter().fold(0u64, |v, &bit| v << 1 | (code & bit != 0) as u64);
        assert_eq!((altitude_ac13(ac), altitude_ac13(ac | 0x40)), (Some(12_300), None));
    }

    #[test]
    fn replies_fill_what_adsb_does_not_send() {
        // no ADS-B at all: DF11 names the aircraft, the replies say the rest; noise, frequency offsets, any phase
        let a = SynthAircraft { squawk: 0x2615, amplitude: 40.0, ..test_aircraft(0.0) };
        let frames = frames_of(&a, 0.0);
        let mut rng = Lcg(11);
        let mut x: Vec<Complex32> = (0..1_000_000).map(|_| Complex32::new(4.0 * rng.gauss(), 4.0 * rng.gauss())).collect();
        for k in 0..40 {
            let y = modulate(&frames[[5, 7, 10, 11, 12, 13][k % 6]], 40.0, rng.next(), (rng.next() - 0.5) * 300e3, rng.next() * 6.28);
            let at = 2000 + 20_000 * k + (rng.next() * 5000.0) as usize;
            y.iter().enumerate().for_each(|(i, v)| x[at + i] += *v);
        }
        let (f, ap) = Demodulator::new().push(&x);
        let mut t = Tracker::new();
        t.add(&f, &ap, FS);
        let list = t.aircraft(1.0, f64::INFINITY);
        assert_eq!(list.len(), 1, "{list:?}");
        let ac = &list[0];
        assert_eq!((ac.squawk.as_deref(), ac.altitude_ft, ac.selected_altitude_ft), (Some("2615"), Some(35000), Some(36000)), "{ac:?}");
        assert!((ac.qnh_hpa.unwrap() - 1013.6).abs() < 0.06 && ac.speed_kind == "GS" && ac.vertical_rate_fpm == Some(1024), "{ac:?}");
        for (got, want, by) in [(ac.speed_kt, 452.0, 2.0), (ac.true_kt, 452.0, 2.0), (ac.track_deg, 123.0, 0.3), (ac.heading_deg, 123.0, 0.3), (ac.mach, 0.784, 0.01)] {
            assert!((got.unwrap() - want).abs() <= by, "{got:?} {want} {ac:?}");
        }
        assert!((calibrated_kt(ac.mach.unwrap(), 35000) - ac.indicated_kt.unwrap()).abs() < 3.0, "{ac:?}");
    }

    #[test]
    fn a_chance_address_changes_nothing() {
        // random replies that happen to carry a known aircraft's address: seldom does one agree with what is known
        let a = test_aircraft(40.0);
        let mut t = Tracker::new();
        let own: Vec<Frame> = frames_of(&a, 0.0).into_iter().filter(|f| f[0] >> 3 == 17).map(|bytes| Frame { at: 1000, bytes, level_db: 20.0 }).collect();
        t.add(&own, &[], FS);
        let before = t.aircraft(1.0, f64::INFINITY)[0].clone();
        let mut rng = Lcg(21);
        let mut changed = 0;
        for k in 0..2000u64 {
            let mut t2 = Tracker { aircraft: t.aircraft.clone(), frames: 0 };
            let mut bytes: [u8; 14] = std::array::from_fn(|_| (rng.next() * 256.0) as u8);
            let df = DF_AP[k as usize % 6];
            bytes[0] = df << 3 | bytes[0] & 7;
            t2.add(&[], &[AddressParity { at: 400_000 + k, df, address: a.icao, bytes }], FS);
            let ac = &t2.aircraft(1.0, f64::INFINITY)[0];
            assert_eq!(ac.squawk, None, "one reply is no squawk");
            changed += (ac.altitude_ft != before.altitude_ft || ac.heading_deg.is_some() || ac.roll_deg.is_some() || ac.true_kt.is_some()
                || ac.callsign != before.callsign || ac.qnh_hpa != before.qnh_hpa) as u32;
        }
        assert!(changed <= 20, "{changed} of 2000");
    }

    #[test]
    fn synth_stream_tracks_moving_aircraft() {
        let a = SynthAircraft { amplitude: 40.0, ..test_aircraft(0.0) };
        let mut d = Demodulator::new();
        let mut t = Tracker::new();
        for k in 0..8 {
            let cs8 = synth_cs8(std::slice::from_ref(&a), k as f64 * 0.5, 0.5, 3.0, k);
            let (f, ap) = d.push(&cs8_to_complex(&cs8));
            t.add(&f, &ap, FS);
        }
        let list = t.aircraft(4.0, f64::INFINITY);
        assert_eq!(list.len(), 1, "{list:?}");
        let (lat, lon, _) = a.at(4.0);
        let ac = &list[0];
        assert!((ac.lat.unwrap() - lat).abs() < 0.02 && (ac.lon.unwrap() - lon).abs() < 0.03, "{ac:?} vs {lat} {lon}");
        assert!(ac.positions >= 3);
    }

    #[test]
    fn demo_capture_is_recognised_at_the_apps_rates() {
        let fleet = demo_fleet(52.23, 21.01);
        for (fs, off) in [(4.56e6, 250e3), (20e6, -3e6)] {
            let iq = cs8_to_complex(&synth_capture(&fleet, 30.0, if fs > 5e6 { 0.3 } else { 1.5 }, fs, off, 3));
            let r = report(&iq, fs, CHANNEL_HZ - off, off).expect("report");
            assert!(r.aircraft.len() >= 3, "{fs}: {:?}", r.aircraft.iter().map(|a| &a.icao).collect::<Vec<_>>());
        }
    }

    #[test]
    fn report_from_a_wider_capture() {
        // the app's narrow capture: 4.56 MS/s, the 1090 signal 250 kHz off centre
        let a = SynthAircraft { amplitude: 40.0, ..test_aircraft(0.0) };
        let x = cs8_to_complex(&synth_cs8(std::slice::from_ref(&a), 0.0, 1.5, 3.0, 9));
        let mut y = resample_poly(&x, 57, 25);
        Mixer::new(-250e3, 4.56e6).process(&mut y);
        let r = report(&y, 4.56e6, CHANNEL_HZ - 250e3, 250e3).expect("report");
        assert_eq!(r.aircraft.len(), 1);
        assert_eq!(r.aircraft[0].callsign.as_deref(), Some("TEST123"));
        assert!(r.mode_ac.is_empty(), "{:?}", r.mode_ac);
    }

    #[test]
    fn gillham_is_a_gray_code_from_minus_1200_ft() {
        let mut by_alt: BTreeMap<i32, u16> = BTreeMap::new();
        for c in 0..0x8000u16 {
            if let Some(a) = gillham_ft(c) {
                assert!(by_alt.insert(a, c).is_none(), "{a} twice");
            }
        }
        let alts: Vec<i32> = by_alt.keys().copied().collect();
        assert_eq!((alts[0], *alts.last().unwrap(), alts.len()), (-1200, 126_700, 1280));
        // one bit changes from each 100 ft to the next
        for w in by_alt.values().collect::<Vec<_>>().windows(2) {
            assert_eq!((w[0] ^ w[1]).count_ones(), 1, "{:04x} {:04x}", w[0], w[1]);
        }
        // the emergency codes are no altitude
        for c in [0x7500, 0x7600, 0x7700] {
            assert_eq!(gillham_ft(c), None);
        }
    }

    #[test]
    fn mode_a_and_c_replies_are_read_among_mode_s_frames() {
        // an aircraft squawking an emergency at 4,500 ft, another with ADS-B, their pulses 17 and 20 dB over the noise;
        // 1.5 s at 2 MS/s, then at 4.56 MS/s
        let a = SynthAircraft { amplitude: 30.0, squawk: 0x7700, vertical_rate_fpm: 0, altitude_ft: 4500, ..test_aircraft(0.0) };
        let b = SynthAircraft { icao: 0x4CA7E2, amplitude: 40.0, squawk: 0x2615, ..test_aircraft(0.0) };
        let x = cs8_to_complex(&synth_cs8(&[a, b], 0.0, 1.5, 3.0, 5));
        for (fs, off) in [(2e6, 0.0), (4.56e6, 250e3)] {
            let mut y = if fs == 2e6 { x.clone() } else { resample_poly(&x, 57, 25) };
            Mixer::new(-off, fs).process(&mut y);
            let r = report(&y, fs, CHANNEL_HZ - off, off).expect("report");
            let codes: Vec<(&str, Option<i32>)> = r.mode_ac.iter().map(|m| (m.code.as_str(), m.altitude_ft)).collect();
            for want in [("7700", None), ("2615", None)] {
                assert!(codes.contains(&want), "{fs}: {codes:?}");
            }
            assert!(codes.contains(&("0120", Some(35_000))) || codes.iter().any(|c| c.1 == Some(35_000)), "{fs}: {codes:?}");
            assert!(codes.iter().any(|c| c.1 == Some(4500)), "{fs}: {codes:?}");
            assert_eq!(codes.len(), 4, "{fs}: {codes:?}");
            assert!(r.mode_ac.iter().all(|m| m.replies >= 5 && m.level_db > 10.0), "{:?}", r.mode_ac);
        }
    }

    #[test]
    fn noise_and_pulse_pairs_are_no_reply() {
        let mut rng = Lcg(3);
        let mut x: Vec<Complex32> = (0..2_000_000).map(|_| Complex32::new(3.0 * rng.gauss(), 3.0 * rng.gauss())).collect();
        // DME-like pairs, 3.5 µs pulses 12 µs apart, many times a second
        for k in 0..2000 {
            let s = 997 * k;
            for p in [s, s + 24] {
                x[p..p + 7].iter_mut().for_each(|v| *v += Complex32::new(40.0, 0.0));
            }
        }
        assert!(mode_ac(&x, &[]).is_empty());
    }

    /// Something else in short bursts with silence between them, as a recording at 208 MHz had it (0.36 ms every 4 ms):
    /// peaks that fall into place are far over the silence, but only four times over the burst itself.
    #[test]
    fn peaks_in_bursts_are_no_reply() {
        let mut rng = Lcg(3);
        let mut x: Vec<Complex32> = (0..2_000_000)
            .map(|i| Complex32::new(if i % 8000 < 728 { 6.0 } else { 0.0 } + 0.4 * rng.gauss(), 0.4 * rng.gauss()))
            .collect();
        // the two framing pulses and those of the code 1014, on a grid of 1.45 µs
        for burst in 0..250 {
            for k in [0, 1, 2, 13, 14] {
                x[burst * 8000 + 300 + (k as f64 * 2.9).round() as usize] = Complex32::new(25.0, 0.0);
            }
        }
        let heard = mode_ac(&x, &[]);
        assert!(heard.is_empty(), "{heard:?}");
    }

    /// Without a CRC a reply is one only where transponders reply; an aircraft's Mode S frames are its own anywhere.
    #[test]
    fn replies_without_a_check_count_only_on_their_channel() {
        let a = SynthAircraft { amplitude: 40.0, squawk: 0x2615, ..test_aircraft(0.0) };
        let x = cs8_to_complex(&synth_cs8(std::slice::from_ref(&a), 0.0, 1.5, 3.0, 9));
        let on = report(&x, FS, CHANNEL_HZ, 0.0).expect("on the channel");
        assert!(on.mode_ac.iter().any(|m| m.code == "2615"), "{:?}", on.mode_ac);
        let off = report(&x, FS, 208.064e6, 0.0).expect("an image");
        assert_eq!((off.aircraft.len(), off.mode_ac.len()), (1, 0), "{:?}", off.mode_ac);
    }
}
