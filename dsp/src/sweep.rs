//! Assembles sweeps from HackRF's RX_SWEEP mode, the same way `hackrf_sweep` does.
//!
//! In sweep mode the firmware retunes across the ranges and sends 16384-byte blocks. Each block starts with a
//! header 0x7F 0x7F + the step frequency (u64 LE, Hz); samples are int8 I/Q. The LO sits at f + offset (7.5 MHz),
//! and in INTERLEAVED style the steps alternate +5 and +15 MHz. Each block yields two quarters of the spectrum
//! away from the DC spike: [f, f + fs/4) and [f + fs/2, f + 3fs/4), using the same bin indices as hackrf_sweep.

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

pub const BLOCK_BYTES: usize = 16384;
/// HackRF tops out at 7250 MHz; hackrf_sweep skips steps above that.
const MAX_FREQ_HZ: u64 = 7_250_000_000;

/// FFT size for a requested bin width, as in hackrf_sweep: in INTERLEAVED mode the bin count must be 8k + 4
/// so the spectrum quarters land on whole bins.
pub fn fft_size(fs: f64, bin_hz: f64) -> usize {
    let mut n = ((fs / bin_hz) as usize).clamp(4, 8180);
    while (n + 4) % 8 != 0 {
        n += 1;
    }
    n.min(8180)
}

/// Sweep range rounded like hackrf_sweep: the upper edge is the lower edge plus a whole number of 20 MHz steps.
pub fn sweep_range_mhz(lo_mhz: u32, hi_mhz: u32, step_mhz: u32) -> (u32, u32) {
    let steps = hi_mhz.saturating_sub(lo_mhz).div_ceil(step_mhz).max(1);
    (lo_mhz, lo_mhz + steps * step_mhz)
}

pub struct SweepAssembler {
    n: usize,
    fs: f64,
    start_hz: u64,
    bin_hz: f64,
    bins: usize,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex32>,
    scratch: Vec<Complex32>,
    power: Vec<f32>,
    row: Vec<f32>,
    finished: Option<Vec<f32>>,
    started: bool,
    leftover: Vec<u8>,
    blocks: u64,
}

impl SweepAssembler {
    /// `lo_mhz`..`hi_mhz` as returned by `sweep_range_mhz`, `n` from `fft_size`, `fs` = 20 MS/s.
    pub fn new(lo_mhz: u32, hi_mhz: u32, n: usize, fs: f64) -> Self {
        let bin_hz = fs / n as f64;
        let bins = (((hi_mhz - lo_mhz) as f64 * 1e6) / bin_hz).round() as usize;
        let window = hann(n);
        let fft = FftPlanner::new().plan_fft_forward(n);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        Self {
            n,
            fs,
            start_hz: lo_mhz as u64 * 1_000_000,
            bin_hz,
            bins,
            window,
            fft,
            buf: vec![Complex32::default(); n],
            scratch,
            power: vec![0.0; n],
            row: vec![f32::NAN; bins],
            finished: None,
            started: false,
            leftover: Vec::new(),
            blocks: 0,
        }
    }

    pub fn bins(&self) -> usize {
        self.bins
    }

    pub fn bin_hz(&self) -> f64 {
        self.bin_hz
    }

    /// Lower edge of the first bin, Hz.
    pub fn start_hz(&self) -> f64 {
        self.start_hz as f64
    }

    /// Blocks with a valid header received so far (for throughput stats).
    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Takes raw data from a USB transfer. Returns how many sweeps finished in this chunk;
    /// `take_row` hands out the most recent one.
    pub fn push(&mut self, data: &[u8]) -> usize {
        let mut done = 0;
        if self.leftover.is_empty() {
            let whole = data.len() / BLOCK_BYTES * BLOCK_BYTES;
            for block in data[..whole].chunks_exact(BLOCK_BYTES) {
                done += self.block(block);
            }
            self.leftover.extend_from_slice(&data[whole..]);
        } else {
            // a short transfer split a block: join it with the previous remainder
            let mut all = std::mem::take(&mut self.leftover);
            all.extend_from_slice(data);
            let whole = all.len() / BLOCK_BYTES * BLOCK_BYTES;
            for block in all[..whole].chunks_exact(BLOCK_BYTES) {
                done += self.block(block);
            }
            self.leftover.extend_from_slice(&all[whole..]);
        }
        done
    }

    pub fn take_row(&mut self) -> Option<Vec<f32>> {
        self.finished.take()
    }

    fn block(&mut self, b: &[u8]) -> usize {
        if b[0] != 0x7F || b[1] != 0x7F {
            return 0;
        }
        self.blocks += 1;
        let f = u64::from_le_bytes(b[2..10].try_into().unwrap());
        let mut done = 0;
        if f == self.start_hz {
            if self.started {
                let fresh = vec![f32::NAN; self.bins];
                self.finished = Some(std::mem::replace(&mut self.row, fresh));
                done = 1;
            }
            self.started = true;
        }
        if !self.started || f > MAX_FREQ_HZ {
            return done;
        }
        let n = self.n;
        let samples = &b[BLOCK_BYTES - 2 * n..];
        for i in 0..n {
            let re = samples[2 * i] as i8 as f32 / 128.0;
            let im = samples[2 * i + 1] as i8 as f32 / 128.0;
            self.buf[i] = Complex32::new(re * self.window[i], im * self.window[i]);
        }
        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let scale = 1.0 / n as f32;
        for (p, x) in self.power.iter_mut().zip(&self.buf) {
            let (re, im) = (x.re * scale, x.im * scale);
            *p = 10.0 * (re * re + im * im + 1e-20).log10();
        }
        let quarter = n / 4;
        self.place(f, 1 + (n * 5) / 8, quarter);
        self.place(f + (self.fs / 2.0) as u64, 1 + n / 8, quarter);
        done
    }

    fn place(&mut self, lo: u64, src: usize, count: usize) {
        let i0 = ((lo as f64 - self.start_hz as f64) / self.bin_hz).round();
        if i0 < 0.0 {
            return;
        }
        let i0 = i0 as usize;
        for i in 0..count {
            if i0 + i < self.bins {
                self.row[i0 + i] = self.power[src + i];
            }
        }
    }
}

/// Hann window as in hackrf_sweep: 0.5 (1 - cos(2πi / (n - 1))).
pub(crate) fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| (0.5 * (1.0 - (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos())) as f32)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: f64 = 20e6;

    /// A sweep block with a tone at absolute `tone_hz`, LO at f + 7.5 MHz.
    fn block(f: u64, tone_hz: f64, seed: &mut u32) -> Vec<u8> {
        let mut b = vec![0u8; BLOCK_BYTES];
        b[0] = 0x7F;
        b[1] = 0x7F;
        b[2..10].copy_from_slice(&f.to_le_bytes());
        let lo = f as f64 + 7.5e6;
        let df = (tone_hz - lo) / FS;
        for k in 0..(BLOCK_BYTES - 10) / 2 {
            *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let r = ((*seed >> 16) % 5) as f64 - 2.0;
            let (s, c) = (2.0 * std::f64::consts::PI * df * k as f64).sin_cos();
            let (i, q) = if df.abs() < 0.5 { (60.0 * c + r, 60.0 * s - r) } else { (r, -r) };
            b[10 + 2 * k] = (i.round() as i8) as u8;
            b[11 + 2 * k] = (q.round() as i8) as u8;
        }
        b
    }

    /// INTERLEAVED step order: f, f+5, f+20, f+25, ...
    fn steps(lo: u64, hi: u64) -> Vec<u64> {
        let mut v = Vec::new();
        let mut f = lo;
        while f < hi {
            v.push(f);
            v.push(f + 5_000_000);
            f += 20_000_000;
        }
        v
    }

    #[test]
    fn sizes_match_hackrf_sweep() {
        assert_eq!(fft_size(FS, 100_000.0), 204); // 98039 Hz bins, as in the README scans
        assert_eq!(fft_size(FS, 1_000_000.0), 20);
        assert_eq!(sweep_range_mhz(1, 6000, 20), (1, 6001));
    }

    #[test]
    fn tone_lands_in_the_right_bin_and_sweeps_are_counted() {
        let n = fft_size(FS, 100_000.0);
        let mut s = SweepAssembler::new(2400, 2440, n, FS);
        let tone = 2_412_300_000.0;
        let mut seed = 1;
        let mut done = 0;
        for _ in 0..3 {
            let data: Vec<u8> =
                steps(2_400_000_000, 2_440_000_000).into_iter().flat_map(|f| block(f, tone, &mut seed)).collect();
            done += s.push(&data);
        }
        // the range start shows up three times: the first starts a sweep, the next two close one each
        assert_eq!(done, 2);
        let row = s.take_row().expect("a sweep");
        assert_eq!(row.len(), s.bins());
        assert!(row.iter().all(|x| x.is_finite()), "every bin of the range is filled");
        let k = row.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        let f_k = s.start_hz() + (k as f64 + 0.5) * s.bin_hz();
        assert!((f_k - tone).abs() < s.bin_hz(), "peak at {f_k} instead of {tone}");
        let floor = row.iter().copied().fold(f32::INFINITY, f32::min);
        assert!(row[k] - floor > 30.0, "tone well above the noise");
    }

    #[test]
    fn short_transfers_do_not_lose_blocks() {
        let n = fft_size(FS, 100_000.0);
        let mut a = SweepAssembler::new(2400, 2440, n, FS);
        let mut b = SweepAssembler::new(2400, 2440, n, FS);
        let mut seed = 7;
        let data: Vec<u8> = steps(2_400_000_000, 2_440_000_000)
            .into_iter()
            .chain([2_400_000_000])
            .flat_map(|f| block(f, 2_431_000_000.0, &mut seed))
            .collect();
        assert_eq!(a.push(&data), 1);
        let mut done = 0;
        for chunk in data.chunks(5000) {
            done += b.push(chunk);
        }
        assert_eq!(done, 1);
        assert_eq!(a.take_row(), b.take_row());
    }
}
