//! Iridium's ring alerts (IRA), on the simplex channels of 1626.0–1626.5 MHz. A satellite sends them in bursts of
//! DE-QPSK at 25 ksym/s (root raised cosine, α = 0.4): an unmodulated preamble, a 12-symbol unique word, then words of
//! a BCH (31,21) code with a parity bit each, interleaved over the symbols. The first three words say which satellite
//! it is, which of its beams, and where the satellite or the beam's footprint is; after them come the pages, each
//! a phone's temporary identity, which are counted and never kept.
//!
//! The layout follows gr-iridium and iridium-toolkit (muccc): a phase step of 0, +90°, 180° and −90° is the bit pair
//! 00, 10, 11 and 01; the words are taken from the symbols backwards, three ways in the header and two ways after it.

use std::collections::HashMap;
use std::sync::OnceLock;

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::psk::{filtered, to_rate};

const SYMBOL_RATE: f64 = 25_000.0;
const SPS: usize = 10;
const RATE: f64 = SYMBOL_RATE * SPS as f64;
const PREAMBLE: usize = 16;
/// The downlink's unique word as absolute phases (label k is 45° + k·90°).
const UW: [u8; 12] = [0, 2, 2, 2, 2, 0, 0, 0, 2, 0, 0, 2];
/// The BCH (31,21) generator of the ring alert's words, x¹⁰+x⁷+x⁵+x⁴+x²+x+1.
const POLY: u32 = 1207;
/// The ring alerts' channel, Hz.
pub const CHANNEL_HZ: f64 = 1626.270833e6;

#[derive(Clone, Debug, Serialize)]
pub struct Satellite {
    /// The satellite's number in Iridium's own scheme (not the catalogue's).
    pub id: u8,
    pub beams: Vec<u8>,
    /// From the satellite's own position, when a frame gave it (the others give the beam's footprint).
    pub altitude_km: Option<f32>,
    pub frames: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Bursts with the downlink's unique word.
    pub bursts: u32,
    /// Ring alert frames whose header passed its code.
    pub frames: u32,
    /// Phones paged in them (counted only).
    pub pages: u32,
    pub satellites: Vec<Satellite>,
    pub seconds: f32,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// The remainder of the 31-bit word `w` (bit 30 the highest power) divided by the generator.
fn rem(mut w: u32) -> u32 {
    while w >= 1 << 10 {
        w ^= POLY << (31 - w.leading_zeros() - 10);
    }
    w
}

/// Error patterns of up to two bits by their remainder.
fn syndromes() -> &'static HashMap<u32, u32> {
    static T: OnceLock<HashMap<u32, u32>> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = HashMap::new();
        for i in 0..31 {
            t.insert(rem(1 << i), 1 << i);
            for j in i + 1..31 {
                t.entry(rem(1 << i | 1 << j)).or_insert(1 << i | 1 << j);
            }
        }
        t
    })
}

/// A 32-bit block (bits in the order sent, first is the highest power): its 21 data bits and the bits corrected, None
/// when it has more errors than the code can mend, or the parity bit disagrees with a mended word.
fn block(bits: &[u8]) -> Option<(u32, u32)> {
    let w = bits[..31].iter().fold(0u32, |w, &b| w << 1 | b as u32);
    let s = rem(w);
    let (word, errs) = if s == 0 {
        (w, 0)
    } else {
        let e = *syndromes().get(&s)?;
        (w ^ e, e.count_ones())
    };
    if errs > 0 && (word.count_ones() + bits[31] as u32) % 2 == 1 {
        return None;
    }
    Some((word >> 10, errs))
}

/// The header's three blocks out of its 48 symbols (two bits each, in the order sent): every third symbol, backwards.
fn deinterleave3(sym: &[[u8; 2]]) -> [Vec<u8>; 3] {
    let n = sym.len();
    let take = |first: usize| (0..n / 3).flat_map(|j| sym[first - 3 * j]).collect::<Vec<u8>>();
    [take(n - 1), take(n - 2), take(n - 3)]
}

/// Two blocks out of 32 symbols: the odd ones backwards, then the even ones backwards.
fn deinterleave2(sym: &[[u8; 2]]) -> [Vec<u8>; 2] {
    let n = sym.len();
    let take = |first: usize| (0..n / 2).flat_map(|j| sym[first - 2 * j]).collect::<Vec<u8>>();
    [take(n - 1), take(n - 2)]
}

/// What one ring alert says.
#[derive(Clone, Debug, PartialEq)]
struct Alert {
    sat: u8,
    beam: u8,
    altitude_km: f32,
    pages: u32,
}

fn bits_of(data: &[u32]) -> Vec<u8> {
    data.iter().flat_map(|&d| (0..21).rev().map(move |i| (d >> i & 1) as u8)).collect()
}

fn field(b: &[u8]) -> i32 {
    b.iter().fold(0, |v, &x| v << 1 | x as i32)
}

/// A ring alert from the symbols after the unique word.
fn alert(sym: &[[u8; 2]]) -> Option<Alert> {
    if sym.len() < 48 {
        return None;
    }
    let mut errs = 0;
    let mut data = Vec::new();
    for b in deinterleave3(&sym[..48]) {
        let (d, e) = block(&b)?;
        errs += e;
        data.push(d);
    }
    if errs > 2 {
        return None;
    }
    // the pages, until a block will not mend
    for chunk in sym[48..].chunks_exact(32) {
        let [odd, even] = deinterleave2(chunk);
        let Some(((a, _), (b, _))) = block(&odd).zip(block(&even)) else { break };
        data.extend([a, b]);
    }
    let bits = bits_of(&data);
    let signed = |s: usize| field(&bits[s + 1..s + 12]) - field(&bits[s..s + 1]) * 2048;
    let (x, y, z) = (signed(13) as f32, signed(25) as f32, signed(37) as f32);
    let altitude_km = (x * x + y * y + z * z).sqrt() * 4.0 - 6378.0 + 23.0;
    let mut pages = 0;
    for page in bits[63..].chunks_exact(42) {
        if page.iter().all(|&b| b == 1) || field(&page[32..34]) != 0 || field(&page[39..42]) != 0 {
            break;
        }
        pages += 1;
    }
    Some(Alert { sat: field(&bits[0..7]) as u8, beam: field(&bits[7..13]) as u8, altitude_km, pages })
}

/// A constellation point: label k at 45° + k·90°.
fn point(label: u8) -> Complex32 {
    Complex32::from_polar(1.0, std::f32::consts::FRAC_PI_4 + label as f32 * std::f32::consts::FRAC_PI_2)
}

fn label(v: Complex32) -> u8 {
    match (v.re >= 0.0, v.im >= 0.0) {
        (true, true) => 0,
        (false, true) => 1,
        (false, false) => 2,
        (true, false) => 3,
    }
}

/// The bit pair of a phase step of `k` quarter turns.
fn pair(k: u8) -> [u8; 2] {
    [[0, 0], [1, 0], [1, 1], [0, 1]][k as usize % 4]
}

/// Bursts in `z` (at RATE): runs of 256-sample spectra with a bin 12 dB over the floor, as (first sample, last sample,
/// frequency of the strongest bin, Hz).
fn bursts(z: &[Complex32]) -> Vec<(usize, usize, f64)> {
    const N: usize = 256;
    const HOP: usize = 64;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let frames: Vec<Vec<f32>> = (0..z.len().saturating_sub(N) / HOP)
        .map(|f| {
            let mut b: Vec<Complex32> = z[f * HOP..f * HOP + N].iter().zip(&win).map(|(v, w)| v * *w).collect();
            fft.process(&mut b);
            b.iter().map(|v| v.norm_sqr()).collect()
        })
        .collect();
    if frames.len() < 16 {
        return Vec::new();
    }
    let mut all: Vec<f32> = frames.iter().flat_map(|f| f.iter().step_by(5).copied()).collect();
    all.sort_by(f32::total_cmp);
    let floor = all[all.len() / 2].max(1e-20);
    let active: Vec<bool> = frames.iter().map(|f| f.iter().cloned().fold(0.0, f32::max) > 16.0 * floor).collect();
    let mut out = Vec::new();
    let mut f = 0;
    while f < frames.len() {
        if !active[f] {
            f += 1;
            continue;
        }
        let start = f;
        while f < frames.len() && active[f] {
            f += 1;
        }
        // a ring alert is at least 76 symbols after its preamble: about 12 hops
        if f - start < 12 {
            continue;
        }
        let mut sum = vec![0f32; N];
        for fr in &frames[start..f] {
            sum.iter_mut().zip(fr).for_each(|(s, v)| *s += v);
        }
        // the middle of the burst's flat-topped spectrum, around its strongest bin
        let k = (0..N).max_by(|&a, &b| sum[a].total_cmp(&sum[b])).unwrap();
        let base = 4.0 * floor * (f - start) as f32;
        let (mut w, mut c) = (0f64, 0f64);
        for d in -24i64..=24 {
            let j = (k as i64 + d).rem_euclid(N as i64) as usize;
            let e = (sum[j] - base).max(0.0) as f64;
            let fj = if j < N / 2 { j as f64 } else { j as f64 - N as f64 } * RATE / N as f64;
            (w, c) = (w + e, c + e * fj);
        }
        if w > 0.0 {
            out.push((start * HOP, (f * HOP + N).min(z.len()), c / w));
        }
    }
    out
}

/// The carrier of a DE-QPSK burst at zero ± a few kHz: the line its fourth power has at four times it.
fn fine_offset(x: &[Complex32]) -> f64 {
    let n = 8192;
    let mut b: Vec<Complex32> = x.iter().take(n).map(|v| v.powi(4)).collect();
    b.resize(n, Complex32::default());
    FftPlanner::<f32>::new().plan_fft_forward(n).process(&mut b);
    let reach = (16e3 / (RATE / n as f64)) as i64;
    let k = (-reach..=reach).max_by(|&a, &c| b[a.rem_euclid(n as i64) as usize].norm_sqr().total_cmp(&b[c.rem_euclid(n as i64) as usize].norm_sqr())).unwrap();
    k as f64 * RATE / n as f64 / 4.0
}

/// The symbols of one burst after its unique word, or None when it has none; and the burst's points on the
/// constellation, where the carrier loop put them.
fn demodulate(z: &[Complex32]) -> Option<(Vec<[u8; 2]>, Vec<Complex32>)> {
    let df = fine_offset(z);
    let mut x = z.to_vec();
    crate::fm::Mixer::new(df, RATE).process(&mut x);
    let y = filtered(&x, &crate::tetra::rrc(0.4, SPS, 6));
    // the preamble's last 16 symbols and the unique word
    let template: Vec<Complex32> = std::iter::repeat_n(0u8, PREAMBLE).chain(UW).map(point).collect();
    let span = template.len() * SPS;
    if y.len() < span + 48 * SPS {
        return None;
    }
    let corr = |t: usize| template.iter().enumerate().map(|(k, c)| y[t + k * SPS] * c.conj()).sum::<Complex32>();
    let (t0, c) = (0..y.len() - span - 48 * SPS).map(|t| (t, corr(t))).max_by(|a, b| a.1.norm_sqr().total_cmp(&b.1.norm_sqr()))?;
    // symbols from the preamble on, turned onto the template, then a carrier loop deciding on each one
    let rot = Complex32::from_polar(1.0, -c.arg());
    let level = y[t0..].iter().step_by(SPS).take(template.len()).map(|v| v.norm()).sum::<f32>() / template.len() as f32;
    let mut theta = 0f32;
    let mut labels = Vec::new();
    let mut points = Vec::new();
    for v in y[t0..].iter().step_by(SPS) {
        // the burst is over
        if labels.len() > template.len() && v.norm() < 0.3 * level {
            break;
        }
        let r = v * rot * Complex32::from_polar(1.0, -theta);
        let l = label(r);
        theta += 0.2 * (r * point(l).conj()).arg();
        labels.push(l);
        points.push(r);
    }
    let miss: u32 = labels[PREAMBLE..PREAMBLE + 12]
        .iter()
        .zip(UW)
        .map(|(&l, u)| match (l + 4 - u) % 4 {
            3 => 1,
            d => d as u32,
        })
        .sum();
    if miss > 2 {
        return None;
    }
    // the last few symbols are the burst's edge
    points.truncate(points.len().saturating_sub(2));
    Some((labels.windows(2).skip(PREAMBLE + 11).map(|w| pair((w[1] + 4 - w[0]) % 4)).collect(), points))
}

/// Ring alerts in the channel `offset_hz` from the capture's centre (±110 kHz around it is searched).
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64) -> Option<Report> {
    let seconds = (iq.len() as f64 / fs) as f32;
    let z = to_rate(iq, fs, offset_hz, RATE as u64, 110e3);
    let mut found = 0;
    let mut alerts = Vec::new();
    let mut points = Vec::new();
    for (s0, s1, f) in bursts(&z) {
        let mut seg = z[s0.saturating_sub(128)..(s1 + 128).min(z.len())].to_vec();
        crate::fm::Mixer::new(f, RATE).process(&mut seg);
        let seg = filtered(&seg, &crate::filter::lowpass(65, 22e3, RATE));
        let Some((sym, p)) = demodulate(&seg) else { continue };
        found += 1;
        constellation::keep_burst(&mut points, &p, 20_000);
        alerts.extend(alert(&sym));
    }
    if alerts.is_empty() && found < 3 {
        return None;
    }
    let mut satellites: Vec<Satellite> = Vec::new();
    for a in &alerts {
        let i = satellites.iter().position(|s| s.id == a.sat).unwrap_or_else(|| {
            satellites.push(Satellite { id: a.sat, beams: Vec::new(), altitude_km: None, frames: 0 });
            satellites.len() - 1
        });
        let s = &mut satellites[i];
        s.frames += 1;
        if !s.beams.contains(&a.beam) {
            s.beams.push(a.beam);
        }
        // a satellite flies 780 km up; the other frames place the beam on the ground
        if (600.0..900.0).contains(&a.altitude_km) {
            s.altitude_km = Some(a.altitude_km);
        }
    }
    satellites.iter_mut().for_each(|s| s.beams.sort());
    let ideal = constellation::phases(4, std::f32::consts::FRAC_PI_4);
    let constellation = constellation::measure("dqpsk", 2, &points, &ideal);
    Some(Report { bursts: found, frames: alerts.len() as u32, pages: alerts.iter().map(|a| a.pages).sum(), satellites, seconds, constellation })
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

/// A 32-bit block of 21 data bits: the code's ten check bits, then a parity bit over the 31.
fn encode(data: u32) -> Vec<u8> {
    let w = data << 10 | rem(data << 10);
    let mut bits: Vec<u8> = (0..31).rev().map(|i| (w >> i & 1) as u8).collect();
    bits.push((w.count_ones() % 2) as u8);
    bits
}

/// The bits of a ring alert from satellite `sat` in beam `beam` with the position (x, y, z) in 4 km units, paging
/// `pages` phones with made-up identities.
fn alert_bits(sat: u8, beam: u8, pos: [i32; 3], pages: u32, g: &mut crate::voice::Lcg) -> Vec<u8> {
    let mut bits = Vec::new();
    let mut put = |v: i64, n: usize| bits.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
    put(sat as i64, 7);
    put(beam as i64, 6);
    for c in pos {
        put((c < 0) as i64, 1);
        put((c.rem_euclid(2048)) as i64, 11);
    }
    // interval, slot, a flag and the broadcast channel's sub-band
    put(3, 7);
    put(1, 1);
    put(0, 1);
    put(9, 5);
    for _ in 0..pages {
        put((g.next() as f64 * 4e9).abs() as i64 & 0xFFFF_FFFF, 32);
        put(0, 2);
        put(((g.next() + 0.5) * 31.0) as i64, 5);
        put(0, 3);
    }
    put((1 << 42) - 1, 42);
    bits
}

/// The phase labels of a whole burst: preamble, unique word, then the blocks interleaved as `alert` takes them apart.
fn burst_labels(bits: &[u8], preamble: usize) -> Vec<u8> {
    let blocks: Vec<Vec<u8>> = bits.chunks(21).map(|c| encode(c.iter().fold(0u32, |w, &b| w << 1 | b as u32) << (21 - c.len()))).collect();
    let sym = |b: &Vec<u8>, j: usize| [b[2 * j], b[2 * j + 1]];
    let mut s = vec![[0u8; 2]; 48];
    for j in 0..16 {
        s[47 - 3 * j] = sym(&blocks[0], j);
        s[46 - 3 * j] = sym(&blocks[1], j);
        s[45 - 3 * j] = sym(&blocks[2], j);
    }
    for two in blocks[3..].chunks(2) {
        let mut c = vec![[0u8; 2]; 32];
        for j in 0..16 {
            c[31 - 2 * j] = sym(&two[0], j);
            c[30 - 2 * j] = sym(&two[1 % two.len()], j);
        }
        s.extend(c);
    }
    let mut labels: Vec<u8> = std::iter::repeat_n(0, preamble).chain(UW).collect();
    for p in s {
        let k = [[0, 0], [1, 0], [1, 1], [0, 1]].iter().position(|q| *q == p).unwrap() as u8;
        labels.push((labels.last().unwrap() + k) % 4);
    }
    labels
}

/// Root raised cosine at `t` symbols.
fn rrc_at(t: f64, a: f64) -> f64 {
    let pi = std::f64::consts::PI;
    if t.abs() < 1e-9 {
        1.0 - a + 4.0 * a / pi
    } else if (t.abs() - 1.0 / (4.0 * a)).abs() < 1e-9 {
        a / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * a)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * a)).cos())
    } else {
        ((pi * t * (1.0 - a)).sin() + 4.0 * a * t * (pi * t * (1.0 + a)).cos()) / (pi * t * (1.0 - (4.0 * a * t).powi(2)))
    }
}

/// Ring alerts as heard from the ground at `fs`: a burst every 90 ms from the first satellite, every 270 ms from a
/// second, each `doppler_hz` (and the second the opposite) off `offset_hz`; made-up satellites, beams and positions,
/// clocks `drift_ppm` fast, noise of `noise` on each part.
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, doppler_hz: f64, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed ^ 0x1D1);
    let n = (fs * seconds) as usize;
    let mut out: Vec<Complex32> = (0..n).map(|_| Complex32::new(noise * g.next(), noise * g.next())).collect();
    let t_sym = 1.0 / (SYMBOL_RATE * (1.0 + drift_ppm * 1e-6));
    let mut k = 0;
    let mut t = 0.013 + (g.next() as f64 + 0.5) * 0.02;
    while t < seconds - 0.02 {
        let second = k % 3 == 2;
        let (sat, beam, pos, df) = if second { (17, 40, [-880, 1180, 1000], -doppler_hz) } else { (42, 16 + (k % 2) as u8, [1100, 850, 1120], doppler_hz) };
        let bits = alert_bits(sat, beam, pos, (k % 3) as u32, &mut g);
        let labels = burst_labels(&bits, if k % 4 == 0 { 64 } else { 16 });
        let phase0 = (g.next() as f64 + 0.5) * std::f64::consts::TAU;
        let (i0, i1) = ((t * fs) as usize, (((t + (labels.len() + 6) as f64 * t_sym) * fs) as usize).min(n));
        for (i, o) in out.iter_mut().enumerate().take(i1).skip(i0) {
            let u = i as f64 / fs - t;
            let c = u / t_sym;
            let mut s = Complex32::default();
            for m in (c.floor() as i64 - 5).max(0)..=(c.ceil() as i64 + 5).min(labels.len() as i64 - 1) {
                s += point(labels[m as usize]) * rrc_at(c - m as f64, 0.4) as f32;
            }
            let ph = phase0 + std::f64::consts::TAU * (offset_hz + df) * (i as f64 / fs);
            *o += s * Complex32::from_polar(0.3, (ph % std::f64::consts::TAU) as f32);
        }
        t += 0.09;
        k += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_mend_up_to_two_errors() {
        let b = encode(0x1A_2B3C);
        assert_eq!(rem(b[..31].iter().fold(0u32, |w, &x| w << 1 | x as u32)), 0);
        assert_eq!(block(&b), Some((0x1A_2B3C, 0)));
        let mut e = b.clone();
        e[3] ^= 1;
        e[20] ^= 1;
        assert_eq!(block(&e), Some((0x1A_2B3C, 2)));
        e[25] ^= 1;
        assert_ne!(block(&e).map(|x| x.0), Some(0x1A_2B3C));
    }

    #[test]
    fn a_frame_round_trips() {
        let mut g = crate::voice::Lcg(1);
        let bits = alert_bits(42, 17, [1100, 850, 1120], 2, &mut g);
        let labels = burst_labels(&bits, 16);
        let sym: Vec<[u8; 2]> = labels.windows(2).skip(PREAMBLE + 11).map(|w| pair((w[1] + 4 - w[0]) % 4)).collect();
        let a = alert(&sym).expect("a ring alert");
        assert_eq!((a.sat, a.beam, a.pages), (42, 17, 2));
        assert!((a.altitude_km - 786.0).abs() < 3.0, "{}", a.altitude_km);
    }

    #[test]
    fn reads_ring_alerts_off_the_air() {
        let fs = 1.0e6;
        // the sweep puts the channel 40 kHz off; Doppler of 25 kHz on top
        let iq = synth(fs, 40e3, 1.0, 25e3, crate::voice::noise_for(14.0, 0.09, 40e3, fs), 60.0, 2);
        let r = report(&iq, fs, 0.0).expect("Iridium");
        assert!(r.frames >= 8, "{r:?}");
        let a = r.satellites.iter().find(|s| s.id == 42).expect("satellite 42");
        assert_eq!(a.beams, vec![16, 17]);
        assert!(a.altitude_km.is_some_and(|h| (h - 786.0).abs() < 3.0), "{a:?}");
        assert!(r.satellites.iter().any(|s| s.id == 17 && s.beams == vec![40]), "{r:?}");
        assert!(r.pages >= 6, "{r:?}");
    }

    #[test]
    fn the_bursts_constellation() {
        let fs = 1.0e6;
        // `fall`: the level drops 10 dB over the capture, the noise with it, as from a satellite going down
        let mer = |snr: f64, fall: bool| {
            let mut iq = synth(fs, 40e3, 1.0, 25e3, crate::voice::noise_for(snr, 0.09, 40e3, fs), 60.0, 2);
            let n = iq.len() as f32;
            if fall {
                iq.iter_mut().enumerate().for_each(|(i, v)| *v *= 1.0 - 0.684 * i as f32 / n);
            }
            let c = report(&iq, fs, 0.0).and_then(|r| r.constellation).expect("constellation");
            assert_eq!((c.modulation, c.ideal.len()), ("dqpsk", 8));
            c.mer_db
        };
        let (weak, strong, falling) = (mer(14.0, false), mer(26.0, false), mer(26.0, true));
        // the decoder's fast carrier loop and its clock to a sample hold a strong signal to about 18 dB
        assert!(weak > 10.0 && strong > weak + 3.0, "{weak} {strong}");
        // each burst on its own level
        assert!((falling - strong).abs() < 1.5, "{strong} {falling}");
    }

    #[test]
    fn at_the_radios_rates_with_more_doppler_and_less_signal() {
        for (i, fs) in [4.56e6, 2.28e6].into_iter().enumerate() {
            let iq = synth(fs, -60e3, 1.0, -35e3, crate::voice::noise_for(11.0, 0.09, 40e3, fs), -90.0, 7 + i as u64);
            let r = report(&iq, fs, 0.0).expect("Iridium");
            assert!(r.frames >= 6 && r.satellites.iter().any(|s| s.id == 42), "{fs}: {r:?}");
        }
    }

    #[test]
    fn other_bursts_are_not_iridium() {
        let fs = 1.0e6;
        let mut g = crate::voice::Lcg(5);
        let noise: Vec<Complex32> = (0..fs as usize).map(|_| Complex32::new(0.05 * g.next(), 0.05 * g.next())).collect();
        assert!(report(&noise, fs, 0.0).is_none(), "noise");
        let pass = crate::psk::Pass { seconds: 1.0, fs, offset_hz: 3000.0, doppler_hz_s: 0.0, drift_ppm: 0.0, noise: 0.02, start_s: 0.0 };
        assert!(report(&crate::orbcomm::synth(12, &pass, 3), fs, 0.0).is_none(), "Orbcomm");
    }
}
