//! Orbcomm, a network of small satellites in low orbits that carry short messages for machines (ships, lorries,
//! pipelines). Each satellite sends all the time on one of a few channels between 137 and 138 MHz: 4800 bit/s of
//! symmetric differential PSK (a quarter turn either way for each bit), shaped by a root raised cosine of 0.4. The
//! stream is packets of 12 octets (an ephemeris takes 24), the lowest bit first, each closed by a Fletcher-16 check. A
//! synchronisation packet opens every frame and says which satellite sends it.
//!
//! What comes out: the satellites, how many packets passed their check, and how many of them were messages and
//! ephemerides. What the messages carry is not read.
//!
//! The packet layout is from Frank Bieberly's ORBCOMM receiver; the code is our own. Checked on synthetic signals only.

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::fm::Mixer;
use crate::psk;

pub const MODE: &str = "Orbcomm";
const SYMBOL_RATE: f64 = 4800.0;
const SPS: usize = 4;
const RATE: u64 = 19_200;
const SYNC: [u8; 3] = [0x65, 0xA8, 0xF9];
/// The satellites' downlink channels (2019), two to a satellite.
pub const CHANNELS: [f64; 8] = [137.25e6, 137.2875e6, 137.3125e6, 137.46e6, 137.6625e6, 137.7125e6, 137.7375e6, 137.8e6];
const MESSAGE: u8 = 0x1A;
const EPHEMERIS: u8 = 0x1F;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// Satellite numbers, from their synchronisation packets.
    pub satellites: Vec<u8>,
    /// Packets whose check held.
    pub packets: u32,
    pub messages: u32,
    pub ephemerides: u32,
    pub seconds: f64,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

fn fletcher_holds(p: &[u8]) -> bool {
    let (a, b) = p.iter().fold((0u8, 0u8), |(a, b), &x| {
        let a = a.wrapping_add(x);
        (a, b.wrapping_add(a))
    });
    a == 0 && b == 0
}

/// The two octets that make a packet's check hold.
fn fletcher(p: &[u8]) -> [u8; 2] {
    let (a, b) = p.iter().fold((0u8, 0u8), |(a, b), &x| {
        let a = a.wrapping_add(x);
        (a, b.wrapping_add(a))
    });
    [0u8.wrapping_sub(a).wrapping_sub(b), b]
}

/// The symbols of the channel `offset_hz` from the centre, at their instants.
fn symbols(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut y = psk::to_rate(iq, fs, offset_hz, RATE, 8000.0);
    let c = psk::centre(&y, RATE as f64, 6000.0);
    Mixer::new(c, RATE as f64).process(&mut y);
    let y = psk::filtered(&y, &crate::tetra::rrc(0.4, SPS, 8));
    psk::symbols(&y, SPS, 480)
}

/// The bits of the symbols: true for a quarter turn forward.
fn bits(s: &[Complex32]) -> Vec<bool> {
    let z: Vec<Complex32> = s.windows(2).map(|w| w[1] * w[0].conj()).collect();
    // what is left of the carrier turns every step a little: squared, the quarter turns cancel out
    let sq: Complex32 = z.iter().map(|v| -(v * v) / v.norm().max(1e-12)).sum();
    let back = Complex32::from_polar(1.0, -sq.arg() / 2.0);
    z.iter().map(|v| (v * back).im > 0.0).collect()
}

fn octet(bits: &[bool], at: usize) -> u8 {
    (0..8).fold(0, |v, i| v | (bits[at + i] as u8) << i)
}

/// One capture. None without a frame whose packets passed their checks.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let s = symbols(iq, fs, offset_hz);
    let b = bits(&s);
    // a quarter turn each symbol, one way or the other: the symbols lie on four phases
    let four = constellation::phases(4, std::f32::consts::FRAC_PI_4);
    let constellation = constellation::measure("sdpsk", 2, &constellation::onto_phases(&s, 4, std::f32::consts::FRAC_PI_4), &four);
    let mut r = Report { seconds: iq.len() as f64 / fs, constellation, ..Report::default() };
    let mut satellites: BTreeMap<u8, u32> = BTreeMap::new();
    // the carrier's half turn is not known: the stream may be upside down
    for b in [b.clone(), b.iter().map(|v| !v).collect()] {
        let mut at = 0;
        while at + 96 <= b.len() {
            if (0..3).any(|k| octet(&b, at + 8 * k) != SYNC[k]) {
                at += 1;
                continue;
            }
            let mut misses = 0;
            let mut good = 0;
            while misses < 2 {
                let len = if b.len() >= at + 8 && octet(&b, at) == EPHEMERIS { 24 } else { 12 };
                if at + 8 * len > b.len() {
                    break;
                }
                let p: Vec<u8> = (0..len).map(|k| octet(&b, at + 8 * k)).collect();
                if fletcher_holds(&p) {
                    misses = 0;
                    good += 1;
                    r.packets += 1;
                    match p[0] {
                        0x65 if p[1..3] == SYNC[1..] => *satellites.entry(p[3]).or_default() += 1,
                        MESSAGE => r.messages += 1,
                        EPHEMERIS => r.ephemerides += 1,
                        _ => {}
                    }
                } else {
                    misses += 1;
                }
                at += 8 * len;
            }
            if good == 0 {
                at += 1;
            }
        }
    }
    r.satellites = satellites.into_keys().collect();
    (!r.satellites.is_empty()).then_some(r)
}

// ---------- synthesis (tests and the demo) ----------

/// A frame of one satellite: its synchronisation packet, then messages, an ephemeris and fill, made up from `g`.
fn frame(satellite: u8, g: &mut crate::voice::Lcg) -> Vec<u8> {
    let mut byte = || ((g.next() + 0.5) * 255.99) as u8;
    let mut packet = |head: &[u8], len: usize| {
        let mut p = head.to_vec();
        while p.len() < len - 2 {
            p.push(byte());
        }
        let c = fletcher(&p);
        p.extend(c);
        p
    };
    let mut out = packet(&[SYNC[0], SYNC[1], SYNC[2], satellite], 12);
    for kind in [MESSAGE, 0x1C, MESSAGE, 0x1D, EPHEMERIS, MESSAGE, 0x1E, 0x1E] {
        out.extend(packet(&[kind], if kind == EPHEMERIS { 24 } else { 12 }));
    }
    out
}

/// A satellite's stream of frames on air.
pub(crate) fn synth(satellite: u8, pass: &psk::Pass, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let n = (pass.seconds * SYMBOL_RATE) as usize + 16;
    let mut bits = Vec::new();
    while bits.len() < n {
        for o in frame(satellite, &mut g) {
            bits.extend((0..8).map(|i| o >> i & 1 == 1));
        }
    }
    let mut phase = 0f32;
    let symbols: Vec<Complex32> = bits[..n]
        .iter()
        .map(|&b| {
            phase += if b { std::f32::consts::FRAC_PI_2 } else { -std::f32::consts::FRAC_PI_2 };
            Complex32::from_polar(1.0, phase)
        })
        .collect();
    psk::place(&symbols, SYMBOL_RATE, 0.4, false, pass, seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check() {
        let mut p = vec![0x1A, 1, 2, 3, 4, 5, 6, 7, 8, 9];
        let c = fletcher(&p);
        p.extend(c);
        assert!(fletcher_holds(&p));
        p[4] ^= 0x10;
        assert!(!fletcher_holds(&p));
    }

    #[test]
    fn a_pass_with_noise_doppler_and_drift() {
        // the channel, and how far the Doppler shift has taken the satellite from it
        for (fs, channel, shift, doppler, drift) in [(2_280_000.0, 312e3, 1800.0, 40.0, 50.0), (240_000.0, -20e3, -2500.0, -40.0, -50.0), (4_560_000.0, -650e3, 2900.0, 30.0, 20.0)] {
            let pass = psk::Pass { seconds: 1.5, fs, offset_hz: channel + shift, doppler_hz_s: doppler, drift_ppm: drift, noise: crate::voice::noise_for(10.0, 0.09 / 8.0, 4800.0 * 1.4, fs), start_s: 0.05 };
            let x = synth(41, &pass, 3);
            let r = report(&x, fs, channel).expect("frames");
            // 1.45 s of 4800 bit/s: a little over seven frames of 960 bits
            assert_eq!(r.satellites, vec![41], "{fs} {r:?}");
            assert!(r.packets >= 40 && r.messages >= 12 && r.ephemerides >= 4, "{fs} {r:?}");
            // 10 dB in the channel's 6.7 kHz, which is more than the symbols' 4.8
            let c = r.constellation.expect("constellation");
            assert_eq!((c.modulation, c.ideal.len()), ("sdpsk", 8));
            assert!((9.0..16.0).contains(&c.mer_db), "{fs} {}", c.mer_db);
        }
    }

    #[test]
    fn noise_is_no_satellite() {
        let fs = 240_000.0;
        let mut g = crate::voice::Lcg(9);
        let x: Vec<Complex32> = (0..(1.5 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&x, fs, 0.0).is_none());
    }
}
