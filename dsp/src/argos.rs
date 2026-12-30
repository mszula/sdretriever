//! Argos: transmitters on 401.65 MHz that satellites collect from all over the world: drifting buoys, floats, weather
//! stations, and animals and birds that carry one. The satellites work out where each is from the Doppler shift.
//!
//! The older messages (PTT-A2) are read, which most send. They are sent as those of the distress beacons are (beacon.rs):
//! the same 24 bits, four that say how much follows (1 to 8 words of 32 bits, with a parity bit), the platform's number of
//! 20 bits, and the words. Newer platforms have numbers of 28 bits, whose last eight take the first word's place; nothing
//! in a message tells which it is, so the number given is the first 20. What the words mean, only the platform's owner
//! knows, and they are left alone. The layout is after the manual of Telonics' ST-13 and a thesis from Porto that read a
//! message off the air. The faster messages of Argos-3 (PTT-A3) and the slow ones of Argos-4 are not read.
//!
//! No check covers a message as a whole that is known, so its shape has to be right: the bare carrier before it, all 24
//! bits but one, the parity, a clear number, and an end where the message says it ends.
//!
//! Checked on synthetic bursts only.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::beacon::{Cut, Finder, HEAD, Kind, SYNC, band, modulate};

/// Where the platforms send, the same all over the world: 401.65 MHz and up to 30 kHz off, with room for their crystals.
pub const BAND_HZ: (f64, f64) = (401.61e6, 401.69e6);

const LENGTH: usize = 4;
const NUMBER: usize = 20;
const WORD: usize = 32;

struct Platforms;

/// A message: the platform's number, and how many words came with it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Message {
    number: u32,
    words: usize,
}

impl Kind for Platforms {
    type Message = Message;
    const MIDDLE_HZ: f64 = 401.65e6;
    const SYNCS: &'static [[u8; HEAD]] = &[SYNC];
    const SHORT: usize = HEAD + LENGTH + NUMBER + WORD;
    const LONG: usize = HEAD + LENGTH + NUMBER + 8 * WORD;
    const PIECE_S: f64 = 1.05;

    fn read(cut: Cut) -> Option<Message> {
        let of = |from: usize, bits: usize| cut.bits[from..from + bits].iter().fold(0u32, |v, &b| v << 1 | b as u32);
        let length = of(HEAD, LENGTH);
        let words = (length >> 1) as usize + 1;
        let own = HEAD + LENGTH + NUMBER;
        let end = own + words * WORD;
        if cut.off > 1 || length.count_ones() % 2 == 1 || cut.bits.len() < end {
            return None;
        }
        let end = end as isize;
        let swing = cut.swing(0, end);
        let shaped = cut.swing(-36, -4) < 0.5 * swing && cut.swing(end - 8, end) > 0.6 * swing && cut.swing(end + 1, end + 9) < 0.5 * swing;
        (shaped && cut.least(HEAD, own) > 0.25 * swing).then(|| Message { number: of(HEAD + LENGTH, NUMBER), words })
    }
}

/// A platform heard.
#[derive(Clone, Debug, Serialize)]
pub struct Platform {
    /// Its number, in five hexadecimal digits.
    pub id: String,
    /// How many bytes its last message carried.
    pub bytes: u32,
    pub hz: f64,
    /// The strength against the noise in the same 100 Hz, dB.
    pub db: f32,
    pub bursts: u32,
    /// Seconds from the beginning of the capture.
    pub first_s: f64,
    pub last_s: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// The latest at the end.
    pub platforms: Vec<Platform>,
    pub seconds: f64,
}

/// The platforms whose bursts are in a capture. None without any.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64) -> Option<Report> {
    let mut narrow = band::<Platforms>(fs, center_hz);
    let mut finder = Finder::<Platforms>::new();
    let mut platforms: Vec<Platform> = Vec::new();
    // the end of a burst that ends with the capture
    let silence = vec![Complex32::default(); fs as usize];
    for part in iq.chunks(fs as usize).chain([&silence[..], &silence[..]]) {
        narrow.push(part);
        for b in finder.push(&mut narrow) {
            let at_s = narrow.seconds(b.at as f64).max(0.0);
            let id = format!("{:05X}", b.message.number);
            let old = platforms.iter().position(|p| p.id == id).map(|i| platforms.remove(i));
            platforms.push(Platform {
                id,
                bytes: (b.message.words * WORD / 8) as u32,
                hz: b.hz,
                db: b.db,
                bursts: old.as_ref().map_or(0, |o| o.bursts) + 1,
                first_s: old.map_or(at_s, |o| o.first_s),
                last_s: at_s,
            });
        }
    }
    (!platforms.is_empty()).then_some(Report { platforms, seconds: iq.len() as f64 / fs })
}

// ---------- made-up platforms ----------

/// A platform's transmission, for the tests and the demo.
pub fn message(number: u32, words: &[u32]) -> Vec<u8> {
    let size = words.len() as u32 - 1;
    let mut out = SYNC.to_vec();
    let mut put = |v: u32, bits: usize| out.extend((0..bits).rev().map(|i| (v >> i & 1) as u8));
    put(size << 1 | (size.count_ones() & 1), LENGTH);
    put(number, NUMBER);
    words.iter().for_each(|&w| put(w, WORD));
    out
}

/// The demo's platforms: the number, the words, the frequency, how often it sends and when first, s.
const DEMO: [(u32, usize, f64, f64, f64); 2] = [(0x5A1E0, 8, 401.6482e6, 17.0, 0.4), (0x3C0D7, 4, 401.6551e6, 23.0, 5.2)];

/// Adds what the demo's platforms send during `x`, which begins at the first burst.
pub fn add_demo(x: &mut [Complex32], fs: f64, center_hz: f64) {
    for (number, words, hz, every_s, first_s) in DEMO {
        for k in 0.. {
            let at = ((first_s + k as f64 * every_s) * fs) as usize;
            if at >= x.len() {
                break;
            }
            let words: Vec<u32> = (0..words as u32).map(|i| (number ^ (k * 8 + i)).wrapping_mul(0x9E37_79B1)).collect();
            x[at..].iter_mut().zip(modulate(&message(number, &words), fs, hz - center_hz, 1.001, 0.25)).for_each(|(v, s)| *v += s);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;
    use crate::voice::Lcg;

    const FS: f64 = 250_000.0;
    const CENTER: f64 = 401.64e6;

    fn noise(x: &mut [Complex32], p: f64, seed: u64) {
        let mut g = Lcg(seed);
        let a = p.sqrt() as f32;
        x.iter_mut().for_each(|v| *v += Complex32::new((0..6).map(|_| g.next()).sum::<f32>(), (0..6).map(|_| g.next()).sum::<f32>()) * a);
    }

    fn words(n: usize, seed: u32) -> Vec<u32> {
        (1..=n as u32).map(|i| (seed + i).wrapping_mul(0x9E37_79B1)).collect()
    }

    /// Messages of a platform each, two seconds apart, `db` over the noise in 1 Hz.
    fn air(messages: &[(Vec<u8>, f64)], clock: f64, db: f64) -> Vec<Complex32> {
        let mut x = vec![Complex32::default(); ((messages.len() as f64 * 2.0 + 0.5) * FS) as usize];
        for (k, (bits, hz)) in messages.iter().enumerate() {
            let at = ((0.4 + 2.0 * k as f64) * FS) as usize;
            x[at..].iter_mut().zip(modulate(bits, FS, hz - CENTER, clock, 1.0)).for_each(|(v, s)| *v += s);
        }
        noise(&mut x, FS / 10f64.powf(db / 10.0), 5);
        x
    }

    /// 15 ones, 00010111, a one, and a length with its parity, as the manual of the ST-13 has them.
    #[test]
    fn begins_as_the_manual_says() {
        let bits = message(0xABCDE, &[0x1234_5678; 5]);
        let hex: String = bits.chunks(4).map(|c| format!("{:X}", c.iter().fold(0, |v, &b| v << 1 | b))).collect();
        assert_eq!(hex, format!("FFFE2F9ABCDE{}", "12345678".repeat(5)));
        let lengths: Vec<u8> = (1..=8).map(|n| message(0, &vec![0; n])[HEAD..HEAD + 4].iter().fold(0, |v, &b| v << 1 | b)).collect();
        assert_eq!(lengths, [0, 3, 5, 6, 9, 10, 12, 15]);
    }

    /// Every length, near the noise's edge and off in clock, on frequencies all over the band.
    #[test]
    fn every_length() {
        for (clock, db) in [(1.0, 60.0), (0.992, 42.0), (1.008, 42.0)] {
            let sent: Vec<_> = (1..=8).map(|n| (message(0x10000 + n as u32, &words(n, 77)), 401.62e6 + 7.1e3 * n as f64)).collect();
            let r = report(&air(&sent, clock, db), FS, CENTER).unwrap();
            assert_eq!(r.platforms.iter().map(|p| (p.id.clone(), p.bytes, p.bursts)).collect::<Vec<_>>(), (1..=8).map(|n| (format!("{:05X}", 0x10000 + n), 4 * n, 1)).collect::<Vec<_>>());
            for (p, (_, hz)) in r.platforms.iter().zip(&sent) {
                assert!((p.hz - hz).abs() < 2.0, "{} {hz}", p.hz);
            }
            assert!((r.platforms[2].first_s - 4.4).abs() < 0.01, "{:?}", r.platforms[2]);
        }
    }

    /// The same platform again, two at once, and the band the wrong way round.
    #[test]
    fn again_and_together() {
        let (a, b) = (message(0x5A1E0, &words(8, 1)), message(0x3C0D7, &words(3, 2)));
        let mut x = air(&[(a.clone(), 401.6482e6), (a.clone(), 401.6482e6)], 1.0, 50.0);
        x[(0.7 * FS) as usize..].iter_mut().zip(modulate(&b, FS, 401.6551e6 - CENTER, 1.0, 1.0)).for_each(|(v, s)| *v += s);
        let said = |r: &Report| r.platforms.iter().map(|p| (p.id.clone(), p.bytes, p.bursts)).collect::<Vec<_>>();
        let r = report(&x, FS, CENTER).unwrap();
        assert_eq!(said(&r), [("3C0D7".into(), 12, 1), ("5A1E0".into(), 32, 2)]);
        let mirrored: Vec<Complex32> = x.iter().map(|v| v.conj()).collect();
        assert_eq!(said(&report(&mirrored, FS, 2.0 * Platforms::MIDDLE_HZ - CENTER).unwrap()), said(&r));
        // one that the capture's end cuts off
        assert!(report(&x[(2.4 * FS) as usize..(3.0 * FS) as usize], FS, CENTER).is_none());
    }

    /// A message that says it is longer or shorter than it is, one with a wrong parity, distress beacons, carriers that
    /// come and go, and noise: nothing.
    #[test]
    fn nothing_else() {
        let with = |code: u8| {
            let mut m = message(0x5A1E0, &words(4, 3));
            (0..4).for_each(|i| m[HEAD + i] = code >> (3 - i) & 1);
            m
        };
        assert!(report(&air(&[(with(0b0110), 401.65e6)], 1.0, 60.0), FS, CENTER).is_some());
        let sent: Vec<_> = [0b0011, 0b1111, 0b0111, 0b0101].into_iter().map(|c| (with(c), 401.65e6)).collect();
        assert!(report(&air(&sent, 1.0, 60.0), FS, CENTER).is_none());
        let beacon = crate::sarsat::Fields::default().put(0b01, 2).put(261, 10).put(0b011, 3).put(0b110, 3).put(0, 1).put(9, 20).put(0, 22);
        let beacon = beacon.message(crate::sarsat::Fields::default().put(0, 6), false);
        assert!(report(&air(&[(beacon, 401.65e6)], 1.0, 60.0), FS, CENTER).is_none());
        let mut x: Vec<Complex32> = (0..(20.0 * FS) as usize)
            .map(|i| {
                let t = i as f64 / FS;
                let tone = |hz: f64, on: bool| if on { Complex32::from_polar(1.0, (TAU * ((hz - CENTER) * t).fract()) as f32) } else { Complex32::default() };
                tone(401.62e6, true) + tone(401.64e6, (t * 1.7) as u64 % 2 == 0) + tone(401.67e6, (t * 0.8) as u64 % 3 == 0)
            })
            .collect();
        noise(&mut x, FS / 1e5, 1);
        assert!(report(&x, FS, CENTER).is_none());
        let mut x = vec![Complex32::default(); (60.0 * FS) as usize];
        noise(&mut x, 1.0, 2);
        assert!(report(&x, FS, CENTER).is_none());
    }

    /// How weak a platform may be.
    #[test]
    #[ignore]
    fn measure() {
        for db in [42.0, 40.0, 38.0, 37.0, 36.0, 35.0, 34.0, 33.0, 32.0] {
            let sent: Vec<_> = (0..40).map(|n| (message(0x20000 + n, &words(4, n * 9)), 401.622e6 + 1.37e3 * n as f64)).collect();
            let r = report(&air(&sent, 1.004, db), FS, CENTER);
            let p = r.map_or(Vec::new(), |r| r.platforms);
            println!("{db} dBHz: {} of 40, wrong {}", p.len(), p.iter().filter(|p| !(0x20000..0x20028).contains(&u32::from_str_radix(&p.id, 16).unwrap())).count());
        }
    }
}
