//! R09 telegrams: buses and trams in Germany and around tell the traffic lights ahead that they are coming, over the
//! voice channels of public transport (VDV 420, before that VÖV 04.05). 2400 bit/s as two tones in continuous phase over
//! narrow FM: half a wave of 1200 Hz for a 1, a whole one of 2400 Hz for a 0.
//!
//! A telegram is a synchronisation word and then octets, lowest bit first, each with a 1 behind it. The first two say
//! what it is and how long, the last two check it. Between them stand the reporting point, a number that the lights
//! know, and in the longer kinds what the vehicle runs as: line, run and destination.
//!
//! The standard is not free to read. The tones, the rate and the length of a bit are in two independent descriptions (the
//! Signal Identification Wiki and the receiver of the TLMS project), the synchronisation, the check and the order of the
//! fields in TLMS's alone; two received telegrams that it published hold with them, check and digits. The code is our own.
//! Who drives is nowhere in it.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::mpt1327::{bits, tones};

const BAUD: f64 = 2400.0;
/// The tones of a 0 and of a 1.
const TONES_HZ: [f64; 2] = [2400.0, 1200.0];
/// What a bit does to the phase: a 0 brings it back to where it was, a 1 turns it over.
const TURNS: [f32; 2] = [1.0, -1.0];
const SYNC: u16 = 0b1111_1100_0000_0001;
/// x¹⁶ and the rest of the check's polynomial.
const POLY: u16 = 0x6F63;
/// The kind of telegram read, in the upper half of the first octet.
const R09: u8 = 9;
/// Octets of a telegram before the check: 3 and as many as it says itself.
const HEAD: usize = 3;
const MOST: usize = HEAD + 15;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Telegram {
    /// When it began, s of the capture.
    pub at_s: f64,
    /// "R09.16"; "R09.14" ends with the run.
    pub kind: String,
    /// The reporting point. How it is made up is each town's own affair.
    pub point: u16,
    pub line: Option<u16>,
    pub run: Option<u8>,
    pub destination: Option<u16>,
    /// Minutes behind the timetable, up to 7; less than nothing for a vehicle ahead of it.
    pub delay_min: i8,
    /// 0 to 3.
    pub priority: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    pub telegrams: Vec<Telegram>,
    pub seconds: f32,
    /// What the channel takes, by how far the tones swing it (Carson).
    pub width_hz: f64,
}

/// The check over octets as they are sent, lowest bit first; its own first bit is the highest.
fn check(d: &[u8]) -> u16 {
    let bits = d.iter().flat_map(|b| (0..8).map(move |k| b >> k & 1));
    bits.fold(0, |r, b| {
        let top = (r >> 15) as u8 ^ b;
        r << 1 ^ if top == 1 { POLY } else { 0 }
    })
}

/// The two octets sent behind `d`: the check turned over.
fn sealed(d: &[u8]) -> [u8; 2] {
    (!check(d)).to_be_bytes().map(u8::reverse_bits)
}

/// The octets of one telegram, its check still behind them, as what they say.
fn read(d: &[u8]) -> Option<Telegram> {
    let extra = (*d.get(1)? & 15) as usize;
    let n = HEAD + extra;
    // a reporting point at least
    if d[0] >> 4 != R09 || extra == 0 || d.len() < n + 2 || sealed(&d[..n]) != d[n..n + 2] {
        return None;
    }
    let digits = |x: &[u8]| x.iter().try_fold(0u16, |v, &c| (c < 10).then_some(v * 10 + c as u16));
    let octet = |i: usize| d[..n].get(i).copied();
    let halves = |i: usize| octet(i).map(|b| [b >> 4, b & 15]);
    let late = (d[1] >> 4 & 7) as i8;
    Some(Telegram {
        at_s: 0.0,
        kind: format!("R09.{}", 10 + extra),
        point: u16::from_be_bytes([d[2], d[3]]),
        line: halves(4).zip(halves(5)).and_then(|(a, b)| digits(&[a[1], b[0], b[1]])),
        run: halves(6).and_then(|a| digits(&a)).map(|v| v as u8),
        destination: halves(7).zip(halves(8)).and_then(|(a, b)| digits(&[a[0], a[1], b[0]])),
        delay_min: if d[1] >> 7 == 1 { -late } else { late },
        priority: octet(4).map(|b| b >> 6),
    })
}

/// The telegrams on the channel `offset_hz` from the centre of a capture.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    if fs < 30e3 || offset_hz.abs() + 12.5e3 > fs / 2.0 {
        return None;
    }
    let (rate, freq, _) = crate::fm::discriminate(iq, fs, offset_hz, 7e3, 24e3);
    let spb = rate / BAUD;
    let len = spb.round() as usize;
    if freq.len() < 100 * len {
        return None;
    }
    let audio = level(&freq, 8 * len);
    let sums = tones(&audio, rate, len, TONES_HZ);
    const PHASES: usize = 5;
    // by when they came: the same one at several places in a bit counts once
    let mut telegrams: Vec<Telegram> = Vec::new();
    for ph in 0..PHASES {
        let start = ph as f64 * spb / PHASES as f64;
        let b = bits(&sums, start, spb, TURNS);
        let mut last = 0u16;
        for (k, &bit) in b.iter().enumerate() {
            last = last << 1 | bit as u16;
            if k < 15 || (last ^ SYNC).count_ones() > 1 {
                continue;
            }
            let octets = |skip: usize| -> Vec<u8> {
                let behind = b.get(k + 1 + skip..).unwrap_or_default().chunks_exact(9).take(MOST + 2);
                behind.take_while(|c| c[8]).map(|c| (0..8).fold(0, |v, i| v | (c[i] as u8) << i)).collect()
            };
            // TLMS's receiver allows for a bit or two before the first octet
            let Some(t) = (0..3).find_map(|skip| read(&octets(skip))) else { continue };
            let at_s = (start + (k as f64 - 15.0) * spb) / rate;
            if !telegrams.iter().any(|x| (x.at_s - at_s).abs() < 0.01) {
                telegrams.push(Telegram { at_s, ..t });
            }
        }
    }
    telegrams.sort_by(|a, b| a.at_s.total_cmp(&b.at_s));
    // the highest of the swing within the first telegram, but for the noise
    let from = (telegrams.first()?.at_s * rate) as usize;
    let mut swing: Vec<f32> = audio.iter().skip(from).take(50 * len).map(|v| v.abs()).collect();
    swing.sort_by(f32::total_cmp);
    let width_hz = 2.0 * (swing[swing.len() * 9 / 10] as f64 + TONES_HZ[0]);
    Some(Report { telegrams, seconds: (iq.len() as f64 / fs) as f32, width_hz })
}

/// So many samples are read at a time, s, and the last of them again with the next, as long as the longest telegram takes.
const BLOCK_S: f64 = 0.5;
const AGAIN_S: f64 = 0.12;

/// The telegrams of a channel being listened to, from its samples before the squelch.
pub struct Listener {
    rate: f64,
    x: Vec<Complex32>,
    /// Samples dropped from the front.
    gone: u64,
    last_s: f64,
}

impl Listener {
    pub fn new(rate: f64) -> Self {
        Self { rate, x: Vec::new(), gone: 0, last_s: f64::NEG_INFINITY }
    }

    pub fn push(&mut self, x: &[Complex32]) -> Vec<Telegram> {
        self.x.extend_from_slice(x);
        let (block, step) = (((BLOCK_S + AGAIN_S) * self.rate) as usize, (BLOCK_S * self.rate) as usize);
        let mut out = Vec::new();
        while self.x.len() >= block {
            for mut t in report(&self.x[..block], self.rate, 0.0).map_or(Vec::new(), |r| r.telegrams) {
                t.at_s += self.gone as f64 / self.rate;
                // the one at the seam comes twice
                if t.at_s > self.last_s + 0.01 {
                    self.last_s = t.at_s;
                    out.push(t);
                }
            }
            self.x.drain(..step);
            self.gone += step as u64;
        }
        out
    }
}

/// The audio without the carrier's own offset: the mean of `half` samples to either side.
fn level(freq: &[f32], half: usize) -> Vec<f32> {
    let mut run = vec![0f64; freq.len() + 1];
    for (i, &v) in freq.iter().enumerate() {
        run[i + 1] = run[i] + v as f64;
    }
    (0..freq.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half).min(freq.len()));
            freq[i] - ((run[b] - run[a]) / (b - a) as f64) as f32
        })
        .collect()
}

// ---------- synthetic telegrams, for tests and the demo ----------

/// Made up: what a vehicle of the demo says, `n` telling it from the others.
fn octets(n: usize) -> Vec<u8> {
    let (point, line, run, destination, late) = [(1204u16, 17u16, 3u8, 42u16, 2u8), (3310, 5, 12, 118, 0x80 | 1), (1205, 17, 3, 42, 2)][n % 3];
    let bcd = |v: u16| ((v / 10 % 10) << 4 | v % 10) as u8;
    let [hi, lo] = point.to_be_bytes();
    vec![0x91, (late & 0x80) | (late & 7) << 4 | 6, hi, lo, 0x40 | (line / 100) as u8, bcd(line), bcd(run as u16), bcd(destination / 10), (destination % 10) as u8 * 16 | 2]
}

/// Reversals for the receiver to wake up on, the synchronisation, the telegram and its check.
fn frame(d: &[u8]) -> Vec<bool> {
    let mut b: Vec<bool> = (0..40).map(|i| i % 2 == 0).collect();
    b.extend((0..16).rev().map(|i| SYNC >> i & 1 == 1));
    for o in d.iter().chain(&sealed(d)) {
        b.extend((0..8).map(|i| o >> i & 1 == 1));
        b.push(true);
    }
    b.push(false);
    b
}

/// `seconds` of a channel at `fs`, `offset_hz` from the centre: a vehicle keys up every 0.45 s and says its telegram once.
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, amp: f32) -> Vec<Complex32> {
    const EVERY_S: f64 = 0.45;
    let n = (seconds / EVERY_S) as usize + 1;
    let all: Vec<Vec<bool>> = (0..n).map(|i| frame(&octets(i))).collect();
    let (mut tone, mut ph) = (0f64, 0f64);
    (0..(seconds * fs) as usize)
        .map(|i| {
            let t = i as f64 / fs;
            let k = (t / EVERY_S) as usize;
            // the carrier comes up a little before the data
            let bit = (t - k as f64 * EVERY_S - 0.05) * BAUD;
            let Some(b) = all[k].get(bit.max(0.0) as usize) else { return Complex32::default() };
            let audio = if bit < 0.0 {
                tone = 0.0;
                0.0
            } else {
                tone = (tone + std::f64::consts::TAU * TONES_HZ[*b as usize] / fs) % std::f64::consts::TAU;
                tone.sin()
            };
            ph = (ph + std::f64::consts::TAU * (offset_hz + 2000.0 * audio) / fs) % std::f64::consts::TAU;
            Complex32::from_polar(amp, ph as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};

    fn noisy(x: &[Complex32], fs: f64, snr_db: f32, ppm: f64, seed: u64) -> Vec<Complex32> {
        let mut x = drift(x, ppm);
        let sigma = (fs / 12.5e3).sqrt() as f32 * 10f32.powf(-snr_db / 20.0) / std::f32::consts::SQRT_2;
        let mut r = Rng(seed);
        for v in &mut x {
            *v += Complex32::new(r.gauss() * sigma, r.gauss() * sigma);
        }
        x
    }

    #[test]
    fn what_the_octets_say() {
        let d = [&octets(0)[..], &sealed(&octets(0))].concat();
        let t = read(&d).unwrap();
        assert_eq!((t.kind.as_str(), t.point, t.line, t.run, t.destination, t.delay_min, t.priority), ("R09.16", 1204, Some(17), Some(3), Some(42), 2, Some(1)));
        for i in 0..88 {
            let mut bad = d.clone();
            bad[i / 8] ^= 1 << (i % 8);
            assert_eq!(read(&bad), None, "bit {i}");
        }
        // one that ends with the run, ahead of its timetable, and one with a digit that is none
        let sent = |mut d: Vec<u8>| {
            d.extend(sealed(&d));
            read(&d).unwrap()
        };
        let t = sent(vec![0x91, 0xA4, 0x12, 0x34, 0x01, 0x23, 0x45]);
        assert_eq!((t.kind.as_str(), t.point, t.line, t.run, t.destination, t.delay_min), ("R09.14", 0x1234, Some(123), Some(45), None, -2));
        assert_eq!(sent(vec![0x91, 0x04, 0x12, 0x34, 0x01, 0x2F, 0x45]).line, None);
        // no more than where it is
        let t = sent(vec![0x91, 0x01, 0x12, 0x34]);
        assert_eq!((t.kind.as_str(), t.point, t.line, t.priority), ("R09.11", 0x1234, None, None));
    }

    #[test]
    fn telegrams_are_read_through_noise_offset_and_drift() {
        for (fs, off, snr) in [(240e3, 31e3, 14.0), (96e3, -7.3e3, 12.0)] {
            let x = noisy(&synth(fs, off, 1.8, 1.0), fs, snr, 20.0, 3);
            let r = report(&x, fs, off + 700.0).expect("telegrams");
            assert_eq!(r.telegrams.iter().map(|t| (t.point, t.line)).collect::<Vec<_>>(), [(1204, Some(17)), (3310, Some(5)), (1205, Some(17)), (1204, Some(17))], "{r:?}");
            assert!((r.telegrams[1].at_s - 0.45 - 0.05 - 40.0 / BAUD).abs() < 0.002, "{r:?}");
        }
    }

    #[test]
    fn weak_ones() {
        let fs = 96e3;
        for (snr, least) in [(8.0, 16), (9.0, 19)] {
            let n = report(&noisy(&synth(fs, 0.0, 9.0, 1.0), fs, snr, 0.0, 7), fs, 0.0).map_or(0, |r| r.telegrams.len());
            assert!(n >= least, "{snr} dB: {n} of 20");
        }
    }

    #[test]
    fn listening_gives_each_telegram_once() {
        let fs = 96e3;
        let x = noisy(&synth(fs, 0.0, 9.0, 1.0), fs, 20.0, 0.0, 7);
        for piece in [1000, 77_777] {
            let mut l = Listener::new(fs);
            let got: Vec<Telegram> = x.chunks(piece).flat_map(|c| l.push(c)).collect();
            // the last of the 20 waits for the samples behind it
            assert!((19..=20).contains(&got.len()), "{} in pieces of {piece}", got.len());
            assert!(got.windows(2).all(|w| (w[1].at_s - w[0].at_s - 0.45).abs() < 0.01), "{got:?}");
        }
    }

    #[test]
    fn nothing_in_noise_or_in_other_data() {
        let fs = 96e3;
        let mut r = Rng(9);
        let noise: Vec<Complex32> = (0..(20.0 * fs) as usize).map(|_| Complex32::new(r.gauss(), r.gauss())).collect();
        assert_eq!(report(&noise, fs, 0.0), None);
        let other = crate::mpt1327::synth(4321, fs, 0.0, 3.0, 1.0);
        assert_eq!(report(&noisy(&other, fs, 20.0, 0.0, 1), fs, 0.0), None);
    }
}
