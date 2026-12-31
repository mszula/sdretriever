//! MPT 1327: the control channel of analogue trunked radio networks (utilities, buses, taxis, ports). Radios wait on it,
//! and it sends them to another channel for each call, where they talk in FM. Data at 1200 bit/s as two tones, one
//! cycle of 1200 Hz for a 1 and one and a half of 1800 Hz for a 0, in continuous phase, over narrow FM.
//!
//! The base station sends slots of 128 bits without a break. The first codeword of a slot carries the number of the
//! system, and is filled up so that its last 32 bits are the reversals and the synchronisation word that the second
//! codeword needs before it. The second one addresses radios. A codeword is 48 bits, 15 of a cyclic code, the last of
//! them turned over, and one for even parity.
//!
//! The numbers of the radios called stay out. Of a call only the channel it goes to is kept.

use rustfft::num_complex::Complex32;
use serde::Serialize;

const BAUD: f64 = 1200.0;
/// The tones of a 0 and of a 1.
const TONES_HZ: [f64; 2] = [1800.0, 1200.0];
/// What each does to the phase over its bit.
const TURNS: [f32; 2] = [-1.0, 1.0];
/// The end of a slot's first codeword: reversals, then the word that says a control channel's codeword follows.
const PREAMBLE: u16 = 0xAAAA;
const SYNC: u16 = 0xC4D7;
/// x¹⁵ + x¹⁴ + x¹³ + x¹¹ + x⁴ + x² + 1, without its first term.
const POLY: u16 = 0x6815;
/// Slots that have to agree on the system.
const LEAST_SLOTS: usize = 2;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Report {
    /// The system's number, 15 bits.
    pub system: u16,
    /// Slots read.
    pub slots: u32,
    /// The channels calls were sent to, by the network's own numbers.
    pub channels: Vec<u16>,
    pub seconds: f32,
}

/// The 16 bits after a codeword's 48: the cyclic code and the parity.
fn check(info: u64) -> u16 {
    let mut r = 0u16;
    for i in (0..48).rev() {
        let top = (r >> 14 & 1) ^ (info >> i & 1) as u16;
        r = (r << 1 & 0x7fff) ^ if top == 1 { POLY } else { 0 };
    }
    r ^= 1;
    r << 1 | ((info.count_ones() + r.count_ones()) & 1) as u16
}

/// The 48 bits of a codeword of 64 (the first bit at the top), if it holds.
fn open(word: u64) -> Option<u64> {
    let info = word >> 16;
    (check(info) == word as u16).then_some(info)
}

/// The channel of a codeword that sends radios to one (GTC): the bit after the first address is 0.
fn go_to_channel(info: u64) -> Option<u16> {
    // from the first: 1, prefix (7), first number (13), 0, data or speech, channel (10), second number (13), slots (2)
    (info >> 47 & 1 == 1 && info >> 26 & 1 == 0).then(|| (info >> 15 & 0x3ff) as u16)
}

/// Bits from the audio, `spb` samples each, from sample `start`. Each is judged with its neighbours, because the phase runs
/// on from one to the next: `turns` says what a 0 and a 1 do to it, 1 to bring it back to where it was, -1 to turn it over.
pub(crate) fn bits(sums: &[Vec<Complex32>; 2], start: f64, spb: f64, turns: [f32; 2]) -> Vec<bool> {
    let n = ((sums[0].len() as f64 - start) / spb) as usize;
    let at = |k: usize, b: usize| sums[b][((start + k as f64 * spb).round() as usize).min(sums[b].len() - 1)];
    (0..n)
        .map(|k| {
            let best = |b: usize| {
                let mut best = 0f32;
                for before in 0..2 {
                    for after in 0..2 {
                        let mut z = at(k, b);
                        if k > 0 {
                            z += at(k - 1, before) * turns[before];
                        }
                        if k + 1 < n {
                            z += at(k + 1, after) * turns[b];
                        }
                        best = best.max(z.norm_sqr());
                    }
                }
                best
            };
            best(1) > best(0)
        })
        .collect()
}

/// Each tone over the bit that starts at each sample, its phase as at that sample.
pub(crate) fn tones(audio: &[f32], rate: f64, len: usize, tones_hz: [f64; 2]) -> [Vec<Complex32>; 2] {
    tones_hz.map(|hz| {
        let w = -std::f64::consts::TAU * hz / rate;
        let mut run = Vec::with_capacity(audio.len() + 1);
        let (mut re, mut im) = (0f64, 0f64);
        run.push((0.0, 0.0));
        for (n, &v) in audio.iter().enumerate() {
            let (s, c) = (w * n as f64).sin_cos();
            re += v as f64 * c;
            im += v as f64 * s;
            run.push((re, im));
        }
        (0..audio.len().saturating_sub(len))
            .map(|i| {
                let (a, b) = (run[i + len].0 - run[i].0, run[i + len].1 - run[i].1);
                let (s, c) = (-w * i as f64).sin_cos();
                Complex32::new((a * c - b * s) as f32, (a * s + b * c) as f32)
            })
            .collect()
    })
}

/// The control channel `offset_hz` from the centre of a capture.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    if fs < 30e3 || offset_hz.abs() + 12.5e3 > fs / 2.0 {
        return None;
    }
    let (rate, freq, _) = crate::fm::discriminate(iq, fs, offset_hz, 7e3, 24e3);
    let spb = rate / BAUD;
    let len = spb.round() as usize;
    if freq.len() < 256 * len {
        return None;
    }
    // the carrier's own offset taken away: the mean of the sixteen bits around
    let half = 8 * len;
    let mut run = vec![0f64; freq.len() + 1];
    for (i, &v) in freq.iter().enumerate() {
        run[i + 1] = run[i] + v as f64;
    }
    let audio: Vec<f32> = (0..freq.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(half), (i + half).min(freq.len()));
            freq[i] - ((run[b] - run[a]) / (b - a) as f64) as f32
        })
        .collect();
    let sums = tones(&audio, rate, len, TONES_HZ);
    const PHASES: usize = 6;
    // slots by when they start, in bits: the same one at several sampling phases counts once
    let mut slots: Vec<(f64, u16, Option<u16>)> = Vec::new();
    for ph in 0..PHASES {
        let start = ph as f64 * spb / PHASES as f64;
        let b = bits(&sums, start, spb, TURNS);
        // a radio wired the other way round turns the tones over: codewords hold all the same, but not the preamble
        for flip in [false, true] {
            let mut last = 0u128;
            for (k, &bit) in b.iter().enumerate() {
                last = last << 1 | (bit != flip) as u128;
                if k < 127 {
                    continue;
                }
                // a whole slot: the system's codeword, which ends in the synchronisation, and an address
                let (first, second) = ((last >> 64) as u64, last as u64);
                if (first as u32 ^ (PREAMBLE as u32) << 16 ^ SYNC as u32).count_ones() > 0 {
                    continue;
                }
                let Some(info) = open(first).filter(|i| i >> 47 == 0) else { continue };
                let system = (info >> 32) as u16;
                let when = (start / spb) + k as f64;
                let to = open(second).and_then(go_to_channel);
                match slots.iter_mut().find(|s| (s.0 - when).abs() < 2.0) {
                    Some(s) => s.2 = s.2.or(to),
                    None => slots.push((when, system, to)),
                }
            }
        }
    }
    let mut votes: Vec<u16> = slots.iter().map(|s| s.1).collect();
    votes.sort_unstable();
    let system = *votes.iter().max_by_key(|&&v| votes.iter().filter(|&&o| o == v).count())?;
    slots.retain(|s| s.1 == system);
    if slots.len() < LEAST_SLOTS {
        return None;
    }
    let mut channels: Vec<u16> = slots.iter().filter_map(|s| s.2).collect();
    channels.sort_unstable();
    channels.dedup();
    Some(Report { system, slots: slots.len() as u32, channels, seconds: (iq.len() as f64 / fs) as f32 })
}

// ---------- synthetic networks, for tests and the demo ----------

fn seal(info: u64) -> u64 {
    info << 16 | check(info) as u64
}

/// A slot's first codeword: filled up so that it ends in the synchronisation.
fn system_codeword(system: u16) -> u64 {
    let base = ((system & 0x7fff) as u64) << 32 | PREAMBLE as u64;
    // the code is linear: each bit of the filling changes the check bits its own way
    let start = check(base) ^ SYNC;
    let ways: Vec<u16> = (0..16).map(|i| check(base) ^ check(base | 1 << (16 + i))).collect();
    let mut rows: Vec<(u16, u16)> = ways.iter().enumerate().map(|(i, &w)| (w, 1u16 << i)).collect();
    let (mut left, mut fill) = (start, 0u16);
    for bit in (0..16).rev() {
        let Some(p) = rows.iter().position(|r| r.0 >> bit & 1 == 1) else { continue };
        let pivot = rows.swap_remove(p);
        for r in rows.iter_mut().filter(|r| r.0 >> bit & 1 == 1) {
            *r = (r.0 ^ pivot.0, r.1 ^ pivot.1);
        }
        if left >> bit & 1 == 1 {
            (left, fill) = (left ^ pivot.0, fill ^ pivot.1);
        }
    }
    seal(base | (fill as u64) << 16)
}

/// Bits of a control channel: `slots` of them, each inviting radios to call but those in `calls` (slot, channel), which send
/// two of them to a channel.
fn slots(system: u16, slots: usize, calls: &[(usize, u16)]) -> Vec<bool> {
    let first = system_codeword(system);
    (0..slots)
        .flat_map(|i| {
            let second = match calls.iter().find(|c| c.0 == i) {
                Some(&(_, ch)) => seal(1 << 47 | 0x2a << 40 | 0x0234 << 27 | (ch as u64 & 0x3ff) << 15 | 0x0345 << 2),
                // ALOHA: anybody may ask in the slot that follows
                None => seal(1 << 47 | 1 << 26 | 1),
            };
            let slot = (first as u128) << 64 | second as u128;
            (0..128).rev().map(move |b| slot >> b & 1 == 1)
        })
        .collect()
}

/// `seconds` of a control channel at `fs`, `offset_hz` from the centre, a call to one of three channels now and then.
pub fn synth(system: u16, fs: f64, offset_hz: f64, seconds: f64, amp: f32) -> Vec<Complex32> {
    let n = (seconds * BAUD / 128.0) as usize + 1;
    let calls: Vec<(usize, u16)> = (3..n).step_by(4).map(|i| (i, [112, 118, 121][i / 4 % 3])).collect();
    modulate(&slots(system, n, &calls), fs, offset_hz, 2500.0, amp, (seconds * fs) as usize)
}

fn modulate(bits: &[bool], fs: f64, offset_hz: f64, deviation_hz: f64, amp: f32, count: usize) -> Vec<Complex32> {
    let spb = fs / BAUD;
    let (mut tone, mut ph) = (0f64, 0f64);
    (0..count)
        .map(|i| {
            let b = bits[(i as f64 / spb) as usize % bits.len()];
            tone = (tone + std::f64::consts::TAU * TONES_HZ[b as usize] / fs) % std::f64::consts::TAU;
            ph = (ph + std::f64::consts::TAU * (offset_hz + deviation_hz * tone.sin()) / fs) % std::f64::consts::TAU;
            Complex32::from_polar(amp, ph as f32)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ofdm::synth::{Rng, drift};

    /// The noise in the channel's 12.5 kHz.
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
    fn a_system_codeword_ends_in_the_synchronisation() {
        for system in [0, 1, 0x1234, 0x7fff] {
            let w = system_codeword(system);
            assert_eq!(w as u32, (PREAMBLE as u32) << 16 | SYNC as u32);
            assert_eq!(open(w).map(|i| (i >> 32) as u16), Some(system));
            // one or two wrong bits, or the word turned over, are noticed
            assert_eq!(open(w ^ 1 << 40), None);
            assert_eq!(open(w ^ 0x8001 << 20), None);
        }
    }

    #[test]
    fn a_control_channel_is_read_through_noise_offset_and_drift() {
        for (fs, off) in [(240e3, 31e3), (96e3, -7.3e3)] {
            let x = noisy(&synth(4321, fs, off, 1.5, 1.0), fs, 9.0, 20.0, 3);
            let r = report(&x, fs, off + 900.0).expect("a control channel");
            assert_eq!((r.system, r.channels.as_slice()), (4321, &[112, 118, 121][..]), "{r:?}");
            assert!(r.slots >= 10, "{r:?}");
        }
    }

    #[test]
    fn the_tones_may_come_turned_over() {
        let fs = 96e3;
        let flipped: Vec<bool> = slots(77, 14, &[(2, 9)]).iter().map(|b| !b).collect();
        let x = noisy(&modulate(&flipped, fs, 0.0, 1800.0, 1.0, (1.5 * fs) as usize), fs, 14.0, -10.0, 5);
        let r = report(&x, fs, 0.0).expect("a control channel");
        assert_eq!((r.system, r.channels), (77, vec![9]));
    }

    #[test]
    fn nothing_in_noise_or_in_other_data_at_the_same_rate() {
        let fs = 96e3;
        let mut r = Rng(9);
        let noise: Vec<Complex32> = (0..(1.5 * fs) as usize).map(|_| Complex32::new(r.gauss(), r.gauss())).collect();
        assert_eq!(report(&noise, fs, 0.0), None);
        // reversals and the synchronisation over and over, but no codeword that holds
        let word = (PREAMBLE as u64) << 16 | SYNC as u64;
        let other: Vec<bool> = (0..1800).map(|i| word >> (31 - i % 32) & 1 == 1).collect();
        assert_eq!(report(&noisy(&modulate(&other, fs, 0.0, 2500.0, 1.0, (1.5 * fs) as usize), fs, 20.0, 0.0, 1), fs, 0.0), None);
    }
}
