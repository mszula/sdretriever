//! Signal detection over sweeps.
//!
//! We keep a ring of the last N sweeps (dB as u16 in 1/256 dB
//! steps, 60k bins × 120 sweeps is 14 MB) and the analysis runs on whatever is in the ring.

use serde::Serialize;

const DB_MIN: f32 = -130.0;
const MISSING: u16 = u16::MAX;

fn quantize(db: f32) -> u16 {
    if db.is_finite() { ((db - DB_MIN) * 256.0).round().clamp(0.0, (MISSING - 1) as f32) as u16 } else { MISSING }
}

fn dequantize(q: u16) -> f32 {
    if q == MISSING { f32::NAN } else { q as f32 / 256.0 + DB_MIN }
}

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Continuous,
    Intermittent,
    Bursts,
}

#[derive(Serialize, Clone, Debug)]
pub struct Signal {
    /// Peak frequency, Hz.
    pub freq: f64,
    pub freq_lo: f64,
    pub freq_hi: f64,
    /// Maximum above the local noise floor, dB.
    pub peak_db: f32,
    /// Mean above the floor (highest in the group), dB.
    pub mean_db: f32,
    /// Fraction of sweeps in which the signal was > 8 dB above the floor.
    pub activity: f32,
    pub kind: Kind,
    /// Sweeps with a jump > 15 dB above the bin's median (bursts).
    pub bursts: u32,
    /// Sweeps in the analysis.
    pub sweeps: u32,
    /// Peak level in dB (uncalibrated, as in hackrf_sweep).
    pub level_db: f32,
    /// Narrow steady line at a multiple of 10 MHz: most likely a HackRF clock harmonic.
    pub clock_spur: bool,
    /// A narrow line that never pauses and stands alone, as a bare carrier does and as what a radio makes itself does. A
    /// capture tuned elsewhere tells them apart (`features::Steady`): the radio's own moves with its tuning.
    pub line: bool,
}

/// What surrounds a line: this far on either side of it.
pub const AROUND_HZ: f64 = 1e6;
/// A line stands this far over what surrounds it.
const LINE_DB: f32 = 8.0;

pub struct Analysis {
    pub mean: Vec<f32>,
    pub max: Vec<f32>,
    pub floor: Vec<f32>,
    pub signals: Vec<Signal>,
    pub sweeps: usize,
}

pub struct Detector {
    bins: usize,
    start_hz: f64,
    bin_hz: f64,
    capacity: usize,
    ring: Vec<u16>,
    next: usize,
    filled: usize,
    baseline: Option<Vec<f32>>,
}

impl Detector {
    /// `start_hz` is the lower edge of the first bin, `bin_hz` the bin width.
    pub fn new(bins: usize, start_hz: f64, bin_hz: f64, capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            bins,
            start_hz,
            bin_hz,
            capacity,
            ring: vec![MISSING; bins * capacity],
            next: 0,
            filled: 0,
            baseline: None,
        }
    }

    /// The radio's own fingerprint: mean level per bin recorded with the antenna off, at the same gains and grid.
    /// HackRF makes its own lines (clock harmonics, mixing products); with a fingerprint each bin's floor becomes
    /// the higher of the environment floor and the fingerprint, so those lines stop counting as signals, while a
    /// real transmitter sitting on one still shows once it rises above it.
    pub fn set_baseline(&mut self, mean_db: &[f32]) {
        let mut b = vec![f32::NAN; self.bins];
        for (d, &v) in b.iter_mut().zip(mean_db) {
            *d = v;
        }
        self.baseline = Some(b);
    }

    pub fn clear_baseline(&mut self) {
        self.baseline = None;
    }

    pub fn has_baseline(&self) -> bool {
        self.baseline.is_some()
    }

    pub fn sweeps(&self) -> usize {
        self.filled
    }

    pub fn clear(&mut self) {
        self.ring.fill(MISSING);
        self.next = 0;
        self.filled = 0;
    }

    pub fn push(&mut self, row: &[f32]) {
        let slot = &mut self.ring[self.next * self.bins..(self.next + 1) * self.bins];
        for (q, &v) in slot.iter_mut().zip(row.iter().chain(std::iter::repeat(&f32::NAN))) {
            *q = quantize(v);
        }
        self.next = (self.next + 1) % self.capacity;
        self.filled = (self.filled + 1).min(self.capacity);
    }

    fn column(&self, j: usize, out: &mut Vec<f32>) {
        out.clear();
        for r in 0..self.filled {
            let x = dequantize(self.ring[r * self.bins + j]);
            if x.is_finite() {
                out.push(x);
            }
        }
    }

    pub fn analyze(&self) -> Analysis {
        let (b, n) = (self.bins, self.filled);
        let mut mean = vec![f32::NAN; b];
        let mut max = vec![f32::NAN; b];
        let mut median_db = vec![f32::NAN; b];
        let mut col = Vec::with_capacity(n);
        for j in 0..b {
            self.column(j, &mut col);
            if col.is_empty() {
                continue;
            }
            let lin: f64 = col.iter().map(|&x| 10f64.powf(x as f64 / 10.0)).sum::<f64>() / col.len() as f64;
            mean[j] = (10.0 * lin.log10()) as f32;
            max[j] = col.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            median_db[j] = median(&mut col);
        }
        let mut floor = noise_floor(&mean, self.bin_hz);
        if let Some(base) = &self.baseline {
            for (f, &b) in floor.iter_mut().zip(base) {
                if b > *f {
                    *f = b;
                }
            }
        }

        let mut activity = vec![0f32; b];
        let mut bursts = vec![0u32; b];
        let mut steady = vec![false; b];
        let mut active = vec![false; b];
        // which sweeps each bin clearly stood out in (bit r = ring row r): bins of one transmitter light up
        // together; 15 dB, as a burst, so that noise flickering around a weak signal's edge does not count
        let mut pattern = vec![0u128; b];
        for (j, pat) in pattern.iter_mut().enumerate() {
            for r in 0..self.filled {
                let x = dequantize(self.ring[r * self.bins + j]);
                if x - floor[j] > 15.0 {
                    *pat |= 1u128 << (r % 128);
                }
            }
        }
        for j in 0..b {
            self.column(j, &mut col);
            let above = col.iter().filter(|&&x| x - floor[j] > 8.0).count();
            activity[j] = if n > 0 { above as f32 / n as f32 } else { 0.0 };
            // "> 15 dB above the bin's median" alone does not make a burst. With few sweeps that median is
            // noisy and single-FFT noise is exponential, so a few noise bins per sweep passed. The burst must also
            // clear the local floor (from 50 MHz of bins, so stable) by the same margin.
            bursts[j] = col.iter().filter(|&&x| x - median_db[j] > 15.0 && x - floor[j] > 15.0).count() as u32;
            steady[j] = mean[j] - floor[j] > 6.0;
            active[j] = steady[j] || bursts[j] >= 1;
        }

        // groups of neighbouring active bins (gaps up to 2 bins)
        let mut groups = Vec::new();
        let mut current: Option<(usize, usize)> = None;
        for (i, _) in active.iter().enumerate().filter(|(_, a)| **a) {
            current = match current {
                Some((s, p)) if i - p <= 3 => Some((s, i)),
                Some(g) => {
                    groups.push(g);
                    Some((i, i))
                }
                None => Some((i, i)),
            };
        }
        groups.extend(current);
        // a crowded band (FM, many carriers side by side) joins into one wide group: split it into transmitters
        let profile: Vec<f32> =
            (0..b).map(|i| if (mean[i] - floor[i]).is_finite() { mean[i] - floor[i] } else { f32::NEG_INFINITY }).collect();
        let groups: Vec<(usize, usize)> = groups
            .into_iter()
            .flat_map(|g| {
                // a group that is never on for long is split by which sweeps its bins lit up in; its level
                // profile comes from a handful of bursts and is too ragged for valleys to mean anything
                // (only with strong bursts: a weak group's patterns are mostly noise at the threshold)
                let strong = (g.0..=g.1).any(|i| max[i] - floor[i] >= 25.0);
                let bursty = strong && (g.0..=g.1).all(|i| activity[i] < 0.6);
                if bursty { split_bursty(g, &profile, &pattern) } else { split_group(g, &profile, self.bin_hz) }
            })
            .collect();

        let freq = |i: usize| self.start_hz + (i as f64 + 0.5) * self.bin_hz;
        let nanmax = |it: &mut dyn Iterator<Item = f32>| it.filter(|x| x.is_finite()).fold(f32::NAN, f32::max);
        let mut signals: Vec<Signal> = groups
            .into_iter()
            .map(|(a, z)| {
                // first bin holding the maximum, like np.nanargmax
                let k = (a..=z)
                    .filter(|&i| max[i].is_finite())
                    .fold(None, |m: Option<usize>, i| match m {
                        Some(j) if max[j] >= max[i] => Some(j),
                        _ => Some(i),
                    })
                    .unwrap_or(a);
                let mean_above = nanmax(&mut (a..=z).map(|i| mean[i] - floor[i]));
                let act = nanmax(&mut (a..=z).map(|i| activity[i]));
                let kind = if !(a..=z).any(|i| steady[i]) {
                    Kind::Bursts
                } else if act >= 0.9 {
                    Kind::Continuous
                } else {
                    Kind::Intermittent
                };
                let fm = freq(k) / 1e6;
                let narrow = freq(z) - freq(a) <= 0.8e6;
                let clock_spur = narrow && (fm - (fm / 10.0).round() * 10.0).abs() < 0.15 && act >= 0.9;
                let line = narrow && act >= 0.98 && {
                    let reach = (AROUND_HZ / self.bin_hz) as usize;
                    // the bins next to it hold its skirts
                    let sides = (a.saturating_sub(reach + 1)..a.saturating_sub(1)).chain(z + 2..(z + 2 + reach).min(b));
                    let mut around: Vec<f32> = sides.map(|i| mean[i]).filter(|x| x.is_finite()).collect();
                    let top = nanmax(&mut (a..=z).map(|i| mean[i]));
                    around.len() >= 6 && top - median(&mut around) >= LINE_DB
                };
                Signal {
                    freq: freq(k),
                    freq_lo: freq(a) - self.bin_hz / 2.0,
                    freq_hi: freq(z) + self.bin_hz / 2.0,
                    peak_db: max[k] - floor[k],
                    mean_db: mean_above,
                    activity: act,
                    kind,
                    bursts: (a..=z).map(|i| bursts[i]).max().unwrap_or(0),
                    sweeps: n as u32,
                    level_db: max[k],
                    clock_spur,
                    line,
                }
            })
            .collect();
        signals.sort_by(|x, y| y.peak_db.partial_cmp(&x.peak_db).unwrap_or(std::cmp::Ordering::Equal));
        Analysis { mean, max, floor, signals, sweeps: n }
    }
}

/// Splits a group of active bins into separate transmitters. First at valleys at least `VALLEY_DB` below both
/// neighbouring peaks; then each part goes to `carve`, which takes out narrow peaks standing well above the part
/// and keeps the core of the rest. A strong station so stops borrowing the width of the weak humps next to it,
/// while a flat OFDM block (ripple of a few dB) stays whole.
fn split_group((a, z): (usize, usize), p: &[f32], bin_hz: f64) -> Vec<(usize, usize)> {
    const VALLEY_DB: f32 = 8.0;
    if z - a < 4 {
        return vec![(a, z)];
    }
    let peaks: Vec<usize> =
        (a..=z).filter(|&i| (i == a || p[i] >= p[i - 1]) && (i == z || p[i] > p[i + 1])).collect();
    let mut cuts = Vec::new();
    if let Some(&first) = peaks.first() {
        let mut cur = first;
        for &q in &peaks[1..] {
            let (vi, v) = (cur..=q).map(|i| (i, p[i])).fold((cur, f32::INFINITY), |m, x| if x.1 < m.1 { x } else { m });
            if p[cur].min(p[q]) - v >= VALLEY_DB {
                cuts.push(vi);
                cur = q;
            } else if p[q] > p[cur] {
                cur = q;
            }
        }
    }
    let mut parts = Vec::new();
    let mut start = a;
    for c in cuts {
        if c > start {
            parts.push((start, c - 1));
        }
        start = c + 1;
    }
    if start <= z {
        parts.push((start, z));
    }
    let mut out = Vec::new();
    for part in parts {
        carve(part, p, bin_hz, &mut out);
    }
    out
}

/// One part of a group as transmitters. A narrow peak standing clear of its shoulders (the level half a channel,
/// `SHARP_MAX_HZ / 2`, away on either side) comes out on its own: an FM station on a hump of weaker ones, too
/// shallow a valley for a cut (an RTL stick hears the band like that, the station clear only at fine bins). Clear
/// means `SHARP_DB`, or more where the part is ragged (a noisy single-FFT row): five times the median step between
/// neighbouring bins, so the ripple of an OFDM block or noise does not pass. What is left on either side is looked
/// at again.
/// Otherwise the part keeps its core, the bins within `CORE_DB` of its peak, and the edges beside the core become
/// groups of their own. Scraps narrower than `SCRAP_HZ` beside a core (a station's skirts at fine bins) stay with it.
fn carve((s, e): (usize, usize), p: &[f32], bin_hz: f64, out: &mut Vec<(usize, usize)>) {
    const CORE_DB: f32 = 10.0;
    const SHARP_DB: f32 = 2.5;
    /// A broadcast FM channel and a little.
    const SHARP_MAX_HZ: f64 = 300e3;
    const SCRAP_HZ: f64 = 100e3;
    let hz = |lo: usize, hi: usize| (hi + 1 - lo) as f64 * bin_hz;
    let k = (s..=e).fold(s, |m, i| if p[i] > p[m] { i } else { m });
    // the peak against the level half a channel away on either side; its core down both slopes while they fall
    let narrow = || {
        let reach = ((SHARP_MAX_HZ / 2.0 / bin_hz) as usize).max(1);
        if hz(s, e) <= 2.0 * SHARP_MAX_HZ {
            return None;
        }
        let mut steps: Vec<f32> = p[s..e].iter().zip(&p[s + 1..=e]).map(|(x, y)| (y - x).abs()).filter(|d| d.is_finite()).collect();
        if steps.is_empty() {
            return None;
        }
        let need = SHARP_DB.max(5.0 * median(&mut steps));
        let shoulder = p[k.saturating_sub(reach).max(s)].max(p[(k + reach).min(e)]);
        let mut lo = k;
        while lo > s && k - lo < reach && p[lo - 1] < p[lo] {
            lo -= 1;
        }
        let mut hi = k;
        while hi < e && hi - k < reach && p[hi + 1] < p[hi] {
            hi += 1;
        }
        (p[k] - shoulder >= need).then_some((lo, hi))
    };
    let core = || {
        let edge = p[k] - CORE_DB;
        let mut lo = k;
        while lo > s && p[lo - 1] >= edge {
            lo -= 1;
        }
        let mut hi = k;
        while hi < e && p[hi + 1] >= edge {
            hi += 1;
        }
        (lo, hi)
    };
    let found = narrow();
    let sharp = found.is_some();
    let (mut lo, mut hi) = found.unwrap_or_else(core);
    if lo > s && hz(s, lo - 1) < SCRAP_HZ {
        lo = s;
    }
    if hi < e && hz(hi + 1, e) < SCRAP_HZ {
        hi = e;
    }
    if lo > s {
        if sharp { carve((s, lo - 1), p, bin_hz, out) } else { out.push((s, lo - 1)) }
    }
    out.push((lo, hi));
    if hi < e {
        if sharp { carve((hi + 1, e), p, bin_hz, out) } else { out.push((hi + 1, e)) }
    }
}

/// Splits a group of bursty bins into transmitters by co-activity: walking up in frequency, a bin stays with the
/// current transmitter when most of the sweeps it lit up in are that transmitter's sweeps; a bin with its own
/// sweeps starts the next one. Inside each transmitter a narrow spike well above its typical level (a Bluetooth
/// advertising channel inside a Wi-Fi channel) is reported on its own as well, without cutting the wide one.
fn split_bursty((a, z): (usize, usize), p: &[f32], pat: &[u128]) -> Vec<(usize, usize)> {
    const SPIKE_DB: f32 = 12.0;
    const SPIKE_MAX_BINS: usize = 25;
    let mut clusters: Vec<(usize, usize)> = Vec::new();
    let (mut start, mut counts) = (a, [0u16; 128]);
    let mut members = 0u16;
    let majority = |counts: &[u16; 128], members: u16| -> u128 {
        let need = ((members as f32 * 0.3).ceil() as u16).max(1);
        (0..128).filter(|&r| counts[r] >= need).fold(0u128, |m, r| m | 1u128 << r)
    };
    for i in a..=z {
        let own = pat[i];
        if members >= 3 && own.count_ones() >= 2 {
            let m = majority(&counts, members);
            if ((own & m).count_ones() as f32) < 0.5 * own.count_ones() as f32 {
                clusters.push((start, i - 1));
                start = i;
                counts = [0; 128];
                members = 0;
            }
        }
        for (r, c) in counts.iter_mut().enumerate() {
            if own >> r & 1 == 1 {
                *c += 1;
            }
        }
        members += 1;
    }
    clusters.push((start, z));
    // neighbours with the same sweeps are one transmitter after all (a spike inside it with sweeps of its own
    // makes the walk start a new cluster)
    let mark = |(s, e): (usize, usize)| -> u128 {
        let mut c = [0u16; 128];
        for &q in &pat[s..=e] {
            for (r, n) in c.iter_mut().enumerate() {
                if q >> r & 1 == 1 {
                    *n += 1;
                }
            }
        }
        majority(&c, (e - s + 1) as u16)
    };
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for c in clusters {
        if let Some(last) = merged.last_mut() {
            let (m1, m2) = (mark(*last), mark(c));
            let small = m1.count_ones().min(m2.count_ones());
            if small > 0 && (m1 & m2).count_ones() as f32 >= 0.5 * small as f32 {
                last.1 = c.1;
                continue;
            }
        }
        merged.push(c);
    }
    let mut out = Vec::new();
    for (s, e) in merged {
        out.push((s, e));
        if e - s < 2 * SPIKE_MAX_BINS {
            continue;
        }
        let mut v: Vec<f32> = (s..=e).map(|i| p[i]).filter(|x| x.is_finite()).collect();
        if v.is_empty() {
            continue;
        }
        let typical = median(&mut v);
        let mut i = s;
        while i <= e {
            if p[i] >= typical + SPIKE_DB {
                let lo = i;
                while i < e && p[i + 1] >= typical + SPIKE_DB {
                    i += 1;
                }
                if i - lo < SPIKE_MAX_BINS {
                    out.push((lo, i));
                }
            }
            i += 1;
        }
    }
    out
}

/// Median like np.nanmedian (mean of the two middle values for even counts). Reorders `v`.
fn median(v: &mut [f32]) -> f32 {
    let m = v.len();
    let (_, &mut upper, _) = v.select_nth_unstable_by(m / 2, f32::total_cmp);
    if m % 2 == 1 {
        upper
    } else {
        let lower = v[..m / 2].iter().copied().fold(f32::NEG_INFINITY, f32::max);
        (lower + upper) / 2.0
    }
}

/// Percentile with linear interpolation like np.nanpercentile. Reorders `v`; empty → NaN.
fn percentile(v: &mut [f32], p: f64) -> f32 {
    let m = v.len();
    if m == 0 {
        return f32::NAN;
    }
    let pos = p / 100.0 * (m - 1) as f64;
    let lo = pos.floor() as usize;
    let (_, &mut a, right) = v.select_nth_unstable_by(lo, f32::total_cmp);
    let b = if pos > lo as f64 { right.iter().copied().fold(f32::INFINITY, f32::min) } else { a };
    a + (b - a) * (pos - lo as f64) as f32
}

/// Noise floor: 10th percentile of the mean in a 50 MHz window, every 1 MHz, linearly interpolated.
pub fn noise_floor(mean: &[f32], bin_hz: f64) -> Vec<f32> {
    let len = mean.len();
    if len == 0 {
        return Vec::new();
    }
    let window = ((50e6 / bin_hz) as usize).max(32);
    let stride = ((1e6 / bin_hz) as usize).max(1);
    let left = window / 2;
    let mut points = Vec::new();
    let mut buf = Vec::with_capacity(window);
    for s in (0..len).step_by(stride) {
        buf.clear();
        for t in 0..window {
            let x = mean[(s + t).saturating_sub(left).min(len - 1)];
            if x.is_finite() {
                buf.push(x);
            }
        }
        points.push((s, percentile(&mut buf, 10.0)));
    }
    (0..len)
        .map(|j| {
            let p = points.partition_point(|&(x, _)| x <= j);
            if p == 0 {
                points[0].1
            } else if p == points.len() {
                points[p - 1].1
            } else {
                let ((x0, y0), (x1, y1)) = (points[p - 1], points[p]);
                y0 + (y1 - y0) * (j - x0) as f32 / (x1 - x0) as f32
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rng(u32);
    impl Rng {
        fn noise(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
            ((self.0 >> 16) % 1000) as f32 / 500.0 - 1.0
        }
    }

    #[test]
    fn percentile_and_median_match_numpy() {
        let mut v = vec![5.0, 1.0, 4.0, 2.0, 3.0];
        assert_eq!(percentile(&mut v, 10.0), 1.4); // np.percentile([1..5], 10) == 1.4
        let mut v = vec![4.0, 1.0, 3.0, 2.0];
        assert_eq!(median(&mut v), 2.5);
    }

    #[test]
    fn finds_continuous_bursts_and_clock_spur() {
        // 100 MHz from 50 MHz in 100 kHz bins; floor -80 dB with ±1 dB noise
        let (bins, start, bin_hz) = (1000usize, 50e6, 100e3);
        let mut d = Detector::new(bins, start, bin_hz, 40);
        let mut rng = Rng(3);
        for r in 0..40 {
            let mut x: Vec<f32> = (0..bins).map(|_| -80.0 + rng.noise()).collect();
            for v in &mut x[300..311] {
                *v = -50.0; // station 80.0-81.1 MHz, always on
            }
            if r == 17 {
                for v in &mut x[600..603] {
                    *v = -62.0; // one burst: the mean rises by ~4 dB, so not steady
                }
            }
            x[500] = -60.0; // 100.05 MHz: narrow steady line next to a multiple of 10 MHz
            d.push(&x);
        }
        let a = d.analyze();
        assert_eq!(a.sweeps, 40);
        let s = &a.signals;
        assert_eq!(s.len(), 3, "{s:#?}");
        let station = s.iter().find(|x| (x.freq - 80.5e6).abs() < 1e6).unwrap();
        assert_eq!(station.kind, Kind::Continuous);
        assert!((station.peak_db - 30.0).abs() < 1.5);
        assert!((station.freq_lo - 80.0e6).abs() < 1.0 && (station.freq_hi - 81.1e6).abs() < 1.0);
        let burst = s.iter().find(|x| (x.freq - 110.1e6).abs() < 0.3e6).unwrap();
        assert_eq!(burst.kind, Kind::Bursts);
        assert_eq!(burst.bursts, 1);
        let spur = s.iter().find(|x| (x.freq - 100.05e6).abs() < 0.1e6).unwrap();
        assert!(spur.clock_spur && !station.clock_spur && !burst.clock_spur);
    }

    #[test]
    fn a_line_stands_alone_and_never_pauses() {
        let (bins, start, bin_hz) = (1000usize, 5100e6, 100e3);
        let mut d = Detector::new(bins, start, bin_hz, 60);
        let mut rng = Rng(4);
        for r in 0..60 {
            let mut x: Vec<f32> = (0..bins).map(|_| -80.0 + rng.noise()).collect();
            // a line and its skirts; one that pauses; a block of 4 MHz with a peak on it, no line of its own
            (x[611], x[612], x[613]) = (-66.0, -55.0, -66.0);
            if r % 12 != 0 {
                x[333] = -55.0;
            }
            x[800..840].fill(-60.0);
            x[820] = -55.0;
            d.push(&x);
        }
        let a = d.analyze();
        let lines: Vec<f64> = a.signals.iter().filter(|s| s.line).map(|s| s.freq).collect();
        assert_eq!(lines, [5161.25e6], "{:#?}", a.signals);
        assert!(a.signals.len() >= 3 && a.signals.iter().all(|s| !s.clock_spur));
    }

    /// A Wi-Fi channel caught in a few sweeps: all its bins light up together, each with the scatter of a single
    /// FFT (±6 dB), so its mean profile is ragged. It must stay one signal, and a neighbour with its own sweeps
    /// must stay apart.
    #[test]
    fn bursty_wide_channel_stays_whole_and_its_neighbour_apart() {
        let (bins, start, bin_hz) = (1000usize, 2400e6, 100e3);
        let mut d = Detector::new(bins, start, bin_hz, 64);
        let mut seed = 7u64;
        let mut u = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 40) as f32 / (1u64 << 24) as f32).max(1e-6)
        };
        for r in 0..64 {
            let mut x: Vec<f32> = (0..bins).map(|_| -90.0 + 10.0 * (-(u().ln())).log10()).collect();
            // channel A, 2412–2430 MHz: on in sweeps 5, 20, 33, 51
            if [5, 20, 33, 51].contains(&r) {
                for v in &mut x[120..300] {
                    *v = -50.0 + 10.0 * (-(u().ln())).log10();
                }
            }
            // channel B right next to it, 2431–2448 MHz: its own sweeps
            if [9, 27, 44, 60].contains(&r) {
                for v in &mut x[310..480] {
                    *v = -55.0 + 10.0 * (-(u().ln())).log10();
                }
            }
            d.push(&x);
        }
        let a = d.analyze();
        let wide: Vec<_> = a.signals.iter().filter(|s| s.freq_hi - s.freq_lo > 5e6).collect();
        assert_eq!(wide.len(), 2, "{:#?}", a.signals);
        let mut w: Vec<(f64, f64)> = wide.iter().map(|s| (s.freq_lo / 1e6, s.freq_hi / 1e6)).collect();
        w.sort_by(|p, q| p.0.total_cmp(&q.0));
        assert!((w[0].0 - 2412.0).abs() < 1.0 && (w[0].1 - 2430.0).abs() < 1.0, "{w:?}");
        assert!((w[1].0 - 2431.0).abs() < 1.0 && (w[1].1 - 2448.0).abs() < 1.0, "{w:?}");
    }

    /// Single-FFT power of white noise is exponentially distributed; with a median from only 20 samples per bin,
    /// "15 dB above the bin's median" alone fires a few times per 60k bins. Real HackRF sweeps look like this.
    #[test]
    fn exponential_noise_gives_no_signals() {
        let (bins, sweeps) = (60_000usize, 20);
        let mut d = Detector::new(bins, 100e6, 98_039.2, 120);
        let mut seed = 99u64;
        for _ in 0..sweeps {
            let row: Vec<f32> = (0..bins)
                .map(|_| {
                    seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                    let u = ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
                    (-70.0 + 10.0 * (-u.ln()).log10()) as f32
                })
                .collect();
            d.push(&row);
        }
        let a = d.analyze();
        assert!(a.signals.is_empty(), "{} false signals, e.g. {:?}", a.signals.len(), a.signals.first());
    }

    #[test]
    fn baseline_hides_the_radios_own_lines_but_not_signals_on_top() {
        let (bins, start, bin_hz) = (1000usize, 4000e6, 100e3);
        let spur = |x: &mut Vec<f32>| {
            x[200] = -55.0; // the radio's own line, there with or without an antenna
            x[600] = -58.0;
        };
        let mut rng = Rng(5);
        let mut base = Detector::new(bins, start, bin_hz, 20);
        for _ in 0..20 {
            let mut x: Vec<f32> = (0..bins).map(|_| -82.0 + rng.noise()).collect();
            spur(&mut x);
            base.push(&x);
        }
        let fingerprint = base.analyze().mean;

        let mut d = Detector::new(bins, start, bin_hz, 20);
        for _ in 0..20 {
            let mut x: Vec<f32> = (0..bins).map(|_| -80.0 + rng.noise()).collect();
            spur(&mut x);
            x[600] = -40.0; // a real transmitter on the second line, 18 dB above it
            for v in &mut x[400..404] {
                *v = -60.0;
            }
            d.push(&x);
        }
        let without = d.analyze().signals.len();
        d.set_baseline(&fingerprint);
        let with = d.analyze().signals;
        assert_eq!(without, 3);
        assert_eq!(with.len(), 2, "{with:#?}");
        assert!(with.iter().any(|s| (s.freq - 4060.05e6).abs() < 1e3), "the transmitter on the line stays");
        assert!(with.iter().all(|s| (s.freq - 4020.05e6).abs() > 1e3), "the bare line is gone");
    }

    #[test]
    fn crowded_band_splits_into_stations() {
        // FM-like: weak humps (+8 dB) side by side over 3 MHz, a strong station (+30 dB, 3 bins) among them, and a
        // second strong one 1 MHz away; then a flat 8 MHz OFDM-like block with ±2 dB ripple further up
        let (bins, start, bin_hz) = (600usize, 85e6, 100e3);
        let mut d = Detector::new(bins, start, bin_hz, 30);
        let mut rng = Rng(11);
        for _ in 0..30 {
            let mut x: Vec<f32> = (0..bins).map(|_| -80.0 + rng.noise() * 0.5).collect();
            for v in &mut x[40..70] {
                *v = -72.0;
            }
            for v in &mut x[49..52] {
                *v = -50.0; // 90.0 MHz
            }
            for v in &mut x[59..62] {
                *v = -55.0; // 91.0 MHz
            }
            for (i, v) in x[300..380].iter_mut().enumerate() {
                *v = -60.0 + 2.0 * ((i as f32) * 0.7).sin();
            }
            d.push(&x);
        }
        let s = d.analyze().signals;
        let near = |f: f64| s.iter().find(|x| x.freq_lo <= f && f <= x.freq_hi).unwrap_or_else(|| panic!("{f}: {s:#?}"));
        let a = near(90.05e6);
        assert!(a.freq_hi - a.freq_lo <= 400e3, "station keeps its own width: {a:?}");
        let b = near(91.05e6);
        assert!(b.freq_hi - b.freq_lo <= 400e3 && b.freq != a.freq);
        let ofdm = near(119.0e6);
        assert!(ofdm.freq_hi - ofdm.freq_lo >= 7.5e6, "flat block stays whole: {ofdm:?}");
        // the weak humps are still there, as their own signals
        assert!(s.iter().any(|x| x.freq_hi <= 89.95e6 && x.freq_lo >= 88.95e6), "{s:#?}");
    }

    #[test]
    fn weak_stations_on_a_hump_come_out_at_fine_bins() {
        // An RTL stick's crowded FM band at 25 kHz bins (recorded 2026-12-06): a smooth hump +8 dB over 5 MHz with
        // stations on it, the weak ones only +3 dB over their shoulders. A flat OFDM block with ±2 dB ripple and a
        // wide block of single-FFT noise (a HackRF row) stay whole: their ripple is not a station.
        let (bins, start, bin_hz) = (2400usize, 80e6, 25e3);
        let at = |f: f64| ((f - start) / bin_hz) as usize;
        // on the hump's slope a station needs a little more to stand +3 dB over the level 150 kHz either side
        let stations = [(93.3e6, 3.5f32), (94.9e6, 12.0), (95.6e6, 3.0)];
        let mut d = Detector::new(bins, start, bin_hz, 20);
        let mut rng = Rng(5);
        let mut seed = 7u64;
        for _ in 0..12 {
            let mut x: Vec<f32> = (0..bins).map(|_| -90.0 + rng.noise() * 0.1).collect();
            let (h0, h1) = (at(92e6), at(97e6));
            for j in h0..h1 {
                x[j] = -90.0 + 8.5 * (std::f32::consts::PI * (j - h0) as f32 / (h1 - h0) as f32).sin();
            }
            for (f, db) in stations {
                x[at(f)] += db;
                x[at(f) + 1] += db - 1.0;
            }
            for (i, v) in x[at(110e6)..at(117.6e6)].iter_mut().enumerate() {
                *v = -80.0 + 2.0 * (i as f32 * 0.18).sin();
            }
            for v in &mut x[at(125e6)..at(133e6)] {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                let u = ((seed >> 11) as f64 + 0.5) / (1u64 << 53) as f64;
                *v = (-80.0 + 10.0 * (-u.ln()).log10()) as f32;
            }
            d.push(&x);
        }
        let s = d.analyze().signals;
        let near = |f: f64| s.iter().find(|x| x.freq_lo <= f && f <= x.freq_hi).unwrap_or_else(|| panic!("{f}: {s:#?}"));
        for (f, _) in stations {
            let st = near(f + bin_hz / 2.0);
            assert!(st.freq_hi - st.freq_lo <= 300e3 && (st.freq - f).abs() <= 50e3, "{f}: {st:?}");
        }
        let ofdm = near(113.8e6);
        assert!(ofdm.freq_hi - ofdm.freq_lo >= 7e6, "flat block stays whole: {ofdm:?}");
        let noise = near(129e6);
        assert!(noise.freq_hi - noise.freq_lo >= 7.5e6, "noisy block stays whole: {noise:?}");
    }

    #[test]
    fn ring_forgets_old_sweeps() {
        let mut d = Detector::new(400, 0.0, 100e3, 5);
        let mut x = vec![-80.0f32; 400];
        x[100] = -40.0;
        d.push(&x);
        for _ in 0..5 {
            d.push(&vec![-80.0f32; 400]);
        }
        assert_eq!(d.sweeps(), 5);
        assert!(d.analyze().signals.is_empty());
    }
}
