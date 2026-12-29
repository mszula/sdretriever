//! DTMB (GB 20600-2006, system D of ITU-R BT.1306: China, Hong Kong, Macao, Cuba, Laos, Cambodia, Pakistan) confirmed by
//! the headers of its frames. A frame is 3780 symbols of data after a header of pseudonoise, whose length is the network's
//! choice:
//! - 420 symbols: a sequence of 255 that goes on past its end, so that the first 165 come again 255 later;
//! - 945 symbols: the same with 511, and the first 434 come again;
//! - 595 symbols: the start of a sequence of 1023, the same in every frame.
//!
//! The data between them never repeats. The receiver looks for that repetition at the frames' own pace, with no copy of
//! the sequences, so it does not depend on getting them right (nor on which of its phases a frame has). The data itself
//! is not decoded.
//!
//! Works on a capture centred on the channel at 8/7 of its width (64/7 MS/s for 8 MHz). The symbols come at 7.56 MBd in
//! 8 MHz and in proportion in 7 and 6.

use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::filter::resample_poly;

/// Symbols of data in a frame.
const BODY: usize = 3780;
/// The capture's rate to the symbol rate: 7.56 / (64/7), whatever the channel's width.
const TO_SYMBOLS: (usize, usize) = (1323, 1600);
/// Frames folded into one look, about 50 ms: a clock 60 ppm off moves them by 24 symbols in that time.
const FRAMES: usize = 90;
/// How far the frames may move from one look to the next, symbols: twice that.
const MOVES: usize = 50;
/// The least correlation of a header with its repetition: noise makes 0.01, over all the places of a frame 0.03.
const LEAST: f64 = 0.1;

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Report {
    /// The frame header's length, symbols: 420, 595 or 945.
    pub header: u16,
    /// Frames whose headers lined up.
    pub frames: u32,
    /// Correlation of a header with its repetition (0…1).
    pub sync_quality: f32,
    pub bandwidth_mhz: f32,
    pub seconds: f32,
}

/// A header's length, how much later a part of it comes again and how long that part is, symbols.
const HEADERS: [(u16, usize, usize); 3] = [(420, 255, 165), (595, 595 + BODY, 595), (945, 511, 434)];

/// DTMB at the centre of a capture at 8/7 of the channel's width.
pub fn report(iq: &[Complex32], fs: f64) -> Option<Report> {
    let x = resample_poly(iq, TO_SYMBOLS.0, TO_SYMBOLS.1);
    let (header, frames, quality) = HEADERS
        .iter()
        .filter_map(|&(header, lag, part)| headers(&x, BODY + header as usize, lag, part).map(|(n, q)| (header, n, q)))
        .max_by(|a, b| a.2.total_cmp(&b.2))?;
    Some(Report {
        header,
        frames,
        sync_quality: quality as f32,
        bandwidth_mhz: (fs * 7.0 / 8.0 / 1e6).round() as f32,
        seconds: (iq.len() as f64 / fs) as f32,
    })
}

/// Frames of `frame` symbols in `x` in which `part` symbols come again `lag` later, and how well they do.
fn headers(x: &[Complex32], frame: usize, lag: usize, part: usize) -> Option<(u32, f64)> {
    let looks: Vec<(f64, usize)> = x
        .windows(FRAMES * frame + lag + part)
        .step_by(FRAMES * frame)
        .filter_map(|w| look(w, frame, lag, part))
        .collect();
    // the frames keep their pace: from one look to the next the headers stay where they were, but for the clock's error
    let steady = |a: usize, b: usize| {
        let d = a.abs_diff(b);
        d.min(frame - d) <= MOVES
    };
    let n = looks.len();
    let good: Vec<f64> = (0..n)
        .filter(|&i| n == 1 || (i > 0 && steady(looks[i - 1].1, looks[i].1)) || (i + 1 < n && steady(looks[i].1, looks[i + 1].1)))
        .map(|i| looks[i].0)
        .collect();
    let enough = !good.is_empty() && 2 * good.len() >= x.len() / (FRAMES * frame + lag + part);
    enough.then(|| ((good.len() * FRAMES) as u32, good.iter().sum::<f64>() / good.len() as f64))
}

/// One look at FRAMES frames laid over each other: the best correlation of `part` symbols with those `lag` later, and
/// where in the frame it is. None when it does not stand out: a carrier repeats after any lag, and so everywhere.
fn look(x: &[Complex32], frame: usize, lag: usize, part: usize) -> Option<(f64, usize)> {
    let mut z = vec![Complex64::default(); frame];
    let mut e = vec![0f64; frame];
    for (i, (a, b)) in x.iter().zip(&x[lag..]).take(FRAMES * frame).enumerate() {
        let c = b * a.conj();
        z[i % frame] += Complex64::new(c.re as f64, c.im as f64);
        e[i % frame] += 0.5 * (a.norm_sqr() + b.norm_sqr()) as f64;
    }
    // over `part` symbols from each place on, around the end of the frame
    let (mut zs, mut es) = (z[..part].iter().sum::<Complex64>(), e[..part].iter().sum::<f64>());
    let mut q = Vec::with_capacity(frame);
    for i in 0..frame {
        q.push(zs.norm() / es.max(1e-30));
        let j = (i + part) % frame;
        zs += z[j] - z[i];
        es += e[j] - e[i];
    }
    let (at, best) = q.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mid = *q.select_nth_unstable_by(frame / 2, f64::total_cmp).1;
    (best > LEAST && best > 4.0 * mid).then_some((best, at))
}

/// A made-up DTMB signal: right headers, and data that is random (64-QAM on 3780 carriers).
pub mod synth {
    use super::*;
    use rustfft::FftPlanner;

    /// `len` symbols of the sequence whose every bit is the sum of those `taps` before it, after a one and zeros.
    fn sequence(taps: &[usize], len: usize) -> Vec<f32> {
        let n = *taps.iter().max().unwrap_or(&1);
        let mut s = vec![0u8; n];
        s[n - 1] = 1;
        while s.len() < len {
            let k = s.len();
            s.push(taps.iter().fold(0, |a, &t| a ^ s[k - t]));
        }
        s[..len].iter().map(|&b| 1.0 - 2.0 * b as f32).collect()
    }

    /// `frames` frames at the symbol rate with headers of `header` symbols.
    pub fn symbols(header: u16, frames: usize, seed: u64) -> Vec<Complex32> {
        let (ring, before, amplitude) = match header {
            420 => (sequence(&[1, 5, 6, 8], 255), 82, std::f32::consts::SQRT_2),
            945 => (sequence(&[2, 7, 8, 9], 511), 217, std::f32::consts::SQRT_2),
            _ => (sequence(&[3, 10], 1023), 0, 1.0),
        };
        let mut rng = crate::ofdm::synth::Rng(seed);
        let ifft = FftPlanner::<f32>::new().plan_fft_inverse(BODY);
        let mut out = Vec::with_capacity(frames * (BODY + header as usize));
        for f in 0..frames {
            // the short sequences start elsewhere in every frame
            let start = if header == 595 { 0 } else { 7 * f + ring.len() - before };
            out.extend((0..header as usize).map(|i| {
                let v = ring[(start + i) % ring.len()] * amplitude * std::f32::consts::FRAC_1_SQRT_2;
                Complex32::new(v, v)
            }));
            let mut level = || (2.0 * (rng.next() * 8.0).floor() - 7.0) as f32 / 42f32.sqrt();
            let mut body: Vec<Complex32> = (0..BODY).map(|_| Complex32::new(level(), level())).collect();
            ifft.process(&mut body);
            out.extend(body.into_iter().map(|v| v / (BODY as f32).sqrt()));
        }
        out
    }

    /// `seconds` of it in a capture at 8/7 of 8 MHz.
    pub fn signal(header: u16, seconds: f64, seed: u64) -> Vec<Complex32> {
        let frames = (seconds * 7.56e6 / (BODY + header as usize) as f64).ceil() as usize;
        resample_poly(&symbols(header, frames, seed), TO_SYMBOLS.1, TO_SYMBOLS.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dvbt::synth::received;

    const FS: f64 = 64e6 / 7.0;

    #[test]
    fn each_header_is_told_through_an_echo_noise_and_drift() {
        for (header, cfo, ppm) in [(420, 12_300.0, 50.0), (595, -4_100.0, -50.0), (945, 31_000.0, 20.0)] {
            let mut x = synth::signal(header, 0.2, header as u64);
            for i in (137..x.len()).rev() {
                x[i] = x[i] + x[i - 137] * Complex32::new(0.3, 0.4);
            }
            // noise as strong as the signal
            let p = (x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len() as f32).sqrt();
            let x = received(&x, FS, cfo, ppm, p * std::f32::consts::FRAC_1_SQRT_2, 3);
            let r = report(&x, FS).unwrap_or_else(|| panic!("PN{header}"));
            assert_eq!((r.header, r.bandwidth_mhz), (header, 8.0), "{r:?}");
            assert!(r.frames >= 270 && r.sync_quality > 0.25, "{r:?}");
        }
    }

    #[test]
    fn what_is_not_dtmb() {
        let mut rng = crate::ofdm::synth::Rng(3);
        let n = (0.2 * FS) as usize;
        let noise: Vec<Complex32> = (0..n).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        assert!(report(&noise, FS).is_none(), "noise");
        let carrier: Vec<Complex32> = noise.iter().enumerate().map(|(i, v)| Complex32::from_polar(3.0, i as f32 * 0.37) + v).collect();
        assert!(report(&carrier, FS).is_none(), "a carrier");
        for mode in [0, 1] {
            let p = crate::dvbt::synth::Params { mode, constellation: 2, hierarchy: 0, cr_hp: 1, cr_lp: 0, guard: 2, cell_id: None };
            assert!(report(&crate::dvbt::synth::signal(&p, 8.0, 0.2, 2), FS).is_none(), "DVB-T {mode}");
        }
        assert!(report(&crate::video::synth::am(FS, -2.75e6, 0.2, 625, true, 5.5, 0.0, 0.02, 1), FS).is_none(), "analogue TV");
        assert!(report(&crate::atsc::synth::signal(48e6 / 7.0, 0.2, 900.0, 0.05, 1), 48e6 / 7.0).is_none(), "ATSC");
    }
}
