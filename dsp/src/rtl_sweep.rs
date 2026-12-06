//! Software sweep for RTL-SDR (it has no hardware sweep mode): the radio retunes step by step, each IQ chunk
//! becomes an averaged spectrum (Welch, Hann window), written into a row on the same bin grid HackRF uses.
//! That way both radios feed the same detector.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

use crate::sweep::hann;

pub struct RtlSweep {
    start_hz: f64,
    bin_hz: f64,
    bins: usize,
    n: usize,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f64>,
    row: Vec<f32>,
    /// Fraction of the band taken from each step (the RTL2832U anti-alias filter rolls off the edges).
    pub usable: f64,
    /// Half-width of the notch around DC, Hz.
    pub dc_notch_hz: f64,
    /// Taken off what the next steps write, dB: a step at a lower or higher gain than the others lands on the same
    /// scale.
    pub offset_db: f32,
}

impl RtlSweep {
    pub fn new(lo_hz: f64, hi_hz: f64, bin_hz: f64, n_fft: usize) -> Self {
        let bins = ((hi_hz - lo_hz) / bin_hz).round() as usize;
        let fft = FftPlanner::new().plan_fft_forward(n_fft);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Self {
            start_hz: lo_hz,
            bin_hz,
            bins,
            n: n_fft,
            window: hann(n_fft),
            fft,
            buf: vec![Complex32::default(); n_fft],
            scratch,
            power: vec![0.0; n_fft],
            row: vec![f32::NAN; bins],
            usable: 0.8,
            dc_notch_hz: 20e3,
            offset_db: 0.0,
        }
    }

    pub fn bins(&self) -> usize {
        self.bins
    }

    pub fn bin_hz(&self) -> f64 {
        self.bin_hz
    }

    pub fn start_hz(&self) -> f64 {
        self.start_hz
    }

    /// Adds an IQ chunk (u8, centred on 127.5) recorded with the LO at `center_hz`, sampled at `fs`.
    pub fn push(&mut self, iq: &[u8], center_hz: f64, fs: f64) {
        let at = |k: usize| ((iq[2 * k] as f32 - 127.5) / 127.5, (iq[2 * k + 1] as f32 - 127.5) / 127.5);
        self.push_by(iq.len() / 2, center_hz, fs, at);
    }

    /// The same for interleaved float IQ in ±1 (radios with more than 8 bits: Airspy, Airspy HF+).
    pub fn push_f32(&mut self, iq: &[f32], center_hz: f64, fs: f64) {
        self.push_by(iq.len() / 2, center_hz, fs, |k| (iq[2 * k], iq[2 * k + 1]));
    }

    fn push_by(&mut self, samples: usize, center_hz: f64, fs: f64, at: impl Fn(usize) -> (f32, f32)) {
        let n = self.n;
        let segments = samples / n;
        if segments == 0 {
            return;
        }
        self.power.fill(0.0);
        for s in 0..segments {
            for i in 0..n {
                let (re, im) = at(s * n + i);
                self.buf[i] = Complex32::new(re * self.window[i], im * self.window[i]);
            }
            self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
            for (p, x) in self.power.iter_mut().zip(&self.buf) {
                *p += (x.norm_sqr() / (n * n) as f32) as f64;
            }
        }
        let df = fs / n as f64;
        let edge = self.usable * fs / 2.0;
        // row bins touched by this step
        let j_lo = ((center_hz - edge - self.start_hz) / self.bin_hz).floor().max(0.0) as usize;
        let j_hi = (((center_hz + edge - self.start_hz) / self.bin_hz).ceil().max(0.0) as usize).min(self.bins);
        if j_hi <= j_lo {
            return;
        }
        let mut sum = vec![0f64; j_hi - j_lo];
        let mut count = vec![0u32; j_hi - j_lo];
        for k in 0..n {
            // after the FFT bin k is offset k·df for k < n/2, (k - n)·df for the rest
            let off = if k < n / 2 { k as f64 * df } else { (k as f64 - n as f64) * df };
            if off.abs() > edge || off.abs() < self.dc_notch_hz {
                continue;
            }
            let j = ((center_hz + off - self.start_hz) / self.bin_hz).floor();
            if j < j_lo as f64 || j >= j_hi as f64 {
                continue;
            }
            let j = j as usize - j_lo;
            sum[j] += self.power[k] / segments as f64;
            count[j] += 1;
        }
        // mean of the fine bins × how many fit in a row bin = power within the row bin's width
        let per_bin = self.bin_hz / df;
        let p: Vec<Option<f64>> = sum.iter().zip(&count).map(|(s, c)| (*c > 0).then(|| s / *c as f64 * per_bin)).collect();
        for j in 0..p.len() {
            // the DC notch can leave a row bin or two empty in the middle of the step: they take their neighbours'
            // level, or every wide transmitter (DVB-T, LTE, DAB) gets a hole at each step's centre and the detector
            // cuts it into pieces one step wide
            let v = p[j].or_else(|| {
                let left = p[..j].iter().rev().find_map(|x| *x)?;
                let right = p[j + 1..].iter().find_map(|x| *x)?;
                Some((left + right) / 2.0)
            });
            if let Some(v) = v {
                self.row[j_lo + j] = (10.0 * (v + 1e-20).log10()) as f32 - self.offset_db;
            }
        }
    }

    /// Copy of the row assembled so far (a slow software sweep shows progress with it).
    pub fn snapshot(&self) -> Vec<f32> {
        self.row.clone()
    }

    /// Hands out the assembled row and starts a fresh one.
    pub fn take_row(&mut self) -> Vec<f32> {
        std::mem::replace(&mut self.row, vec![f32::NAN; self.bins])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtl_tone_lands_in_the_right_bin() {
        let (fs, step): (f64, f64) = (2.4e6, 1.8e6);
        let mut s = RtlSweep::new(430e6, 440e6, 100e3, 256);
        let tone: f64 = 433.92e6;
        let mut seed = 1u32;
        let mut f = 430e6 + step / 2.0;
        while f - step / 2.0 < 440e6 {
            let iq: Vec<u8> = (0..16384)
                .flat_map(|k| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    let r = ((seed >> 16) % 3) as f64 - 1.0;
                    let d = (tone - f) / fs;
                    let (sn, c) =
                        if d.abs() < 0.5 { (2.0 * std::f64::consts::PI * d * k as f64).sin_cos() } else { (0.0, 0.0) };
                    [(127.5 + 50.0 * c + r) as u8, (127.5 + 50.0 * sn - r) as u8]
                })
                .collect();
            s.push(&iq, f, fs);
            f += step;
        }
        let row = s.take_row();
        assert!(row.iter().all(|x| x.is_finite()), "the steps cover the whole range");
        let k = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        let f_k = 430e6 + (k as f64 + 0.5) * 100e3;
        assert!((f_k - tone).abs() <= 100e3, "peak at {f_k}");
        assert!(s.take_row().iter().all(|x| x.is_nan()), "the next row starts empty");
    }

    #[test]
    fn float_and_byte_chunks_give_the_same_row() {
        let fs = 2.4e6;
        let (mut a, mut b) = (RtlSweep::new(99e6, 101e6, 100e3, 256), RtlSweep::new(99e6, 101e6, 100e3, 256));
        let bytes: Vec<u8> = (0..8192)
            .flat_map(|k| {
                let (sn, c) = (2.0 * std::f64::consts::PI * 0.1 * k as f64).sin_cos();
                [(127.5 + 60.0 * c).round() as u8, (127.5 + 60.0 * sn).round() as u8]
            })
            .collect();
        let floats: Vec<f32> = bytes.iter().map(|&v| (v as f32 - 127.5) / 127.5).collect();
        a.push(&bytes, 100e6, fs);
        b.push_f32(&floats, 100e6, fs);
        let (ra, rb) = (a.take_row(), b.take_row());
        assert!(ra.iter().zip(&rb).all(|(x, y)| x.to_bits() == y.to_bits() || (x - y).abs() < 1e-4));
        let k = rb.iter().enumerate().max_by(|p, q| p.1.total_cmp(q.1)).unwrap().0;
        assert_eq!(k, 12, "a tone 240 kHz above 100 MHz");
    }

    #[test]
    fn no_hole_at_the_step_centre_with_fine_bins() {
        // noise as wide as the step, centre on a 25 kHz bin edge: the DC notch empties the two bins around it
        let fs = 2.4e6;
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (127.5 + ((seed >> 16) % 61) as f64 - 30.0) as u8
        };
        let bytes: Vec<u8> = (0..2 * 32768).map(|_| noise()).collect();
        let mut s = RtlSweep::new(469e6, 471e6, 25e3, 256);
        s.push(&bytes, 470e6, fs);
        let row = s.take_row();
        let mid: Vec<f32> = row[20..60].to_vec(); // 469.5–470.5 MHz
        assert!(mid.iter().all(|x| x.is_finite()), "{mid:?}");
        let mut sorted = mid.clone();
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        assert!(mid.iter().all(|x| (x - median).abs() < 3.0), "{mid:?}");
    }

    #[test]
    fn a_step_at_another_gain_lands_on_the_same_scale() {
        let fs = 2.4e6;
        let bytes: Vec<u8> = (0..8192)
            .flat_map(|k| {
                let (sn, c) = (2.0 * std::f64::consts::PI * 0.1 * k as f64).sin_cos();
                [(127.5 + 60.0 * c).round() as u8, (127.5 + 60.0 * sn).round() as u8]
            })
            .collect();
        let mut s = RtlSweep::new(99e6, 101e6, 100e3, 256);
        s.push(&bytes, 100e6, fs);
        let plain = s.take_row();
        s.offset_db = 7.0;
        s.push(&bytes, 100e6, fs);
        let lowered = s.take_row();
        for (p, l) in plain.iter().zip(&lowered).filter(|(p, _)| p.is_finite()) {
            assert!((p - l - 7.0).abs() < 1e-4, "{p} vs {l}");
        }
    }
}
