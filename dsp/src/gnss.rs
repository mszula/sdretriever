//! GNSS: which navigation satellites are in view and how well each is heard, from their open ranging codes alone. Each
//! GPS satellite sends its own 1023-chip Gold code (C/A) on 1575.42 MHz at 1.023 Mchip/s, so the code repeats every
//! millisecond; on the ground it lies some 20 dB under the noise of its 2 MHz. Correlating with a satellite's code
//! finds it: for every carrier offset the satellite's motion and the radio's own clock may give, the correlation at
//! every code phase at once is one inverse FFT. Five milliseconds add up coherently (the 50 bit/s data changes at most
//! every twenty), from one FFT of all five whose every fifth bin is their sum, and eight such stretches in power.
//! A fix would also give the receiver's position. That stays out: it would tell where the radio is.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::Mixer;

/// GPS L1.
pub const L1_HZ: f64 = 1_575.42e6;
const CHIPS: usize = 1023;
const CHIP_RATE: f64 = 1.023e6;
/// The rate the capture is brought to: two samples a chip, so that a millisecond's 2048 make a fast FFT.
const FS: f64 = 2.048e6;
const N: usize = 2048;
/// How far a satellite's motion moves its carrier for a receiver standing still: up to about 4.5 kHz.
const DOPPLER_HZ: f64 = 5e3;
/// How far the radio's own reference may move it: 5 ppm at L1.
const REFERENCE_HZ: f64 = 8e3;
/// Milliseconds added coherently, and stretches of them added in power.
const COHERENT: usize = 5;
const STRETCHES: usize = 8;
/// Spacing of the carrier offsets tried: a bin of the stretch's FFT, and half of one by a second FFT moved down by it.
/// Over five milliseconds, 50 Hz off costs 1 dB.
const STEP_HZ: f64 = 100.0;
/// A correlation peak this many times the mean around it is a satellite. Noise, summed over eight stretches, passes
/// it in about one capture of a hundred, over all codes and offsets.
const LEAST_RATIO: f32 = 5.0;
/// A peak this much weaker than another satellite's, a whole number of kHz from its carrier, is the other's code
/// leaking through (Gold codes keep their cross-correlation 24 dB down).
const LEAK_DB: f32 = 17.0;
/// Skipped at the start of a capture, while the radio's gain settles.
const SETTLE_S: f64 = 0.005;

/// G2's two taps whose sum, with G1, makes each satellite's code (IS-GPS-200, table 3-Ia).
const TAPS: [(usize, usize); 32] = [
    (2, 6), (3, 7), (4, 8), (5, 9), (1, 9), (2, 10), (1, 8), (2, 9), (3, 10), (2, 3), (3, 4), (5, 6), (6, 7), (7, 8), (8, 9), (9, 10),
    (1, 4), (2, 5), (3, 6), (4, 7), (5, 8), (6, 9), (1, 3), (4, 6), (5, 7), (6, 8), (7, 9), (8, 10), (1, 6), (2, 7), (3, 8), (4, 9),
];

#[derive(Clone, Debug, Serialize)]
pub struct Satellite {
    /// GPS: the PRN, 1–32.
    pub prn: u8,
    /// Carrier to noise density, dB-Hz: some 45 to 50 for a satellite high in a clear sky, 30 through a window.
    pub cn0_db: f32,
    /// Where its carrier was, Hz from L1: the satellite's motion plus the radio's own error.
    pub offset_hz: f32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sky {
    /// Strongest first.
    pub satellites: Vec<Satellite>,
}

/// The C/A code of satellite `prn` (1–32), as chips of 0 and 1.
pub fn ca_code(prn: usize) -> Vec<u8> {
    let (a, b) = TAPS[prn - 1];
    let (mut g1, mut g2) = ([1u8; 11], [1u8; 11]);
    (0..CHIPS)
        .map(|_| {
            let chip = g1[10] ^ g2[a] ^ g2[b];
            let f1 = g1[3] ^ g1[10];
            let f2 = g2[2] ^ g2[3] ^ g2[6] ^ g2[8] ^ g2[9] ^ g2[10];
            g1.copy_within(1..10, 2);
            g2.copy_within(1..10, 2);
            g1[1] = f1;
            g2[1] = f2;
            chip
        })
        .collect()
}

/// The satellites heard in `iq` (at `fs`), whose L1 lies `offset_hz` from its centre.
pub fn gps(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Sky> {
    let blocks = COHERENT * STRETCHES;
    let skip = (SETTLE_S * fs) as usize;
    let x = to_rate(iq.get(skip..)?, fs, offset_hz, blocks * N)?;
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(N);
    let inv = planner.plan_fft_inverse(N);
    let long = planner.plan_fft_forward(COHERENT * N);
    // each stretch's spectrum, as received and moved down by half a bin
    let period = (FS / STEP_HZ) as usize;
    let spectra: [Vec<Vec<Complex32>>; 2] = [0usize, 1].map(|half| {
        (0..STRETCHES)
            .map(|s| {
                let at = s * COHERENT * N;
                let mut b: Vec<Complex32> = (0..COHERENT * N)
                    .map(|i| {
                        let turn = (half * (at + i) % period) as f32 / period as f32;
                        x[at + i] * Complex32::from_polar(1.0, -2.0 * std::f32::consts::PI * turn)
                    })
                    .collect();
                long.process(&mut b);
                b
            })
            .collect()
    });
    let reach = ((DOPPLER_HZ + REFERENCE_HZ) / STEP_HZ).ceil() as i32;
    let mut found: Vec<(Satellite, f32)> = Vec::new();
    let mut sum = vec![0f32; N];
    let mut z = vec![Complex32::default(); N];
    for prn in 1..=TAPS.len() {
        let code = code_spectrum(prn, &fwd);
        let mut best = Best::default();
        for j in -reach..=reach {
            let v = j.rem_euclid(2) as usize;
            let f = j as f64 * STEP_HZ;
            search(&spectra[v], &code, (j - v as i32) / 2, f, &inv, &mut sum, &mut z);
            best.offer(&sum, f);
        }
        let Some((tau, f, ratio)) = best.peak() else { continue };
        if ratio < LEAST_RATIO {
            continue;
        }
        let (cn0_db, f) = refine(&x, &code, tau, f, &fwd, &inv);
        found.push((Satellite { prn: prn as u8, cn0_db, offset_hz: f as f32 }, ratio));
    }
    found.sort_by(|a, b| b.0.cn0_db.total_cmp(&a.0.cn0_db));
    let mut satellites: Vec<Satellite> = Vec::new();
    for (s, _) in found {
        let leak = satellites.iter().any(|t| {
            let apart = (s.offset_hz - t.offset_hz).rem_euclid(1000.0);
            t.cn0_db - s.cn0_db >= LEAK_DB && apart.min(1000.0 - apart) < 120.0
        });
        if !leak {
            satellites.push(s);
        }
    }
    Some(Sky { satellites })
}

/// The capture at `FS`, L1 at zero, `count` samples of it.
fn to_rate(iq: &[Complex32], fs: f64, offset_hz: f64, count: usize) -> Option<Vec<Complex32>> {
    // decimate by a whole number to twice the rate or more, so that straight lines between samples are near enough
    let d = ((fs / (2.0 * FS)).floor() as usize).max(1);
    let mid = fs / d as f64;
    let taps = lowpass((8 * d).max(48) + 1, 1.0e6, fs);
    let need = ((count + 2) as f64 * mid / FS).ceil() as usize * d + taps.len();
    if iq.len() < need {
        return None;
    }
    let mut x = iq[..need].to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    let mut y = Vec::with_capacity(need / d + 1);
    ComplexDecimator::new(taps, d).process(&x, &mut y);
    let step = mid / FS;
    let out: Vec<Complex32> = (0..count)
        .map(|k| {
            let t = k as f64 * step;
            let i = t as usize;
            let fr = (t - i as f64) as f32;
            y[i] * (1.0 - fr) + y[i + 1] * fr
        })
        .collect();
    Some(out)
}

/// The conjugate spectrum of a satellite's code sampled at `FS`, chips of 0 as +1.
fn code_spectrum(prn: usize, fwd: &Arc<dyn Fft<f32>>) -> Vec<Complex32> {
    let chips = ca_code(prn);
    let mut c: Vec<Complex32> = (0..N).map(|i| Complex32::new(1.0 - 2.0 * chips[i * CHIPS / N] as f32, 0.0)).collect();
    fwd.process(&mut c);
    c.iter().map(|v| v.conj()).collect()
}

/// Power at each code phase for the carrier `f`, summed over the stretches into `sum`. The stretch's spectrum, moved
/// down by `q` of its bins, has in every fifth bin the spectrum of its milliseconds added up.
fn search(spectra: &[Vec<Complex32>], code: &[Complex32], q: i32, f: f64, inv: &Arc<dyn Fft<f32>>, sum: &mut [f32], z: &mut [Complex32]) {
    let len = (COHERENT * N) as i32;
    sum.fill(0.0);
    for (s, x) in spectra.iter().enumerate() {
        for (i, o) in z.iter_mut().enumerate() {
            *o = x[((COHERENT * i) as i32 + q).rem_euclid(len) as usize] * code[i];
        }
        inv.process(z);
        // a carrier off by f is a code clock off by f/1540, which moves the peak to earlier phases
        let drift = (s as f64 * f / L1_HZ * (COHERENT * N) as f64).round() as i64;
        for (tau, v) in z.iter().enumerate() {
            sum[(tau as i64 + drift).rem_euclid(N as i64) as usize] += v.norm_sqr();
        }
    }
}

/// The strongest cell of a satellite's search and the mean of the rest of its offset.
#[derive(Default)]
struct Best {
    peak: f32,
    tau: usize,
    f: f64,
    mean: f32,
}

impl Best {
    fn offer(&mut self, s: &[f32], f: f64) {
        let (tau, &peak) = s.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        if peak <= self.peak {
            return;
        }
        let near = |t: usize| {
            let d = t.abs_diff(tau);
            d.min(N - d) <= 3
        };
        let (total, count) = s.iter().enumerate().filter(|(t, _)| !near(*t)).fold((0f64, 0usize), |(a, n), (_, &v)| (a + v as f64, n + 1));
        *self = Best { peak, tau, f, mean: (total / count.max(1) as f64) as f32 };
    }

    fn peak(&self) -> Option<(usize, f64, f32)> {
        (self.mean > 0.0).then(|| (self.tau, self.f, self.peak / self.mean))
    }
}

/// C/N0 of a satellite found at code phase `tau` and carrier `f`, measured again nearer its carrier (less lost between
/// the offsets tried), and the carrier within 25 Hz.
fn refine(x: &[Complex32], code: &[Complex32], tau: usize, f: f64, fwd: &Arc<dyn Fft<f32>>, inv: &Arc<dyn Fft<f32>>) -> (f32, f64) {
    let mut best = (f32::MIN, f);
    for g in [f - 50.0, f - 25.0, f, f + 25.0, f + 50.0] {
        let step = -2.0 * std::f64::consts::PI * g / FS;
        let mut power = vec![0f32; N];
        for s in 0..STRETCHES {
            let mut acc = vec![Complex32::default(); N];
            for m in 0..COHERENT {
                let at = (s * COHERENT + m) * N;
                let mut b: Vec<Complex32> =
                    (0..N).map(|i| x[at + i] * Complex32::from_polar(1.0, ((step * (at + i) as f64) % std::f64::consts::TAU) as f32)).collect();
                fwd.process(&mut b);
                for (v, c) in b.iter_mut().zip(code) {
                    *v *= c;
                }
                inv.process(&mut b);
                for (a, v) in acc.iter_mut().zip(&b) {
                    *a += v;
                }
            }
            let drift = (s as f64 * g / L1_HZ * (COHERENT * N) as f64).round() as i64;
            for (t, a) in acc.iter().enumerate() {
                power[(t as i64 + drift).rem_euclid(N as i64) as usize] += a.norm_sqr();
            }
        }
        let at = |d: i64| power[(tau as i64 + d).rem_euclid(N as i64) as usize];
        let (top, centre) = (-2..=2).map(|d| (at(d), d)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        let near = |t: usize| {
            let d = t.abs_diff((tau as i64 + centre).rem_euclid(N as i64) as usize);
            d.min(N - d) <= 3
        };
        let rest: Vec<f32> = power.iter().enumerate().filter(|(t, _)| !near(*t)).map(|(_, &p)| p).collect();
        let mean = rest.iter().sum::<f32>() / rest.len() as f32;
        let (mut noise, mut a) = (mean, 0f32);
        // a strong satellite's own code leaves about a 1023rd of its peak at every other phase: not noise
        for _ in 0..3 {
            noise = (mean - a * a / CHIPS as f32).max(0.05 * mean);
            // between two samples the triangle's top: the nearer neighbour rises above the farther by twice what is
            // missing
            let amp = |p: f32| (p - noise).max(0.0).sqrt();
            let (l, r) = (amp(at(centre - 1)), amp(at(centre + 1)));
            a = amp(top) + (l.max(r) - l.min(r)) / 2.0;
        }
        let snr = a * a / noise;
        if snr > best.0 {
            best = (snr, g);
        }
    }
    let t = (COHERENT as f64 * 1e-3) as f32;
    ((best.0.max(1e-6) / t).log10() * 10.0, best.1)
}

// ---------- synthesis (tests and the demo) ----------

/// A satellite on air: its PRN, C/N0 (dB-Hz), carrier offset (Hz) and code phase (chips) at the start.
#[derive(Clone, Copy, Debug)]
pub struct OnAir {
    pub prn: usize,
    pub cn0_db: f64,
    pub offset_hz: f64,
    pub phase: f64,
}

/// `seconds` of satellites in complex noise of unit power at `fs`, L1 at `centre_hz` from the middle. Each satellite's
/// code runs fast by its offset over L1 (the radio's clock and its motion move code and carrier alike) and carries
/// random 50 bit/s data.
pub fn synth(satellites: &[OnAir], fs: f64, centre_hz: f64, seconds: f64, seed: u64) -> Vec<Complex32> {
    let n = (seconds * fs) as usize;
    let mut rng = crate::voice::Lcg(seed);
    let mut gauss = move || {
        let u = (rng.next() + 0.5).max(1e-7) as f64;
        let v = (rng.next() + 0.5) as f64;
        let r = (-u.ln()).sqrt();
        let a = 2.0 * std::f64::consts::PI * v;
        Complex32::new((r * a.cos()) as f32, (r * a.sin()) as f32)
    };
    let mut x: Vec<Complex32> = (0..n).map(|_| gauss()).collect();
    for (i, s) in satellites.iter().enumerate() {
        let code = ca_code(s.prn);
        let amp = (10f64.powf(s.cn0_db / 10.0) / fs).sqrt() as f32;
        let rate = CHIP_RATE * (1.0 + s.offset_hz / L1_HZ) / fs;
        let mut bits = crate::voice::Lcg(seed ^ (0x9e37 + i as u64 * 7919));
        let first = (bits.next() + 0.5) as f64 * 20.0;
        let data: Vec<f32> = (0..(seconds * 50.0) as usize + 2).map(|_| if bits.bit() == 1 { 1.0 } else { -1.0 }).collect();
        let step = 2.0 * std::f64::consts::PI * (centre_hz + s.offset_hz) / fs;
        for (k, v) in x.iter_mut().enumerate() {
            let chip = s.phase + k as f64 * rate;
            let c = 1.0 - 2.0 * code[(chip as usize) % CHIPS] as f32;
            let d = data[((chip / CHIPS as f64 + first) / 20.0) as usize];
            *v += Complex32::from_polar(amp * c * d, (step * k as f64 % (2.0 * std::f64::consts::PI)) as f32);
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS_TEST: f64 = 4.56e6;

    #[test]
    fn each_code_starts_as_the_interface_specification_says() {
        // the first ten chips of each code, in octal (IS-GPS-200, table 3-Ia)
        let first: [u16; 32] = [
            0o1440, 0o1620, 0o1710, 0o1744, 0o1133, 0o1455, 0o1131, 0o1454, 0o1626, 0o1504, 0o1642, 0o1750, 0o1764, 0o1772, 0o1775, 0o1776,
            0o1156, 0o1467, 0o1633, 0o1715, 0o1746, 0o1763, 0o1063, 0o1706, 0o1743, 0o1761, 0o1770, 0o1774, 0o1127, 0o1453, 0o1625, 0o1712,
        ];
        for (p, &want) in first.iter().enumerate() {
            let c = ca_code(p + 1);
            let got = c[..10].iter().fold(0u16, |a, &b| (a << 1) | b as u16);
            assert_eq!(got, want, "PRN {}", p + 1);
        }
    }

    #[test]
    fn codes_are_gold_codes() {
        // balanced, and any two cross-correlate at −1, −65 or 63 at every shift
        let codes: Vec<Vec<i32>> = (1..=32).map(|p| ca_code(p).iter().map(|&b| 1 - 2 * b as i32).collect()).collect();
        for c in &codes {
            assert_eq!(c.iter().sum::<i32>(), -1);
        }
        for a in 0..32 {
            for b in (a + 1)..32 {
                for shift in (0..CHIPS).step_by(31) {
                    let r: i32 = (0..CHIPS).map(|i| codes[a][i] * codes[b][(i + shift) % CHIPS]).sum();
                    assert!([-1, -65, 63].contains(&r), "{} {} {} {}", a + 1, b + 1, shift, r);
                }
            }
        }
    }

    fn sky(on_air: &[OnAir], seed: u64) -> Sky {
        let x = synth(on_air, FS_TEST, 300e3, 0.06, seed);
        gps(&x, FS_TEST, 300e3).expect("long enough")
    }

    #[test]
    fn finds_each_satellite_with_its_strength_and_carrier() {
        // the radio's clock 4 ppm off (−6.3 kHz at L1), each satellite's motion on top
        let on_air = [
            OnAir { prn: 3, cn0_db: 47.0, offset_hz: -6_300.0 + 2_310.0, phase: 117.3 },
            OnAir { prn: 11, cn0_db: 42.0, offset_hz: -6_300.0 - 3_870.0, phase: 802.9 },
            OnAir { prn: 22, cn0_db: 38.0, offset_hz: -6_300.0 + 640.0, phase: 455.5 },
            OnAir { prn: 31, cn0_db: 35.0, offset_hz: -6_300.0 - 1_125.0, phase: 3.1 },
        ];
        let s = sky(&on_air, 7);
        assert_eq!(s.satellites.len(), on_air.len(), "{s:?}");
        for a in &on_air {
            let got = s.satellites.iter().find(|g| g.prn as usize == a.prn).unwrap_or_else(|| panic!("PRN {} missing: {s:?}", a.prn));
            assert!((got.cn0_db as f64 - a.cn0_db).abs() < 2.0, "PRN {} C/N0 {} not {}", a.prn, got.cn0_db, a.cn0_db);
            assert!((got.offset_hz as f64 - a.offset_hz).abs() < 60.0, "PRN {} at {} not {}", a.prn, got.offset_hz, a.offset_hz);
        }
    }

    #[test]
    fn a_satellite_seen_through_a_window_is_still_found() {
        for seed in 1..=4 {
            let s = sky(&[OnAir { prn: 14, cn0_db: 35.0, offset_hz: 3_170.0, phase: 222.2 }], seed);
            let got: Vec<u8> = s.satellites.iter().map(|g| g.prn).collect();
            assert_eq!(got, [14], "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn at_the_rates_radios_capture_with() {
        // an RTL-SDR's 2.4 MS/s, and HackRF's 20 MS/s for wide targets, which last 80 ms
        for (fs, seconds) in [(2.4e6, 0.06), (20e6, 0.08)] {
            let on_air = [OnAir { prn: 26, cn0_db: 44.0, offset_hz: -2_480.0, phase: 900.0 }];
            let x = synth(&on_air, fs, -150e3, seconds, 5);
            let s = gps(&x, fs, -150e3).expect("long enough");
            assert_eq!(s.satellites.len(), 1, "{fs}: {s:?}");
            assert!((s.satellites[0].cn0_db - 44.0).abs() < 2.0, "{fs}: {s:?}");
        }
    }

    #[test]
    fn noise_alone_holds_no_satellite() {
        for seed in 1..=4 {
            let s = sky(&[], seed);
            assert!(s.satellites.is_empty(), "seed {seed}: {s:?}");
        }
    }

    #[test]
    fn a_strong_satellite_leaks_into_no_other_code() {
        let on_air = [
            OnAir { prn: 5, cn0_db: 53.0, offset_hz: 4_000.0, phase: 600.0 },
            OnAir { prn: 17, cn0_db: 36.0, offset_hz: -2_250.0, phase: 40.0 },
        ];
        let s = sky(&on_air, 11);
        let prns: Vec<u8> = s.satellites.iter().map(|g| g.prn).collect();
        assert_eq!(prns, [5, 17], "{s:?}");
    }

    #[test]
    fn too_short_a_capture_says_nothing() {
        let x = synth(&[], FS_TEST, 0.0, 0.01, 1);
        assert!(gps(&x, FS_TEST, 0.0).is_none());
    }
}
