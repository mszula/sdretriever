//! ATSC 1.0 (8VSB, ATSC A/53 Part 2) confirmed by what only it has: a pilot tone 309 kHz above the lower edge of its
//! 6 MHz channel, and a field sync segment every 24.2 ms (313 segments of 832 symbols at 10.76 MBd) whose PN511
//! and PN63 sequences come back the same in every field while the data between them never repeats. The receiver
//! looks for that repetition itself, with no copy of the sequences, so it does not depend on getting them right.
//!
//! Works on a capture centred on the channel at 8/7 of 6 MHz (48/7 MS/s), from a receiver whose clock may be up to
//! 60 ppm off: that makes a field up to 10 samples longer or shorter, so its length in the capture is found first.
//!
//! The eight levels for the card come from demodulating a few segments: with the pilot moved to 0 Hz, the matched
//! root-raised-cosine and the real part at each symbol give the level with no interference from the others (A/53
//! Part 2 annex D). The pilot's phase, followed over the capture, is the carrier's; the symbol clock is found again
//! in each segment as the timing where the levels stand tightest.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};

/// Symbol rate: 4.5 MHz × 684/286.
pub const SYMBOL_RATE: f64 = 4.5e6 * 684.0 / 286.0;
pub(crate) const SEGMENT: usize = 832;
pub(crate) const FIELD: usize = 313 * SEGMENT;
/// The pilot sits a quarter of the symbol rate below the channel's centre.
pub const PILOT_HZ: f64 = -SYMBOL_RATE / 4.0;
/// Roll-off of the root-raised-cosine, whose symbol is twice ATSC's: the spectrum is half as wide.
pub(crate) const ROLL_OFF: f64 = 0.1152;
/// Segments demodulated for the levels, spread over the start of the capture, and timings tried in each symbol:
/// TIMINGS over the whole symbol, then as many again between the best one's neighbours.
const LEVEL_SEGMENTS: usize = 6;
const TIMINGS: usize = 16;
/// Samples of the capture in each measure of the pilot's phase.
const PHASE_BLOCK: usize = 2048;
/// The receiver's clock makes a field longer or shorter: 10 ppm off, it moves by 1.7 samples, and a sample of the
/// signal is unlike the one next to it. So the field's length is first looked for in the capture summed over BOX
/// samples, which change slowly enough that lags LAG_STEP apart, LAG_STEPS of them on either side of the nominal
/// field, find the field sync at up to ±60 ppm; then sample by sample at the lags around the best, at that sync.
const BOX: usize = 8;
const LAG_STEP: usize = 4;
const LAG_STEPS: usize = 2;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    /// Field syncs seen (each found again a field later).
    pub fields: u32,
    /// Correlation of a field sync with the next one (0…1).
    pub sync_quality: f32,
    /// The eight levels of a few segments, for the card (`wasm.rs`).
    #[serde(skip)]
    pub levels: Option<Constellation>,
    /// The pilot over the signal around it, in a 1 kHz bin, dB.
    pub pilot_db: f32,
    /// Where the pilot was against where it belongs: the receiver's frequency error, Hz.
    pub pilot_offset_hz: f64,
    pub seconds: f32,
    /// What the data said, when it was asked for and could be read.
    pub data: Option<crate::atsc_data::Data>,
}

/// The pilot: power spectrum in bins of fs/8192, its peak near −2.69 MHz against the median of the channel.
fn pilot(iq: &[Complex32], fs: f64) -> Option<(f32, f64)> {
    const M: usize = 8192;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(M);
    let win = crate::sweep::hann(M);
    let mut psd = vec![0f32; M];
    for b in iq.chunks_exact(M).take(64) {
        let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        for (k, v) in buf.iter().enumerate() {
            psd[(k + M / 2) % M] += v.norm_sqr();
        }
    }
    let bin = fs / M as f64;
    let at = |hz: f64| ((hz / bin).round() as i64 + (M / 2) as i64) as usize;
    let (lo, hi) = (at(PILOT_HZ - 60e3), at(PILOT_HZ + 60e3));
    let (k, peak) = (lo..=hi).map(|k| (k, psd[k])).max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut band: Vec<f32> = (at(-2.4e6)..=at(2.4e6)).map(|k| psd[k]).collect();
    band.sort_by(f32::total_cmp);
    let floor = band[band.len() / 2].max(1e-30);
    // the window spreads the tone over its neighbours: take them in
    let tone = peak + psd[k - 1].max(psd[k + 1]);
    Some((10.0 * (tone / floor).log10(), (k as f64 - (M / 2) as f64) * bin - PILOT_HZ))
}

/// `x` against itself `lag` later, folded over the fields: windows that start `n` times `stride` apart from `from`,
/// each `w` long, of x[r·lag + i]·x*[(r+1)·lag + i] summed over every pair of fields that fits. Gives the best
/// window's correlation (0…1) and where it starts.
fn fold(x: &[Complex32], lag: usize, from: usize, stride: usize, n: usize, w: usize) -> Option<(f32, usize)> {
    use rustfft::num_complex::Complex64;
    let per = (w / stride).max(1);
    let t = n + per - 1;
    let last = from + (t - 1) * stride;
    let pairs = x.len().checked_sub(last + 1)? / lag;
    if pairs == 0 {
        return None;
    }
    let mut z = vec![Complex32::default(); t];
    let mut e = vec![0f32; t];
    for r in 0..pairs {
        let (a, b) = (&x[r * lag + from..], &x[(r + 1) * lag + from..]);
        for i in 0..t {
            let (u, v) = (a[i * stride], b[i * stride]);
            z[i] += u * v.conj();
            e[i] += 0.5 * (u.norm_sqr() + v.norm_sqr());
        }
    }
    let (mut zs, mut es) = (vec![Complex64::default(); t + 1], vec![0f64; t + 1]);
    for i in 0..t {
        zs[i + 1] = zs[i] + Complex64::new(z[i].re as f64, z[i].im as f64);
        es[i + 1] = es[i] + e[i] as f64;
    }
    (0..n)
        .map(|j| (((zs[j + per] - zs[j]).norm() / (es[j + per] - es[j]).max(1e-20)) as f32, from + j * stride))
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// The length of a field in the capture, `nominal` samples if the receiver's clock were right (see [`BOX`]).
fn field_lag(iq: &[Complex32], nominal: usize, w: usize) -> usize {
    let span = LAG_STEPS * LAG_STEP;
    let Some((_, coarse, at)) = (nominal - span..=nominal + span)
        .step_by(LAG_STEP)
        .filter_map(|lag| {
            // each field, `lag` after the one before, in blocks of BOX samples summed: the fields one after another
            let (n, per) = (lag.div_ceil(BOX), w / BOX);
            let row = n + per - 1;
            let fields = (iq.len() - row * BOX) / lag + 1;
            let block = |at: usize| iq[at..at + BOX].iter().sum::<Complex32>();
            let blocks: Vec<Complex32> =
                (0..fields).flat_map(|r| (0..row).map(move |i| block(r * lag + i * BOX))).collect();
            fold(&blocks, row, 0, 1, n, per).map(|(q, j)| (q, lag, j * BOX))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return nominal;
    };
    // a sync at the very start is looked for a field later
    let from = if at >= BOX { at - BOX } else { at + coarse - BOX };
    (coarse - LAG_STEP..=coarse + LAG_STEP)
        .filter_map(|lag| fold(iq, lag, from, 1, 2 * BOX + 1, w).map(|(q, _)| (q, lag)))
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(coarse, |(_, lag)| lag)
}

/// ATSC 1.0 at the centre of a capture at 48/7 MS/s, and its data down to the names of the programmes.
pub fn report_with_data(iq: &[Complex32], fs: f64) -> Option<Report> {
    let (mut r, sync) = look(iq, fs)?;
    // the window that repeats best lies within the sync segment, which is longer than it
    r.data = crate::atsc_data::read(iq, fs, PILOT_HZ + r.pilot_offset_hz, sync);
    Some(r)
}

/// Where the pilot is and about where the first field sync is, for `atsc_data::decode`.
pub(crate) fn found(iq: &[Complex32], fs: f64) -> Option<(f64, usize)> {
    look(iq, fs).map(|(r, sync)| (PILOT_HZ + r.pilot_offset_hz, sync))
}

/// ATSC 1.0 at the centre of a capture at 48/7 MS/s.
pub fn report(iq: &[Complex32], fs: f64) -> Option<Report> {
    look(iq, fs).map(|r| r.0)
}

/// The report, and about where the first field sync is, in samples.
fn look(iq: &[Complex32], fs: f64) -> Option<(Report, usize)> {
    if (fs - 48e6 / 7.0).abs() > 10.0 {
        return None;
    }
    let nominal = (FIELD as f64 / SYMBOL_RATE * fs).round() as usize;
    let w = (511.0 / SYMBOL_RATE * fs).round() as usize;
    if iq.len() < 2 * (nominal + (LAG_STEPS + 1) * LAG_STEP) + w {
        return None;
    }
    let (pilot_db, pilot_offset_hz) = pilot(iq, fs)?;
    if pilot_db < 10.0 {
        return None;
    }
    let lag = field_lag(iq, nominal, w);
    // every sample against the one a field later, summed over the length of a PN511
    let m = iq.len() - lag;
    let mut c = Vec::with_capacity(m);
    let mut e = Vec::with_capacity(m);
    let (mut acc, mut en) = (Complex32::default(), 0f64);
    for i in 0..m {
        acc += iq[i] * iq[i + lag].conj();
        en += 0.5 * (iq[i].norm_sqr() + iq[i + lag].norm_sqr()) as f64;
        if i >= w {
            acc -= iq[i - w] * iq[i - w + lag].conj();
            en -= 0.5 * (iq[i - w].norm_sqr() + iq[i - w + lag].norm_sqr()) as f64;
        }
        if i + 1 >= w {
            c.push(acc);
            e.push(en as f32);
        }
    }
    let k = c.len() / lag;
    if k == 0 {
        return None;
    }
    let mut fold = vec![Complex32::default(); lag];
    let mut fe = vec![0f32; lag];
    for r in 0..k {
        for d in 0..lag {
            fold[d] += c[r * lag + d];
            fe[d] += e[r * lag + d];
        }
    }
    let q: Vec<f32> = (0..lag).map(|d| fold[d].norm() / fe[d].max(1e-20)).collect();
    let (d, best) = q.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut sorted = q.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[lag / 2];
    if best < 0.3 || best < 8.0 * median {
        return None;
    }
    let pairs = (0..k).filter(|&r| c[r * lag + d].norm() / e[r * lag + d].max(1e-20) > 0.3).count();
    let levels = levels(iq, fs, PILOT_HZ + pilot_offset_hz);
    let seconds = (iq.len() as f64 / fs) as f32;
    Some((Report { fields: pairs as u32 + 1, sync_quality: best, levels, pilot_db, pilot_offset_hz, seconds, data: None }, d))
}

/// The root-raised-cosine at `t`, its symbol `tsym` long.
pub(crate) fn rrc(t: f64, tsym: f64, a: f64) -> f64 {
    let pi = std::f64::consts::PI;
    let x = t / tsym;
    if x.abs() < 1e-9 {
        return 1.0 - a + 4.0 * a / pi;
    }
    if (x.abs() - 1.0 / (4.0 * a)).abs() < 1e-9 {
        return a / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * a)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * a)).cos());
    }
    ((pi * x * (1.0 - a)).sin() + 4.0 * a * x * (pi * x * (1.0 + a)).cos()) / (pi * x * (1.0 - (4.0 * a * x).powi(2)))
}

/// The levels of the data, the pilot at `pilot_hz` from the centre. The pilot's phase is measured in blocks and a
/// line through them gives what is left of the frequency error and the carrier's phase at any time. The filter is
/// narrower than the capture's rate, so its sum over the samples gives the filtered signal at any time exactly.
fn levels(iq: &[Complex32], fs: f64, pilot_hz: f64) -> Option<Constellation> {
    use std::f64::consts::TAU;
    let blocks = (iq.len() / PHASE_BLOCK).min(128);
    if blocks < 8 {
        return None;
    }
    let mut phases = Vec::with_capacity(blocks);
    for b in 0..blocks {
        let m: Complex32 = (b * PHASE_BLOCK..(b + 1) * PHASE_BLOCK)
            .map(|n| iq[n] * Complex32::from_polar(1.0, (-TAU * pilot_hz * n as f64 / fs).rem_euclid(TAU) as f32))
            .sum();
        let p = m.arg() as f64;
        let last = phases.last().copied().unwrap_or(p);
        phases.push(last + (p - last + std::f64::consts::PI).rem_euclid(TAU) - std::f64::consts::PI);
    }
    // least squares through the middle of each block
    let at: Vec<f64> = (0..blocks).map(|b| (b as f64 + 0.5) * PHASE_BLOCK as f64).collect();
    let (mt, mp) = (at.iter().sum::<f64>() / blocks as f64, phases.iter().sum::<f64>() / blocks as f64);
    let slope = at.iter().zip(&phases).map(|(t, p)| (t - mt) * (p - mp)).sum::<f64>() / at.iter().map(|t| (t - mt).powi(2)).sum::<f64>();
    let phase = |n: f64| mp + slope * (n - mt) + TAU * pilot_hz * n / fs;
    // the pulse on a fine grid of the capture's samples
    const OVER: usize = 64;
    const SPAN: i64 = 24;
    let table: Vec<f32> = (-SPAN * OVER as i64..=SPAN * OVER as i64)
        .map(|i| rrc(i as f64 / OVER as f64 / fs, 2.0 / SYMBOL_RATE, ROLL_OFF) as f32)
        .collect();
    let level = |n: f64| -> f32 {
        let c = n.floor() as i64;
        let mut acc = Complex32::default();
        for m in c - SPAN + 1..=c + SPAN {
            let i = ((n - m as f64) * OVER as f64).round() as i64 + SPAN * OVER as i64;
            if let (Some(v), Some(&w)) = (iq.get(m as usize), table.get(i as usize)) {
                acc += v * w;
            }
        }
        (acc * Complex32::from_polar(1.0, (-phase(n)).rem_euclid(TAU) as f32)).re
    };
    let sps = fs / SYMBOL_RATE;
    let span = blocks * PHASE_BLOCK;
    let step = (span as f64 - (SEGMENT as f64 + 2.0) * sps) / LEVEL_SEGMENTS as f64;
    let mut values = Vec::with_capacity(LEVEL_SEGMENTS * SEGMENT);
    for s in 0..LEVEL_SEGMENTS {
        let start = SPAN as f64 + s as f64 * step;
        let at = |tau: f64| -> Vec<f32> { (0..SEGMENT).map(|k| level(start + (tau + k as f64) * sps)).collect() };
        let best = |taus: &mut dyn Iterator<Item = f64>| {
            taus.filter_map(|tau| constellation::fsk("vsb8", &at(tau), 8).map(|c| (tau, c.mer_db))).max_by(|a, b| a.1.total_cmp(&b.1))
        };
        let coarse = best(&mut (0..TIMINGS).map(|i| i as f64 / TIMINGS as f64))?.0;
        let fine = best(&mut (0..=TIMINGS).map(|i| coarse + (i as f64 / TIMINGS as f64 - 0.5) * 2.0 / TIMINGS as f64))?.0;
        values.extend(at(fine));
    }
    constellation::fsk("vsb8", &values, 8)
}

/// An 8VSB signal centred on its channel at `fs`: field syncs (PN511, three PN63 with the middle one inverted
/// every other field, VSB mode, reserved) and 8-level data, random or a transport stream's (`atsc_data::synth`), the
/// pilot's DC offset, and the VSB shape: a root-raised-cosine (α 0.1152) half as wide as the symbol rate, the symbols
/// turned a quarter turn apiece.
pub mod synth {
    use super::*;

    pub fn signal(fs: f64, seconds: f64, freq_err_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        drifting(fs, seconds, freq_err_hz, 0.0, noise, seed)
    }

    /// [`signal`] through a receiver whose clock is `ppm` fast, so that the symbols come that much slower.
    pub fn drifting(fs: f64, seconds: f64, freq_err_hz: f64, ppm: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut rng = crate::ofdm::synth::Rng(seed);
        carrying(&mut || 2.0 * (rng.next() * 8.0).floor() - 7.0, fs, seconds, freq_err_hz, ppm, noise, seed)
    }

    /// The same with the levels that `data` gives, one after another.
    pub fn carrying(
        data: &mut dyn FnMut() -> f64,
        fs: f64,
        seconds: f64,
        freq_err_hz: f64,
        ppm: f64,
        noise: f32,
        seed: u64,
    ) -> Vec<Complex32> {
        let syncs = [false, true].map(crate::atsc_data::training);
        let mut rng = crate::ofdm::synth::Rng(seed ^ 0x51);
        let n_sym = (seconds * SYMBOL_RATE) as usize + 64;
        let mut a: Vec<f64> = Vec::with_capacity(n_sym);
        while a.len() < n_sym {
            let field = a.len() / FIELD;
            if (a.len() % FIELD) / SEGMENT == 0 {
                a.extend(syncs[field % 2].iter().map(|&v| v as f64));
                a.extend((0..24).map(|i| if (i / 4) % 2 == 0 { -5.0 } else { 5.0 }));
                a.extend((0..92).map(|i| if i % 3 == 0 { 5.0 } else { -5.0 }));
                a.extend((0..12).map(|_| 2.0 * (rng.next() * 8.0).floor() - 7.0));
            } else {
                a.extend([5.0, -5.0, -5.0, 5.0]);
                a.extend((0..828).map(|_| data()));
            }
        }
        // the pulse on a fine grid
        const OVER: usize = 64;
        const SPAN: i64 = 32;
        let t2 = 2.0 / SYMBOL_RATE;
        let table: Vec<f64> = (-(SPAN * OVER as i64)..=SPAN * OVER as i64).map(|i| rrc(i as f64 / OVER as f64 / SYMBOL_RATE, t2, ROLL_OFF)).collect();
        let quarter = [Complex32::new(1.0, 0.0), Complex32::new(0.0, -1.0), Complex32::new(-1.0, 0.0), Complex32::new(0.0, 1.0)];
        let len = (seconds * fs) as usize;
        let mut out = Vec::with_capacity(len);
        for m in 0..len {
            let ts = m as f64 / fs * SYMBOL_RATE / (1.0 + ppm * 1e-6);
            let c = ts.floor() as i64;
            let mut acc = Complex32::default();
            for k in (c - SPAN).max(0)..=c + SPAN {
                let Some(&v) = a.get(k as usize) else { break };
                let i = ((ts - k as f64) * OVER as f64).round() as i64 + SPAN * OVER as i64;
                if i < 0 || i as usize >= table.len() {
                    continue;
                }
                acc += quarter[(k % 4) as usize] * ((v + 1.25) * table[i as usize] * 0.1) as f32;
            }
            out.push(acc);
        }
        crate::fm::Mixer::new(-freq_err_hz, fs).process(&mut out);
        let mut rng = crate::ofdm::synth::Rng(seed ^ 0xA75C);
        for v in &mut out {
            *v += Complex32::new(noise * rng.gauss(), noise * rng.gauss());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_syncs_and_the_pilot_of_an_8vsb_signal() {
        let fs = 48e6 / 7.0;
        let x = synth::signal(fs, 0.3, 4100.0, 0.15, 1);
        let r = report(&x, fs).expect("ATSC");
        assert!(r.fields >= 10, "{r:?}");
        assert!(r.pilot_db > 15.0 && (r.pilot_offset_hz - 4100.0).abs() < 1000.0, "{r:?}");
    }

    #[test]
    fn eight_levels_measure_the_noise_on_them() {
        let fs = 48e6 / 7.0;
        let mer = |noise: f32| {
            let x = synth::drifting(fs, 0.12, -2300.0, 3.0, noise, 4);
            let c = report(&x, fs).expect("ATSC").levels.expect("levels");
            assert_eq!((c.modulation, c.dims), ("vsb8", 1));
            c.mer_db
        };
        let (clean, a, b) = (mer(0.0), mer(0.02), mer(0.04));
        assert!(clean > 36.0, "{clean}");
        // twice the noise, a quarter of the ratio (and a little of what limits the clean signal)
        assert!(((a - b) - 6.02).abs() < 1.0, "{a} {b}");
        assert!(b > 18.0, "{b}");
    }

    #[test]
    fn a_receiver_clock_30_ppm_off() {
        // the field is 5 samples longer than it should be
        let fs = 48e6 / 7.0;
        let x = synth::drifting(fs, 0.3, 3700.0, 30.0, 0.08, 5);
        let r = report(&x, fs).expect("ATSC");
        assert!(r.fields >= 10 && r.sync_quality > 0.6, "{r:?}");
        assert!(r.pilot_db > 15.0 && (r.pilot_offset_hz - 3700.0).abs() < 1000.0, "{r:?}");
        let c = r.levels.expect("levels");
        assert_eq!((c.modulation, c.dims), ("vsb8", 1));
        assert!(c.mer_db > 17.0, "{}", c.mer_db);
    }

    #[test]
    fn field_syncs_whatever_the_clock_up_to_50_ppm() {
        let fs = 48e6 / 7.0;
        for ppm in [-50.0, -20.0, -10.0, 10.0, 20.0, 50.0] {
            let x = synth::drifting(fs, 0.2, -1800.0, ppm, 0.1, 6);
            let r = report(&x, fs).unwrap_or_else(|| panic!("{ppm} ppm"));
            assert!(r.fields >= 7 && r.sync_quality > 0.6, "{ppm} ppm: {r:?}");
        }
    }

    #[test]
    fn ofdm_and_noise_are_not_atsc() {
        let fs = 48e6 / 7.0;
        let p = crate::dvbt::synth::Params { mode: 1, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 2, cell_id: None };
        let x = crate::dvbt::synth::signal(&p, 6.0, 0.3, 2);
        assert!(report(&x, fs).is_none());
        let mut rng = crate::ofdm::synth::Rng(3);
        let noise: Vec<Complex32> = (0..(0.3 * fs) as usize).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert!(report(&noise, fs).is_none());
    }
}
