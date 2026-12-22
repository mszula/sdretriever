//! End-of-train devices (AAR S-9152), the box on the last car of North American freight trains. It tells the head of
//! the train the brake pipe's pressure, whether the end moves, its marker light and its battery, about once a minute
//! and whenever something changes, on 457.9375 MHz. The locomotive's answers and commands go out on 452.9375 MHz in
//! another format, which is not read.
//!
//! 1200 bit/s FFSK on narrow FM: 1200 Hz for a one, 1800 Hz for a zero. A packet opens with 69 bits of alternating
//! bit sync and an 11-bit Barker code, then come 45 bits of data, the lowest bit of each field first, and 18 bits of a
//! BCH code over them, scrambled with a fixed key. A packet counts only when the code holds.
//!
//! The layout and the code are from PyEOT (Eric Reuter); the code here is our own. Checked on synthetic packets only.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::receiver::{Mode, Receiver, Squelch};
use crate::voice::Track;

pub const CHANNEL_HZ: f64 = 457.9375e6;
const BAUD: f64 = 1200.0;
/// The end of the bit sync and the Barker code.
const SYNC: [u8; 17] = [1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 0, 0, 1, 0, 0, 1, 0];
const PACKET_BITS: usize = 74;
/// x¹⁸+x¹⁷+x¹⁶+x¹⁵+x¹²+x¹¹+x⁹+x³+x²+x+1
const GENERATOR: u32 = 0x7_9A0F;
const KEY: u32 = 0x2_B770;
const SYNC_MATCH: f32 = 0.8;

/// One end-of-train device and what it said last.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Unit {
    /// The number set in the device (17 bits), which railroads track it by.
    pub unit: u32,
    pub pressure_psi: u8,
    /// "ok", "low", "very_low" or None when not watched.
    pub battery: Option<&'static str>,
    /// How much of the battery's charge has been used, percent.
    pub charge_used_pct: u8,
    pub moving: bool,
    pub marker_light: bool,
    /// The device is being armed (linked to a locomotive), or has just been.
    pub arming: Option<&'static str>,
    pub turbine: bool,
    pub packets: u32,
    pub first_s: f64,
    pub last_s: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    pub units: Vec<Unit>,
    pub packets: u32,
    pub seconds: f64,
}

fn remainder(data: u64) -> u32 {
    let mut v = data << 18;
    for i in (18..63).rev() {
        if v >> i & 1 == 1 {
            v ^= (GENERATOR as u64) << (i - 18);
        }
    }
    v as u32 & 0x3_FFFF
}

/// The 18 check bits as sent, the first in the top one.
fn check_bits(data: u64) -> u32 {
    remainder(data) ^ KEY
}

/// `n` bits from `at`, the first the lowest.
fn field(bits: &[u8], at: usize, n: usize) -> u32 {
    (0..n).fold(0, |v, i| v | (bits[at + i] as u32) << i)
}

/// A packet from the frame sync on, when its code holds.
fn unit_of(p: &[u8], t: f64) -> Option<Unit> {
    let data = (0..45).fold(0u64, |v, i| v | (p[11 + i] as u64) << i);
    let sent = (0..18).fold(0u32, |v, j| v << 1 | p[56 + j] as u32);
    if check_bits(data) != sent {
        return None;
    }
    let arming = (p[15..18] == [1, 1, 1]).then_some(if p[51] == 0 { "arming" } else { "armed" });
    Some(Unit {
        unit: field(p, 18, 17),
        pressure_psi: field(p, 35, 7) as u8,
        battery: match field(p, 13, 2) {
            3 => Some("ok"),
            2 => Some("low"),
            1 => Some("very_low"),
            _ => None,
        },
        charge_used_pct: (field(p, 42, 7) * 100 / 127) as u8,
        moving: p[53] == 1,
        marker_light: p[55] == 1,
        arming,
        turbine: p[52] == 1,
        packets: 1,
        first_s: t,
        last_s: t,
    })
}

/// The two tones as a signed frequency: −1 at 1200 Hz, +1 at 1800 Hz.
fn tones(audio: &[f32], rate: f64) -> (Vec<f32>, f64) {
    let step = -2.0 * std::f64::consts::PI * 1500.0 / rate;
    let mixed: Vec<Complex32> = audio.iter().enumerate().map(|(i, &a)| Complex32::from_polar(a, (step * i as f64 % std::f64::consts::TAU) as f32)).collect();
    let mut low = Vec::with_capacity(mixed.len() / 2 + 1);
    ComplexDecimator::new(lowpass(63, 750.0, rate), 2).process(&mixed, &mut low);
    let rate = rate / 2.0;
    let scale = (rate / (2.0 * std::f64::consts::PI * 300.0)) as f32;
    let mut prev = Complex32::new(1.0, 0.0);
    let out = low.iter().map(|&v| ((v * std::mem::replace(&mut prev, v).conj()).arg() * scale).clamp(-2.0, 2.0)).collect();
    (out, rate)
}

/// The packets in FM audio at `rate`.
pub fn packets(audio: &[f32], rate: f64) -> Vec<Unit> {
    let (y, rate) = tones(audio, rate);
    let sps = rate / BAUD;
    let n = sps.round() as usize;
    let mut track = Track::with_symbols(rate, BAUD, vec![1.0 / n as f32; n]);
    track.push(&y);
    let pattern: Vec<f32> = SYNC.iter().map(|&b| if b == 1 { 1.0 } else { -1.0 }).collect();
    let end = track.end() - (PACKET_BITS + 8) as f64 * sps;
    let mut out = Vec::new();
    let mut from = 0.0;
    while let Some((pos, fit)) = track.hunt(from, end, &pattern, SYNC_MATCH) {
        let at = pos + 6.0 * sps;
        let bits: Vec<u8> = (0..PACKET_BITS).map(|j| (track.symbol(at + j as f64 * sps, &fit) > 0.0) as u8).collect();
        match unit_of(&bits, track.seconds(pos)) {
            Some(u) => {
                out.push(u);
                from = at + PACKET_BITS as f64 * sps;
            }
            None => from = pos + sps,
        }
    }
    out
}

/// One capture: the channel `offset_hz` from the centre. None without a packet whose code held.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let mut rx = Receiver::new(fs, offset_hz, Mode::Nfm, 12_500.0, Squelch::Off);
    let mut audio = Vec::new();
    for chunk in iq.chunks(1 << 18) {
        audio.extend(rx.process(chunk));
    }
    let mut r = Report { seconds: iq.len() as f64 / fs, ..Report::default() };
    for u in packets(&audio, rx.audio_rate) {
        r.packets += 1;
        match r.units.iter_mut().find(|x| x.unit == u.unit) {
            Some(x) => *x = Unit { packets: x.packets + 1, first_s: x.first_s, ..u },
            None => r.units.push(u),
        }
    }
    (r.packets > 0).then_some(r)
}

// ---------- synthesis (tests) ----------

/// What a synthetic device says.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub struct Said {
    pub unit: u32,
    pub pressure_psi: u8,
    pub moving: bool,
    pub light: bool,
}

/// The 74 bits of a packet from the frame sync on.
#[cfg(test)]
fn packet_bits(s: &Said) -> Vec<u8> {
    let mut d = vec![0u8; 45];
    let mut put = |at: usize, n: usize, v: u32| (0..n).for_each(|i| d[at - 11 + i] = (v >> i & 1) as u8);
    put(13, 2, 3);
    put(15, 3, 0);
    put(18, 17, s.unit);
    put(35, 7, s.pressure_psi as u32);
    put(42, 7, 20);
    put(50, 1, 1);
    put(53, 1, s.moving as u32);
    put(54, 1, 1);
    put(55, 1, s.light as u32);
    let data = d.iter().enumerate().fold(0u64, |v, (i, &b)| v | (b as u64) << i);
    let check = check_bits(data);
    [SYNC[6..].to_vec(), d, (0..18).rev().map(|j| (check >> j & 1) as u8).collect()].concat()
}

/// Packets at `times` (seconds), on narrow FM of 3 kHz.
#[cfg(test)]
pub fn synth(said: &[(f64, Said)], seconds: f64, fs: f64, offset_hz: f64, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed);
    let n = (seconds * fs) as usize;
    let mut tone = vec![None::<u8>; n];
    for (t, s) in said {
        let bits: Vec<u8> = [(0..69).map(|i| (i % 2) as u8).collect(), packet_bits(s), vec![0]].concat();
        let per = fs / (BAUD * (1.0 + drift_ppm * 1e-6));
        let start = (t * fs) as usize;
        for (k, &b) in bits.iter().enumerate() {
            let (a, z) = (start + (k as f64 * per) as usize, start + ((k + 1) as f64 * per) as usize);
            tone[a.min(n)..z.min(n)].iter_mut().for_each(|v| *v = Some(b));
        }
    }
    let (mut audio, mut phase) = (0f64, 0f64);
    tone.iter()
        .map(|t| {
            let noise = Complex32::new(noise * g.next(), noise * g.next());
            let Some(b) = t else { return noise };
            audio += 2.0 * std::f64::consts::PI * if *b == 1 { 1200.0 } else { 1800.0 } / fs;
            phase += 2.0 * std::f64::consts::PI * (offset_hz + 3000.0 * audio.sin()) / fs;
            phase %= std::f64::consts::TAU;
            Complex32::from_polar(0.3, phase as f32) + noise
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: Said = Said { unit: 0x1_2345 & 0x1_FFFF, pressure_psi: 89, moving: true, light: true };

    #[test]
    fn a_packet_round_trips() {
        let b = packet_bits(&ONE);
        assert_eq!(b.len(), PACKET_BITS);
        let u = unit_of(&b, 0.0).unwrap();
        assert_eq!((u.unit, u.pressure_psi, u.moving, u.marker_light, u.battery, u.charge_used_pct), (ONE.unit, 89, true, true, Some("ok"), 15));
        // one wrong bit anywhere and the code says so
        for i in 11..PACKET_BITS {
            let mut bad = b.clone();
            bad[i] ^= 1;
            assert!(unit_of(&bad, 0.0).is_none(), "{i}");
        }
    }

    #[test]
    fn packets_with_noise_offset_and_drift() {
        for (fs, drift) in [(2_280_000.0, 120.0), (240_000.0, -120.0)] {
            let other = Said { unit: 77_001, pressure_psi: 0, moving: false, light: false };
            let said = [(0.1, ONE), (0.4, other), (0.8, ONE)];
            let x = synth(&said, 1.2, fs, 0.1 * fs + 700.0, crate::voice::noise_for(14.0, 0.09, 12.5e3, fs), drift, 3);
            let r = report(&x, fs, 0.1 * fs).expect("packets");
            assert_eq!((r.packets, r.units.len()), (3, 2), "{r:?}");
            assert_eq!((r.units[0].unit, r.units[0].packets, r.units[1].pressure_psi), (ONE.unit, 2, 0));
        }
    }

    #[test]
    fn noise_is_no_train() {
        let fs = 240_000.0;
        let mut g = crate::voice::Lcg(8);
        let x: Vec<Complex32> = (0..(2.0 * fs) as usize).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        assert!(report(&x, fs, 0.0).is_none());
    }
}
