//! EFR (Europäische Funk-Rundsteuerung): the stations of long waves that switch street lights, meters' tariffs and solar
//! plants for the power companies of Germany, Hungary and their neighbours. In between they send the time, for the clocks
//! in those receivers, and that is what is read here, as `timecode` reads the other stations.
//!
//! They send bytes at 200 Bd as a serial port does (a start bit, eight bits from the lowest, even parity, a stop bit) in
//! FSK, 340 Hz between the tones, the lower one for a 1 and for silence. A telegram is 68 L L 68, L bytes, their sum and
//! 16. The first of those bytes counts the telegrams and the next two are the address. The time goes to address 0, 0
//! about every ten seconds, in seven bytes. The format is after K. Betke, "EFR" (2001, 2006), and the worked example in
//! the German Wikipedia's "Funkrundsteuertechnik".
//!
//! Telegrams to the receivers are left alone: today they carry 16 bytes that look encrypted.

use std::f64::consts::TAU;

use rustfft::num_complex::{Complex32, Complex64};

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;
use crate::sonde::date_ms;
use crate::timecode::Reading;

/// Where they are: Mainflingen, Lakihegy and Burg.
pub const STATIONS: [(f64, &str); 3] = [(129.1e3, "DCF49"), (135.6e3, "HGA22"), (139.0e3, "DCF39")];

const BAUD: f64 = 200.0;
/// The two tones, from the middle.
const TONE_HZ: f64 = 170.0;
/// What a channel is brought down to, about, Hz.
const RATE: f64 = 2000.0;
const MIDDLE_RATE: f64 = 32_000.0;
/// Bits of a byte on the air, and bytes of the telegram with the time.
const BITS: usize = 11;
const BYTES: usize = 16;
/// How such a telegram begins.
const HEAD: [u8; 4] = [0x68, 0x0A, 0x0A, 0x68];
/// How much of the power has to be in the tones that the head's bits call for: 1 is a clean one, 0 is noise.
const LIKE: f64 = 0.4;
/// How long before a telegram's end the second begins that it names. The format says nothing of it: this is against
/// DCF77, MSF and ALS162 on a recording, where the three stations are up to 25 ms from it.
const BEFORE_END_S: f64 = 0.1;

/// A byte's bits as they are sent.
fn bits_of(byte: u8) -> [bool; BITS] {
    std::array::from_fn(|k| match k {
        0 => false,
        1..=8 => byte >> (k - 1) & 1 == 1,
        9 => byte.count_ones() % 2 == 1,
        _ => true,
    })
}

/// The time in a telegram's bytes. None when it holds anything else, or is damaged.
fn read(b: &[u8; BYTES]) -> Option<Reading> {
    let sum = b[4..14].iter().fold(0u8, |s, v| s.wrapping_add(*v));
    if b[..4] != HEAD || b[14..] != [sum, 0x16] || b[5..7] != [0, 0] {
        return None;
    }
    let d = &b[7..14];
    // milliseconds, of which only 0 was seen, are the ten lowest bits
    let (ms, second, minute) = ((d[1] as i64 & 3) << 8 | d[0] as i64, d[1] as i64 >> 2, d[2] as i64);
    let (summer, hour) = (d[3] & 0x80 != 0, d[3] as i64 & 0x7F);
    let (weekday, day, month, year) = (d[4] as i64 >> 5, d[4] as i64 & 31, d[5] as i64, 2000 + d[6] as i64);
    if ms != 0 || second > 59 || minute > 59 || hour > 23 || d[6] > 99 {
        return None;
    }
    let days = (date_ms(year, month, day)? / 86_400_000.0) as i64;
    // Monday is 1, and 1970 began on a Thursday
    if (days + 3).rem_euclid(7) + 1 != weekday {
        return None;
    }
    let offset_min = if summer { 120 } else { 60 };
    let unix_s = days * 86_400 + hour * 3600 + minute * 60 + second - offset_min as i64 * 60;
    Some(Reading { unix_s, offset_min, summer: Some(summer), change: false, leap: false, dut1_ms: None })
}

/// One station's channel.
pub(crate) struct Channel {
    pub id: &'static str,
    pub hz: f64,
    mixer: Mixer,
    first: ComplexDecimator,
    second: ComplexDecimator,
    middle: Vec<Complex32>,
    rate: f64,
    /// How late the filters are, s.
    late_s: f64,
    z: Vec<Complex32>,
    /// Samples dropped before z[0].
    gone: u64,
}

impl Channel {
    pub fn new(fs: f64, center_hz: f64, (hz, id): (f64, &'static str)) -> Self {
        let a = ((fs / MIDDLE_RATE).round() as usize).max(1);
        let fs1 = fs / a as f64;
        let b = ((fs1 / RATE).round() as usize).max(1);
        let rate = fs1 / b as f64;
        let (first, second) = (lowpass(4 * a, 0.5 * fs1, fs), lowpass(8 * b, 400.0, fs1));
        let late_s = (first.len() - 1) as f64 / 2.0 / fs + (second.len() - 1) as f64 / 2.0 / fs1;
        let (first, second) = (ComplexDecimator::new(first, a), ComplexDecimator::new(second, b));
        let mixer = Mixer::new(hz - center_hz, fs);
        Self { id, hz, mixer, first, second, middle: Vec::new(), rate, late_s, z: Vec::new(), gone: 0 }
    }

    /// New samples of the stream; the times read in them, each with the stream's second when it was.
    pub fn push(&mut self, iq: &[Complex32]) -> Vec<(f64, Reading)> {
        let mut x = iq.to_vec();
        self.mixer.process(&mut x);
        self.middle.clear();
        self.first.process(&x, &mut self.middle);
        self.second.process(&self.middle, &mut self.z);
        let bit = self.rate / BAUD;
        let whole = ((BYTES * BITS) as f64 * bit).ceil() as usize + 1;
        // a second at a time at least
        if self.z.len() < whole + self.rate as usize {
            return Vec::new();
        }
        let starts = self.z.len() - whole;
        let tones = [TONE_HZ, -TONE_HZ].map(|f| Tone::new(&self.z, f / self.rate));
        // each bit as the difference of its tones' levels, 1 for a clean one
        let len = bit.round() as usize;
        let soft: Vec<f64> = (0..=self.z.len() - len)
            .map(|i| {
                let [zero, one] = [0, 1].map(|k| tones[k].level(i, len));
                (one - zero) / (one + zero).max(1e-12)
            })
            .collect();
        let at = |start: usize, k: usize| soft[(start + (k as f64 * bit).round() as usize).min(soft.len() - 1)];
        let head: Vec<bool> = HEAD.iter().flat_map(|b| bits_of(*b)).collect();
        let like = |s: usize| {
            let sum = head.iter().enumerate().map(|(k, one)| if *one { at(s, k) } else { -at(s, k) }).sum::<f64>();
            sum / head.len() as f64
        };
        let mut read_here = Vec::new();
        let mut start = 0;
        while start < starts {
            let mut best = like(start);
            if best < LIKE {
                start += 1;
                continue;
            }
            // the best place within a bit
            for s in start + 1..(start + len).min(starts) {
                let l = like(s);
                if l > best {
                    (best, start) = (l, s);
                }
            }
            let mut bytes = [0u8; BYTES];
            let framed = bytes.iter_mut().enumerate().all(|(n, byte)| {
                let sent: [bool; BITS] = std::array::from_fn(|k| at(start, n * BITS + k) > 0.0);
                *byte = (0..8).fold(0, |v, k| v | (sent[k + 1] as u8) << k);
                sent == bits_of(*byte)
            });
            if let Some(r) = read(&bytes).filter(|_| framed) {
                let end_s = (self.gone as f64 + start as f64) / self.rate + (BYTES * BITS) as f64 / BAUD - self.late_s;
                read_here.push((end_s - BEFORE_END_S, r));
                start += whole - 1;
            } else {
                start += len;
            }
        }
        let used = start.min(self.z.len());
        self.z.drain(..used);
        self.gone += used as u64;
        read_here
    }
}

/// The level of a tone in any stretch of a signal, from running sums. `f` is in cycles a sample.
struct Tone(Vec<Complex64>);

impl Tone {
    fn new(z: &[Complex32], f: f64) -> Self {
        let mut sum = Complex64::default();
        let sums = z.iter().enumerate().map(|(i, v)| {
            sum += Complex64::new(v.re as f64, v.im as f64) * Complex64::from_polar(1.0, -TAU * (f * i as f64).fract());
            sum
        });
        Self([Complex64::default()].into_iter().chain(sums).collect())
    }

    fn level(&self, from: usize, len: usize) -> f64 {
        (self.0[from + len] - self.0[from]).norm()
    }
}

// ---------- synthesis (tests and the demo) ----------

/// A telegram with `data` for an address, as bytes.
fn telegram(count: u8, address: [u8; 2], data: &[u8]) -> Vec<u8> {
    let body = [&[count << 4 | 7, address[0], address[1]], data].concat();
    let (len, sum) = (body.len() as u8, body.iter().fold(0u8, |s, v| s.wrapping_add(*v)));
    [&[0x68, len, len, 0x68], &body[..], &[sum, 0x16]].concat()
}

/// The telegram that gives `unix_s`.
fn time_telegram(unix_s: i64, offset_min: i32) -> Vec<u8> {
    let local = unix_s + offset_min as i64 * 60;
    let day = local.div_euclid(86_400);
    let (y, m, d) = crate::dfm::date_of(day);
    let s = local.rem_euclid(86_400);
    let weekday = (day + 3).rem_euclid(7) as u8 + 1;
    let hour = (s / 3600) as u8 | if offset_min == 120 { 0x80 } else { 0 };
    let data = [0, (s % 60) as u8 * 4, (s / 60 % 60) as u8, hour, weekday << 5 | d as u8, m as u8, (y as i64 - 2000) as u8];
    telegram((unix_s / 10 % 16) as u8, [0, 0], &data)
}

/// Adds a station to `out`, which begins at `start_s` (seconds since 1970 UTC): `hz` from the middle, with a clock
/// `drift_ppm` faster than the receiver's. The time goes out every ten seconds, and something else in between.
pub(crate) fn send(out: &mut [Complex32], fs: f64, hz: f64, start_s: f64, power: f32, offset_min: i32, drift_ppm: f64) {
    let (mut turn, mut bits, mut from) = (i64::MIN, Vec::new(), 0.0);
    for (i, o) in out.iter_mut().enumerate() {
        let t = start_s + i as f64 / fs * (1.0 + drift_ppm * 1e-6);
        // half of every ten seconds is for each of the two telegrams
        let now = t.div_euclid(5.0) as i64;
        if now != turn {
            turn = now;
            let named = now.div_euclid(2) * 10 + 2;
            let bytes = if now % 2 == 0 {
                time_telegram(named, offset_min)
            } else {
                let data: Vec<u8> = (0..16).map(|k| ((named + 77 * k) * 2_654_435 >> 9) as u8).collect();
                telegram((now % 16) as u8, [0x20, 0x0A], &data)
            };
            bits = bytes.iter().flat_map(|b| bits_of(*b)).collect::<Vec<bool>>();
            from = if now % 2 == 0 { named as f64 + BEFORE_END_S - bits.len() as f64 / BAUD } else { named as f64 + 4.0 };
        }
        let k = ((t - from) * BAUD).floor();
        let one = k < 0.0 || bits.get(k as usize).copied().unwrap_or(true);
        let tone = if one { -TONE_HZ } else { TONE_HZ };
        let turns = (hz * i as f64 / fs).fract() + (tone * t.rem_euclid(1000.0)).fract();
        *o += Complex32::from_polar(power, (TAU * turns) as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 48e3;
    /// 2026-12-02 22:29 UTC.
    const T0: i64 = 1_796_250_540;

    fn heard(station: usize, start_s: f64, seconds: f64, noise: f32, off_hz: f64, ppm: f64, offset_min: i32) -> Vec<(f64, Reading)> {
        let centre = 134e3;
        let mut g = crate::voice::Lcg(9);
        let mut x: Vec<Complex32> = (0..(seconds * FS) as usize).map(|_| Complex32::new(noise * g.next(), noise * g.next())).collect();
        send(&mut x, FS, STATIONS[station].0 - centre + off_hz, start_s, 0.1, offset_min, ppm);
        // a neighbour, stronger
        send(&mut x, FS, STATIONS[(station + 1) % 3].0 - centre, start_s + 1.3, 0.3, offset_min, 0.0);
        let mut c = Channel::new(FS, centre, STATIONS[station]);
        x.chunks(7001).flat_map(|p| c.push(p)).collect()
    }

    fn bytes(hex: &str) -> [u8; BYTES] {
        let v: Vec<u8> = hex.split(' ').map(|h| u8::from_str_radix(h, 16).unwrap()).collect();
        v.try_into().unwrap()
    }

    #[test]
    fn a_published_telegram() {
        // Wikipedia's: Sunday, 10 June 2012, 17:02:30 in summer time
        let sent = bytes("68 0A 0A 68 65 00 00 00 78 02 91 EA 06 0C 6C 16");
        let r = read(&sent).unwrap();
        assert_eq!((r.unix_s, r.offset_min, r.summer), (1_339_340_550, 120, Some(true)));
        assert_eq!(time_telegram(r.unix_s, 120)[7..14], sent[7..14]);
    }

    #[test]
    fn one_wrong_byte_is_never_a_time() {
        let good: [u8; BYTES] = time_telegram(T0, 60).try_into().unwrap();
        assert!(read(&good).is_some());
        for at in 0..BYTES {
            for flip in 1..=255u8 {
                let mut b = good;
                b[at] ^= flip;
                assert_eq!(read(&b), None, "{at} {flip}");
            }
        }
        // a weekday that is not that date's, the sum put right
        let mut b = good;
        b[11] ^= 0x20;
        b[14] = b[4..14].iter().fold(0u8, |s, v| s.wrapping_add(*v));
        assert_eq!(read(&b), None);
    }

    #[test]
    fn the_time_beside_a_stronger_station() {
        for (station, noise, off_hz, ppm, offset_min) in [(0, 0.05, 3.0, 20.0, 60), (1, 0.3, -12.0, -60.0, 120), (2, 0.5, 8.0, 100.0, 60)] {
            let got = heard(station, T0 as f64 + 0.4, 41.0, noise, off_hz, ppm, offset_min);
            assert_eq!(got.len(), 4, "{station}: {got:?}");
            for (k, (at_s, r)) in got.iter().enumerate() {
                assert_eq!((r.unix_s, r.offset_min), (T0 + 2 + 10 * k as i64, offset_min));
                assert!((T0 as f64 + 0.4 + at_s - r.unix_s as f64).abs() < 0.01, "{station}: {at_s}");
            }
        }
    }

    /// From where nothing is read to where nearly all is, no time is wrong.
    #[test]
    fn a_weak_station_is_read_or_missed_but_never_wrong() {
        let mut read = Vec::new();
        for noise in [0.6, 0.9, 1.2, 1.8, 3.0] {
            let got = heard(0, T0 as f64, 100.0, noise, 0.0, 0.0, 60);
            for (at_s, r) in &got {
                assert!((T0 as f64 + at_s - r.unix_s as f64).abs() < 0.02, "{noise}: {at_s} {r:?}");
            }
            read.push(got.len());
        }
        println!("{read:?}");
        assert!(read[0] >= 9 && read[4] == 0, "{read:?}");
    }
}
