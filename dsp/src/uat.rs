//! UAT (Universal Access Transceiver, RTCA DO-282), the second ADS-B of the United States: aircraft that fly below
//! 18,000 ft may report themselves on 978 MHz instead of Mode S at 1090 MHz, and ground stations send weather and the
//! traffic their radars see back up (FIS-B, TIS-B) in the first part of every second.
//!
//! Binary CPFSK at 1.041667 Mbit/s, ±312.5 kHz, read here as the sign of the frequency, which at each bit of a frame
//! whose code held is also the card's constellation: two levels of FSK. A frame opens with a 36-bit
//! sync (an uplink's is a downlink's turned over), then octets under a Reed–Solomon code over GF(256): 30 in a short
//! aircraft frame (18 of data), 48 in a long one (34), 552 in a ground uplink, as six blocks of 92 (72 of data)
//! interleaved octet by octet. A frame counts only when its code holds.
//!
//! What aircraft say goes into the records of ADS-B (adsb.rs): address, call sign, position, altitudes, velocity. Of
//! uplinks the weather in words (FIS-B product 413: METAR, TAF, winds aloft, pilots' reports), in letters of six bits.
//! Radar pictures, warnings with their areas and the traffic relayed from radars are not read.
//!
//! The fields are DO-282's as dump978 (Oliver Jowett) reads them; the code is our own. The contents of frames have been
//! checked on the real ones that dump978 publishes, the way from the radio to them on synthetic signals only.

use std::collections::{BTreeMap, HashSet};

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::adsb::Aircraft;
use crate::constellation::Constellation;
use crate::filter::{ComplexDecimator, lowpass, taps_for};
use crate::fm::Mixer;
use crate::rs::ReedSolomon;

pub const CHANNEL_HZ: f64 = 978e6;
const BIT_RATE: f64 = 1_041_666.667;
const DOWN_SYNC: u64 = 0xE_ACDD_A4E2;
const SYNC_BITS: usize = 36;
const SYNC_ERRORS: u32 = 4;
const SHORT: usize = 30;
const LONG: usize = 48;
const BLOCK: usize = 92;
const BLOCKS: usize = 6;
const UPLINK: usize = BLOCK * BLOCKS;
/// How fast the bit clock follows the frame.
const TIMING_GAIN: f64 = 0.04;
const CHARS: &[u8; 40] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ  ..";

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// Aircraft frames whose code held.
    pub frames: u32,
    /// Ground uplinks whose six blocks all held, and the stations they came from.
    pub uplinks: u32,
    pub stations: u32,
    /// The weather they sent, the latest of each kind for each place.
    pub weather: Vec<Bulletin>,
    pub seconds: f64,
    pub aircraft: Vec<Aircraft>,
    /// The bits of those frames, as the frequency at each.
    pub constellation: Option<Constellation>,
}

/// A weather report as the ground station sent it, in the code pilots read.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bulletin {
    /// "METAR", "SPECI", "TAF", "WINDS", "PIREP"...
    pub kind: String,
    /// The airport or place, as in the report.
    pub place: String,
    /// Everything after them.
    pub text: String,
}

/// FIS-B's six-bit letters. 28 is a tab: the next letter's number says how many spaces.
const DLAC: &[u8; 64] = b"\x03ABCDEFGHIJKLMNOPQRSTUVWXYZ\x1A\t\x1E\n| !\"#$%&'()*+,-./0123456789:;<=>?";
const GENERIC_TEXT: u16 = 413;

fn letters(b: &[u8]) -> String {
    let mut out = String::new();
    let mut tab = false;
    for k in 0..b.len() * 8 / 6 {
        let (i, shift) = (k * 6 / 8, k * 6 % 8);
        let two = (b[i] as u16) << 8 | b.get(i + 1).copied().unwrap_or(0) as u16;
        let v = (two >> (10 - shift) & 63) as usize;
        if std::mem::take(&mut tab) {
            out.extend(std::iter::repeat_n(' ', v));
        } else if v == 28 {
            tab = true;
        } else {
            out.push(DLAC[v] as char);
        }
    }
    out
}

/// The text reports in an uplink's 432 octets: eight of header, then frames with their length (9 bits) and type.
fn bulletins(u: &[u8]) -> Vec<Bulletin> {
    let mut out = Vec::new();
    // the station says whether there is anything
    if u[6] & 0x20 == 0 {
        return out;
    }
    let mut b = &u[8..];
    while let [first, second, rest @ ..] = b {
        let len = (*first as usize) << 1 | (second >> 7) as usize;
        let Some(frame) = rest.get(..len).filter(|_| len > 0) else { break };
        b = &rest[len..];
        if second & 15 == 0 {
            text_product(frame, &mut out);
        }
    }
    out
}

/// A FIS-B product (type 0): flags, its number (11 bits), whether it is a part of a longer one, and when it was made.
fn text_product(f: &[u8], out: &mut Vec<Bulletin>) {
    let &[a, b, c, ..] = f else { return };
    let (product, part) = ((a as u16 & 0x1F) << 6 | b as u16 >> 2, b & 2 != 0);
    // hours and minutes, perhaps with seconds, perhaps with the date
    let at = [4, 5, 5, 6][(b as usize & 1) << 1 | c as usize >> 7];
    if product != GENERIC_TEXT || part || f.len() <= at {
        return;
    }
    for report in letters(&f[at..]).split(['\x1E', '\x03']) {
        let mut words = report.split_whitespace();
        let (Some(kind), Some(place)) = (words.next(), words.next()) else { continue };
        // some end in an equals sign, as teleprinters had it
        let text = words.collect::<Vec<_>>().join(" ");
        let text = text.trim_end_matches('=').trim_end();
        if kind.len() >= 3 && kind.chars().all(|c| c.is_ascii_uppercase() || c == '.') && !text.is_empty() {
            out.push(Bulletin { kind: kind.into(), place: place.into(), text: text.into() });
        }
    }
}

/// Bits kept for the constellation.
const LEVELS: usize = 20_000;

struct Codes {
    short: ReedSolomon,
    long: ReedSolomon,
    uplink: ReedSolomon,
}

impl Codes {
    fn new() -> Self {
        Self { short: ReedSolomon::new(0x187, 1, 120, 12), long: ReedSolomon::new(0x187, 1, 120, 14), uplink: ReedSolomon::new(0x187, 1, 120, 20) }
    }
}

/// The frequency of the channel `offset_hz` from the centre, sample by sample (radians a sample), its power, and the
/// rate they are at.
fn discriminate(iq: &[Complex32], fs: f64, offset_hz: f64) -> (Vec<f32>, Vec<f32>, f64) {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let d = ((fs / 2.0e6).floor() as usize).max(1);
    let mut y = Vec::with_capacity(x.len() / d + 1);
    ComplexDecimator::new(lowpass(taps_for(25, 2.28e6, fs), 650e3, fs), d).process(&x, &mut y);
    let mut prev = Complex32::new(0.0, 0.0);
    let f = y.iter().map(|&v| (v * std::mem::replace(&mut prev, v).conj()).arg()).collect();
    (f, y.iter().map(|v| v.norm_sqr()).collect(), fs / d as f64)
}

fn at(f: &[f32], pos: f64) -> f32 {
    let i = pos.max(0.0) as usize;
    match (f.get(i), f.get(i + 1)) {
        (Some(a), Some(b)) => a + (b - a) * (pos - i as f64) as f32,
        _ => 0.0,
    }
}

fn sync_bit(k: usize) -> bool {
    DOWN_SYNC >> (SYNC_BITS - 1 - k) & 1 == 1
}

/// Where a sync starts, as found by its hard bits: the place, and whether it is an uplink's.
fn find_sync(hard: &[bool], from: usize, to: usize, sps: f64) -> Option<(usize, bool)> {
    'next: for p in from..to {
        let (mut wrong, mut right) = (0u32, 0u32);
        for k in 0..SYNC_BITS {
            let i = (p as f64 + k as f64 * sps).round() as usize;
            if hard[i] == sync_bit(k) {
                right += 1;
            } else {
                wrong += 1;
            }
            if wrong > SYNC_ERRORS && right > SYNC_ERRORS {
                continue 'next;
            }
        }
        return Some((p, wrong > SYNC_ERRORS));
    }
    None
}

/// The sync's place to a fraction of a sample, the frequency's middle and half its swing.
fn settle(f: &[f32], p: usize, sps: f64, up: bool) -> (f64, f32, f32) {
    let sign = |k: usize| if sync_bit(k) != up { 1.0 } else { -1.0 };
    let score = |s: f64| (0..SYNC_BITS).map(|k| sign(k) * at(f, s + k as f64 * sps)).sum::<f32>();
    let start = (-6..=6).map(|q| p as f64 + q as f64 * 0.125).max_by(|a, b| score(*a).total_cmp(&score(*b))).unwrap();
    let (mut hi, mut lo, mut n_hi, mut n_lo) = (0f32, 0f32, 0f32, 0f32);
    for k in 0..SYNC_BITS {
        let v = at(f, start + k as f64 * sps);
        if sign(k) > 0.0 {
            (hi, n_hi) = (hi + v, n_hi + 1.0);
        } else {
            (lo, n_lo) = (lo + v, n_lo + 1.0);
        }
    }
    let (hi, lo) = (hi / n_hi, lo / n_lo);
    (start, (hi + lo) / 2.0, ((hi - lo) / 2.0).max(1e-6))
}

/// `n` bits from `start` on, the bit clock following them; and the frequency at each, the sync's middle at 0 and its
/// swing at 1.
fn read_bits(f: &[f32], start: f64, n: usize, sps: f64, dc: f32, unit: f32) -> (Vec<bool>, Vec<f32>) {
    let mut out = Vec::with_capacity(n);
    let mut levels = Vec::with_capacity(n);
    let mut t = start;
    for k in 0..n {
        let v = (at(f, t) - dc) / unit;
        levels.push(v);
        let b = v > 0.0;
        if k > 0 && b != out[k - 1] {
            // where the frequency crosses its middle between them is where the bit begins
            let e = (at(f, t - sps / 2.0) - dc) / unit;
            t -= TIMING_GAIN * sps * (e * v.signum()).clamp(-1.0, 1.0) as f64;
        }
        out.push(b);
        t += sps;
    }
    (out, levels)
}

fn octets(bits: &[bool]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0u8, |v, &b| v << 1 | b as u8)).collect()
}

/// An aircraft frame put right: its data octets, 18 or 34.
fn downlink(b: &[u8], codes: &Codes) -> Option<Vec<u8>> {
    if b.len() < SHORT {
        return None;
    }
    if b.len() >= LONG {
        let mut w = b[..LONG].to_vec();
        if codes.long.correct(&mut w).is_some() && w[0] >> 3 != 0 {
            return Some(w[..LONG - 14].to_vec());
        }
    }
    let mut w = b[..SHORT].to_vec();
    (codes.short.correct(&mut w).is_some() && w[0] >> 3 == 0).then(|| w[..SHORT - 12].to_vec())
}

/// A ground uplink put right: its 432 data octets, block after block.
fn uplink(b: &[u8], codes: &Codes) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(BLOCKS * (BLOCK - 20));
    for block in 0..BLOCKS {
        let mut w: Vec<u8> = (0..BLOCK).map(|i| b[i * BLOCKS + block]).collect();
        codes.uplink.correct(&mut w)?;
        out.extend_from_slice(&w[..BLOCK - 20]);
    }
    Some(out)
}

fn velocity(raw: u32, supersonic: bool) -> Option<f64> {
    (raw & 0x3FF != 0).then(|| {
        let v = ((raw & 0x3FF) - 1) as f64 * if supersonic { 4.0 } else { 1.0 };
        if raw & 0x400 != 0 { -v } else { v }
    })
}

fn altitude(raw: u32) -> Option<i32> {
    (raw != 0).then(|| (raw as i32 - 1) * 25 - 1000)
}

/// Three letters of a call sign in base 40, or the emitter category and two.
fn base40(v: u32) -> [u8; 3] {
    [CHARS[(v / 1600 % 40) as usize], CHARS[(v / 40 % 40) as usize], CHARS[(v % 40) as usize]]
}

/// What an aircraft frame says, into the record of its aircraft.
fn heard(f: &[u8], t: f64, level_db: f32, sky: &mut BTreeMap<String, Aircraft>) {
    let (kind, qualifier) = (f[0] >> 3, f[0] & 7);
    let address = (f[1] as u32) << 16 | (f[2] as u32) << 8 | f[3] as u32;
    // ICAO addresses from aircraft, the radar's (TIS-B) and the ones rebroadcast (ADS-R); others are made up for the flight
    let key = if [0, 2, 6].contains(&qualifier) { format!("{address:06X}") } else { format!("~{address:06X}") };
    let ac = sky.entry(key.clone()).or_insert_with(|| Aircraft::heard(key, t, level_db));
    *ac.frames.entry("UAT".into()).or_default() += 1;
    ac.last_s = t;
    ac.level_db = 0.8 * ac.level_db + 0.2 * level_db;
    // the state vector, in every frame
    let raw_lat = (f[4] as u32) << 15 | (f[5] as u32) << 7 | (f[6] as u32) >> 1;
    let raw_lon = (f[6] as u32 & 1) << 23 | (f[7] as u32) << 15 | (f[8] as u32) << 7 | (f[9] as u32) >> 1;
    let nic = f[11] & 0xF;
    if raw_lat != 0 || raw_lon != 0 || nic != 0 {
        let lat = raw_lat as f64 * 360.0 / 16_777_216.0;
        let lon = raw_lon as f64 * 360.0 / 16_777_216.0;
        let (lat, lon) = (if lat > 90.0 { lat - 180.0 } else { lat }, if lon > 180.0 { lon - 360.0 } else { lon });
        (ac.lat, ac.lon, ac.position_s) = (Some(lat), Some(lon), t);
        ac.positions += 1;
        ac.trail.push([lat, lon, t]);
        if ac.trail.len() > 64 {
            ac.trail.remove(0);
        }
    }
    let alt = altitude((f[10] as u32) << 4 | (f[11] as u32) >> 4);
    let geometric = f[9] & 1 == 1;
    if geometric {
        ac.gnss_altitude_ft = alt.or(ac.gnss_altitude_ft);
    } else {
        ac.altitude_ft = alt.or(ac.altitude_ft);
    }
    let state = (f[12] >> 6) & 3;
    let a = ((f[12] as u32 & 0x1F) << 6) | (f[13] as u32 >> 2);
    let b = ((f[13] as u32 & 3) << 9) | ((f[14] as u32) << 1) | (f[15] as u32 >> 7);
    if state < 2 {
        let (ns, ew) = (velocity(a, state == 1), velocity(b, state == 1));
        if let (Some(ns), Some(ew)) = (ns, ew) {
            ac.speed_kt = Some(ns.hypot(ew) as f32);
            ac.speed_kind = "GS";
            ac.track_deg = Some(ew.atan2(ns).to_degrees().rem_euclid(360.0) as f32);
        }
        let vv = ((f[15] as u32 & 0x7F) << 4) | (f[16] as u32 >> 4);
        if vv & 0x1FF != 0 {
            let v = ((vv & 0x1FF) as i32 - 1) * 64;
            ac.vertical_rate_fpm = Some(if vv & 0x200 != 0 { -v } else { v });
        }
    } else if state == 2 {
        // on the ground: the speed, and the track when it is one
        if a & 0x3FF != 0 {
            (ac.speed_kt, ac.speed_kind) = (Some(((a & 0x3FF) - 1) as f32), "GS");
        }
        if b >> 9 & 3 == 1 {
            ac.track_deg = Some((b & 0x1FF) as f32 * 360.0 / 512.0);
        }
    }
    if f.len() < LONG - 14 {
        return;
    }
    // the mode status, in frames of types 1 and 3: the call sign when it is one, not a squawk
    if (kind == 1 || kind == 3) && f[26] & 2 != 0 {
        let v = |i: usize| (f[i] as u32) << 8 | f[i + 1] as u32;
        let mut cs = base40(v(17))[1..].to_vec();
        cs.extend(base40(v(19)));
        cs.extend(base40(v(21)));
        let cs = String::from_utf8_lossy(&cs).trim().trim_matches('.').trim().to_string();
        if !cs.is_empty() {
            ac.callsign = Some(cs);
        }
    }
    // the other altitude, in frames of types 1, 2, 5 and 6
    if [1, 2, 5, 6].contains(&kind) {
        let other = altitude((f[29] as u32) << 4 | (f[30] as u32) >> 4);
        if geometric {
            ac.altitude_ft = other.or(ac.altitude_ft);
        } else {
            ac.gnss_altitude_ft = other.or(ac.gnss_altitude_ft);
        }
    }
}

/// One capture: the channel `offset_hz` from the centre. None when no frame's code held.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let (f, power, rate) = discriminate(iq, fs, offset_hz);
    let sps = rate / BIT_RATE;
    let hard: Vec<bool> = f.iter().map(|&v| v > 0.0).collect();
    let noise = {
        let mut p: Vec<f32> = power.iter().step_by(97).copied().collect();
        p.sort_by(f32::total_cmp);
        p.get(p.len() / 2).copied().unwrap_or(1.0).max(1e-12)
    };
    let codes = Codes::new();
    let frame_end = |bits: usize| (bits as f64 * sps).ceil() as usize + 2;
    let last = f.len().saturating_sub(frame_end(SYNC_BITS + SHORT * 8));
    let mut r = Report { seconds: iq.len() as f64 / fs, ..Report::default() };
    let mut sky: BTreeMap<String, Aircraft> = BTreeMap::new();
    let mut stations = HashSet::new();
    let mut levels = Vec::new();
    let mut from = 2;
    while let Some((p, up)) = find_sync(&hard, from, last, sps) {
        let (start, dc, unit) = settle(&f, p, sps, up);
        let data = start + SYNC_BITS as f64 * sps;
        let room = (((f.len() as f64 - data) / sps) as usize).saturating_sub(2);
        let n = if up { UPLINK * 8 } else { LONG * 8 }.min(room / 8 * 8);
        let (bits, soft) = read_bits(&f, data, n, sps, dc, unit);
        let b = octets(&bits);
        let len = if up {
            (b.len() == UPLINK).then(|| uplink(&b, &codes)).flatten().map(|u| {
                r.uplinks += 1;
                // a station by where it says it is, which nothing here keeps
                stations.insert(u[..6].to_vec());
                for w in bulletins(&u) {
                    r.weather.retain(|o| (&o.kind, &o.place) != (&w.kind, &w.place));
                    r.weather.push(w);
                }
                UPLINK
            })
        } else {
            downlink(&b, &codes).map(|d| {
                r.frames += 1;
                let len = if d.len() > 18 { LONG } else { SHORT };
                let end = (data as usize + frame_end(len * 8)).min(power.len());
                let mean = power[data as usize..end].iter().sum::<f32>() / (end - data as usize).max(1) as f32;
                heard(&d, start / rate, 10.0 * (mean / noise).log10(), &mut sky);
                len
            })
        };
        from = match len {
            Some(len) => {
                crate::constellation::keep(&mut levels, &soft[..len * 8], LEVELS);
                data as usize + frame_end(len * 8)
            }
            None => p + 1,
        };
    }
    r.constellation = crate::constellation::fsk("fsk2", &levels, 2);
    r.stations = stations.len() as u32;
    r.aircraft = sky.into_values().collect();
    (r.frames + r.uplinks > 0).then_some(r)
}

// ---------- synthesis (tests) ----------

/// A made-up aircraft.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub address: u32,
    pub callsign: &'static str,
    pub lat: f64,
    pub lon: f64,
    pub altitude_ft: i32,
    pub north_kt: i32,
    pub east_kt: i32,
    pub vertical_fpm: i32,
}

#[cfg(test)]
fn char40(c: u8) -> u32 {
    CHARS.iter().position(|&x| x == c).unwrap_or(36) as u32
}

/// A long frame of type 1 (state vector, mode status, the other altitude), or a short one of type 0.
#[cfg(test)]
fn payload(p: &Plane, long: bool) -> Vec<u8> {
    let mut f = vec![0u8; if long { 34 } else { 18 }];
    f[0] = (long as u8) << 3;
    f[1..4].copy_from_slice(&p.address.to_be_bytes()[1..]);
    let lat = ((p.lat.rem_euclid(180.0)) / 360.0 * 16_777_216.0).round() as u32 & 0x7F_FFFF;
    let lon = ((p.lon.rem_euclid(360.0)) / 360.0 * 16_777_216.0).round() as u32 & 0xFF_FFFF;
    f[4] = (lat >> 15) as u8;
    f[5] = (lat >> 7) as u8;
    f[6] = (lat << 1) as u8 | (lon >> 23) as u8 & 1;
    f[7] = (lon >> 15) as u8;
    f[8] = (lon >> 7) as u8;
    f[9] = (lon << 1) as u8;
    let alt = ((p.altitude_ft + 1000) / 25 + 1) as u32;
    f[10] = (alt >> 4) as u8;
    f[11] = (alt << 4) as u8 | 8;
    let signed = |v: i32, sign: u32| (if v < 0 { sign } else { 0 }) | (v.unsigned_abs() + 1);
    let (ns, ew) = (signed(p.north_kt, 0x400), signed(p.east_kt, 0x400));
    let vv = if p.vertical_fpm < 0 { 0x200 } else { 0 } | (p.vertical_fpm.unsigned_abs() / 64 + 1);
    f[12] = (ns >> 6) as u8 & 0x1F;
    f[13] = (ns << 2) as u8 | (ew >> 9) as u8 & 3;
    f[14] = (ew >> 1) as u8;
    f[15] = (ew << 7) as u8 | (vv >> 4) as u8 & 0x7F;
    f[16] = (vv << 4) as u8;
    if long {
        let cs: Vec<u32> = format!("{:<8}", p.callsign).bytes().map(char40).collect();
        let put = |f: &mut [u8], i: usize, v: u32| f[i..i + 2].copy_from_slice(&(v as u16).to_be_bytes());
        put(&mut f, 17, 1 * 1600 + cs[0] * 40 + cs[1]);
        put(&mut f, 19, cs[2] * 1600 + cs[3] * 40 + cs[4]);
        put(&mut f, 21, cs[5] * 1600 + cs[6] * 40 + cs[7]);
        f[26] = 2;
        let gnss = ((p.altitude_ft + 150 + 1000) / 25 + 1) as u32;
        f[29] = (gnss >> 4) as u8;
        f[30] = (gnss << 4) as u8;
    }
    f
}

#[cfg(test)]
fn sync_bits(up: bool) -> Vec<bool> {
    (0..SYNC_BITS).map(|k| sync_bit(k) != up).collect()
}

#[cfg(test)]
fn bits_of(octets: &[u8]) -> Vec<bool> {
    octets.iter().flat_map(|&o| (0..8).rev().map(move |i| o >> i & 1 == 1)).collect()
}

/// An aircraft's frame on air, its bits.
#[cfg(test)]
pub(crate) fn aircraft_frame(p: &Plane, long: bool) -> Vec<bool> {
    let codes = Codes::new();
    let data = payload(p, long);
    let parity = if long { codes.long.parity(&data) } else { codes.short.parity(&data) };
    [sync_bits(false), bits_of(&data), bits_of(&parity)].concat()
}

/// A FIS-B text product as an uplink's frame, made at 12:34.
#[cfg(test)]
fn text_frame(text: &str) -> Vec<u8> {
    let mut bits: Vec<bool> = Vec::new();
    for c in text.bytes() {
        let v = DLAC.iter().position(|d| *d == c).unwrap();
        bits.extend((0..6).rev().map(|k| v >> k & 1 == 1));
    }
    let head = [(GENERIC_TEXT >> 6) as u8, (GENERIC_TEXT << 2) as u8, 12 << 2 | 34 >> 4, (34 & 15) << 4];
    let body = [&head[..], &octets(&bits.chunks(8).flat_map(|c| (0..8).map(|k| c.get(k).copied().unwrap_or(false))).collect::<Vec<_>>())].concat();
    [vec![(body.len() >> 1) as u8, (body.len() << 7) as u8], body].concat()
}

/// A ground station's uplink, its bits: these reports, and made-up data from `seed` in place of other products.
#[cfg(test)]
pub(crate) fn uplink_frame(station: u8, seed: u64, reports: &str) -> Vec<bool> {
    let codes = Codes::new();
    let mut g = crate::voice::Lcg(seed);
    let mut raw = vec![0u8; UPLINK];
    let mut all = vec![0x12, 0x34, station, 0x56, 0x78, 0x01, 0x20, 0];
    if !reports.is_empty() {
        all.extend(text_frame(reports));
    }
    // a radar picture (product 63) to the end
    let left = BLOCKS * (BLOCK - 20) - all.len() - 2;
    all.extend([(left >> 1) as u8, (left << 7) as u8, 0, 63 << 2]);
    all.extend((0..left - 2).map(|_| ((g.next() + 0.5) * 255.99) as u8));
    for block in 0..BLOCKS {
        let data = all[block * (BLOCK - 20)..][..BLOCK - 20].to_vec();
        let word = [data.clone(), codes.uplink.parity(&data)].concat();
        for (i, &o) in word.iter().enumerate() {
            raw[i * BLOCKS + block] = o;
        }
    }
    [sync_bits(true), bits_of(&raw)].concat()
}

/// Frames at their times (seconds) on one channel, CPFSK of ±312.5 kHz.
#[cfg(test)]
pub(crate) fn synth(frames: &[(f64, Vec<bool>)], seconds: f64, fs: f64, offset_hz: f64, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    use crate::voice::{Air, Lcg, modulate_at};
    let pulse = crate::pager::pulse();
    let mut g = Lcg(seed);
    let n = (seconds * fs) as usize;
    let mut out: Vec<Complex32> = (0..n).map(|_| Complex32::new(noise * g.next(), noise * g.next())).collect();
    for (t, bits) in frames {
        let levels: Vec<f32> = bits.iter().map(|&b| if b { 1.0 } else { -1.0 }).collect();
        let air = Air { seconds: t + (bits.len() + 8) as f64 / BIT_RATE, fs, offset_hz, noise: 0.0, drift_ppm, start_s: *t };
        let x = modulate_at(BIT_RATE, &levels, &pulse, 312_500.0, &air, &mut g);
        let from = ((t - 2e-6) * fs).max(0.0) as usize;
        for (o, v) in out.iter_mut().zip(&x).skip(from) {
            *o += v;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Plane = Plane { address: 0xA1_2345, callsign: "N123AB", lat: 12.3456, lon: -45.6789, altitude_ft: 4500, north_kt: 90, east_kt: -60, vertical_fpm: -640 };
    const TWO: Plane = Plane { address: 0xA6_789A, callsign: "TEST42", lat: -10.5, lon: 150.25, altitude_ft: 12_000, north_kt: -200, east_kt: 15, vertical_fpm: 1280 };

    // a tab stands for the spaces of its next letter, here two
    const FIRST: &str = "METAR KZZZ 121153Z 18008KT 10SM FEW050 21/10 A2990=\x1ETAF.AMD KZZZ 121720Z\tB1218/1318 18010KT P6SM SCT040\x1E\x03";
    const LATER: &str = "METAR KZZZ 121253Z 20012KT 10SM CLR 22/10 A2992=\x1E";

    #[test]
    fn uplinks_with_nothing_to_read() {
        let mut u = vec![0u8; 432];
        assert_eq!(bulletins(&u), []);
        u[6] = 0x20;
        let f = text_frame(LATER);
        u[8..8 + f.len()].copy_from_slice(&f);
        assert_eq!(bulletins(&u).len(), 1);
        // a part of a longer one, another product, a length that goes past the end, and no application data
        for (at, v) in [(11, f[3] | 2), (11, f[3] ^ 4), (8, 0xFF), (6, 0)] {
            let mut w = u.clone();
            w[at] = v;
            assert_eq!(bulletins(&w), [], "{at}");
        }
    }

    #[test]
    fn frames_with_noise_offset_and_drift() {
        for (fs, drift) in [(2_280_000.0, 80.0), (4_560_000.0, -80.0), (2_000_000.0, 40.0)] {
            let frames = vec![
                (0.0102, uplink_frame(7, 1, FIRST)),
                (0.0302, aircraft_frame(&ONE, true)),
                (0.0405, aircraft_frame(&TWO, false)),
                (0.0510, uplink_frame(9, 2, LATER)),
                (0.0603, aircraft_frame(&ONE, false)),
            ];
            let x = synth(&frames, 0.08, fs, 0.2 * fs + 6000.0, crate::voice::noise_for(14.0, 0.09, 1.3e6, fs), drift, 5);
            let r = report(&x, fs, 0.2 * fs).expect("frames");
            assert_eq!((r.frames, r.uplinks, r.stations, r.aircraft.len()), (3, 2, 2, 2), "{fs} {r:?}");
            let a = r.aircraft.iter().find(|a| a.icao == "A12345").unwrap();
            assert_eq!((a.callsign.as_deref(), a.altitude_ft, a.gnss_altitude_ft, a.vertical_rate_fpm), (Some("N123AB"), Some(4500), Some(4650), Some(-640)));
            assert!((a.lat.unwrap() - ONE.lat).abs() < 1e-4 && (a.lon.unwrap() - ONE.lon).abs() < 1e-4, "{a:?}");
            assert!((a.speed_kt.unwrap() - 108.2).abs() < 0.1 && (a.track_deg.unwrap() - 326.3).abs() < 0.1, "{a:?}");
            assert_eq!((a.positions, a.frames["UAT"]), (2, 2));
            let b = r.aircraft.iter().find(|a| a.icao == "A6789A").unwrap();
            assert!(b.callsign.is_none() && b.altitude_ft == Some(12_000) && (b.lat.unwrap() + 10.5).abs() < 1e-4, "{b:?}");
            // the later report of the same place in the place of the first
            let w: Vec<(&str, &str, &str)> = r.weather.iter().map(|w| (w.kind.as_str(), w.place.as_str(), w.text.as_str())).collect();
            assert_eq!(w, [("TAF.AMD", "KZZZ", "121720Z 1218/1318 18010KT P6SM SCT040"), ("METAR", "KZZZ", "121253Z 20012KT 10SM CLR 22/10 A2992")]);
            // every bit of the five frames, two uplinks and three aircraft frames, one of them long
            let c = r.constellation.as_ref().expect("the bits");
            assert_eq!((c.modulation, c.symbols), ("fsk2", 2 * 552 * 8 + (48 + 30 + 30) * 8));
            assert!((12.0..16.0).contains(&c.mer_db), "{fs}: {}", c.mer_db);
        }
        // two samples a bit and the filter that keeps out the noise stop a clean signal near 18 dB
        for (snr, least, most) in [(10.0, 9f32, 13f32), (45.0, 17.0, 20.0)] {
            let (fs, frames) = (2_280_000.0, vec![(0.0102, uplink_frame(7, 1, "")), (0.0302, aircraft_frame(&ONE, true))]);
            let x = synth(&frames, 0.05, fs, 0.2 * fs + 6000.0, crate::voice::noise_for(snr, 0.09, 1.3e6, fs), 40.0, 5);
            let c = report(&x, fs, 0.2 * fs).and_then(|r| r.constellation).expect("the bits");
            assert!((least..most).contains(&c.mer_db), "{snr} dB: {}", c.mer_db);
        }
    }

    #[test]
    fn the_wide_capture_too() {
        let fs = 20e6;
        let frames = vec![(0.002, aircraft_frame(&TWO, true)), (0.005, uplink_frame(1, 3, ""))];
        let x = synth(&frames, 0.01, fs, -3.1e6, crate::voice::noise_for(14.0, 0.09, 1.3e6, fs), 30.0, 2);
        let r = report(&x, fs, -3.1e6).expect("frames");
        assert_eq!((r.frames, r.uplinks, r.aircraft[0].callsign.as_deref()), (1, 1, Some("TEST42")));
    }

    #[test]
    fn noise_is_no_uat() {
        let fs = 2_280_000.0;
        let mut g = crate::voice::Lcg(4);
        let x: Vec<Complex32> = (0..(0.2 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&x, fs, 0.0).is_none());
    }
}
