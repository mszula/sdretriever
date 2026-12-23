//! ISDB-T (ARIB STD-B31, ABNT NBR 15601) confirmed and described by its TMCC: in every one of the 13 segments a few
//! carriers send the same bit each symbol by differential BPSK, 204 bits a frame: a sync word (inverted every
//! other frame), the segment type, the transmission parameters of the three hierarchical layers (modulation, code
//! rate, time interleaving, segments), the emergency warning flag, and 82 parity bits of a difference-set cyclic
//! code (184,102) shortened from (273,191). The carriers are found as `ofdm` finds them. A frame (204 symbols,
//! about a quarter of a second in mode 3) need not fit whole in the capture: its tail before the next sync word is
//! the same as the previous frame's, so the two are stitched together and the parity decides.
//!
//! The capture comes at 8/7 of the channel's width; ISDB-T's own rate is 512/63 MHz for a 6 MHz channel (32/27 of
//! that), so it is resampled first.
//!
//! The constellation of the layer with the most segments comes from its data carriers, each symbol equalised from
//! its scattered pilots: every 12th carrier, 3 further each symbol, boosted to 4/3. Their signs come from a sequence
//! that starts anew in each segment, which the receiver does not hold, so it takes the square of the channel, which
//! a sign does not change, and its square root, whose sign it does not know: a square constellation looks the same
//! turned over. Segments are numbered from the middle out, the odd ones below (ARIB STD-B31 figure 3-2).

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};
use crate::ofdm::{binary_carriers, demodulate, find_word, groups, remainder, timing};

/// The segment at each place from the bottom of the channel to the top.
pub(crate) const SEGMENTS: [usize; 13] = [11, 9, 7, 5, 3, 1, 0, 2, 4, 6, 8, 10, 12];
/// Symbols whose data cells go into the constellation.
const CELL_SYMBOLS: usize = 8;

/// The generator without its x^82: x^77 + x^76 + x^71 + x^67 + x^66 + x^56 + x^52 + x^48 + x^40 + x^36 + x^34 +
/// x^24 + x^22 + x^18 + x^10 + x^4 + 1.
const PARITY_LOW: u128 = (1 << 77)
    | (1 << 76)
    | (1 << 71)
    | (1 << 67)
    | (1 << 66)
    | (1 << 56)
    | (1 << 52)
    | (1 << 48)
    | (1 << 40)
    | (1 << 36)
    | (1 << 34)
    | (1 << 24)
    | (1 << 22)
    | (1 << 18)
    | (1 << 10)
    | (1 << 4)
    | 1;
/// B1…B16 of even frames (w0); odd frames send it inverted (w1).
const SYNC: [u8; 16] = crate::dvbt::SYNC;
const MODULATIONS: [&str; 4] = ["DQPSK", "QPSK", "16-QAM", "64-QAM"];
const RATES: [&str; 5] = ["1/2", "2/3", "3/4", "5/6", "7/8"];
const GUARDS: [(usize, &str); 4] = [(4, "1/4"), (8, "1/8"), (16, "1/16"), (32, "1/32")];

/// One hierarchical layer in use.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Layer {
    /// "A", "B" or "C".
    pub name: String,
    pub modulation: String,
    pub code_rate: String,
    /// Time interleaving length I.
    pub interleave: u8,
    pub segments: u8,
    pub bitrate_mbps: f32,
}

/// What the TMCC of a multiplex says.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    /// 1, 2 or 3 (2K, 4K, 8K).
    pub mode: u8,
    pub guard: String,
    /// The centre segment can be received alone (one-seg).
    pub partial_reception: bool,
    pub layers: Vec<Layer>,
    /// The emergency warning broadcast's start flag is up.
    pub emergency: bool,
    /// ISDB-TSB (sound) rather than television.
    pub sound: bool,
    /// TMCC frames whose parity checked.
    pub frames: u32,
    pub bandwidth_mhz: f32,
    pub seconds: f32,
    /// The data cells of the layer with the most segments, for the card (`wasm.rs`).
    #[serde(skip)]
    pub cells: Option<Constellation>,
}

/// B1…B203 of a frame from its TMCC information (B20…B121, 102 bits) and its parity in the sync word's sense.
pub(crate) fn tmcc_bits(odd: bool, info: &[u8]) -> Vec<u8> {
    let mut b = vec![0u8]; // B0, the differential reference
    b.extend(SYNC.iter().map(|&v| v ^ odd as u8));
    b.extend([0, 0, 0]); // coherent segments
    b.extend(info);
    b.extend(crate::ofdm::parity(info, PARITY_LOW, 82));
    b
}

/// TMCC information bits (B20…B121) for up to three layers: (modulation, code rate, interleave code, segments).
pub(crate) fn tmcc_info(partial: bool, emergency: bool, layers: &[(u8, u8, u8, u8)]) -> Vec<u8> {
    let mut b = Vec::new();
    let put = |b: &mut Vec<u8>, v: u32, n: usize| b.extend((0..n).rev().map(|i| (v >> i & 1) as u8));
    put(&mut b, 0, 2); // television
    put(&mut b, 0b1111, 4); // no parameter switching coming
    put(&mut b, emergency as u32, 1);
    for _ in 0..2 {
        // current and next: the same
        put(&mut b, partial as u32, 1);
        for i in 0..3 {
            match layers.get(i) {
                Some(&(m, r, t, s)) => {
                    put(&mut b, m as u32, 3);
                    put(&mut b, r as u32, 3);
                    put(&mut b, t as u32, 3);
                    put(&mut b, s as u32, 4);
                }
                None => put(&mut b, 0x1FFF, 13),
            }
        }
    }
    put(&mut b, 0b111, 3);
    put(&mut b, 0xFFF, 12);
    b
}

/// B1…B203 of every frame whose parity checks: from its sync word on, a frame cut off at the end of the capture
/// continuing with the bits the same distance before the sync word.
fn frames(bits: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for flip in [0u8, 1] {
        let b: Vec<u8> = bits.iter().map(|v| v ^ flip).collect();
        for (i, _) in find_word(&b, &SYNC, 1) {
            let word: Option<Vec<u8>> = (0..203)
                .map(|j| {
                    let at = i + j;
                    if at < b.len() { Some(b[at]) } else { at.checked_sub(204).map(|k| b[k]) }
                })
                .collect();
            let Some(word) = word else { continue };
            if remainder(&word[19..], PARITY_LOW, 82) == 0 {
                out.push(word);
            }
        }
    }
    out
}

fn field(word: &[u8], b: usize, n: usize) -> u32 {
    // B_k is word[k - 1]
    word[b - 1..b - 1 + n].iter().fold(0, |v, &x| v << 1 | x as u32)
}

/// TMCC of the ISDB-T multiplex at the centre of a capture at 8/7 of the channel's width (`fs`).
pub fn report(iq: &[Complex32], fs: f64, tu_us: Option<f32>) -> Option<Report> {
    let bandwidth = [6.0, 7.0, 8.0f64].into_iter().find(|w| (fs - w * 8e6 / 7.0).abs() < 10.0)?;
    let rate = fs * 32.0 / 27.0;
    let sizes: Vec<usize> = [2048usize, 4096, 8192]
        .into_iter()
        .filter(|&n| tu_us.is_none_or(|t| ((n as f64 / rate * 1e6) / t as f64 - 1.0).abs() < 0.03))
        .collect();
    if sizes.is_empty() {
        return None;
    }
    let x = crate::filter::resample_poly(iq, 32, 27);
    let t = timing(&x, &sizes, &[4, 8, 16, 32], (0.2 * rate) as usize)?;
    if t.quality < 0.2 {
        return None;
    }
    let sym = demodulate(&x, &t);
    let cs = binary_carriers(&sym);
    let good = groups(&cs).into_iter().filter(|g| g.0 >= 4).find_map(|(_, z)| {
        let bits: Vec<u8> = z.iter().map(|&v| (v < 0.0) as u8).collect();
        let f = frames(&bits);
        (!f.is_empty()).then_some(f)
    })?;
    let w = &good[0];
    let mode = match t.n {
        2048 => 1u8,
        4096 => 2,
        _ => 3,
    };
    let guard = GUARDS.iter().find(|g| t.n / g.0 == t.g)?.1;
    let tu = t.n as f64 / rate;
    let frac = |s: &str| {
        let (a, b) = s.split_once('/').unwrap();
        a.parse::<f64>().unwrap() / b.parse::<f64>().unwrap()
    };
    let ts = tu * (1.0 + frac(guard));
    let carriers = 96.0 * (1 << (mode - 1)) as f64;
    let mut layers = Vec::new();
    // (modulation, segments) of each layer as the TMCC numbers them
    let mut plan = Vec::new();
    for (i, name) in ["A", "B", "C"].iter().enumerate() {
        let at = 28 + 13 * i;
        let (m, r, ti, s) = (field(w, at, 3), field(w, at + 3, 3), field(w, at + 6, 3), field(w, at + 9, 4));
        if m as usize >= MODULATIONS.len() || r as usize >= RATES.len() || !(1..=13).contains(&s) {
            continue;
        }
        plan.push((m as u8, s as usize));
        let bits = [2.0, 2.0, 4.0, 6.0][m as usize];
        let rate_v = frac(RATES[r as usize]);
        // I = 4, 8, 16, 32 in mode 1; half that in mode 2, a quarter in mode 3
        let interleave = if (1..=4).contains(&ti) { [4u8, 2, 1][mode as usize - 1] << (ti - 1) } else { 0 };
        layers.push(Layer {
            name: name.to_string(),
            modulation: MODULATIONS[m as usize].into(),
            code_rate: RATES[r as usize].into(),
            interleave,
            segments: s as u8,
            bitrate_mbps: (s as f64 * carriers * bits * rate_v * 188.0 / 204.0 / ts / 1e6) as f32,
        });
    }
    let cells = cells(&sym, &cs, mode, &plan, rate / sym.first().map_or(1, |s| s.len()) as f64);
    Some(Report {
        mode,
        guard: guard.into(),
        partial_reception: field(w, 27, 1) == 1,
        layers,
        emergency: field(w, 26, 1) == 1,
        sound: field(w, 20, 2) == 1,
        frames: good.len() as u32,
        bandwidth_mhz: bandwidth as f32,
        seconds: (iq.len() as f64 / fs) as f32,
        cells,
    })
}

/// The constellation of the layer with the most segments, from the demodulated symbols, the carriers that send one
/// bit a symbol (TMCC and AC, left out) and each layer's (modulation, segments). Only when every segment is coherent:
/// differential ones have no scattered pilots.
fn cells(sym: &[Vec<Complex32>], binary: &[crate::ofdm::Binary], mode: u8, plan: &[(u8, usize)], spacing_hz: f64) -> Option<Constellation> {
    let n = sym.first()?.len();
    let per_seg = 108usize << (mode - 1);
    let kmax = 13 * per_seg;
    if sym.len() < 8 || n <= kmax || plan.iter().map(|p| p.1).sum::<usize>() != 13 || plan.iter().any(|p| p.0 == 0) {
        return None;
    }
    // where carrier 0 is: the whole carriers of frequency error, from the channel's edges
    let power: Vec<f32> = (0..n).map(|b| sym.iter().map(|s| s[b].norm_sqr()).sum()).collect();
    let span = ((n - kmax - 1) / 2) as i64;
    let at = |w: i64, k: usize| (k as i64 - (kmax / 2) as i64 + w).rem_euclid(n as i64) as usize;
    let w = (-span..=span).max_by(|&a, &b| {
        let sum = |w: i64| (0..=kmax).map(|k| power[at(w, k)]).sum::<f32>();
        sum(a).total_cmp(&sum(b))
    })?;
    let bin = |k: usize| at(w, k);
    let mut one_bit = vec![false; n];
    binary.iter().for_each(|b| one_bit[b.bin] = true);
    // the layer of each segment, and the one measured
    let mut layer_of = [0usize; 13];
    let mut s = 0;
    for (l, &(_, count)) in plan.iter().enumerate() {
        layer_of[s..s + count].fill(l);
        s += count;
    }
    let (chosen, &(m, _)) = plan.iter().enumerate().max_by_key(|(_, p)| p.1)?;
    let (name, ideal) = match m {
        1 => ("qpsk", constellation::phases(4, std::f32::consts::FRAC_PI_4)),
        2 => ("qam16", constellation::square(16)),
        _ => ("qam64", constellation::square(64)),
    };
    // which carriers hold the pilots in the first symbol: the boosted ones stand out
    let first = (0..4)
        .max_by(|&a, &b| {
            let score = |c: usize| -> f32 {
                (0..sym.len()).map(|r| (3 * ((c + r) % 4)..kmax).step_by(12).map(|k| sym[r][bin(k)].norm_sqr()).sum::<f32>()).sum()
            };
            score(a).total_cmp(&score(b))
        })
        .unwrap_or(0);
    let mut out = Vec::new();
    for (r, y) in sym.iter().enumerate().take(CELL_SYMBOLS) {
        let off = 3 * ((first + r) % 4);
        let ks: Vec<usize> = (off..=kmax).step_by(12).collect();
        // the channel squared at the pilots, its delay's slope taken out, smoothed between them
        let h2: Vec<Complex32> = ks.iter().map(|&k| y[bin(k)] * y[bin(k)] * (9.0 / 16.0)).collect();
        let turn: Complex32 = h2.windows(2).map(|v| v[1] * v[0].conj()).sum();
        let slope = turn.arg() / 12.0;
        let flat: Vec<Complex32> = ks.iter().zip(&h2).map(|(&k, &h)| h * Complex32::from_polar(1.0, -slope * k as f32)).collect();
        let smooth = crate::dvbt2::smooth_channel(&flat, 12);
        for k in 0..kmax {
            let seg = SEGMENTS[k / per_seg];
            if layer_of[seg] != chosen || (k + 12 - off) % 12 == 0 || one_bit[bin(k)] {
                continue;
            }
            let i = k.saturating_sub(off).min(smooth.len() - 1);
            let h = (smooth[i] * Complex32::from_polar(1.0, slope * k as f32)).sqrt();
            if h.norm_sqr() > 0.0 {
                out.push((y[bin(k)] / h, k as u32));
            }
        }
    }
    constellation::measure_carriers(name, &out, kmax as u32 + 1, spacing_hz, &ideal)
}

/// An ISDB-T signal at its own rate (512/63 MHz for 6 MHz): 13 coherent segments in the standard's order with
/// scattered pilots (their signs made up), TMCC and AC carriers (here at made-up places in each segment: the
/// receiver does not look for them where the standard puts them), random QAM by layer, and the continual pilot at
/// the top.
pub mod synth {
    use super::*;
    use rustfft::FftPlanner;

    pub struct Params {
        pub mode: u8,
        /// Guard as 1/den.
        pub den: usize,
        pub partial: bool,
        pub emergency: bool,
        /// (modulation, code rate, interleave code, segments) of layers A, B, C.
        pub layers: Vec<(u8, u8, u8, u8)>,
    }

    pub fn signal(p: &Params, seconds: f64, seed: u64) -> (Vec<Complex32>, f64) {
        let scale_m = 1usize << (p.mode - 1);
        let n = 2048 * scale_m;
        let g = n / p.den;
        let fs = 512e6 / 63.0;
        let per_seg = 108 * scale_m;
        let kmax = 13 * per_seg;
        let total = (seconds * fs) as usize;
        let info = tmcc_info(p.partial, p.emergency, &p.layers);
        // 1: TMCC, 3: AC (sends ones), in every segment
        let mut kind = vec![0u8; kmax + 1];
        // as many as the standard has (1 TMCC and 2 AC carriers a segment in mode 1, twice that in mode 2, four
        // times in mode 3), off the scattered pilots' carriers (multiples of 3)
        for seg in 0..13 {
            let base = seg * per_seg;
            for j in 0..scale_m {
                kind[base + per_seg * (2 * j + 1) / (2 * scale_m) / 3 * 3 + 1] = 1;
            }
            for j in 0..2 * scale_m {
                kind[base + per_seg * (2 * j + 1) / (4 * scale_m) / 3 * 3 + 2] = 3;
            }
        }
        // segment of each carrier and its layer's bits per symbol
        let mut seg_bits = Vec::new();
        for (m, _, _, s) in &p.layers {
            for _ in 0..*s {
                seg_bits.push([2usize, 2, 4, 6][*m as usize]);
            }
        }
        let mut rng = crate::ofdm::synth::Rng(seed);
        let ifft = FftPlanner::<f32>::new().plan_fft_inverse(n);
        let mut state = vec![1f32; kmax + 1];
        let mut out = Vec::with_capacity(total + n + g);
        let mut idx = 0usize;
        let mut frame = Vec::new();
        while out.len() < total {
            let (f, l) = (idx / 204, idx % 204);
            if l == 0 {
                frame = tmcc_bits(f % 2 == 1, &info);
            }
            let mut x = vec![Complex32::default(); n];
            for k in 0..=kmax {
                let seg = SEGMENTS[(k / per_seg).min(12)];
                let ref_sign = if (k * 7 + 3) % 5 < 2 { -1.0 } else { 1.0 };
                let v = match kind[k] {
                    1 | 3 => {
                        let bit = if kind[k] == 1 { frame[l] } else { 1 };
                        let s = if l == 0 { ref_sign } else { state[k] * (1.0 - 2.0 * bit as f32) };
                        state[k] = s;
                        Complex32::new(4.0 / 3.0 * s, 0.0)
                    }
                    _ if k == kmax || (k % per_seg) % 12 == 3 * (l % 4) => Complex32::new(4.0 / 3.0 * ref_sign, 0.0),
                    _ => {
                        let bits = seg_bits.get(seg).copied().unwrap_or(2);
                        let levels = 1usize << (bits / 2);
                        let norm = [0.0, 0.0, 2.0f32.sqrt(), 0.0, 10.0f32.sqrt(), 0.0, 42.0f32.sqrt()][bits];
                        let lv = |r: f64| (2.0 * (r * levels as f64).floor() - (levels as f64 - 1.0)) as f32;
                        Complex32::new(lv(rng.next()), lv(rng.next())) / norm
                    }
                };
                x[(k as i64 - (kmax / 2) as i64).rem_euclid(n as i64) as usize] = v;
            }
            ifft.process(&mut x);
            let scale = 1.0 / (n as f32).sqrt();
            out.extend(x[n - g..].iter().map(|v| v * scale));
            out.extend(x.iter().map(|v| v * scale));
            idx += 1;
        }
        out.truncate(total);
        (out, fs)
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;

    #[test]
    fn the_generator_divides_x273_plus_1() {
        let mut p = vec![0u8; 274];
        p[0] = 1;
        p[273] = 1;
        assert_eq!(remainder(&p, PARITY_LOW, 82), 0);
    }

    #[test]
    fn tmcc_info_has_102_bits_and_checks() {
        let info = tmcc_info(true, false, &[(1, 1, 2, 1), (3, 2, 1, 12)]);
        assert_eq!(info.len(), 102);
        let b = tmcc_bits(false, &info);
        assert_eq!(b.len(), 204);
        assert_eq!(remainder(&b[20..], PARITY_LOW, 82), 0);
    }

    /// `seconds` of the signal from `skip` seconds on, through a receiver, at the capture's rate.
    fn received(p: &Params, skip: f64, seconds: f64, cfo_spacings: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let (x, fs) = signal(p, skip + seconds, seed);
        let x = &x[(skip * fs) as usize..];
        let n = 2048.0 * (1 << (p.mode - 1)) as f64;
        let y = crate::dvbt::synth::received(x, fs, cfo_spacings * fs / n, ppm, noise, seed + 1);
        // to the capture's rate, 8/7 of 6 MHz
        crate::filter::resample_poly(&y, 27, 32)
    }

    #[test]
    fn mode_3_with_one_seg_and_a_12_segment_layer() {
        // QPSK 2/3 I=4 on one segment, 64-QAM 3/4 I=2 on twelve: Japan's usual setting
        let p = Params { mode: 3, den: 8, partial: true, emergency: false, layers: vec![(1, 1, 3, 1), (3, 2, 2, 12)] };
        let y = received(&p, 0.0, 0.5, 5.3, 12.0, 0.15, 1);
        let r = report(&y, 48e6 / 7.0, None).expect("TMCC");
        assert_eq!((r.mode, r.guard.as_str(), r.partial_reception, r.emergency, r.sound), (3, "1/8", true, false, false));
        assert_eq!(r.layers.len(), 2, "{r:?}");
        let (a, b) = (&r.layers[0], &r.layers[1]);
        assert_eq!((a.modulation.as_str(), a.code_rate.as_str(), a.interleave, a.segments), ("QPSK", "2/3", 4, 1));
        assert_eq!((b.modulation.as_str(), b.code_rate.as_str(), b.interleave, b.segments), ("64-QAM", "3/4", 2, 12));
        assert!((a.bitrate_mbps - 0.416).abs() < 0.002 && (b.bitrate_mbps - 16.85).abs() < 0.02, "{r:?}");
    }

    #[test]
    fn a_cut_frame_with_the_emergency_flag_in_mode_2() {
        // symbols 100…330 of a 630 µs symbol: the one sync word in them (symbol 204) has only 126 symbols after
        // it, so the frame's other 77 bits come from before it
        let p = Params { mode: 2, den: 4, partial: false, emergency: true, layers: vec![(2, 0, 1, 13)] };
        let sym = 5120.0 * 63.0 / 512e6;
        let y = received(&p, 100.0 * sym, 230.0 * sym, -2.6, -18.0, 0.12, 5);
        let r = report(&y, 48e6 / 7.0, Some(504.0)).expect("TMCC");
        assert_eq!((r.mode, r.guard.as_str(), r.emergency), (2, "1/4", true));
        assert_eq!(r.layers.iter().map(|l| (l.modulation.as_str(), l.segments, l.interleave)).collect::<Vec<_>>(), vec![("16-QAM", 13, 2)]);
    }

    #[test]
    fn the_biggest_layer_measures_the_noise_on_it() {
        let p = Params { mode: 3, den: 8, partial: true, emergency: false, layers: vec![(1, 1, 3, 1), (3, 2, 2, 12)] };
        let mer = |noise: f32| {
            let y = received(&p, 0.0, 0.5, -3.6, 9.0, noise, 7);
            let c = report(&y, 48e6 / 7.0, None).expect("TMCC").cells.expect("cells");
            assert_eq!(c.modulation, "qam64");
            // carrier by carrier: the middle segment is the other layer's, and the clock error spills most between the
            // carriers far from the middle
            let m = c.carriers.as_ref().expect("carriers");
            let (n, v) = (m.mer_db.len(), |i: usize| m.mer_db[i].unwrap());
            assert!(n == 96 && m.mer_db[n / 2].is_none() && (m.spacing_hz - 992.06).abs() < 0.1, "{m:?}");
            if noise == 0.0 {
                assert!(v(0) < v(n / 2 - 8) - 10.0 && v(n - 1) < v(n / 2 + 8) - 10.0, "{:?}", m.mer_db);
            }
            c.mer_db
        };
        let (clean, a, b) = (mer(0.0), mer(0.03), mer(0.05));
        assert!(clean > 30.0, "{clean}");
        // 1/(2σ²) on each carrier, added to what limits the clean signal: mostly what 9 ppm of clock error spills
        // between the carriers far from the middle
        let expected = |s: f32| -10.0 * (2.0 * s * s + 10f32.powf(-clean / 10.0)).log10();
        assert!((a - expected(0.03)).abs() < 1.0 && (b - expected(0.05)).abs() < 1.0, "{clean} {a} {b}");
    }

    #[test]
    fn dvbt_is_not_isdbt() {
        let p = crate::dvbt::synth::Params { mode: 0, constellation: 1, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 2, cell_id: None };
        let x = crate::dvbt::synth::signal(&p, 6.0, 0.3, 2);
        assert!(report(&x, 48e6 / 7.0, None).is_none());
    }
}
