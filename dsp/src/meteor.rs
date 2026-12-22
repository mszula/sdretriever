//! Meteor-M, Russia's weather satellites, send the pictures of their scanner as LRPT on 137.1 or 137.9 MHz while they
//! pass. The mode used now ("72k"): offset QPSK at 72,000 symbols a second, shaped by a root raised cosine of 0.5. The
//! bits are a convolutional code (K = 7, rate ½, CCSDS's polynomials), under which the frames go differentially
//! (NRZ-M). A frame (CADU) is a sync word, 0x1ACFFC1D, and 1020 octets scrambled by CCSDS's sequence: four interleaved
//! Reed–Solomon words of 255, which carry a VCDU of 892 octets with CCSDS space packets in it.
//!
//! What comes out: how many frames passed their code, the spacecraft and virtual channels their headers name, and the
//! applications (APIDs) of the packets in them, which say which channels of the scanner were sent. The pictures are not
//! put together.
//!
//! The carrier loop settles on one of four phases. Turned a quarter, offset QPSK comes out as the same stream one bit
//! later with every other bit turned over; half a turn, as the stream turned over, which the code and the differential
//! coding do not mind. So the four ways the code bits may pair are tried, and the one the code fits best is kept.
//!
//! From SatDump's description of the mode and CCSDS 131.0 and 132.0; the code is our own. The older mode, interleaved
//! 80k, is not read. Checked on synthetic signals only: we have no recording of a pass.

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::fm::Mixer;
use crate::psk;
use crate::rs::ReedSolomon;
use crate::voice::{conv_encode, viterbi};

pub const MODE: &str = "Meteor LRPT";
const SYMBOL_RATE: f64 = 72_000.0;
const SPS: usize = 4;
const RATE: u64 = 288_000;
const POLYS: [u32; 2] = [0x4F, 0x6D];
const MEMORY: u32 = 6;
const ASM: u32 = 0x1ACF_FC1D;
const CADU_BITS: usize = 8192;
const CODED: usize = 1020;
const VCDU: usize = 892;
/// Where the packets start in a VCDU: after its header (6), the insert zone (2) and the M_PDU header (2).
const DATA_ZONE: usize = 10;
/// Soft bits the pairings are tried on.
const TRIAL: usize = 6000;
/// The share of code bits that may disagree with the decoded stream coded again, on the best pairing.
const MOST_WRONG: f32 = 0.12;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// Frames whose four Reed–Solomon words held, and the octets they put right.
    pub frames: u32,
    pub corrected: u32,
    /// The spacecraft identifier the frames carry (the one most of them do).
    pub spacecraft: Option<u8>,
    /// Virtual channels, and the applications of the packets found.
    pub channels: Vec<u8>,
    pub apids: Vec<u16>,
    pub seconds: f64,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// CCSDS's scrambling sequence for `n` octets: 1 + x³ + x⁵ + x⁷ + x⁸, from all ones.
fn scrambler(n: usize) -> Vec<u8> {
    let mut b: Vec<u8> = vec![1; 8];
    while b.len() < 8 * n {
        let k = b.len() - 8;
        b.push(b[k + 7] ^ b[k + 5] ^ b[k + 3] ^ b[k]);
    }
    b.chunks(8).map(|c| c.iter().fold(0, |v, &x| v << 1 | x)).collect()
}

fn code() -> ReedSolomon {
    ReedSolomon::new(0x187, 11, 112, 32)
}

/// Soft bits, positive for one, in the order sent, from the channel `offset_hz` from the centre.
/// The symbols of the channel `offset_hz` from the centre, at their instants and on QPSK's four phases.
fn symbols(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    // the sweep knows the signal by its strongest bin, anywhere in its 120 kHz: its middle first
    let mut y = psk::to_rate(iq, fs, offset_hz, RATE, 110e3);
    Mixer::new(psk::centre(&y, RATE as f64, 90e3), RATE as f64).process(&mut y);
    // then the carrier, from its fourth power: the four phases are one there
    let y4: Vec<Complex32> = y.iter().map(|v| (v * v) * (v * v)).collect();
    let f = psk::line(&y4, RATE as f64, 24e3, 32_768) / 4.0;
    Mixer::new(f, RATE as f64).process(&mut y);
    let mut y = psk::filtered(&y, &crate::tetra::rrc(0.5, SPS, 8));
    psk::normalise(&mut y);
    psk::costas4(&mut y, 0.01);
    // the real parts half a symbol later, and the pairs are QPSK's
    let half = SPS / 2;
    let z: Vec<Complex32> = (half..y.len()).map(|n| Complex32::new(y[n - half].re, y[n].im)).collect();
    psk::symbols(&z, SPS, 1000)
}

fn soft_bits(s: &[Complex32]) -> Vec<f32> {
    let scale = s.iter().map(|v| v.re.abs() + v.im.abs()).sum::<f32>() / (2 * s.len()).max(1) as f32;
    s.iter().flat_map(|v| [v.re / scale.max(1e-12), v.im / scale.max(1e-12)]).map(|v| v.clamp(-2.0, 2.0)).collect()
}

/// The soft bits paired from `offset` on, every other one turned over when `turned`.
fn paired(soft: &[f32], offset: usize, turned: bool) -> Vec<f32> {
    soft[offset..].iter().enumerate().map(|(k, &v)| if turned && k % 2 == 1 { -v } else { v }).collect()
}

/// How much of `soft` disagrees with what its decoding gives coded again.
fn wrong(soft: &[f32]) -> f32 {
    let bits = viterbi(soft, POLYS, MEMORY);
    let again = conv_encode(&bits, POLYS);
    // the end is the decoder's guess at a tail that was never sent
    let n = again.len().saturating_sub(200);
    again[..n].iter().zip(soft).filter(|(b, v)| (**b == 1) != (**v > 0.0)).count() as f32 / n.max(1) as f32
}

/// The decoded stream after the differential coding: the frames' own bits.
fn stream(soft: &[f32]) -> Option<Vec<u8>> {
    if soft.len() < 2 * CADU_BITS {
        return None;
    }
    let tries = [(0, false), (1, true), (0, true), (1, false)];
    let (best, err) = tries
        .iter()
        .map(|&(o, t)| ((o, t), wrong(&paired(&soft[..TRIAL + o], o, t))))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    if err > MOST_WRONG {
        return None;
    }
    let bits = viterbi(&paired(soft, best.0, best.1), POLYS, MEMORY);
    Some((1..bits.len()).map(|k| bits[k] ^ bits[k - 1]).collect())
}

fn word_at(bits: &[u8], at: usize) -> u32 {
    (0..32).fold(0, |v, i| v << 1 | bits[at + i] as u32)
}

fn octets(bits: &[u8]) -> Vec<u8> {
    bits.chunks(8).map(|c| c.iter().fold(0, |v, &b| v << 1 | b)).collect()
}

/// The packets of a VCDU that begin in it: their applications.
fn apids(vcdu: &[u8]) -> Vec<u16> {
    let first = ((vcdu[8] as usize & 7) << 8) | vcdu[9] as usize;
    let mut out = Vec::new();
    if first == 0x7FF {
        return out;
    }
    let mut at = DATA_ZONE + first;
    while at + 6 <= vcdu.len() {
        let h = &vcdu[at..at + 6];
        // version 0 and a length that a scanner's packet can have, or this is no packet
        if h[0] >> 5 != 0 {
            break;
        }
        out.push(((h[0] as u16 & 7) << 8) | h[1] as u16);
        at += 6 + (((h[4] as usize) << 8) | h[5] as usize) + 1;
    }
    out
}

/// One capture. None without a frame whose code held.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let s = symbols(iq, fs, offset_hz);
    let bits = stream(&soft_bits(&s))?;
    let code = code();
    let pn = scrambler(CODED);
    let qpsk = constellation::phases(4, std::f32::consts::FRAC_PI_4);
    let constellation = constellation::measure("oqpsk", 2, &constellation::onto_phases(&s, 4, std::f32::consts::FRAC_PI_4), &qpsk);
    let mut r = Report { seconds: iq.len() as f64 / fs, constellation, ..Report::default() };
    let (mut spacecraft, mut channels, mut apps) = (BTreeMap::<u8, u32>::new(), BTreeMap::<u8, u32>::new(), BTreeMap::<u16, u32>::new());
    let mut at = 0;
    while at + CADU_BITS <= bits.len() {
        if (word_at(&bits, at) ^ ASM).count_ones() > 3 {
            at += 1;
            continue;
        }
        let mut block: Vec<u8> = octets(&bits[at + 32..at + CADU_BITS]).iter().zip(&pn).map(|(b, p)| b ^ p).collect();
        let mut fixed = Some(0);
        for j in 0..4 {
            let mut w: Vec<u8> = (0..255).map(|i| block[4 * i + j]).collect();
            fixed = fixed.zip(code.correct(&mut w)).map(|(a, b)| a + b);
            for (i, &v) in w.iter().enumerate() {
                block[4 * i + j] = v;
            }
        }
        if let Some(n) = fixed {
            r.frames += 1;
            r.corrected += n as u32;
            let v = &block[..VCDU];
            *spacecraft.entry(v[0] << 2 | v[1] >> 6).or_default() += 1;
            *channels.entry(v[1] & 0x3F).or_default() += 1;
            for a in apids(v) {
                *apps.entry(a).or_default() += 1;
            }
            at += CADU_BITS;
        } else {
            at += 1;
        }
    }
    r.spacecraft = spacecraft.into_iter().max_by_key(|&(_, n)| n).map(|(s, _)| s);
    r.channels = channels.into_keys().collect();
    // an application named once may be a slip; two packets of it are a channel
    r.apids = apps.into_iter().filter(|&(_, n)| n >= 2).map(|(a, _)| a).collect();
    (r.frames > 0).then_some(r)
}

// ---------- synthesis (tests and the demo) ----------

/// Frames of a made-up spacecraft, with packets of `apids` running through them.
fn cadus(spacecraft: u8, channel: u8, apids: &[u16], frames: usize, seed: u64) -> Vec<u8> {
    let mut g = crate::voice::Lcg(seed);
    let mut byte = || ((g.next() + 0.5) * 255.99) as u8;
    // the packets one after another, and where each starts
    let mut packets = Vec::new();
    let mut starts = Vec::new();
    let room = frames * (VCDU - DATA_ZONE);
    let mut k = 0u16;
    while packets.len() < room {
        let len = 60 + byte() as usize;
        let apid = apids[k as usize % apids.len()];
        starts.push(packets.len());
        packets.extend([(apid >> 8) as u8 & 7 | 0x08, apid as u8, 0xC0 | (k >> 8) as u8 & 0x3F, k as u8, ((len - 1) >> 8) as u8, (len - 1) as u8]);
        packets.extend((0..len).map(|_| byte()));
        k += 1;
    }
    let code = code();
    let pn = scrambler(CODED);
    let mut out = Vec::new();
    for f in 0..frames {
        let zone = f * (VCDU - DATA_ZONE)..(f + 1) * (VCDU - DATA_ZONE);
        let first = starts.iter().find(|&&s| zone.contains(&s)).map_or(0x7FF, |s| s - zone.start);
        let mut v = vec![0x40 | spacecraft >> 2, (spacecraft & 3) << 6 | channel, 0, (f >> 8) as u8, f as u8, 0, 0, 0, (first >> 8) as u8, first as u8];
        v.extend_from_slice(&packets[zone]);
        let mut block = vec![0u8; CODED];
        for j in 0..4 {
            let data: Vec<u8> = (0..223).map(|i| v[4 * i + j]).collect();
            let parity = code.parity(&data);
            for (i, &o) in data.iter().chain(&parity).enumerate() {
                block[4 * i + j] = o;
            }
        }
        out.extend(ASM.to_be_bytes());
        out.extend(block.iter().zip(&pn).map(|(b, p)| b ^ p));
    }
    out
}

/// A pass: frames of a made-up spacecraft with its scanner's channels 64-66 and the telemetry (70).
pub(crate) fn synth(pass: &psk::Pass, seed: u64) -> Vec<Complex32> {
    let symbols = (pass.seconds * SYMBOL_RATE) as usize + 64;
    let frames = symbols * 2 / 2 / CADU_BITS + 2;
    let data = cadus(57, 5, &[64, 65, 66, 70], frames, seed);
    let mut e = 0u8;
    let nrzm: Vec<u8> = data.iter().flat_map(|&o| (0..8).rev().map(move |i| o >> i & 1)).map(|d| {
        e ^= d;
        e
    }).collect();
    let coded = conv_encode(&nrzm, POLYS);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let level = |b: u8| if b == 1 { s } else { -s };
    let symbols: Vec<Complex32> = coded.chunks_exact(2).take(symbols).map(|c| Complex32::new(level(c[0]), level(c[1]))).collect();
    psk::place(&symbols, SYMBOL_RATE, 0.5, true, pass, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrambling_sequence() {
        assert_eq!(scrambler(8), [0xFF, 0x48, 0x0E, 0xC0, 0x9A, 0x0D, 0x70, 0xBC]);
    }

    #[test]
    fn a_pass_with_noise_doppler_and_drift() {
        // the power of the shaped symbols at 0.3, in a channel of 108 kHz
        let noise = |fs: f64| crate::voice::noise_for(9.0, 0.09 / 8.0, 108e3, fs);
        for (fs, channel, shift, doppler, drift, seed) in [(2_280_000.0, 400e3, 2300.0, 30.0, 40.0, 1), (4_560_000.0, -650e3, -3100.0, -30.0, -40.0, 2)] {
            let pass = psk::Pass { seconds: 0.6, fs, offset_hz: channel + shift, doppler_hz_s: doppler, drift_ppm: drift, noise: noise(fs), start_s: 0.02 };
            let x = synth(&pass, seed);
            // where the sweep saw it: a bin 30 kHz from the middle
            let r = report(&x, fs, channel + 30e3).expect("frames");
            // 0.58 s of 72,000 symbols: five frames of 8192 code bits pairs, the first and last cut
            assert!(r.frames >= 3, "{fs} {r:?}");
            assert_eq!((r.spacecraft, r.channels.as_slice(), r.apids.as_slice()), (Some(57), [5].as_slice(), [64, 65, 66, 70].as_slice()), "{fs} {r:?}");
            // 9 dB in 108 kHz, which is more than the 72,000 symbols take
            let c = r.constellation.expect("constellation");
            assert_eq!((c.modulation, c.ideal.len()), ("oqpsk", 8));
            assert!((8.0..15.0).contains(&c.mer_db), "{fs} {}", c.mer_db);
        }
    }

    #[test]
    fn every_carrier_phase() {
        let fs = 576_000.0;
        for turn in 0..4 {
            let pass = psk::Pass { seconds: 0.45, fs, offset_hz: 0.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.01, start_s: 0.01 };
            let rot = Complex32::from_polar(1.0, turn as f32 * std::f32::consts::FRAC_PI_2);
            let x: Vec<Complex32> = synth(&pass, 3).iter().map(|v| v * rot).collect();
            assert!(report(&x, fs, 0.0).is_some_and(|r| r.frames >= 2), "{turn}");
        }
    }

    #[test]
    fn noise_and_orbcomm_are_no_meteor() {
        let fs = 576_000.0;
        let mut g = crate::voice::Lcg(9);
        let x: Vec<Complex32> = (0..(0.5 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&x, fs, 0.0).is_none());
        let pass = psk::Pass { seconds: 0.5, fs, offset_hz: 2000.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.01, start_s: 0.0 };
        assert!(report(&crate::orbcomm::synth(12, &pass, 1), fs, 0.0).is_none());
    }
}
