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
/// The end of a block, where the radio has settled: after a long hop the first half is still off frequency.
const SETTLED_BYTES: usize = BLOCK_BYTES / 4;
/// Two blocks (INTERLEAVED) cover this much.
const STEP_HZ: u64 = 20_000_000;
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

/// What the converter saw of one 20 MHz step, in int8 levels.
#[derive(Clone, Copy, Default)]
struct StepLevel {
    /// Sum of squares without the DC offset.
    power: f64,
    clipped: u32,
    samples: u32,
    blocks: u32,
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
    /// Taken off every level, dB: rows at different gains land on one scale.
    offset_db: f32,
    /// The gain each step is taken at: 0 the usual one, 1 and up the lower ones for loud steps.
    tiers: Vec<u8>,
    /// The gain the radio is at.
    tier: u8,
    levels: Vec<StepLevel>,
    /// True hertz per hertz of the radio, 1 + its clock error (app/src/clock.ts): the firmware tunes and labels its
    /// blocks on the radio's own scale, the row is on the true one.
    scale: f64,
}

impl SweepAssembler {
    /// `lo_mhz`..`hi_mhz` as returned by `sweep_range_mhz`, `n` from `fft_size`, `fs` = 20 MS/s.
    pub fn new(lo_mhz: u32, hi_mhz: u32, n: usize, fs: f64) -> Self {
        let bin_hz = fs / n as f64;
        let bins = (((hi_mhz - lo_mhz) as f64 * 1e6) / bin_hz).round() as usize;
        let steps = ((hi_mhz - lo_mhz) as u64 * 1_000_000).div_ceil(STEP_HZ) as usize;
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
            offset_db: 0.0,
            tiers: vec![0; steps],
            tier: 0,
            levels: vec![StepLevel::default(); steps],
            scale: 1.0,
        }
    }

    /// The radio's clock is `ppm` off: what it says is on f lies on f (1 + ppm), and goes there in the row. At 0 the
    /// row is the same as without.
    pub fn set_clock(&mut self, ppm: f64) {
        self.scale = 1.0 + ppm * 1e-6;
    }

    /// The radio starts sweeping anew at a gain `offset_db` above the scale of the rows: the usual one over the whole
    /// range (`tier` 0) or a lower one over the loud steps, whose spectra go into the row to come.
    pub fn restart(&mut self, offset_db: f32, tier: u8) {
        self.offset_db = offset_db;
        self.tier = tier;
        self.started = false;
        self.leftover.clear();
        self.levels.fill(StepLevel::default());
    }

    /// The gain (tier) each 20 MHz step is to be taken at.
    pub fn set_tiers(&mut self, tiers: &[u8]) {
        self.tiers = tiers.to_vec();
    }

    /// Every step taken at this gain has come since `restart`.
    pub fn tier_done(&self) -> bool {
        self.tiers.iter().zip(&self.levels).all(|(&t, l)| t != self.tier || l.blocks >= 2)
    }

    /// Level of each step since the last call or restart: RMS (int8 levels) and the fraction of clipped samples,
    /// in pairs; NaN for steps not received.
    pub fn take_levels(&mut self) -> Vec<f32> {
        let out = self
            .levels
            .iter()
            .flat_map(|l| {
                let n = l.samples as f64;
                if l.samples == 0 { [f32::NAN; 2] } else { [(l.power / n).sqrt() as f32, (l.clipped as f64 / n) as f32] }
            })
            .collect();
        self.levels.fill(StepLevel::default());
        out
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
        if self.tier == 0 {
            if f == self.start_hz {
                if self.started {
                    let fresh = vec![f32::NAN; self.bins];
                    self.finished = Some(std::mem::replace(&mut self.row, fresh));
                    done = 1;
                }
                self.started = true;
            }
            if !self.started {
                return done;
            }
        }
        if f > MAX_FREQ_HZ || f < self.start_hz {
            return done;
        }
        let step = ((f - self.start_hz) / STEP_HZ) as usize;
        self.measure(step, &b[BLOCK_BYTES - SETTLED_BYTES..]);
        if self.tiers.get(step).copied().unwrap_or(0) != self.tier {
            return done;
        }
        let n = self.n;
        // a loud step's spectrum stands for several rows: averaged, or its noise peaks would stay put long enough to
        // pass for signals. Otherwise the end of the block, as hackrf_sweep
        let segments = if self.tier > 0 { (SETTLED_BYTES / (2 * n)).max(1) } else { 1 };
        self.power.fill(0.0);
        for samples in b.rchunks_exact(2 * n).take(segments) {
            for i in 0..n {
                let re = samples[2 * i] as i8 as f32 / 128.0;
                let im = samples[2 * i + 1] as i8 as f32 / 128.0;
                self.buf[i] = Complex32::new(re * self.window[i], im * self.window[i]);
            }
            self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
            let scale = 1.0 / n as f32;
            for (p, x) in self.power.iter_mut().zip(&self.buf) {
                let (re, im) = (x.re * scale, x.im * scale);
                *p += re * re + im * im;
            }
        }
        for p in &mut self.power {
            *p = 10.0 * (*p / segments as f32 + 1e-20).log10() - self.offset_db;
        }
        let quarter = n / 4;
        self.place(f, 1 + (n * 5) / 8, quarter);
        self.place(f + (self.fs / 2.0) as u64, 1 + n / 8, quarter);
        done
    }

    fn measure(&mut self, step: usize, samples: &[u8]) {
        let Some(l) = self.levels.get_mut(step) else { return };
        let (mut squares, mut sum_i, mut sum_q) = (0i64, 0i64, 0i64);
        for s in samples.chunks_exact(2) {
            let (i, q) = (s[0] as i8 as i64, s[1] as i8 as i64);
            squares += i * i + q * q;
            sum_i += i;
            sum_q += q;
            l.clipped += (i >= 127 || i <= -127) as u32 + (q >= 127 || q <= -127) as u32;
        }
        let pairs = (samples.len() / 2) as f64;
        // HackRF's DC offset alone can be a few levels, as much as the noise
        l.power += squares as f64 - ((sum_i * sum_i + sum_q * sum_q) as f64) / pairs;
        l.samples += samples.len() as u32 / 2 * 2;
        l.blocks += 1;
    }

    fn place(&mut self, lo: u64, src: usize, count: usize) {
        if self.scale != 1.0 {
            return self.place_scaled(lo, src, count);
        }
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

    /// `place` for a radio whose clock is off: each bin of the row takes the bin of the block its middle falls in, so
    /// the quarters still meet without a gap. At the ends of the range the nearest bin stands for the few that the
    /// radio, tuned beside, never saw.
    fn place_scaled(&mut self, lo: u64, src: usize, count: usize) {
        let (start, bin, s) = (self.start_hz as f64, self.bin_hz, self.scale);
        let first_quarter = lo == self.start_hz;
        let last_quarter = (lo as f64 + count as f64 * bin - (start + self.bins as f64 * bin)).abs() < bin / 2.0;
        let from = if first_quarter { 0 } else { ((lo as f64 * s - start) / bin).floor().max(0.0) as usize };
        let to = if last_quarter { self.bins } else { (from + count + 2).min(self.bins) };
        for i in from..to {
            let j = (((start + (i as f64 + 0.5) * bin) / s - lo as f64) / bin).floor();
            let j = if first_quarter { j.max(0.0) } else { j };
            let j = if last_quarter { j.min(count as f64 - 1.0) } else { j };
            if j >= 0.0 && j < count as f64 {
                self.row[i] = self.power[src + j as usize];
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
    fn a_radio_whose_clock_is_off_has_its_rows_moved_onto_the_true_scale() {
        let n = fft_size(FS, 100_000.0);
        // what the radio takes for 2412.3 MHz
        let said = 2_412_300_000.0;
        let row = |ppm: Option<f64>| {
            let mut s = SweepAssembler::new(2400, 2440, n, FS);
            if let Some(ppm) = ppm {
                s.set_clock(ppm);
            }
            let mut seed = 5;
            for _ in 0..2 {
                let data: Vec<u8> = steps(2_400_000_000, 2_440_000_000).into_iter().flat_map(|f| block(f, said, &mut seed)).collect();
                s.push(&data);
            }
            (s.take_row().expect("a sweep"), s.start_hz(), s.bin_hz())
        };
        let (plain, start, bin) = row(None);
        // at 0 nothing moves, to the bit
        assert_eq!(row(Some(0.0)).0, plain);
        for ppm in [100.0, -100.0] {
            let (r, _, _) = row(Some(ppm));
            assert!(r.iter().all(|x| x.is_finite()), "{ppm} ppm: the quarters meet and the ends are filled");
            let k = r.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
            let f_k = start + (k as f64 + 0.5) * bin;
            let truth = said * (1.0 + ppm * 1e-6);
            assert!((f_k - truth).abs() < bin, "{ppm} ppm: peak at {f_k} instead of {truth}");
            assert!((f_k - said).abs() > bin, "{ppm} ppm: moved off where the radio said");
            // the row is the same spectrum, shifted
            let floor = r.iter().copied().fold(f32::INFINITY, f32::min);
            assert!(r[k] - floor > 30.0);
        }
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

    /// A pass over 2400–2440 MHz: noise of ±`amp` levels in the first step, ±`loud` in the second.
    fn pass(amp: f64, loud: f64, seed: &mut u32) -> Vec<u8> {
        let mut noise = |a: f64| {
            *seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (((*seed >> 16) as f64 / 32767.5 - 1.0) * a).round().clamp(-128.0, 127.0) as i8 as u8
        };
        steps(2_400_000_000, 2_440_000_000)
            .into_iter()
            .flat_map(|f| {
                let a = if f < 2_420_000_000 { amp } else { loud };
                let mut b: Vec<u8> = (0..BLOCK_BYTES).map(|_| noise(a)).collect();
                b[..2].copy_from_slice(&[0x7F; 2]);
                b[2..10].copy_from_slice(&f.to_le_bytes());
                b
            })
            .collect()
    }

    fn median(x: &[f32]) -> f32 {
        let mut v = x.to_vec();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn levels_show_which_step_clips() {
        let mut s = SweepAssembler::new(2400, 2440, fft_size(FS, 100_000.0), FS);
        let mut seed = 3;
        s.push(&pass(10.0, 300.0, &mut seed));
        let l = s.take_levels();
        assert_eq!(l.len(), 4);
        assert!((l[0] - 10.0 / 3f32.sqrt()).abs() < 0.2, "rms {}", l[0]);
        assert_eq!(l[1], 0.0);
        assert!(l[3] > 0.5, "clipped {}", l[3]);
        assert!(s.take_levels().iter().all(|x| x.is_nan()), "taken");
    }

    #[test]
    fn a_loud_step_comes_from_the_lower_gain() {
        let n = fft_size(FS, 100_000.0);
        let mut s = SweepAssembler::new(2400, 2440, n, FS);
        let mut seed = 5;
        s.set_tiers(&[0, 2]);
        let data = pass(10.0, 300.0, &mut seed);
        s.push(&data);
        assert_eq!(s.push(&data[..BLOCK_BYTES]), 1);
        let half = s.bins() / 2;
        let row = s.take_row().unwrap();
        assert!(row[..half].iter().all(|x| x.is_finite()) && row[half..].iter().all(|x| x.is_nan()), "without the loud step");
        // only the loud step, 20 dB down
        s.restart(-20.0, 2);
        assert!(!s.tier_done());
        let data = pass(1.0, 30.0, &mut seed);
        s.push(&data[2 * BLOCK_BYTES..3 * BLOCK_BYTES]);
        assert!(!s.tier_done(), "half of the step is still to come");
        s.push(&data[3 * BLOCK_BYTES..]);
        assert!(s.tier_done());
        // and back: the rest of the row
        s.restart(0.0, 0);
        let data = pass(10.0, 300.0, &mut seed);
        assert_eq!(s.push(&data), 0);
        assert_eq!(s.push(&data[..BLOCK_BYTES]), 1);
        let row = s.take_row().unwrap();
        assert!(row.iter().all(|x| x.is_finite()));
        // 30 levels at -20 dB is what 300 would be: 29.5 dB over the quiet step's 10
        let d = median(&row[half..]) - median(&row[..half]);
        assert!((d - 29.5).abs() < 2.5, "{d} dB between the steps");
        // averaged: smoother than one FFT
        let spread = |x: &[f32]| x.iter().fold(f32::MIN, |a, &v| a.max(v)) - median(x);
        assert!(spread(&row[half + 1..]) < 5.0 && spread(&row[..half]) > 6.0, "{} {}", spread(&row[half + 1..]), spread(&row[..half]));
    }

    #[test]
    fn a_lower_gain_at_the_bottom_of_the_range_makes_no_row() {
        let mut s = SweepAssembler::new(2400, 2440, fft_size(FS, 100_000.0), FS);
        let mut seed = 9;
        s.set_tiers(&[1, 0]);
        s.restart(-12.0, 1);
        let data = pass(30.0, 30.0, &mut seed);
        for _ in 0..3 {
            assert_eq!(s.push(&data[..2 * BLOCK_BYTES]), 0);
        }
        assert!(s.tier_done());
    }
}
