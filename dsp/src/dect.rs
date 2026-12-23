//! DECT base station identity (cordless phones, 1880–1900 MHz in Europe). GFSK
//! 1.152 Mb/s, discriminator over a 3-sample delay at 4 samples per bit, the base's synchronisation field
//! (S-field 0xAAAAE98A), the A-field with its R-CRC, and from identity messages (TA = 3) the base's RFPI (ARI + RPN,
//! with the manufacturer's EMC code). Physical layer constants after gr-dect2. Only what the base broadcasts
//! openly; no calls.

use std::collections::BTreeMap;

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass, resample_poly};
use crate::fm::Mixer;

pub const BIT_RATE: f64 = 1_152_000.0;
const SPB: usize = 4;
pub const FS: f64 = BIT_RATE * SPB as f64;
const SYNC: u32 = 0xAAAA_E98A;
const SYNC_ERRORS: u32 = 2;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// Brings the carrier at `offset_hz` to 4.608 MS/s (4 samples per bit).
pub fn to_dect_rate(iq: &[Complex32], fs: f64, offset_hz: f64) -> Vec<Complex32> {
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    if (fs - FS).abs() < 1.0 {
        return x;
    }
    let fsi = fs.round() as u64;
    // an integer decimation that leaves a small rational step (see tetra::to_tetra_rate)
    let d = (1..=(fs / 9.2e6).floor().max(1.0) as u64)
        .filter(|d| fsi % d == 0)
        .min_by_key(|&d| {
            let f1 = fsi / d;
            let g = gcd(FS as u64, f1);
            (FS as u64 / g) * (f1 / g)
        })
        .unwrap_or(1) as usize;
    let (x, fs1) = if d >= 2 {
        let mut y = Vec::with_capacity(x.len() / d + 1);
        ComplexDecimator::new(lowpass(8 * d + 1, 1.0e6, fs), d).process(&x, &mut y);
        (y, fs / d as f64)
    } else {
        (x, fs)
    };
    let g = gcd(FS as u64, fs1.round() as u64);
    resample_poly(&x, (FS as u64 / g) as usize, (fs1.round() as u64 / g) as usize)
}

/// Stretches of the stream louder than the noise (bursts), as (start, end) sample indices with a margin.
fn bursts(x: &[Complex32]) -> Vec<(usize, usize)> {
    const B: usize = 64;
    let p: Vec<f32> = x.chunks(B).map(|c| c.iter().map(|v| v.norm_sqr()).sum::<f32>() / c.len() as f32).collect();
    if p.is_empty() {
        return Vec::new();
    }
    let mut s = p.clone();
    let mid = s.len() / 2;
    let floor = *s.select_nth_unstable_by(mid, f32::total_cmp).1;
    let loud: Vec<bool> = p.iter().map(|&v| v > floor * 6.0).collect();
    let mut out: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < loud.len() {
        if !loud[i] {
            i += 1;
            continue;
        }
        let a = i;
        while i < loud.len() && loud[i] {
            i += 1;
        }
        let (s0, s1) = ((a * B).saturating_sub(2 * B), ((i + 2) * B).min(x.len()));
        match out.last_mut() {
            Some(l) if s0 <= l.1 => l.1 = s1,
            _ => out.push((s0, s1)),
        }
    }
    out
}

/// GFSK discriminator after gr-dect2: angle(y[i]·conj(y[i+3])), minus its moving average (the carrier offset).
fn discriminate(seg: &[Complex32], taps: &[f32]) -> Vec<f32> {
    let half = taps.len() / 2;
    let y: Vec<Complex32> = (0..seg.len())
        .map(|n| {
            let mut acc = Complex32::default();
            for (k, &c) in taps.iter().enumerate() {
                let i = n as i64 + half as i64 - k as i64;
                if i >= 0 && (i as usize) < seg.len() {
                    acc += seg[i as usize] * c;
                }
            }
            acc
        })
        .collect();
    if y.len() < 4 {
        return Vec::new();
    }
    let d: Vec<f32> = (0..y.len() - 3).map(|i| (y[i] * y[i + 3].conj()).arg()).collect();
    let w = 201usize;
    let mut out = vec![0f32; d.len()];
    let mut acc = 0f32;
    for i in 0..d.len() + w / 2 {
        if i < d.len() {
            acc += d[i];
        }
        if i >= w {
            acc -= d[i - w];
        }
        if i >= w / 2 {
            let j = i - w / 2;
            let n = (i.min(d.len() - 1) + 1).min(w).min(i + 1) as f32;
            out[j] = d[j] - acc / n;
        }
    }
    out
}

/// R-CRC of the A-field: 48 bits (header + tail), generator 0x0589, initial 0, final XOR 0x0001.
fn rcrc(bits: &[u8]) -> u16 {
    let mut reg: u16 = 0;
    for &b in &bits[..48] {
        let fb = (reg >> 15) as u8 & 1 ^ b;
        reg <<= 1;
        if fb == 1 {
            reg ^= 0x0589;
        }
    }
    reg ^ 0x0001
}

fn value(bits: &[u8]) -> u64 {
    bits.iter().fold(0u64, |v, &b| v << 1 | b as u64)
}

/// A base station identity heard in identity messages.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Base {
    /// The 40-bit RFPI as ten hex digits.
    pub rfpi: String,
    /// ARI class (0 = A, residential).
    pub ari_class: u8,
    /// Manufacturer code (EMC) for class A.
    pub emc: u16,
    pub fpn: u32,
    pub rpn: u8,
    pub count: u32,
    /// Whether the count rests on A-fields with a good R-CRC (otherwise on repetition alone).
    pub crc_ok: bool,
}

/// What one capture showed on a DECT carrier.
#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Where the bursts were found, relative to the capture centre, Hz.
    pub offset_hz: f64,
    /// Synchronisation fields of a base (RFP) found.
    pub syncs: u32,
    /// A-fields with a good R-CRC.
    pub crc_ok: u32,
    /// A-field types (TA) seen, as "3": 12.
    pub tails: BTreeMap<String, u32>,
    pub bases: Vec<Base>,
    pub seconds: f32,
    /// The GFSK of the bursts whose R-CRC held, for the card.
    #[serde(skip)]
    pub eye: Option<crate::constellation::Eye>,
}

/// A-fields (64 bits after each base sync, up to `SYNC_ERRORS` bit errors) from 4.608 MS/s IQ.
pub fn a_fields(x: &[Complex32]) -> Vec<Vec<u8>> {
    fields(x).into_iter().map(|f| f.0).collect()
}

/// The A-fields, each with the sample of its sync's first bit.
fn fields(x: &[Complex32]) -> Vec<(Vec<u8>, usize)> {
    let taps = lowpass(81, 0.9e6, FS);
    let mut out = Vec::new();
    for (a, z) in bursts(x) {
        let d = discriminate(&x[a..z], &taps);
        // the sampling phase with the most syncs wins
        let mut best: Vec<(Vec<u8>, usize)> = Vec::new();
        for ph in 0..SPB {
            let bits: Vec<u8> = d.iter().skip(ph).step_by(SPB).map(|&v| (v < 0.0) as u8).collect();
            let mut found = Vec::new();
            if bits.len() >= 96 {
                let mut reg = 0u32;
                for (i, &b) in bits.iter().enumerate() {
                    reg = reg << 1 | b as u32;
                    if i >= 31 && (reg ^ SYNC).count_ones() <= SYNC_ERRORS && i + 1 + 64 <= bits.len() {
                        found.push((bits[i + 1..i + 65].to_vec(), a + ph + (i - 31) * SPB));
                    }
                }
            }
            if found.len() > best.len() {
                best = found;
            }
        }
        out.extend(best);
    }
    out
}

/// The base on the carrier near `offset_hz` (searched ±200 kHz, the tolerance of cheap crystals); None without a
/// single base synchronisation field.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    // the bursts' own centre first (the sweep places a carrier only to its bin), then a little either side
    let centre = crate::ble::burst_centre(iq, fs, offset_hz);
    let mut best: Option<(Vec<(Vec<u8>, usize)>, f64, Vec<Complex32>)> = None;
    for at in [centre, centre - 100e3, centre + 100e3, offset_hz] {
        let x = to_dect_rate(iq, fs, at);
        let afs = fields(&x);
        let good = afs.iter().filter(|a| rcrc(&a.0) as u64 == value(&a.0[48..64])).count();
        if best.as_ref().is_none_or(|b| afs.len() > b.0.len()) {
            best = Some((afs, at, x));
        }
        if good >= 2 {
            break;
        }
    }
    let (fields, found_at, x) = best?;
    if fields.is_empty() {
        return None;
    }
    // the eye: sync and A-field of the bursts whose R-CRC held, through the discriminator's filter
    let taps = lowpass(81, 0.9e6, FS);
    let margin = taps.len();
    let bursts: Vec<Vec<f32>> = fields
        .iter()
        .filter(|(a, at)| rcrc(a) as u64 == value(&a[48..64]) && *at >= margin)
        .filter_map(|(_, at)| x.get(at - margin..at + 96 * SPB + margin))
        .take(64)
        .map(|b| crate::constellation::frequency(&crate::filter::convolve_same(b, &taps)[margin..b.len() - margin]))
        .collect();
    let bursts: Vec<&[f32]> = bursts.iter().map(Vec::as_slice).collect();
    let eye = crate::constellation::eye("gfsk", &bursts, SPB as f64, 0.5, Some(FS / std::f64::consts::TAU));
    let afs: Vec<Vec<u8>> = fields.into_iter().map(|f| f.0).collect();
    let mut tails: BTreeMap<String, u32> = BTreeMap::new();
    let mut ids: BTreeMap<u64, (u32, u32)> = BTreeMap::new();
    let mut crc_ok = 0;
    for a in &afs {
        let ta = value(&a[0..3]);
        *tails.entry(ta.to_string()).or_default() += 1;
        let ok = rcrc(a) as u64 == value(&a[48..64]);
        crc_ok += ok as u32;
        if ta == 3 {
            let e = ids.entry(value(&a[8..48])).or_default();
            e.0 += 1;
            e.1 += ok as u32;
        }
    }
    let with_crc = ids.values().any(|v| v.1 > 0);
    let mut bases: Vec<Base> = ids
        .into_iter()
        .filter(|(_, (n, ok))| if with_crc { *ok > 0 } else { *n >= 2 })
        .map(|(v, (n, ok))| {
            let ari = v >> 8;
            Base {
                rfpi: format!("{v:010X}"),
                ari_class: (ari >> 29) as u8,
                emc: (ari >> 13 & 0xFFFF) as u16,
                fpn: (ari & 0x1FFF) as u32,
                rpn: (v & 0xFF) as u8,
                count: if with_crc { ok } else { n },
                crc_ok: with_crc,
            }
        })
        .collect();
    bases.sort_by(|a, b| b.count.cmp(&a.count));
    Some(Report { offset_hz: found_at, syncs: afs.len() as u32, crc_ok, tails, bases, seconds: (iq.len() as f64 / fs) as f32, eye })
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

/// A base for the synthesiser: its RFPI and how strong it is.
#[derive(Clone, Debug)]
pub struct SynthBase {
    pub rfpi: u64,
}

fn put(bits: &mut Vec<u8>, v: u64, n: usize) {
    bits.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
}

/// The bits of one base burst: S-field, A-field (TA = 3 identity or TA = 4 system info, with R-CRC), B-field.
fn burst_bits(b: &SynthBase, identity: bool, rnd: &mut impl FnMut() -> u8) -> Vec<u8> {
    let mut bits = Vec::new();
    put(&mut bits, SYNC as u64, 32);
    let mut a = Vec::new();
    put(&mut a, if identity { 3 } else { 4 }, 3);
    put(&mut a, 0, 5);
    if identity {
        put(&mut a, b.rfpi, 40);
    } else {
        a.extend((0..40).map(|_| rnd()));
    }
    let c = rcrc(&a);
    put(&mut a, c as u64, 16);
    bits.extend(a);
    bits.extend((0..324).map(|_| rnd()));
    bits
}

/// GFSK, BT 0.5, h 0.5 at 4.608 MS/s: a burst on a base's slot every 10 ms, identity and system info in turn.
pub fn synth(base: &SynthBase, seconds: f64, noise: f32, seed: u64) -> Vec<Complex32> {
    let mut st = seed ^ 0xDEC7;
    let mut rnd = move || {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (st >> 40) as u8 & 1
    };
    let n = (FS * seconds) as usize;
    let mut freq = vec![0f32; n];
    let mut on = vec![false; n];
    let frame = (FS * 0.01) as usize;
    let mut k = 0;
    let mut start = 2000;
    while start + 500 * SPB < n {
        for (i, &bit) in burst_bits(base, k % 2 == 0, &mut rnd).iter().enumerate() {
            for s in 0..SPB {
                freq[start + i * SPB + s] = if bit == 1 { 1.0 } else { -1.0 };
            }
        }
        on[start..start + 420 * SPB].iter_mut().for_each(|v| *v = true);
        k += 1;
        start += frame;
    }
    // Gaussian pulse shaping, BT 0.5 (σ in bits = √ln2 / (2π·BT))
    let sigma = (2f64.ln()).sqrt() / (2.0 * std::f64::consts::PI * 0.5) * SPB as f64;
    let g: Vec<f32> = (-(3 * SPB as i64)..=3 * SPB as i64).map(|t| (-(t as f64).powi(2) / (2.0 * sigma * sigma)).exp() as f32).collect();
    let gs: f32 = g.iter().sum();
    let half = g.len() / 2;
    let dev = 2.0 * std::f32::consts::PI * 0.25 * BIT_RATE as f32 / FS as f32; // h = 0.5: ±R/4
    let mut phase = 0f32;
    let mut gauss_state = seed.wrapping_add(3);
    let mut gauss = move || {
        gauss_state = gauss_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let u = ((gauss_state >> 11) as f64 / (1u64 << 53) as f64).max(1e-12);
        gauss_state = gauss_state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let v = (gauss_state >> 11) as f64 / (1u64 << 53) as f64;
        ((-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * v).cos()) as f32
    };
    (0..n)
        .map(|i| {
            let mut f = 0f32;
            for (k, &c) in g.iter().enumerate() {
                let j = i as i64 + k as i64 - half as i64;
                if j >= 0 && (j as usize) < n {
                    f += freq[j as usize] * c;
                }
            }
            phase += dev * f / gs;
            let a = if on[i] { 0.5 } else { 0.0 };
            Complex32::from_polar(a, phase) + Complex32::new(noise * gauss(), noise * gauss())
        })
        .collect()
}

/// A synthetic capture at any rate: the base resampled to `fs` and moved to `offset_hz`.
pub fn synth_capture(base: &SynthBase, seconds: f64, fs: f64, offset_hz: f64, seed: u64) -> Vec<u8> {
    let x = synth(base, seconds, 0.02, seed);
    let mut y = if (fs - FS).abs() < 1.0 {
        x
    } else {
        let g = gcd(fs.round() as u64, FS as u64);
        resample_poly(&x, (fs.round() as u64 / g) as usize, (FS as u64 / g) as usize)
    };
    Mixer::new(-offset_hz, fs).process(&mut y);
    y.iter().flat_map(|v| [(v.re * 100.0).round().clamp(-127.0, 127.0) as i8 as u8, (v.im * 100.0).round().clamp(-127.0, 127.0) as i8 as u8]).collect()
}

/// The demo's base: a Gigaset-like class A identity.
pub fn demo_base() -> SynthBase {
    // ARI class A: ARC 0, EMC 0x2222, FPN 0x0ABC; RPN 0
    SynthBase { rfpi: ((0x2222u64 << 13 | 0x0ABC) << 8) & 0xFF_FFFF_FFFF }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    #[test]
    fn synthetic_base_is_identified() {
        let b = demo_base();
        let x = synth(&b, 0.2, 0.05, 1);
        let afs = a_fields(&x);
        assert!(afs.len() >= 15, "{}", afs.len());
        let r = report(&x, FS, 0.0).expect("report");
        assert_eq!(r.bases.len(), 1, "{r:?}");
        assert_eq!(r.bases[0].emc, 0x2222);
        assert_eq!(r.bases[0].rfpi, format!("{:010X}", b.rfpi));
        assert!(r.bases[0].crc_ok);
        // DECT's GFSK: h 0.5, so a quarter of 1.152 Mb/s
        let e = r.eye.as_ref().expect("eye");
        assert_eq!(e.modulation, "gfsk");
        assert!((e.deviation_hz.unwrap() / 288e3 - 1.0).abs() < 0.03, "{e:?}");
        // noise of 0.05 beside 0.5 leaves about a tenth of the deviation in the discriminator's half-bit average
        assert!(e.error < 0.13, "{}", e.error);
    }

    #[test]
    fn base_from_the_apps_captures() {
        let b = demo_base();
        for (fs, off, miss) in [(4.56e6, 250e3, 80e3), (20e6, -3e6, -150e3)] {
            let iq = cs8_to_complex(&synth_capture(&b, if fs > 5e6 { 0.08 } else { 0.5 }, fs, off, 2));
            let r = report(&iq, fs, off + miss).expect("report");
            assert_eq!(r.bases.first().map(|x| x.emc), Some(0x2222), "{fs}: {r:?}");
        }
    }
}
