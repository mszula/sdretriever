//! ATSC 1.0 (8VSB, ATSC A/53 Part 2) confirmed by what only it has: a pilot tone 309 kHz above the lower edge of its
//! 6 MHz channel, and a field sync segment every 24.2 ms (313 segments of 832 symbols at 10.76 MBd) whose PN511
//! and PN63 sequences come back the same in every field while the data between them never repeats. The receiver
//! looks for that repetition itself, with no copy of the sequences, so it does not depend on getting them right.
//!
//! Works on a capture centred on the channel at 8/7 of 6 MHz (48/7 MS/s).

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

/// Symbol rate: 4.5 MHz × 684/286.
pub const SYMBOL_RATE: f64 = 4.5e6 * 684.0 / 286.0;
const SEGMENT: usize = 832;
const FIELD: usize = 313 * SEGMENT;
/// The pilot sits a quarter of the symbol rate below the channel's centre.
pub const PILOT_HZ: f64 = -SYMBOL_RATE / 4.0;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    /// Field syncs seen (each found again a field later).
    pub fields: u32,
    /// Correlation of a field sync with the next one (0…1).
    pub sync_quality: f32,
    /// The pilot over the signal around it, in a 1 kHz bin, dB.
    pub pilot_db: f32,
    /// Where the pilot was against where it belongs: the receiver's frequency error, Hz.
    pub pilot_offset_hz: f64,
    pub seconds: f32,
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

/// ATSC 1.0 at the centre of a capture at 48/7 MS/s.
pub fn report(iq: &[Complex32], fs: f64) -> Option<Report> {
    if (fs - 48e6 / 7.0).abs() > 10.0 {
        return None;
    }
    let lag = (FIELD as f64 / SYMBOL_RATE * fs).round() as usize;
    let w = (511.0 / SYMBOL_RATE * fs).round() as usize;
    if iq.len() < 2 * lag + w {
        return None;
    }
    let (pilot_db, pilot_offset_hz) = pilot(iq, fs)?;
    if pilot_db < 10.0 {
        return None;
    }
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
    Some(Report { fields: pairs as u32 + 1, sync_quality: best, pilot_db, pilot_offset_hz, seconds: (iq.len() as f64 / fs) as f32 })
}

/// An 8VSB signal centred on its channel at `fs`: field syncs (PN511, three PN63 with the middle one inverted
/// every other field, VSB mode, reserved) and random 8-level data, the pilot's DC offset, and the VSB shape: a
/// root-raised-cosine (α 0.1152) half as wide as the symbol rate, the symbols turned a quarter turn apiece.
pub mod synth {
    use super::*;

    fn pn(taps: &[usize], init: &[u8], len: usize) -> Vec<f64> {
        let mut s = init.to_vec();
        (0..len)
            .map(|_| {
                let out = s[s.len() - 1];
                let fb = taps.iter().fold(0, |a, &t| a ^ s[t]);
                s.rotate_right(1);
                s[0] = fb;
                if out == 1 { 5.0 } else { -5.0 }
            })
            .collect()
    }

    fn rrc(t: f64, tsym: f64, a: f64) -> f64 {
        let x = t / tsym;
        if x.abs() < 1e-9 {
            return 1.0 - a + 4.0 * a / std::f64::consts::PI;
        }
        if (x.abs() - 1.0 / (4.0 * a)).abs() < 1e-9 {
            let pi = std::f64::consts::PI;
            return a / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * a)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * a)).cos());
        }
        let pi = std::f64::consts::PI;
        ((pi * x * (1.0 - a)).sin() + 4.0 * a * x * (pi * x * (1.0 + a)).cos()) / (pi * x * (1.0 - (4.0 * a * x).powi(2)))
    }

    pub fn signal(fs: f64, seconds: f64, freq_err_hz: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let pn511 = pn(&[8, 6, 5, 3, 2, 0], &[0, 1, 0, 0, 0, 0, 0, 0, 0], 511);
        let pn63 = pn(&[5, 0], &[1, 0, 0, 1, 1, 1], 63);
        let mut rng = crate::ofdm::synth::Rng(seed);
        let n_sym = (seconds * SYMBOL_RATE) as usize + 64;
        let mut a: Vec<f64> = Vec::with_capacity(n_sym);
        while a.len() < n_sym {
            let field = a.len() / FIELD;
            let seg = (a.len() % FIELD) / SEGMENT;
            a.extend([5.0, -5.0, -5.0, 5.0]);
            if seg == 0 {
                a.extend(&pn511);
                a.extend(&pn63);
                a.extend(pn63.iter().map(|v| if field % 2 == 1 { -v } else { *v }));
                a.extend(&pn63);
                a.extend((0..24).map(|i| if (i / 4) % 2 == 0 { -5.0 } else { 5.0 }));
                a.extend((0..92).map(|i| if i % 3 == 0 { 5.0 } else { -5.0 }));
                a.extend((0..12).map(|_| [-7.0, -5.0, -3.0, -1.0, 1.0, 3.0, 5.0, 7.0][(rng.next() * 8.0) as usize]));
            } else {
                a.extend((0..828).map(|_| [-7.0, -5.0, -3.0, -1.0, 1.0, 3.0, 5.0, 7.0][(rng.next() * 8.0) as usize]));
            }
        }
        // the pulse on a fine grid
        const OVER: usize = 64;
        const SPAN: i64 = 16;
        let t2 = 2.0 / SYMBOL_RATE;
        let table: Vec<f64> = (-(SPAN * OVER as i64)..=SPAN * OVER as i64).map(|i| rrc(i as f64 / OVER as f64 / SYMBOL_RATE, t2, 0.1152)).collect();
        let quarter = [Complex32::new(1.0, 0.0), Complex32::new(0.0, -1.0), Complex32::new(-1.0, 0.0), Complex32::new(0.0, 1.0)];
        let len = (seconds * fs) as usize;
        let mut out = Vec::with_capacity(len);
        for m in 0..len {
            let ts = m as f64 / fs * SYMBOL_RATE;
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
