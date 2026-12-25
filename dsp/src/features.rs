//! What a signal looks like, independent of where it sits: occupied width, spectrum shape, envelope, bursts and
//! their rhythm, OFDM symbol timing, FM with a stereo pilot, FSK levels. These feed the classifier; none of them
//! looks at the carrier frequency, because band plans differ from country to country.

use rustfft::FftPlanner;
use rustfft::num_complex::{Complex32, Complex64};
use serde::Serialize;

use crate::detector::AROUND_HZ;
use crate::filter::{ComplexDecimator, lowpass};
use crate::fm::{Mixer, mpx_of};
use crate::rds::{MIN_PILOT_DB, decode_mpx};

#[derive(Clone, Debug, Serialize, Default)]
pub struct Envelope {
    /// Fraction of 250 µs windows (longer in a narrow signal's own channel) more than 6 dB above the quietest ones.
    pub duty: f32,
    /// Median length of an active stretch, ms.
    pub burst_ms: f32,
    /// Strongest repetition period of the on/off pattern, ms (TDMA frames, beacons).
    pub period_ms: Option<f32>,
    /// Standard deviation over mean of |x| while active: ~0 constant envelope (FM, FSK), ~0.52 OFDM/noise.
    pub cv: f32,
    /// Peak to average power while active, dB.
    pub papr_db: f32,
    /// Active power over the quiet floor, dB.
    pub snr_db: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Ofdm {
    /// Useful symbol duration, µs (the cyclic prefix repeats its tail).
    pub tu_us: f32,
    /// Guard interval, µs, when the symbol rhythm confirmed it.
    pub tg_us: Option<f32>,
    /// Correlation at Tu over the neighbouring lags.
    pub score: f32,
    /// Standard families with this symbol duration (several can share one).
    pub matches: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FmBroadcast {
    pub pilot_snr_db: f32,
    pub rds_groups: usize,
    /// RMS deviation of the instantaneous frequency, kHz.
    pub deviation_khz: f32,
    /// Where the carrier really is relative to the analysed offset (mean instantaneous frequency), Hz.
    pub carrier_offset_hz: f32,
    /// The RDS groups themselves, for accumulating a station over several captures.
    #[serde(skip)]
    pub groups: Vec<crate::rds::Group>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Fsk {
    /// Number of frequency levels found (2 or 4).
    pub levels: usize,
    /// Distance between the outer levels / 2, Hz.
    pub deviation_hz: f32,
    /// Symbol rate from the shortest common run between level changes, Bd.
    pub symbol_rate: Option<f32>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct Features {
    /// Width holding 99% of the power, Hz.
    pub width_hz: f32,
    /// Mean power inside that width over the channel's noise floor, dB.
    pub snr_db: f32,
    /// Spectral flatness inside that width, 0..1 (OFDM and noise-like digital ≈ 0.7–0.9, analog FM/AM lower).
    pub flatness: f32,
    /// A narrow line at the centre above the rest of the signal, dB (AM carrier, unmodulated carrier).
    pub carrier_db: f32,
    /// How deep a carrier is modulated in amplitude, RMS over its mean, what noise does to it taken away. None without a
    /// carrier.
    pub am_depth: Option<f32>,
    pub envelope: Envelope,
    pub ofdm: Option<Ofdm>,
    pub fm: Option<FmBroadcast>,
    pub fsk: Option<Fsk>,
    /// The modulation and symbol rate, read blind (blind.rs).
    pub symbols: Option<crate::blind::Symbols>,
    /// A narrow signal's middle from the analysed offset, Hz, where it clearly stands over the noise: the sweep's target
    /// can lie tens of kHz beside it. The width and the rest are then measured around it. None for wider signals.
    pub centre_hz: Option<f32>,
    /// A carrier sweeping as a sawtooth (chirp.rs).
    pub sweep: Option<crate::chirp::Sweep>,
}

/// Symbol durations of OFDM standards (µs) and their guard intervals as fractions of Tu.
fn ofdm_table() -> Vec<(&'static str, f64, Vec<f64>)> {
    let dvb = vec![1.0 / 4.0, 1.0 / 8.0, 1.0 / 16.0, 1.0 / 32.0, 1.0 / 128.0, 19.0 / 128.0, 19.0 / 256.0];
    let mut t = vec![
        ("Wi-Fi 802.11a/g/n/ac", 3.2, vec![0.25, 0.125]),
        ("Wi-Fi 6 (802.11ax)", 12.8, vec![1.0 / 16.0, 0.125, 0.25]),
        ("LTE / 5G NR 15 kHz", 66.667, vec![0.0703, 0.25]),
        ("5G NR 30 kHz", 33.333, vec![0.0703]),
        ("5G NR 60 kHz", 16.667, vec![0.0703]),
        ("DAB mode I", 1000.0, vec![0.246]),
        ("DAB mode II", 250.0, vec![0.246]),
        ("DAB mode IV", 500.0, vec![0.246]),
        ("ISDB-T mode 1", 252.0, vec![0.25, 0.125, 1.0 / 16.0, 1.0 / 32.0]),
        ("ISDB-T mode 2", 504.0, vec![0.25, 0.125, 1.0 / 16.0, 1.0 / 32.0]),
        ("ISDB-T mode 3", 1008.0, vec![0.25, 0.125, 1.0 / 16.0, 1.0 / 32.0]),
    ];
    // DVB-T/T2: Tu = FFT size × 7/64 µs in an 8 MHz channel, × 8/7 in 7 MHz, × 8/6 in 6 MHz
    for (bw, k) in [("8 MHz", 1.0), ("7 MHz", 8.0 / 7.0), ("6 MHz", 8.0 / 6.0)] {
        for (name, n) in [("1K", 1024.0), ("2K", 2048.0), ("4K", 4096.0), ("8K", 8192.0), ("16K", 16384.0), ("32K", 32768.0)] {
            let label: &'static str = Box::leak(format!("DVB-T/T2 {name}, {bw}").into_boxed_str());
            t.push((label, n * 7.0 / 64.0 * k, dvb.clone()));
        }
    }
    t
}

/// Brings the candidate to zero frequency and decimates to roughly 2.5× its width (at least `min_fs`).
pub fn channelize(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64) -> (Vec<Complex32>, f64) {
    let want = (width_hz * 1.25).max(25e3);
    let d = ((fs / (want * 2.0)).floor() as usize).max(1);
    let mut x = iq.to_vec();
    Mixer::new(offset_hz, fs).process(&mut x);
    if d == 1 {
        // too wide to decimate, but still cut away what is outside the candidate
        if want * 0.55 >= fs * 0.45 {
            return (x, fs);
        }
        let mut f = ComplexDecimator::new(lowpass(129, want * 0.55, fs), 1);
        let mut y = Vec::with_capacity(x.len());
        f.process(&x, &mut y);
        return (y, fs);
    }
    let taps = lowpass(8 * d + 1, want * 0.55, fs);
    let mut dec = ComplexDecimator::new(taps, d);
    let mut y = Vec::with_capacity(x.len() / d + 1);
    dec.process(&x, &mut y);
    (y, fs / d as f64)
}

pub fn analyze(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64) -> Features {
    let (x, fs_c) = channelize(iq, fs, offset_hz, width_hz);
    if x.len() < 4096 {
        return Features::default();
    }
    // the channel filter's passband: past it the spectrum is the filter's stopband, far below the noise
    let pass_hz = (width_hz * 1.25).max(25e3) * 0.5;
    let (width, flatness, carrier, snr_db) = spectrum_shape(&x, fs_c, pass_hz);
    let (envelope, bursts) = envelope(&x, fs_c, 250e-6);
    // OFDM sums many carriers, so its envelope varies a lot (Rayleigh, CV ≈ 0.52); a constant-envelope signal
    // that repeats itself (an FM station playing a tone) would otherwise pass the cyclic-prefix test
    let ofdm = if envelope.cv > 0.3 { ofdm(&x, fs_c, &bursts) } else { None };
    // a weak station's envelope is as rough as noise (an RTL stick hears FM at 9-10 dB with CV 0.37-0.41), yet its
    // pilot still shows: whatever the envelope, the pilot and RDS decide (classify), and noise has neither
    let fm = if (60e3..=350e3).contains(&width) {
        let (mpx, fs_mpx, _) = mpx_of(iq, fs, offset_hz);
        let d = decode_mpx(&mpx, fs_mpx);
        let mean = mpx.iter().sum::<f32>() / mpx.len().max(1) as f32;
        let dev = (mpx.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / mpx.len().max(1) as f32).sqrt() / 1e3;
        Some(FmBroadcast {
            pilot_snr_db: d.pilot_snr_db as f32,
            rds_groups: d.groups.len(),
            deviation_khz: dev,
            carrier_offset_hz: mean,
            groups: d.groups,
        })
    } else {
        None
    };
    // not for OFDM or a station with a stereo pilot
    let broadcast = fm.as_ref().is_some_and(|f| f.pilot_snr_db > MIN_PILOT_DB as f32);
    let mut f = Features { width_hz: width as f32, snr_db, flatness, carrier_db: carrier, envelope, ofdm, fm, ..Default::default() };
    // The sweep sees a signal through bins tens of kHz wide: a narrow one's target can be many times wider than it and
    // its frequency off the signal's middle. Such a signal is found again near its target, and what it looks like is
    // measured in a channel of its own, as wide as it and around its middle, away from the noise and the neighbours the
    // target also held. Wider signals are measured where the target says: adjacent carriers stay apart.
    let own = if width > 0.0 { width.min(width_hz) } else { width_hz };
    f.sweep = if f.ofdm.is_none() && !broadcast { crate::chirp::measure(&x, fs_c) } else { None };
    let first_cv = f.envelope.cv;
    let narrow = (f.ofdm.is_none() && !broadcast && own < NARROW_HZ).then(|| narrow(iq, fs, offset_hz, width_hz, &x, fs_c, own));
    let (c, first_levels) = match narrow.as_ref().and_then(|n| n.channel.as_ref()) {
        Some((y, fs_y)) => {
            let (w, flatness, carrier, snr_db) = spectrum_shape(y, *fs_y, (own * 1.25).max(25e3) * 0.5);
            // windows long enough to hold the channel's noise steady: through a channel this narrow, 250 µs of noise
            // alone now and then rose 6 dB over the quietest and passed for a burst
            let (e, b) = self::envelope(y, *fs_y, (16.0 / (own * 1.25).max(25e3)).max(250e-6));
            (f.width_hz, f.flatness, f.carrier_db, f.snr_db, f.envelope) = (w as f32, flatness, carrier, snr_db, e);
            // the frequency levels of the target's channel, should its own show none
            let first = (f.ofdm.is_none() && first_cv < 0.35).then(|| (x.as_slice(), fs_c, bursts));
            (Measured { x: y, fs: *fs_y, width: w, bursts: b }, first)
        }
        None => (Measured { x: &x, fs: fs_c, width, bursts }, None),
    };
    f.am_depth = if f.carrier_db > 10.0 { am_depth(c.x, c.fs) } else { None };
    let levels = if f.envelope.cv < 0.35 && f.ofdm.is_none() { fsk(c.x, c.fs, &c.bursts) } else { None };
    let levels = levels.or_else(|| first_levels.and_then(|(x, fs_c, b)| fsk(x, fs_c, &b)));
    // not for a carrier either: AM's phase stands still
    (f.symbols, f.fsk) = if f.ofdm.is_none() && f.carrier_db <= 10.0 && !broadcast && f.sweep.is_none() { blind(&c, levels) } else { (None, levels) };
    // where the signal is, once it clearly stands over the noise of its channel
    f.centre_hz = narrow.filter(|_| f.snr_db >= NARROW_SNR_DB).map(|n| n.shift as f32);
    f
}

/// Narrower than this, a signal is found again near its target and measured in a channel of its own.
const NARROW_HZ: f64 = 100e3;
/// A narrow signal's centre counts once it stands this far over the noise of its channel (noise alone: about 3 dB).
const NARROW_SNR_DB: f32 = 6.0;

/// A channel cut for a signal, with the width and bursts measured on it.
struct Measured<'a> {
    x: &'a [Complex32],
    fs: f64,
    width: f64,
    bursts: Vec<u32>,
}

/// A narrow signal found again near its target.
struct Narrow {
    /// Where its middle is from the target, Hz.
    shift: f64,
    /// The channel cut around it, as wide as it measured, and its rate; none when the target's channel was close enough.
    channel: Option<(Vec<Complex32>, f64)>,
}

/// Finds a narrow signal `own` wide near its target (`offset_hz`, `width_hz` wide), whose channel `x` at `fs_c` was cut
/// by `channelize`, and cuts it a channel of its own when the target was off its middle or much wider than it.
fn narrow(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64, x: &[Complex32], fs_c: f64, own: f64) -> Narrow {
    // the first channel, and the wider one cut to look for the signal around it if that one was too narrow: a channel
    // lying inside either is cut from it, with far fewer samples than the capture
    let first = (width_hz * 1.25).max(25e3);
    let reach = (width_hz / 2.0).max(2.0 * own).max(50e3).min(0.3 * fs);
    let mut wider: Option<(Vec<Complex32>, f64, f64)> = None;
    let shift = if reach + own <= 0.5 * first {
        centre_of(x, fs_c, own, reach)
    } else {
        let (z, fs_z) = channelize(iq, fs, offset_hz, 2.0 * reach);
        let s = centre_of(&z, fs_z, own, reach);
        wider = Some((z, fs_z, (2.5 * reach).max(25e3)));
        s
    };
    let need = shift.abs() + 0.5 * (own * 1.25).max(25e3);
    let channel = (shift.abs() > own / 16.0 || width_hz > 2.0 * own).then(|| match &wider {
        _ if need <= 0.5 * first => channelize(x, fs_c, shift, own),
        Some((z, fs_z, pass)) if need <= 0.5 * pass => channelize(z, *fs_z, shift, own),
        _ => channelize(iq, fs, offset_hz + shift, own),
    });
    Narrow { shift, channel }
}

/// The modulation read blind (blind.rs) in the channel `c`, and the frequency levels that go with it (none when it found
/// phase shift keying: those levels were the steps of its phase).
fn blind(c: &Measured, levels: Option<Fsk>) -> (Option<crate::blind::Symbols>, Option<Fsk>) {
    // bursts a millisecond long at least; noise breaks a weak continuous signal into scraps, and then all of it
    let mut parts: Vec<(usize, usize)> = active(&c.bursts).into_iter().filter(|(a, b)| (b - a) as f64 >= c.fs * 1e-3).collect();
    if parts.iter().map(|(a, b)| b - a).sum::<usize>() < 4096 {
        parts = vec![(0, c.x.len())];
    }
    let symbols = crate::blind::analyze(c.x, c.fs, c.width, &parts, levels.as_ref().map(|k| (k.levels, k.deviation_hz, k.symbol_rate)));
    let levels = levels.filter(|_| symbols.as_ref().is_none_or(|s| s.index.is_some()));
    (symbols, levels)
}

/// Where in `x` (at `fs_w`) the signal `width_hz` wide really is, from zero: the place within `reach` where a channel as
/// wide as it holds the most power (the detector's peak was the strongest thing near it), then the middle of what
/// stands over the floor there.
fn centre_of(x: &[Complex32], fs_w: f64, width_hz: f64, reach: f64) -> f64 {
    let n = 2048.min(x.len().next_power_of_two() / 2).max(64);
    let p = psd(&x, n);
    let mut sorted = p.clone();
    sorted.sort_by(f64::total_cmp);
    let floor = sorted[n / 2];
    let over: Vec<f64> = p.iter().map(|v| (v - floor).max(0.0)).collect();
    let bin = fs_w / n as f64;
    let freq = |k: usize| (k as f64 - (n / 2) as f64) * bin;
    let half = ((width_hz / 2.0 / bin).round() as usize).max(1);
    let held = |k: usize| over[k.saturating_sub(half)..(k + half + 1).min(n)].iter().sum::<f64>();
    let Some(best) = (0..n).filter(|&k| freq(k).abs() <= reach).max_by(|&a, &b| held(a).total_cmp(&held(b))) else { return 0.0 };
    let (mut w, mut s) = (0.0, 0.0);
    for k in best.saturating_sub(half + half / 2)..(best + half + half / 2 + 1).min(n) {
        (w, s) = (w + over[k], s + over[k] * freq(k));
    }
    if w > 0.0 { s / w } else { 0.0 }
}

/// Averaged power spectrum (Hann, 1024 bins), centred.
fn psd(x: &[Complex32], n: usize) -> Vec<f64> {
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let win: Vec<f32> = crate::sweep::hann(n);
    let mut acc = vec![0f64; n];
    let mut buf = vec![Complex32::default(); n];
    let mut count = 0;
    for chunk in x.chunks_exact(n).take(400) {
        for i in 0..n {
            buf[i] = chunk[i] * win[i];
        }
        fft.process(&mut buf);
        for i in 0..n {
            acc[(i + n / 2) % n] += buf[i].norm_sqr() as f64;
        }
        count += 1;
    }
    for v in &mut acc {
        *v /= count.max(1) as f64;
    }
    acc
}

/// What is steady in a capture, over all of it: the middle level of each 5 kHz bin over many spectra, so that packets on
/// the air for less than half of the time stay out.
pub struct Steady {
    levels: Vec<f64>,
    fs: f64,
}

impl Steady {
    const RBW_HZ: f64 = 5e3;
    /// Spectra taken, spread over the capture; with fewer than the least their middle is too uncertain.
    const SPECTRA: std::ops::RangeInclusive<usize> = 64..=600;

    /// None for a capture too short to tell.
    pub fn new(iq: &[Complex32], fs: f64) -> Option<Self> {
        let n = ((fs / Self::RBW_HZ) as usize).next_power_of_two();
        let count = (iq.len() / n).min(*Self::SPECTRA.end());
        if count < *Self::SPECTRA.start() {
            return None;
        }
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        let win = crate::sweep::hann(n);
        let mut rows = vec![0f32; count * n];
        let mut buf = vec![Complex32::default(); n];
        for (row, chunk) in rows.chunks_exact_mut(n).zip(iq.chunks_exact(iq.len() / count)) {
            for ((b, v), w) in buf.iter_mut().zip(chunk).zip(&win) {
                *b = v * w;
            }
            fft.process(&mut buf);
            for (i, v) in buf.iter().enumerate() {
                row[(i + n / 2) % n] = v.norm_sqr();
            }
        }
        let levels = (0..n).map(|i| median((0..count).map(|k| rows[k * n + i] as f64).collect())).collect();
        Some(Self { levels, fs })
    }

    /// How far the strongest thing within `width_hz` around `offset_hz` stands over what surrounds it, dB: about 0 where
    /// there is nothing. The sweep's `Signal::line` is measured the same way, so a line that is there in the sweep and not
    /// here was not there with the radio tuned like this. None where the capture does not hold enough around the target.
    pub fn stands_db(&self, offset_hz: f64, width_hz: f64) -> Option<f32> {
        /// The sweep knows a line's place to its bin.
        const BIN_HZ: f64 = 50e3;
        let (n, fs) = (self.levels.len(), self.fs);
        let half = width_hz / 2.0 + BIN_HZ;
        // the edges of a capture fall off with the radio's filter, and in the middle is the spike of its own DC
        if offset_hz.abs() + half > 0.4 * fs || offset_hz.abs() < half {
            return None;
        }
        let within = |from: f64, to: f64| -> Vec<f64> {
            let at = |i: usize| (i as f64 - n as f64 / 2.0) * fs / n as f64;
            let held = |i: &usize| (from..to).contains(&(at(*i) - offset_hz).abs()) && at(*i).abs() < 0.45 * fs;
            (0..n).filter(held).map(|i| self.levels[i]).collect()
        };
        let around = within(half, half + AROUND_HZ);
        if around.len() as f64 * fs / (n as f64) < AROUND_HZ / 2.0 {
            return None;
        }
        let (top, floor) = (within(0.0, half).into_iter().fold(0.0, f64::max), median(around));
        // a radio that gave nothing says nothing
        (floor > 0.0).then(|| (10.0 * (top / floor).max(1e-3).log10()) as f32)
    }
}

/// (99% power width in Hz, flatness inside it, centre line over its surroundings in dB, SNR in dB), measured
/// within ±`pass_hz` (the channel filter's passband).
fn spectrum_shape(x: &[Complex32], fs: f64, pass_hz: f64) -> (f64, f32, f32, f32) {
    let n = 1024.min(x.len().next_power_of_two() / 2).max(64);
    let p = psd(x, n);
    let half = ((pass_hz / fs * n as f64) as usize).clamp(8, n / 2 - 1);
    let (first, last) = (n / 2 - half, n / 2 + half);
    // the noise floor from the passband only: the stopband past it lies tens of dB lower, and with it as the floor
    // the noise in the passband counted as signal (a 25 kHz TETRA carrier came out 320 kHz wide)
    let mut sorted = p[first..=last].to_vec();
    sorted.sort_by(f64::total_cmp);
    let floor = sorted[sorted.len() / 10];
    // the width takes away the noise's mean level, not its low edge and not clipped at zero: averaged noise then adds
    // about nothing (its bins scatter both ways), while over a low edge a few hundred noise bins together outweighed
    // the 1% of a narrow signal the width leaves out; a weak wide signal (LTE a few dB over the noise) stays whole
    let noise = sorted[..(sorted.len() * 3 / 10).max(1)].iter().sum::<f64>() / ((sorted.len() * 3 / 10).max(1)) as f64;
    let sig: Vec<f64> = (0..n).map(|i| if (first..=last).contains(&i) { p[i] - noise } else { 0.0 }).collect();
    let total: f64 = sig.iter().sum::<f64>().max(1e-30);
    let (mut lo, mut hi, mut acc) = (first, last, 0.0);
    while lo < last && acc + sig[lo] < total * 0.005 {
        acc += sig[lo];
        lo += 1;
    }
    acc = 0.0;
    while hi > lo && acc + sig[hi] < total * 0.005 {
        acc += sig[hi];
        hi -= 1;
    }
    // a strong signal: the stretch around its peak within 20 dB of it and clearly over the noise (gaps of up to 3
    // bins bridged); weak lines and skirts elsewhere in the window, which the 99% width takes in, stay out
    let pk = (first..=last).max_by(|&a, &b| p[a].total_cmp(&p[b])).unwrap_or(n / 2);
    if p[pk] >= noise * 10f64.powf(1.5) {
        let thr = (noise * 1.5).max(p[pk] / 100.0);
        let grow = |from: usize, step: isize| -> usize {
            let (mut edge, mut i, mut gap) = (from, from as isize, 0);
            loop {
                i += step;
                if i < first as isize || i > last as isize {
                    break;
                }
                if p[i as usize] >= thr {
                    edge = i as usize;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 3 {
                        break;
                    }
                }
            }
            edge
        };
        (lo, hi) = (grow(pk, -1), grow(pk, 1));
    }
    let width = (hi - lo + 1) as f64 * fs / n as f64;
    let band = &p[lo..=hi];
    let geo = (band.iter().map(|v| (v + 1e-30).ln()).sum::<f64>() / band.len() as f64).exp();
    let arith = band.iter().sum::<f64>() / band.len() as f64;
    let flatness = (geo / arith) as f32;
    let c = n / 2;
    let centre = p[c - 1..=c + 1].iter().cloned().fold(0.0, f64::max);
    let around: Vec<f64> = p[lo..=hi].iter().enumerate().filter(|(i, _)| (lo + i).abs_diff(c) > 4).map(|(_, v)| *v).collect();
    let med = if around.is_empty() { floor } else { median(around) };
    let carrier = (10.0 * (centre / med.max(1e-30)).log10()) as f32;
    let snr = (10.0 * (arith / floor.max(1e-30)).log10()) as f32;
    (width, flatness, carrier, snr)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Samples outside any burst.
const QUIET: u32 = u32::MAX;

/// Envelope statistics over windows `window_s` long and, per sample, the number of the burst it belongs to (QUIET
/// outside bursts).
fn envelope(x: &[Complex32], fs: f64, window_s: f64) -> (Envelope, Vec<u32>) {
    let w = ((fs * window_s) as usize).max(8);
    let pw: Vec<f64> = x.chunks(w).map(|c| c.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / c.len() as f64).collect();
    let mut s = pw.clone();
    s.sort_by(f64::total_cmp);
    let quiet = s[s.len() / 10].max(1e-30);
    let on: Vec<bool> = pw.iter().map(|&p| p > quiet * 4.0).collect();
    let duty = on.iter().filter(|&&b| b).count() as f32 / on.len() as f32;
    // no window 6 dB above the quietest ones: the signal never pauses (or never shows), so treat it as one burst
    let always_on = s[s.len() - 1] < quiet * 4.0;
    let (on, duty) = if always_on { (vec![true; pw.len()], 1.0) } else { (on, duty) };
    let mut runs = Vec::new();
    let mut run = 0usize;
    for &b in &on {
        if b {
            run += 1;
        } else if run > 0 {
            runs.push(run);
            run = 0;
        }
    }
    if run > 0 {
        runs.push(run);
    }
    runs.sort();
    let burst_ms = runs.get(runs.len() / 2).map_or(0.0, |&r| r as f32 * w as f32 / fs as f32 * 1e3);
    let period_ms = if duty > 0.02 && duty < 0.95 { periodicity(&on).map(|k| k as f32 * w as f32 / fs as f32 * 1e3) } else { None };
    let mut ids = vec![QUIET; on.len()];
    let mut id = 0u32;
    for i in 0..on.len() {
        if on[i] {
            if i > 0 && !on[i - 1] {
                id += 1;
            }
            ids[i] = id;
        }
    }
    let burst: Vec<u32> = (0..x.len()).map(|i| ids[i / w]).collect();
    let mags: Vec<f32> = x.iter().zip(&burst).filter(|(_, b)| **b != QUIET).map(|(v, _)| v.norm()).collect();
    let (cv, papr_db, act_pw) = if mags.len() > 100 {
        let m = mags.iter().sum::<f32>() / mags.len() as f32;
        let var = mags.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / mags.len() as f32;
        let p: Vec<f32> = mags.iter().map(|v| v * v).collect();
        let pm = p.iter().sum::<f32>() / p.len() as f32;
        let mut ps = p.clone();
        ps.sort_by(f32::total_cmp);
        let peak = ps[(ps.len() as f32 * 0.999) as usize - 1];
        (var.sqrt() / m.max(1e-12), 10.0 * (peak / pm.max(1e-12)).log10(), pm as f64)
    } else {
        (0.0, 0.0, quiet)
    };
    let snr_db = if always_on { 0.0 } else { (10.0 * (act_pw / quiet).log10()) as f32 };
    (Envelope { duty, burst_ms, period_ms, cv, papr_db, snr_db }, burst)
}

/// The depth of a carrier's amplitude modulation (`Features::am_depth`), the carrier near zero frequency. The variation
/// of the envelope alone does not tell AM from a bare carrier: noise 15 dB below one moves its envelope by 13%, as
/// shallow AM does. But noise, or a neighbour in the channel, moves the envelope and the phase alike, and AM the
/// envelope only: what is in phase with the carrier counts for as much as it exceeds what is in quadrature.
fn am_depth(x: &[Complex32], fs: f64) -> Option<f32> {
    /// The carrier's phase is taken anew this often, so its own drift does not count.
    const BLOCK_S: f64 = 4e-3;
    /// By chance, or with a neighbour's help, one of the two is larger by up to a fifth.
    const CLEAR: f64 = 1.4;
    let block = ((fs * BLOCK_S) as usize).max(16);
    // the carrier's frequency to a few Hz: the phase it gains over longer and longer lags
    let (mut w, mut lag) = (0f64, 1usize);
    while lag <= block {
        let turn: Complex64 = x[lag.min(x.len())..].iter().zip(x).map(|(a, b)| widen(a * b.conj())).sum();
        w += (turn * Complex64::from_polar(1.0, -w * lag as f64)).arg() / lag as f64;
        lag *= 2;
    }
    // the blocks with their carrier brought to the real axis; not the first one, where the channel's filter fills up
    let blocks: Vec<(f64, Vec<Complex64>)> = x
        .chunks_exact(block)
        .skip(1)
        .map(|c| {
            let y: Vec<Complex64> = c.iter().enumerate().map(|(i, v)| widen(*v) * Complex64::from_polar(1.0, -w * i as f64)).collect();
            let carrier = y.iter().sum::<Complex64>() / block as f64;
            let back = carrier.conj() / carrier.norm().max(1e-30);
            (carrier.norm(), y.into_iter().map(|v| v * back).collect())
        })
        .collect();
    // a keyed carrier only while it is on
    let on = 0.7 * blocks.iter().map(|b| b.0).fold(0.0, f64::max);
    let held: Vec<&Complex64> = blocks.iter().filter(|b| b.0 >= on).flat_map(|b| &b.1).collect();
    if held.len() < 1000 {
        return None;
    }
    let over = |f: fn(&Complex64) -> f64| held.iter().map(|v| f(v)).sum::<f64>() / held.len() as f64;
    let mean = over(|v| v.re);
    let (in_phase, quadrature) = (over(|v| v.re * v.re) - mean * mean, over(|v| v.im * v.im));
    Some(if in_phase > CLEAR * quadrature { ((in_phase - quadrature).sqrt() / mean) as f32 } else { 0.0 })
}

fn widen(v: Complex32) -> Complex64 {
    Complex64::new(v.re as f64, v.im as f64)
}
/// The stretches (start, end) of samples in one burst each.
fn active(burst: &[u32]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < burst.len() {
        if burst[i] == QUIET {
            i += 1;
            continue;
        }
        let a = i;
        while i < burst.len() && burst[i] == burst[a] {
            i += 1;
        }
        out.push((a, i));
    }
    out
}

/// Lag (in windows) of the strongest repetition of an on/off pattern, if clearly periodic.
fn periodicity(on: &[bool]) -> Option<usize> {
    let v: Vec<f32> = on.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect();
    let m = v.iter().sum::<f32>() / v.len() as f32;
    let c: Vec<f32> = v.iter().map(|x| x - m).collect();
    let e: f32 = c.iter().map(|x| x * x).sum();
    if e <= 0.0 {
        return None;
    }
    let max_lag = c.len() / 3;
    let r = |lag: usize| c[..c.len() - lag].iter().zip(&c[lag..]).map(|(a, b)| a * b).sum::<f32>() / e;
    // neighbouring windows always look alike: only look for a repeat once the correlation has gone negative
    let start = (1..max_lag).find(|&lag| r(lag) < 0.0)?;
    let mut best = (0usize, 0f32);
    for lag in start..max_lag {
        let v = r(lag);
        if v > best.1 {
            best = (lag, v);
        }
    }
    (best.1 > 0.5).then_some(best.0)
}

/// Normalised correlation of x with itself `lag` samples later, over pairs inside the same burst, and the number
/// of pairs it rests on.
fn corr_pairs(x: &[Complex32], burst: &[u32], lag: usize) -> (f32, usize) {
    if lag >= x.len() {
        return (0.0, 0);
    }
    let (mut acc, mut e, mut pairs) = (Complex32::default(), 0f32, 0usize);
    for i in 0..x.len() - lag {
        if burst[i] != QUIET && burst[i] == burst[i + lag] {
            acc += x[i] * x[i + lag].conj();
            e += x[i].norm_sqr();
            pairs += 1;
        }
    }
    (if e > 0.0 { acc.norm() / e } else { 0.0 }, pairs)
}

fn corr_at(x: &[Complex32], burst: &[u32], lag: usize) -> f32 {
    corr_pairs(x, burst, lag).0
}

/// Cyclic-prefix search, twice: over every sample (a continuous carrier whose load comes and goes, like LTE)
/// and inside bursts only (packets separated by silence, like Wi-Fi). The clearer result wins.
fn ofdm(x: &[Complex32], fs: f64, burst: &[u32]) -> Option<Ofdm> {
    let n = x.len().min((fs * 0.06) as usize);
    let whole = vec![0u32; n];
    // Across the gaps, two packets that happen to start alike a fixed time apart (BLE, Wi-Fi beacons) mimic a
    // prefix. So when the quiet stretches hold most of the time, they have to show the same symbol on their own:
    // a carrier at low load does (LTE between data bursts still sends its reference signals), silence does not.
    let quiet: Vec<u32> = burst[..n].iter().map(|&v| if v == QUIET { 0 } else { QUIET }).collect();
    let quiet_share = quiet.iter().filter(|&&v| v == 0).count() as f32 / n.max(1) as f32;
    let a = ofdm_with(&x[..n], fs, &whole, false).filter(|a| {
        quiet_share < 0.5
            || ofdm_with(&x[..n], fs, &quiet, false).is_some_and(|q| (q.tu_us - a.tu_us).abs() / a.tu_us < 0.01)
    });
    let b = if burst[..n].iter().any(|&v| v == QUIET) { ofdm_with(&x[..n], fs, &burst[..n], true) } else { None };
    match (a, b) {
        (Some(a), Some(b)) => Some(if b.score > a.score { b } else { a }),
        (a, b) => a.or(b),
    }
}

/// Standards that transmit in packets or slots. Broadcast OFDM (DAB, DVB-T, ISDB-T) never stops, so a match
/// found only inside bursts is something else that happens to repeat (a Wi-Fi DSSS beacon did).
fn can_burst(name: &str) -> bool {
    name.starts_with("Wi-Fi") || name.contains("LTE") || name.contains("5G")
}

fn ofdm_with(x: &[Complex32], fs: f64, burst: &[u32], in_bursts: bool) -> Option<Ofdm> {
    // 60 ms are plenty: even DVB-T2 32K repeats every ~4 ms
    let n = x.len();
    let table: Vec<_> = ofdm_table().into_iter().filter(|(name, _, _)| !in_bursts || can_burst(name)).collect();
    let mut best: Option<(f32, f64)> = None;
    for (_, tu, _) in table.iter().map(|(a, b, c)| (*a, *b, c)) {
        let lag = (tu * 1e-6 * fs).round() as usize;
        if lag < 8 || lag * 4 > n {
            continue;
        }
        let (rho, pairs) = corr_pairs(x, burst, lag);
        // LTE's prefix is only 7% of a symbol and the channel is never clean, so ρ itself stays small. But it has
        // to rest on many symbols (a burst barely longer than Tu, like a BLE packet, gives a handful of pairs)
        // and stand clear of what random phases give: about 1/√pairs.
        if rho < 0.01 || pairs < 10 * lag || rho < 4.0 / (pairs as f32).sqrt() {
            continue;
        }
        let nb: Vec<f32> = [0.90, 0.93, 0.96, 1.04, 1.07, 1.10]
            .iter()
            .map(|k| corr_at(x, burst, ((lag as f64) * k).round() as usize))
            .collect();
        let floor = nb.iter().sum::<f32>() / nb.len() as f32;
        let score = rho / floor.max(1e-4);
        // a periodic signal (an interference comb, a test tone) also matches itself one period later, and
        // again two periods later; OFDM symbols carry fresh data, so at 2·Tu the correlation is gone
        let periodic = corr_at(x, burst, 2 * lag) > 0.35 * rho;
        if score > 3.0 && !periodic && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, tu));
        }
    }
    let (score, tu) = best?;
    let matches: Vec<String> =
        table.iter().filter(|(_, t, _)| (t - tu).abs() / tu < 0.01).map(|(name, _, _)| name.to_string()).collect();
    let guards: Vec<f64> =
        table.iter().filter(|(_, t, _)| (t - tu).abs() / tu < 0.01).flat_map(|(_, _, g)| g.iter().copied()).collect();
    let tg_us = guard(x, fs, tu, &guards);
    // without the symbol rhythm to back it, ask for a clearer peak
    if tg_us.is_none() && score < 5.0 {
        return None;
    }
    Some(Ofdm { tu_us: tu as f32, tg_us: tg_us.map(|v| v as f32), score, matches })
}

/// The guard interval whose symbol period Tu + Tg best matches the rhythm of the CP correlation.
fn guard(x: &[Complex32], fs: f64, tu_us: f64, fractions: &[f64]) -> Option<f64> {
    let lag = (tu_us * 1e-6 * fs).round() as usize;
    if x.len() < lag * 6 {
        return None;
    }
    let c: Vec<Complex32> = (0..x.len() - lag).map(|i| x[i] * x[i + lag].conj()).collect();
    let mut best: Option<(f64, f64)> = None;
    for &f in fractions {
        let tg = tu_us * f;
        let win = ((tg * 1e-6 * fs).round() as usize).max(1);
        // moving sum over one guard length peaks once per symbol
        let mut s = vec![0f32; c.len().saturating_sub(win)];
        let mut acc = Complex32::default();
        for i in 0..c.len() {
            acc += c[i];
            if i >= win {
                acc -= c[i - win];
                s[i - win] = acc.norm();
            }
        }
        let ts = (tu_us + tg) * 1e-6 * fs;
        let (mut re, mut im, mut tot) = (0f64, 0f64, 0f64);
        for (i, &v) in s.iter().enumerate() {
            let ph = 2.0 * std::f64::consts::PI * i as f64 / ts;
            re += v as f64 * ph.cos();
            im += v as f64 * ph.sin();
            tot += v as f64;
        }
        let strength = (re * re + im * im).sqrt() / tot.max(1e-30);
        if strength > 0.05 && best.is_none_or(|(b, _)| strength > b) {
            best = Some((strength, tg));
        }
    }
    best.map(|(_, tg)| tg)
}

/// FSK: levels of the instantaneous frequency and the symbol rate from the run lengths between level changes.
fn fsk(x: &[Complex32], fs: f64, burst: &[u32]) -> Option<Fsk> {
    let f: Vec<f32> = (1..x.len())
        .filter(|&i| burst[i] != QUIET && burst[i] == burst[i - 1])
        .map(|i| (x[i] * x[i - 1].conj()).arg() * fs as f32 / (2.0 * std::f32::consts::PI))
        .collect();
    if f.len() < 2000 {
        return None;
    }
    let mut s = f.clone();
    s.sort_by(f32::total_cmp);
    let (lo, hi) = (s[s.len() / 50], s[s.len() * 49 / 50]);
    if hi - lo < 200.0 {
        return None;
    }
    let bins = 64;
    let mut h = vec![0u32; bins];
    for &v in &f {
        if v >= lo && v <= hi {
            h[(((v - lo) / (hi - lo)) * (bins - 1) as f32) as usize] += 1;
        }
    }
    // smooth and find clear peaks
    let sm: Vec<f32> = (0..bins).map(|i| (i.saturating_sub(2)..(i + 3).min(bins)).map(|j| h[j] as f32).sum::<f32>()).collect();
    let max = sm.iter().cloned().fold(0.0, f32::max);
    let peaks: Vec<usize> = (1..bins - 1).filter(|&i| sm[i] >= sm[i - 1] && sm[i] > sm[i + 1] && sm[i] > max * 0.3).collect();
    if peaks.len() < 2 || peaks.len() > 4 {
        return None;
    }
    // a valley between the outer peaks deep enough to call it discrete levels
    let (a, b) = (peaks[0], *peaks.last().unwrap());
    let valley = sm[a..=b].iter().cloned().fold(f32::INFINITY, f32::min);
    if valley > max * 0.6 {
        return None;
    }
    let level = |i: usize| lo + (i as f32 + 0.5) / bins as f32 * (hi - lo);
    let deviation = (level(b) - level(a)) / 2.0;
    let mid = (level(a) + level(b)) / 2.0;
    // run lengths of the sign of (f - mid); their common minimum is one symbol
    let mut runs = Vec::new();
    let mut run = 1usize;
    for w in f.windows(2) {
        if (w[0] > mid) == (w[1] > mid) {
            run += 1;
        } else {
            runs.push(run);
            run = 1;
        }
    }
    runs.retain(|&r| r >= 2);
    let symbol_rate = if runs.len() > 20 {
        runs.sort();
        let short = runs[runs.len() / 10].max(1) as f32;
        let one = runs.iter().filter(|&&r| (r as f32) < short * 1.5).map(|&r| r as f32).sum::<f32>()
            / runs.iter().filter(|&&r| (r as f32) < short * 1.5).count().max(1) as f32;
        Some(fs as f32 / one)
    } else {
        None
    };
    Some(Fsk { levels: peaks.len(), deviation_hz: deviation, symbol_rate })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;
    use crate::rds_synth::{SynthStation, synth_cs8};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((self.0 >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
        fn gauss(&mut self) -> f32 {
            ((-2.0 * self.next().ln()).sqrt() * (2.0 * std::f64::consts::PI * self.next()).cos()) as f32
        }
    }

    /// OFDM with QPSK on `used` of `nfft` carriers and a cyclic prefix of `cp` samples.
    fn ofdm_signal(nfft: usize, used: usize, cp: usize, symbols: usize, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut rng = Rng(seed);
        let ifft = FftPlanner::<f32>::new().plan_fft_inverse(nfft);
        let mut out = Vec::new();
        for _ in 0..symbols {
            let mut s = vec![Complex32::default(); nfft];
            for k in 1..=used / 2 {
                for idx in [k, nfft - k] {
                    let (a, b) = (rng.next() < 0.5, rng.next() < 0.5);
                    s[idx] = Complex32::new(if a { 1.0 } else { -1.0 }, if b { 1.0 } else { -1.0 });
                }
            }
            ifft.process(&mut s);
            let scale = 1.0 / (used as f32).sqrt();
            out.extend(s[nfft - cp..].iter().map(|v| v * scale));
            out.extend(s.iter().map(|v| v * scale));
        }
        out.iter().map(|v| v + Complex32::new(noise * rng.gauss(), noise * rng.gauss())).collect()
    }

    #[test]
    fn lte_like_ofdm_is_found_with_its_guard() {
        // LTE 10 MHz: 1024-point FFT at 15.36 MS/s, 600 carriers, normal CP 72 samples
        let x = ofdm_signal(1024, 600, 72, 200, 0.5, 1);
        let f = analyze(&x, 15.36e6, 0.0, 9e6);
        let o = f.ofdm.expect("OFDM");
        assert!((o.tu_us - 66.667).abs() < 0.1, "{o:?}");
        assert!(o.matches.iter().any(|m| m.starts_with("LTE")));
        let tg = o.tg_us.expect("guard");
        assert!((tg - 4.69).abs() < 0.3, "guard {tg}");
        assert!(f.envelope.cv > 0.4, "OFDM envelope is not constant: {}", f.envelope.cv);
        assert!(f.fsk.is_none() && f.fm.is_none());
    }

    #[test]
    fn broadcast_ofdm_is_not_matched_inside_bursts() {
        // 2K DVB-T symbols, but in short packets with silence between: no TV transmitter does that
        let fs = 64e6 / 7.0;
        let mut x = Vec::new();
        for k in 0..12 {
            x.extend(ofdm_signal(2048, 1705, 256, 4, 0.01, 10 + k));
            x.extend(vec![Complex32::new(0.0, 0.0); 40_000]);
        }
        let f = analyze(&x, fs, 0.0, 7.6e6);
        assert!(f.envelope.duty < 0.5, "{:?}", f.envelope);
        assert!(f.ofdm.as_ref().is_none_or(|o| o.matches.iter().all(|m| !m.starts_with("DVB"))), "{:?}", f.ofdm);
    }

    #[test]
    fn dvb_t_8k_found_at_a_different_sample_rate() {
        // DVB-T 8K in 8 MHz: 8192-point FFT at 64/7 MS/s, CP 1/8; captured as is (no resampling)
        let x = ofdm_signal(8192, 6817, 1024, 12, 0.3, 2);
        let f = analyze(&x, 64e6 / 7.0, 0.0, 7.6e6);
        let o = f.ofdm.expect("OFDM");
        assert!((o.tu_us - 896.0).abs() < 1.0, "{o:?}");
        assert!(o.matches.iter().any(|m| m.contains("8K") && m.contains("8 MHz")));
        assert!((o.tg_us.expect("guard") - 112.0).abs() < 2.0);
    }

    #[test]
    fn noise_is_not_ofdm() {
        let mut rng = Rng(5);
        let x: Vec<Complex32> = (0..400_000).map(|_| Complex32::new(rng.gauss(), rng.gauss())).collect();
        let f = analyze(&x, 10e6, 0.0, 8e6);
        assert!(f.ofdm.is_none(), "{:?}", f.ofdm);
    }

    #[test]
    fn fm_broadcast_shows_its_pilot() {
        let fs = 2.28e6;
        let cs8 = synth_cs8(fs, 1.5, &[SynthStation::example(400e3)], 0.03, 9);
        let f = analyze(&cs8_to_complex(&cs8), fs, 400e3, 200e3);
        assert!(f.envelope.cv < 0.2, "constant envelope: {}", f.envelope.cv);
        let fm = f.fm.expect("FM");
        assert!(fm.pilot_snr_db > 15.0 && fm.rds_groups > 5, "{fm:?}");
        assert!(f.ofdm.is_none());
    }

    #[test]
    fn weak_fm_still_shows_its_pilot() {
        // noise roughens the envelope past what a constant-envelope signal shows, as on an RTL stick's weak
        // stations (recorded 2026-12-06: 9-10 dB, CV 0.37-0.41, pilot 11-13 dB); the same noise alone is no station
        let fs = 2.28e6;
        let weak = analyze(&cs8_to_complex(&synth_cs8(fs, 1.5, &[SynthStation::example(400e3)], 0.7, 9)), fs, 400e3, 200e3);
        assert!(weak.envelope.cv > 0.35, "rough envelope: {}", weak.envelope.cv);
        let fm = weak.fm.as_ref().expect("the FM path runs");
        assert!(fm.pilot_snr_db > 10.0, "{fm:?}");
        assert_eq!(crate::classify::classify(&weak).class, "fm_broadcast");
        let noise = analyze(&cs8_to_complex(&synth_cs8(fs, 1.5, &[], 0.7, 9)), fs, 400e3, 200e3);
        assert!(!crate::classify::classify(&noise).class.starts_with("fm_broadcast"), "{:?}", noise.fm);
    }

    #[test]
    fn two_fsk_bursts_give_levels_rate_and_rhythm() {
        // 2-FSK ±20 kHz at 10 kBd, 30 ms packets every 100 ms, at 1 MS/s
        let fs = 1e6;
        let mut rng = Rng(3);
        let mut x = Vec::new();
        let mut phase = 0f64;
        for pkt in 0..10 {
            let _ = pkt;
            for sym in 0..300 {
                let _ = sym;
                let f = if rng.next() < 0.5 { 20e3 } else { -20e3 };
                for _ in 0..100 {
                    phase += 2.0 * std::f64::consts::PI * f / fs;
                    x.push(Complex32::from_polar(0.5, phase as f32) + Complex32::new(0.01 * rng.gauss(), 0.01 * rng.gauss()));
                }
            }
            for _ in 0..70_000 {
                x.push(Complex32::new(0.01 * rng.gauss(), 0.01 * rng.gauss()));
            }
        }
        let f = analyze(&x, fs, 0.0, 60e3);
        let k = f.fsk.expect("FSK");
        assert_eq!(k.levels, 2);
        assert!((k.deviation_hz - 20e3).abs() < 3e3, "{k:?}");
        let rate = k.symbol_rate.expect("rate");
        assert!((rate - 10e3).abs() < 1.5e3, "rate {rate}");
        assert!((f.envelope.duty - 0.3).abs() < 0.08, "duty {}", f.envelope.duty);
        assert!((f.envelope.period_ms.expect("period") - 100.0).abs() < 5.0, "{:?}", f.envelope);
        assert!((f.envelope.burst_ms - 30.0).abs() < 3.0);
    }

    #[test]
    fn a_narrow_signal_beside_a_wide_target_is_measured_where_it_is() {
        // the sweep's bins are tens of kHz wide: a TETRA carrier's target can land 40 kHz below it and 400 kHz wide
        let fs = 4_560_000.0;
        let tetra = cs8_to_complex(&crate::tetra::synth_capture(&crate::tetra::demo_cell(), 0.5, fs, 300e3, 1));
        let mut rng = Rng(6);
        let carrier: Vec<Complex32> = (0..(fs * 0.5) as usize)
            .map(|i| Complex32::from_polar(0.4, ((i as f64 * 300e3 / fs).fract() * std::f64::consts::TAU) as f32) + Complex32::new(0.01 * rng.gauss(), 0.01 * rng.gauss()))
            .collect();
        let am = cs8_to_complex(&crate::am::synth_capture(fs, 300e3, 0.6, 0.3, 0.1, 0.01, 3));
        for (err, width) in [(-42e3, 392e3), (20e3, 250e3), (0.0, 24.5e3)] {
            let f = analyze(&tetra, fs, 300e3 + err, width);
            let at = f.centre_hz.expect("centre") as f64 + err;
            assert!(at.abs() < 300.0, "{err}: {at}");
            assert!((20e3..27e3).contains(&f.width_hz), "{err}: {}", f.width_hz);
            assert_eq!(crate::classify::classify(&f).class, "psk_continuous", "{err}");
            // a carrier is told by its line in the middle, and AM by its carrier: both need to be where it is
            for (what, x, class) in [("carrier", &carrier, "carrier"), ("AM", &am, "am")] {
                let f = analyze(x, fs, 300e3 + err, width);
                assert!((f.centre_hz.expect("centre") as f64 + err).abs() < 300.0, "{what} {err}: {:?}", f.centre_hz);
                assert_eq!(crate::classify::classify(&f).class, class, "{what} {err}: {f:?}");
            }
        }
        // wide signals are measured where the target says: an LTE carrier keeps its width, and no centre
        let f = analyze(&ofdm_signal(1024, 600, 72, 200, 0.5, 1), 15.36e6, 0.0, 9e6);
        assert!(f.centre_hz.is_none() && f.width_hz > 8e6, "{} {:?}", f.width_hz, f.centre_hz);
        // noise has no middle
        let noise: Vec<Complex32> = (0..(fs * 0.5) as usize).map(|_| Complex32::new(0.05 * rng.gauss(), 0.05 * rng.gauss())).collect();
        assert!(analyze(&noise, fs, 300e3, 25e3).centre_hz.is_none());
    }

    #[test]
    fn am_voice_has_a_carrier_and_no_constant_envelope() {
        let fs = 250e3;
        let mut rng = Rng(8);
        let x: Vec<Complex32> = (0..250_000)
            .map(|i| {
                let t = i as f64 / fs;
                let audio = 0.6 * (2.0 * std::f64::consts::PI * 700.0 * t).sin() * (2.0 * std::f64::consts::PI * 3.0 * t).sin();
                Complex32::new((0.4 * (1.0 + audio)) as f32 + 0.005 * rng.gauss(), 0.005 * rng.gauss())
            })
            .collect();
        let f = analyze(&x, fs, 0.0, 8e3);
        assert!(f.carrier_db > 10.0, "carrier {}", f.carrier_db);
        // shallow AM barely moves the envelope; the carrier line is what gives it away
        assert!(f.envelope.cv > 0.05, "cv {}", f.envelope.cv);
        assert!(f.fsk.is_none() && f.ofdm.is_none());
    }

    /// A bare carrier `noise` strong per component around it, with `depth` of AM by a 700 Hz tone.
    fn carrier(fs: f64, hz: f64, depth: f64, noise: f32, seed: u64) -> Vec<Complex32> {
        let mut rng = Rng(seed);
        let turn = |f: f64, i: usize| (i as f64 * f / fs).fract() * std::f64::consts::TAU;
        (0..(fs * 0.4) as usize)
            .map(|i| Complex32::from_polar((0.1 * (1.0 + depth * turn(700.0, i).sin())) as f32, turn(hz, i) as f32) + Complex32::new(noise * rng.gauss(), noise * rng.gauss()))
            .collect()
    }

    #[test]
    fn noise_on_a_bare_carrier_is_no_modulation() {
        let fs = 4_560_000.0;
        // from 32 down to 8 dB over the noise of a 25 kHz channel, where noise alone moves the envelope by 2 to 28%
        for (k, noise) in [0.02f32, 0.06, 0.12, 0.3].into_iter().enumerate() {
            let class = |depth: f64| {
                let f = analyze(&carrier(fs, 312_345.0, depth, noise, 5 + k as u64), fs, 300e3, 250e3);
                (crate::classify::classify(&f).class, f)
            };
            let (bare, f) = class(0.0);
            assert_eq!(bare, "carrier", "{noise}: {f:?}");
            assert!(f.am_depth.expect("a carrier") < 0.05, "{noise}: {f:?}");
            let (am, f) = class(0.5);
            assert_eq!(am, "am", "{noise}: {f:?}");
            assert!((f.am_depth.expect("a carrier") - 0.354).abs() < 0.06, "{noise}: {f:?}");
        }
    }

    #[test]
    fn a_neighbour_in_the_channel_is_no_modulation_either() {
        let fs = 250e3;
        let mut x = carrier(fs, 0.0, 0.0, 0.002, 3);
        for (v, n) in x.iter_mut().zip(carrier(fs, 6_100.0, 0.0, 0.0, 4)) {
            *v += n * 0.2;
        }
        let f = analyze(&x, fs, 0.0, 25e3);
        assert!(f.envelope.cv > 0.1 && f.am_depth == Some(0.0), "{f:?}");
    }

    #[test]
    fn a_target_with_nothing_steady_at_it_is_told_from_one_with_a_line() {
        let fs = 4_560_000.0;
        let stands = |x: &[Complex32], hz: f64| Steady::new(x, fs).and_then(|s| s.stands_db(hz, 250e3));
        // a line only 4 dB over the noise in a sweep's bin of 100 kHz, up to a bin away from its target
        let mut x = carrier(fs, 900e3, 0.0, 0.3, 9);
        for hz in [900e3, 845e3, 960e3] {
            assert!(stands(&x, hz).expect("held") > 10.0, "{hz}: {:?}", stands(&x, hz));
        }
        for hz in [-900e3, 400e3, 1400e3] {
            assert!(stands(&x, hz).expect("held").abs() < 1.5, "{hz}: {:?}", stands(&x, hz));
        }
        // packets passing by, a tenth of the time and far stronger, are not steady
        for (i, v) in x.iter_mut().enumerate().filter(|(i, _)| i % 90_000 < 9_000) {
            *v += Complex32::from_polar(1.0, ((i as f64 * -900e3 / fs).fract() * std::f64::consts::TAU) as f32);
        }
        assert!(stands(&x, -900e3).expect("held").abs() < 1.5, "{:?}", stands(&x, -900e3));
        // a station is there whatever its width; at the capture's edge, at its own DC or in too short a one, there is no
        // telling
        let turned = |(i, v): (usize, &Complex32)| v * Complex32::from_polar(1.0, ((i as f64 * 1e6 / fs).fract() * std::f64::consts::TAU) as f32);
        let station: Vec<Complex32> = ofdm_signal(256, 40, 18, 5000, 0.5, 2).iter().enumerate().map(turned).collect();
        assert!(Steady::new(&station, fs).and_then(|s| s.stands_db(1e6, 700e3)).expect("held") > 10.0);
        assert!(stands(&x, 1.8e6).is_none() && stands(&x, 100e3).is_none() && Steady::new(&x[..50_000], fs).is_none());
        assert!(stands(&vec![Complex32::default(); x.len()], 900e3).is_none());
    }
}
