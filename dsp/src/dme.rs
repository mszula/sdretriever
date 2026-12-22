//! DME and TACAN, 962–1213 MHz. An aircraft asks with pairs of pulses, the beacon on the ground answers 63 MHz away,
//! and fills the time between with pairs at random (squitter), so it always sends about as many. A pulse is about
//! 3.5 µs wide at half its height; the pair's spacing says the mode: 12 µs for X, 30 µs for Y's replies and 36 µs for
//! Y's interrogations. The frequency on ICAO's 1 MHz raster then gives the channel, the same in every country, and with
//! it the VOR or ILS frequency the channel is paired with. A TACAN's antenna turns 15 times a second: its pulses grow
//! and shrink at 15 Hz, and at 135 Hz from the nine lobes around it.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::{ComplexDecimator, lowpass, taps_for};
use crate::fm::Mixer;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub pairs: u32,
    /// Pairs a second.
    pub rate: f32,
    /// Measured spacing of the pairs, µs.
    pub spacing_us: f32,
    /// "X" or "Y".
    pub mode: &'static str,
    /// A beacon's replies (and squitter); false for an aircraft's interrogations.
    pub reply: bool,
    /// 1–126.
    pub channel: u16,
    /// The VOR or ILS frequency the channel is paired with, Hz.
    pub paired_hz: Option<f64>,
    pub tacan: bool,
    /// Depth of the pulses' amplitude modulation at 15 and 135 Hz.
    pub depth15: f32,
    pub depth135: f32,
    pub seconds: f32,
}

/// The channel, mode and direction of a pulse pair `spacing_us` apart on `mhz` (the 1 MHz raster).
pub fn channel_of(mhz: i32, spacing_us: u32) -> Option<(u16, &'static str, bool)> {
    let n = |k: i32| k as u16;
    Some(match (spacing_us, mhz) {
        (12, 962..=1024) => (n(mhz - 961), "X", true),
        (12, 1151..=1213) => (n(mhz - 1087), "X", true),
        (12, 1025..=1150) => (n(mhz - 1024), "X", false),
        (30, 1025..=1087) => (n(mhz - 961), "Y", true),
        (30, 1088..=1150) => (n(mhz - 1087), "Y", true),
        (36, 1025..=1150) => (n(mhz - 1024), "Y", false),
        _ => return None,
    })
}

/// The VOR or ILS frequency of a channel: 17X–59Y on 108.00–112.25 MHz, 70X–126Y on 112.30–117.95, Y 50 kHz above X.
pub fn paired_hz(channel: u16, mode: &str) -> Option<f64> {
    let y = if mode == "Y" { 50e3 } else { 0.0 };
    match channel {
        17..=59 => Some(108.0e6 + (channel - 17) as f64 * 100e3 + y),
        70..=126 => Some(112.3e6 + (channel - 70) as f64 * 100e3 + y),
        _ => None,
    }
}

/// A pulse: its middle (µs), amplitude, and width at half the amplitude (µs).
#[derive(Clone, Copy, Debug)]
struct Pulse {
    at: f64,
    amp: f32,
    width: f64,
}

/// Pulses in a power envelope at `rate`: over 12 dB above the floor, timed by where they cross half their amplitude.
fn pulses(p: &[f32], rate: f64) -> Vec<Pulse> {
    let mut sorted: Vec<f32> = p.iter().step_by(7).copied().collect();
    sorted.sort_by(f32::total_cmp);
    let floor = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0).max(1e-20);
    let us = 1e6 / rate;
    let mut out = Vec::new();
    let mut i = 0;
    while i < p.len() {
        if p[i] <= 16.0 * floor {
            i += 1;
            continue;
        }
        let start = i;
        while i < p.len() && p[i] > 16.0 * floor {
            i += 1;
        }
        let (k, &peak) = p[start..i].iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        let k = start + k;
        // half the amplitude is a quarter of the power
        let half = peak / 4.0;
        let cross = |from: usize, step: i64| -> Option<f64> {
            let mut j = from as i64;
            while j + step >= 0 && ((j + step) as usize) < p.len() {
                let (a, b) = (p[j as usize], p[(j + step) as usize]);
                if b < half {
                    return Some(j as f64 + step as f64 * ((a - half) / (a - b).max(1e-20)) as f64);
                }
                j += step;
                if (j - from as i64).abs() > (8.0 / us) as i64 {
                    return None;
                }
            }
            None
        };
        if let (Some(l), Some(r)) = (cross(k, -1), cross(k, 1)) {
            out.push(Pulse { at: (l + r) / 2.0 * us, amp: peak.sqrt(), width: (r - l) * us });
        }
    }
    out
}

/// Least squares of a + b·cos(ωt) + c·sin(ωt) for 15 and 135 Hz: the depth of each.
fn modulation(t: &[f64], a: &[f32]) -> (f32, f32) {
    let w = [2.0 * std::f64::consts::PI * 15.0, 2.0 * std::f64::consts::PI * 135.0];
    let basis = |t: f64| [1.0, (w[0] * t).cos(), (w[0] * t).sin(), (w[1] * t).cos(), (w[1] * t).sin()];
    let mut m = [[0f64; 6]; 5];
    for (&t, &a) in t.iter().zip(a) {
        let b = basis(t);
        for r in 0..5 {
            for c in 0..5 {
                m[r][c] += b[r] * b[c];
            }
            m[r][5] += b[r] * a as f64;
        }
    }
    // Gauss–Jordan
    for c in 0..5 {
        let piv = (c..5).max_by(|&x, &y| m[x][c].abs().total_cmp(&m[y][c].abs())).unwrap();
        m.swap(c, piv);
        if m[c][c].abs() < 1e-12 {
            return (0.0, 0.0);
        }
        for r in 0..5 {
            if r != c {
                let f = m[r][c] / m[c][c];
                for k in c..6 {
                    m[r][k] -= f * m[c][k];
                }
            }
        }
    }
    let x: Vec<f64> = (0..5).map(|r| m[r][5] / m[r][r]).collect();
    let dc = x[0].abs().max(1e-12);
    ((x[1].hypot(x[2]) / dc) as f32, (x[3].hypot(x[4]) / dc) as f32)
}

/// Looks for DME pulse pairs on the channel nearest `center_hz + offset_hz`.
pub fn report(iq: &[Complex32], fs: f64, center_hz: f64, offset_hz: f64) -> Option<Report> {
    let hz = center_hz + offset_hz;
    let mhz = (hz / 1e6).round() as i32;
    let at = mhz as f64 * 1e6 - center_hz;
    if !(962..=1213).contains(&mhz) || at.abs() > fs / 2.0 - 0.5e6 {
        return None;
    }
    // to about 2.2 MS/s, the channel's ±450 kHz (the next one is 1 MHz away)
    let d = ((fs / 2.2e6).floor() as usize).max(1);
    let rate = fs / d as f64;
    let mut x = iq.to_vec();
    Mixer::new(at, fs).process(&mut x);
    let mut z = Vec::with_capacity(x.len() / d + 1);
    ComplexDecimator::new(lowpass(taps_for(41, 4.56e6, fs), 450e3, fs), d).process(&x, &mut z);
    let p: Vec<f32> = z.iter().map(|v| v.norm_sqr()).collect();
    let seconds = (iq.len() as f64 / fs) as f32;
    let found: Vec<Pulse> = pulses(&p, rate).into_iter().filter(|q| (2.0..=5.5).contains(&q.width)).collect();
    // pairs: two pulses of about the same height, one of the three spacings apart
    let spacings = [12u32, 30, 36];
    let mut pairs: Vec<(usize, f64, f64, f32)> = Vec::new();
    let mut i = 0;
    while i + 1 < found.len() {
        let (a, b) = (found[i], found[i + 1]);
        let dt = b.at - a.at;
        let ratio = b.amp / a.amp.max(1e-12);
        if let Some(s) = spacings.iter().position(|&s| (dt - s as f64).abs() <= 1.5).filter(|_| (0.6..=1.6).contains(&ratio)) {
            pairs.push((s, a.at * 1e-6, dt, (a.amp + b.amp) / 2.0));
            i += 2;
        } else {
            i += 1;
        }
    }
    let (best, count) = (0..3).map(|s| (s, pairs.iter().filter(|p| p.0 == s).count())).max_by_key(|&(_, c)| c)?;
    // most pulses pair up, and most pairs keep the one spacing
    if count < 15 || 2 * count * 10 < found.len() * 6 || count * 10 < pairs.len() * 8 {
        return None;
    }
    let (channel, mode, reply) = channel_of(mhz, spacings[best])?;
    let mine: Vec<&(usize, f64, f64, f32)> = pairs.iter().filter(|p| p.0 == best).collect();
    let spacing_us = (mine.iter().map(|p| p.2).sum::<f64>() / count as f64) as f32;
    let (mut depth15, mut depth135) = (0.0, 0.0);
    if seconds >= 0.3 && count >= 150 {
        let t: Vec<f64> = mine.iter().map(|p| p.1).collect();
        let a: Vec<f32> = mine.iter().map(|p| p.3).collect();
        (depth15, depth135) = modulation(&t, &a);
    }
    Some(Report {
        pairs: count as u32,
        rate: count as f32 / seconds,
        spacing_us,
        mode,
        reply,
        channel,
        paired_hz: paired_hz(channel, mode),
        tacan: depth15 > 0.06 || depth135 > 0.06,
        depth15,
        depth135,
        seconds,
    })
}

// ---------------------------------------------------------------- synthesis (tests and the demo)

/// Pulse pairs `spacing_us` apart at random times, `rate` a second, on a carrier `offset_hz` from the centre; Gaussian
/// pulses `width_us` wide at half their height. A TACAN's (`tacan`) grow and shrink by 20% at 15 Hz and 10% at 135 Hz.
/// The transmitter's clock runs `drift_ppm` fast.
#[allow(clippy::too_many_arguments)]
pub fn synth(fs: f64, offset_hz: f64, seconds: f64, spacing_us: f64, width_us: f64, rate: f64, tacan: bool, noise: f32, drift_ppm: f64, seed: u64) -> Vec<Complex32> {
    let mut g = crate::voice::Lcg(seed ^ 0xD3E);
    let n = (fs * seconds) as usize;
    let mut env = vec![0f32; n];
    let scale = 1.0 / (1.0 + drift_ppm * 1e-6);
    let mut t = 20e-6;
    let reach = (3.0 * width_us * 1e-6 * fs) as i64;
    let k = 4.0 * std::f64::consts::LN_2 / (width_us * 1e-6).powi(2);
    while t < seconds - 100e-6 {
        let a = if tacan {
            let tau = 2.0 * std::f64::consts::PI * t;
            1.0 + 0.2 * (15.0 * tau).cos() + 0.1 * (135.0 * tau + 0.7).cos()
        } else {
            1.0
        };
        for at in [t, t + spacing_us * 1e-6 * scale] {
            let c = (at * fs) as i64;
            for j in (c - reach).max(0)..(c + reach).min(n as i64) {
                let dt = j as f64 / fs - at;
                env[j as usize] += (a * (-k * dt * dt).exp()) as f32;
            }
        }
        // exponential gaps, at least 60 µs (a beacon's dead time)
        t += 60e-6 + -(g.next() as f64 + 0.5).max(1e-9).ln() / rate;
    }
    let step = 2.0 * std::f64::consts::PI * offset_hz / fs;
    (0..n)
        .map(|i| Complex32::from_polar(0.3 * env[i], (step * i as f64 % (2.0 * std::f64::consts::PI)) as f32) + Complex32::new(noise * g.next(), noise * g.next()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 4.56e6;

    #[test]
    fn channels_and_pairs() {
        assert_eq!(channel_of(1172, 12), Some((85, "X", true)));
        assert_eq!(channel_of(978, 12), Some((17, "X", true)));
        assert_eq!(channel_of(1104, 30), Some((17, "Y", true)));
        assert_eq!(channel_of(1041, 36), Some((17, "Y", false)));
        assert_eq!(channel_of(1157, 12), Some((70, "X", true)));
        assert_eq!(channel_of(1000, 30), None);
        assert_eq!(paired_hz(17, "X"), Some(108.0e6));
        assert_eq!(paired_hz(70, "X"), Some(112.3e6));
        assert!((paired_hz(126, "Y").unwrap() - 117.95e6).abs() < 1.0);
        assert!((paired_hz(59, "Y").unwrap() - 112.25e6).abs() < 1.0);
        assert_eq!(paired_hz(65, "X"), None);
    }

    #[test]
    fn reads_a_beacon_in_x_and_y() {
        // 85X replies on 1172 MHz, 17Y on 1104 MHz; the sweep knows them only roughly
        for (i, (mhz, spacing, channel, mode)) in [(1172.0, 12.0, 85, "X"), (1104.0, 30.0, 17, "Y")].into_iter().enumerate() {
            let center = mhz * 1e6 + 600e3;
            let iq = synth(FS, -600e3 + 15e3, 1.5, spacing, 3.5, 1200.0, false, 0.04, 90.0, i as u64);
            let r = report(&iq, FS, center, -600e3 + 180e3).expect("a beacon");
            assert_eq!((r.channel, r.mode, r.reply, r.tacan), (channel, mode, true, false), "{r:?}");
            assert!((r.spacing_us - spacing as f32).abs() < 0.3, "{}", r.spacing_us);
            assert!((800.0..1400.0).contains(&r.rate), "{}", r.rate);
            assert!(r.depth15 < 0.03 && r.depth135 < 0.03, "{r:?}");
        }
    }

    #[test]
    fn tells_tacan_by_its_turning_antenna() {
        let iq = synth(FS, 300e3, 1.5, 12.0, 3.5, 2000.0, true, 0.04, -60.0, 3);
        let r = report(&iq, FS, 1160e6 - 300e3, 300e3).expect("a beacon");
        assert!(r.tacan, "{r:?}");
        assert!((r.depth15 - 0.2).abs() < 0.04 && (r.depth135 - 0.1).abs() < 0.04, "{r:?}");
        assert_eq!((r.channel, r.mode), (73, "X"));
        assert_eq!(r.paired_hz, Some(112.6e6));
    }

    #[test]
    fn an_aircraft_asking_and_a_short_wide_capture() {
        let iq = synth(FS, 0.0, 1.5, 36.0, 3.5, 150.0, false, 0.04, 0.0, 4);
        let r = report(&iq, FS, 1041e6, 0.0).expect("interrogations");
        assert_eq!((r.channel, r.mode, r.reply), (17, "Y", false));
        let fs = 20e6;
        let iq = synth(fs, 2e6, 0.08, 12.0, 3.5, 2700.0, false, 0.04, 30.0, 5);
        let r = report(&iq, fs, 1000e6, 2e6).expect("a beacon");
        assert_eq!((r.channel, r.mode, r.tacan), (41, "X", false));
    }

    #[test]
    fn other_pulses_and_noise_are_no_dme() {
        let mut g = crate::voice::Lcg(9);
        let noise: Vec<Complex32> = (0..(FS * 0.5) as usize).map(|_| Complex32::new(0.04 * g.next(), 0.04 * g.next())).collect();
        assert!(report(&noise, FS, 1100e6, 0.0).is_none(), "noise");
        // radar-like and secondary-radar pulses: too narrow or too wide
        let narrow = synth(FS, 0.0, 0.5, 12.0, 0.8, 1500.0, false, 0.04, 0.0, 6);
        assert!(report(&narrow, FS, 1030e6, 0.0).is_none(), "0.8 µs pulses");
        let wide = synth(FS, 0.0, 0.5, 13.0, 6.4, 1500.0, false, 0.04, 0.0, 7);
        assert!(report(&wide, FS, 1100e6, 0.0).is_none(), "6.4 µs pulses");
        // pairs that DME does not use here: 36 µs on a reply-only frequency
        let odd = synth(FS, 0.0, 0.5, 36.0, 3.5, 1500.0, false, 0.04, 0.0, 8);
        assert!(report(&odd, FS, 1000e6, 0.0).is_none(), "36 µs on 1000 MHz");
    }
}
