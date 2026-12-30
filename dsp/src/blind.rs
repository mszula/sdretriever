//! Blind analysis: the modulation of a signal no decoder read, from the signal alone. First the symbol rate: the data
//! changes once a symbol, which leaves a line at the rate in the spectrum of the signal's power (the filter of phase
//! shift keying makes the envelope dip between symbols) or of how fast its phase turns (frequency shift keying). Then
//! the symbols at their instants, and what they are:
//! - Frequency shift keying: the levels the features found, read at each symbol, and the modulation index (neighbouring
//!   levels' distance over the symbol rate). Two levels half the symbol rate apart are MSK, and on air GMSK or GFSK
//!   (GSM, Bluetooth, DECT, AIS), whose filter blurs the levels on purpose: those get no picture.
//! - Phase shift keying: the power of the symbols that wipes the data off leaves a line: the square for BPSK, the fourth
//!   power for QPSK, the eighth for 8PSK. π/4-DQPSK turns by an odd number of eighths a symbol, so the fourth power of
//!   the turn is −1 rather than 1. 16-QAM has the fourth power's line too, but three amplitudes.
//! The name is a measurement, not a decoder's word: the card says so, and recognition names no service by it.

use rustfft::FftPlanner;
use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::constellation::{self, Constellation};

/// Samples looked at, at most.
const MOST: usize = 1 << 18;
/// A symbol rate's line must stand this far over the spectrum around it.
const LEAST_LINE_DB: f32 = 8.0;
/// Fewer symbols than this say too little.
const LEAST_SYMBOLS: usize = 200;
/// How strong the line of a power of the symbols must be (1 for clean symbols, about 0.15 for noise).
const POWER_LINE: f32 = 0.4;
/// Spread of the amplitude at the symbol instants over its mean, past which the symbols are taken for QAM.
const QAM_SPREAD: f32 = 0.2;
/// The receiving filter's roll-off: most systems use 0.2 to 0.35, and a wrong guess costs a little MER.
const ROLL_OFF: f64 = 0.3;
/// Symbols over which the symbol clock's phase is measured.
const BLOCK: usize = 64;
/// Empty symbols between bursts, so that the carrier is found again in each.
const GAP: usize = 24;

#[derive(Clone, Debug, Serialize)]
pub struct Symbols {
    /// bpsk, qpsk, pi4_dqpsk, psk8, qam16, fsk2, fsk4, gmsk
    pub modulation: &'static str,
    /// Symbols a second.
    pub symbol_rate: f32,
    /// How far the symbol rate's line stands over the spectrum around it, dB.
    pub line_db: f32,
    /// Frequency shift keying: neighbouring levels' distance over the symbol rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<f32>,
    #[serde(skip)]
    pub constellation: Option<Constellation>,
}

/// The modulation of `x` (a channel at `fs`, `width_hz` wide, brought to zero) in its active stretches `segments`
/// (start, end). `fsk` holds the number of levels, the deviation (Hz) and a rough symbol rate when the features found
/// frequency levels.
pub fn analyze(x: &[Complex32], fs: f64, width_hz: f64, segments: &[(usize, usize)], fsk: Option<(usize, f32, Option<f32>)>) -> Option<Symbols> {
    let mut segs: Vec<&[Complex32]> = Vec::new();
    let mut total = 0;
    for &(a, b) in segments {
        let b = b.min(x.len()).min(a + MOST - total);
        if b > a + 64 {
            segs.push(&x[a..b]);
            total += b - a;
        }
        if total >= MOST {
            break;
        }
    }
    if total < 4096 {
        return None;
    }
    let (lo, hi) = ((width_hz / 40.0).max(50.0), (1.3 * width_hz).min(0.45 * fs));
    let Some((m, deviation, rough)) = fsk else { return phase_keyed(&segs, fs, width_hz, lo, hi) };
    // near the rate the run lengths gave, if they gave one: a transmitter's steps can leave stronger lines higher up
    let (lo_f, hi_f) = rough.map_or((lo, hi), |r| ((0.6 * r as f64).max(lo), (1.6 * r as f64).min(hi)));
    let f = frequency_keyed(&segs, fs, lo_f, hi_f, m, deviation);
    // filtered phase shift keying turns its phase in steps, which can pass for levels of frequency (π/4-DQPSK's turns
    // of an odd eighth look like two); read at the symbols, such levels come out poor
    let poor = f.as_ref().is_none_or(|s| s.modulation != "gmsk" && s.constellation.as_ref().is_none_or(|c| c.mer_db < 10.0));
    if poor {
        if let Some(p) = phase_keyed(&segs, fs, width_hz, lo, hi) {
            return Some(p);
        }
    }
    f
}

/// How fast the phase turns, sample to sample, in radians.
fn turns(s: &[Complex32]) -> Vec<f32> {
    s.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect()
}

fn frequency_keyed(segs: &[&[Complex32]], fs: f64, lo: f64, hi: f64, m: usize, deviation: f32) -> Option<Symbols> {
    let turned: Vec<Vec<f32>> = segs.iter().map(|s| turns(s)).collect();
    let steps: Vec<Vec<f32>> = turned.iter().map(|t| t.windows(2).map(|w| (w[1] - w[0]).abs()).collect()).collect();
    let (rate, line_db) = rate_line(&steps, fs, lo, hi)?;
    let index = 2.0 * deviation / (m - 1) as f32 / rate as f32;
    let name = match m {
        2 if (0.35..0.7).contains(&index) => "gmsk",
        2 => "fsk2",
        _ => "fsk4",
    };
    let sps = fs / rate;
    // averaged over the whole symbol, as for square pulses, or over less of its middle, where a shaped one has left its
    // neighbours behind (a Nyquist pulse, as C4FM's, not at all): whichever reads the levels best
    let read = |n: usize| {
        let values: Vec<f32> = turned.iter().flat_map(|t| levels_at(&boxcar(t, n), sps)).collect();
        (values.len() >= LEAST_SYMBOLS).then(|| constellation::fsk(name, &values, m)).flatten()
    };
    let constellation = if name == "gmsk" || sps < 2.0 {
        None
    } else {
        [1.0, 0.5, 0.25].into_iter().filter_map(|k| read((k * sps).round().max(1.0) as usize)).max_by(|a, b| a.mer_db.total_cmp(&b.mer_db)).map(blind)
    };
    Some(Symbols { modulation: name, symbol_rate: rate as f32, line_db, index: Some(index), constellation })
}

/// The modulation's usual written name, as the card writes it.
pub fn shown(modulation: &str) -> &'static str {
    match modulation {
        "bpsk" => "BPSK",
        "qpsk" => "QPSK",
        "pi4_dqpsk" => "π/4-DQPSK",
        "psk8" => "8PSK",
        "qam16" => "16-QAM",
        "fsk2" => "2FSK",
        "fsk4" => "4FSK",
        "gmsk" => "GMSK",
        _ => "",
    }
}

fn blind(mut c: Constellation) -> Constellation {
    c.blind = true;
    c
}

/// The mean of the last `n` values at each one.
fn boxcar(v: &[f32], n: usize) -> Vec<f32> {
    let n = n.max(1);
    let mut out = Vec::with_capacity(v.len());
    let mut sum = 0f32;
    for (i, &x) in v.iter().enumerate() {
        sum += x;
        if i >= n {
            sum -= v[i - n];
        }
        out.push(sum / n.min(i + 1) as f32);
    }
    out
}

/// Frequency at each symbol: in each block of symbols, the instant (of 16 a symbol) that spreads the levels most, the
/// instants between blocks followed linearly.
fn levels_at(f: &[f32], sps: f64) -> Vec<f32> {
    const TRIES: usize = 16;
    let count = (f.len() as f64 / sps) as usize;
    if count < 16 {
        return Vec::new();
    }
    let at = |t: f64| {
        let i = t.floor() as usize;
        let fr = (t - i as f64) as f32;
        f[i] * (1.0 - fr) + f[(i + 1).min(f.len() - 1)] * fr
    };
    let nb = (count / BLOCK).max(1);
    let per = count / nb;
    let mut taus: Vec<f64> = (0..nb)
        .map(|b| {
            let spread = |tau: f64| {
                let v: Vec<f32> = (b * per..(b + 1) * per).map(|k| k as f64 * sps + tau).filter(|&t| t < (f.len() - 1) as f64).map(at).collect();
                let mean = v.iter().sum::<f32>() / v.len().max(1) as f32;
                v.iter().map(|x| (x - mean) * (x - mean)).sum::<f32>()
            };
            let best = (0..TRIES).max_by(|&a, &b| spread(a as f64 * sps / TRIES as f64).total_cmp(&spread(b as f64 * sps / TRIES as f64))).unwrap();
            best as f64 * sps / TRIES as f64
        })
        .collect();
    for i in 1..taus.len() {
        let d = taus[i] - taus[i - 1];
        taus[i] -= sps * (d / sps).round();
    }
    let tau_at = |k: usize| {
        let c = k as f64 / per as f64 - 0.5;
        if c <= 0.0 || nb == 1 {
            return taus[0];
        }
        let i = (c.floor() as usize).min(nb - 1);
        if i + 1 >= nb {
            return taus[nb - 1];
        }
        let fr = c - i as f64;
        taus[i] * (1.0 - fr) + taus[i + 1] * fr
    };
    (0..count).map(|k| k as f64 * sps + tau_at(k)).filter(|&t| t >= 0.0 && t < (f.len() - 1) as f64).map(at).collect()
}

fn phase_keyed(segs: &[&[Complex32]], fs: f64, width_hz: f64, lo: f64, hi: f64) -> Option<Symbols> {
    // the carrier's frequency first, so that what the powers of the symbols leave stays near zero
    let joined: Vec<Complex32> = segs.iter().flat_map(|s| s.iter().copied()).collect();
    let centre = crate::psk::centre(&joined, fs, 0.6 * width_hz);
    let step = Complex32::from_polar(1.0, (-2.0 * std::f64::consts::PI * centre / fs) as f32);
    let segs: Vec<Vec<Complex32>> = segs
        .iter()
        .map(|s| {
            let mut turn = Complex32::new(1.0, 0.0);
            s.iter()
                .map(|v| {
                    let out = v * turn;
                    turn *= step;
                    out
                })
                .collect()
        })
        .collect();
    let power: Vec<Vec<f32>> = segs.iter().map(|s| s.iter().map(|v| v.norm_sqr()).collect()).collect();
    let steps: Vec<Vec<f32>> = segs.iter().map(|s| turns(s).iter().map(|t| t.abs()).collect()).collect();
    let (rate, line_db) = [rate_line(&power, fs, lo, hi), rate_line(&steps, fs, lo, hi)].into_iter().flatten().max_by(|a, b| a.1.total_cmp(&b.1))?;
    let mut sps = fs / rate;
    if sps < 2.2 {
        return None;
    }
    // a slow signal in a wide channel: a quarter of a symbol averaged into one sample keeps the filter short and
    // barely touches the signal's band
    let d = if sps > 8.0 { (sps / 4.0).floor() as usize } else { 1 };
    let segs: Vec<Vec<Complex32>> =
        if d > 1 { segs.iter().map(|s| s.chunks_exact(d).map(|c| c.iter().sum::<Complex32>() / d as f32).collect()).collect() } else { segs };
    sps /= d as f64;
    let h = rrc(ROLL_OFF, sps, 6);
    let symbols: Vec<Vec<Complex32>> = segs.iter().map(|s| timed(&filter(s, &h), sps)).filter(|s| s.len() >= 24).collect();
    let count: usize = symbols.iter().map(|s| s.len()).sum();
    if count < LEAST_SYMBOLS {
        return None;
    }
    // one unit of power
    let p = symbols.iter().flatten().map(|v| v.norm_sqr()).sum::<f32>() / count as f32;
    let symbols: Vec<Vec<Complex32>> = symbols.iter().map(|s| s.iter().map(|v| v / p.sqrt()).collect()).collect();
    let mags: Vec<f32> = symbols.iter().flatten().map(|v| v.norm()).collect();
    let mean = mags.iter().sum::<f32>() / count as f32;
    let spread = (mags.iter().map(|m| (m - mean) * (m - mean)).sum::<f32>() / count as f32).sqrt() / mean.max(1e-9);
    let line = |m: i32, weighted: bool| power_line(&symbols, m, weighted);
    let joined: Vec<Complex32> = symbols.iter().flat_map(|s| s.iter().copied().chain(std::iter::repeat_n(Complex32::default(), GAP))).collect();
    let picture = |name: &'static str, m: usize, first: f32, ideal: &[Complex32]| {
        let points = constellation::onto_phases(&joined, m, first);
        let c = constellation::measure(name, 2, &points, ideal)?;
        (c.mer_db >= 6.0 && all_used(&points, ideal)).then(|| blind(c))
    };
    let quarter = std::f32::consts::FRAC_PI_4;
    let (name, constellation) = if line(2, false) > POWER_LINE {
        ("bpsk", picture("bpsk", 2, 0.0, &constellation::phases(2, 0.0)))
    } else if line(4, false) > POWER_LINE || (spread > QAM_SPREAD && line(4, true) > POWER_LINE) {
        if turned_by_odd_eighths(&symbols) {
            ("pi4_dqpsk", picture("pi4_dqpsk", 8, 0.0, &constellation::phases(8, 0.0)))
        } else {
            let qpsk = picture("qpsk", 4, quarter, &constellation::phases(4, quarter));
            let qam = (spread > QAM_SPREAD).then(|| picture("qam16", 4, quarter, &constellation::square(16))).flatten();
            match (qpsk, qam) {
                (q, Some(a)) if q.as_ref().is_none_or(|q| a.mer_db > q.mer_db + 3.0) => ("qam16", Some(a)),
                (q, _) => ("qpsk", q),
            }
        }
    } else if line(8, false) > POWER_LINE {
        ("psk8", picture("psk8", 8, 0.0, &constellation::phases(8, 0.0)))
    } else {
        return None;
    };
    // a name the picture does not bear out is no name: an AM carrier's phase stands still, which the square would take
    // for BPSK, but all its symbols lie on one point
    constellation.as_ref()?;
    Some(Symbols { modulation: name, symbol_rate: rate as f32, line_db, index: None, constellation })
}

/// Every ideal point holds a fair share of the symbols, each taken for the nearest one at unit power.
fn all_used(points: &[Complex32], ideal: &[Complex32]) -> bool {
    let p = points.iter().map(|v| v.norm_sqr()).sum::<f32>() / points.len().max(1) as f32;
    if p <= 0.0 {
        return false;
    }
    let mut count = vec![0usize; ideal.len()];
    for v in points {
        let v = v / p.sqrt();
        let i = (0..ideal.len()).min_by(|&a, &b| (v - ideal[a]).norm_sqr().total_cmp(&(v - ideal[b]).norm_sqr())).unwrap();
        count[i] += 1;
    }
    count.iter().all(|&c| c * ideal.len() * 4 >= points.len())
}

/// The strongest line between `lo` and `hi` Hz in the spectrum of the series (one a segment, its mean taken off),
/// averaged over all of them, and how far it stands over the spectrum around it (dB). A line at half the frequency
/// almost as strong is the rate, and the one found its second harmonic.
fn rate_line(series: &[Vec<f32>], fs: f64, lo: f64, hi: f64) -> Option<(f64, f32)> {
    let mut lens: Vec<usize> = series.iter().map(|s| s.len()).collect();
    lens.sort();
    let median = *lens.get(lens.len() / 2)?;
    let mut n = 256usize;
    while n * 2 <= median.min(1 << 15) {
        n *= 2;
    }
    let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
    let mut psd = vec![0f32; n / 2];
    let mut chunks = 0;
    for s in series {
        if s.len() < n / 2 {
            continue;
        }
        let mut start = 0;
        loop {
            let piece = &s[start..(start + n).min(s.len())];
            let mean = piece.iter().sum::<f32>() / piece.len() as f32;
            let win = crate::sweep::hann(piece.len());
            let mut buf: Vec<Complex32> = piece.iter().zip(&win).map(|(v, w)| Complex32::new((v - mean) * w, 0.0)).collect();
            buf.resize(n, Complex32::default());
            fft.process(&mut buf);
            for (k, p) in psd.iter_mut().enumerate() {
                *p += buf[k].norm_sqr();
            }
            chunks += 1;
            start += n / 2;
            if start + n > s.len() {
                break;
            }
        }
    }
    if chunks == 0 {
        return None;
    }
    let bin = fs / n as f64;
    let (k_lo, k_hi) = (((lo / bin).ceil() as usize).max(4), ((hi / bin).floor() as usize).min(n / 2 - 3));
    if k_hi < k_lo + 4 {
        return None;
    }
    let over = |k: usize| {
        let reach = (k / 4).max(16);
        let mut around: Vec<f32> = (k.saturating_sub(reach)..(k + reach + 1).min(n / 2)).filter(|&j| j.abs_diff(k) > 3).map(|j| psd[j]).collect();
        around.sort_by(f32::total_cmp);
        let floor = around.get(around.len() / 2).copied().unwrap_or(0.0).max(1e-30);
        10.0 * (psd[k] / floor).log10()
    };
    let peak = (k_lo..=k_hi).max_by(|&a, &b| psd[a].total_cmp(&psd[b]))?;
    let mut k = peak;
    let half = (peak / 2).saturating_sub(1)..=(peak / 2 + 1);
    if let Some(h) = half.filter(|&j| j >= k_lo).max_by(|&a, &b| psd[a].total_cmp(&psd[b])) {
        if over(h) >= LEAST_LINE_DB && over(h) >= over(peak) - 6.0 {
            k = h;
        }
    }
    let db = over(k);
    if db < LEAST_LINE_DB {
        return None;
    }
    let (a, b, c) = (psd[k - 1] as f64, psd[k] as f64, psd[k + 1] as f64);
    let d = a - 2.0 * b + c;
    let f = (k as f64 + if d.abs() > 1e-30 { 0.5 * (a - c) / d } else { 0.0 }) * bin;
    Some((f, db))
}

/// A root raised cosine at `sps` samples a symbol (any number), `span` symbols either side, unit gain at zero frequency.
pub(crate) fn rrc(alpha: f64, sps: f64, span: usize) -> Vec<f32> {
    let pi = std::f64::consts::PI;
    let half = (span as f64 * sps).round() as i64;
    let h: Vec<f64> = (-half..=half)
        .map(|i| {
            let t = i as f64 / sps;
            if t.abs() < 1e-9 {
                1.0 - alpha + 4.0 * alpha / pi
            } else if (t.abs() - 1.0 / (4.0 * alpha)).abs() < 1e-6 {
                alpha / 2f64.sqrt() * ((1.0 + 2.0 / pi) * (pi / (4.0 * alpha)).sin() + (1.0 - 2.0 / pi) * (pi / (4.0 * alpha)).cos())
            } else {
                ((pi * t * (1.0 - alpha)).sin() + 4.0 * alpha * t * (pi * t * (1.0 + alpha)).cos()) / (pi * t * (1.0 - (4.0 * alpha * t).powi(2)))
            }
        })
        .collect();
    let sum: f64 = h.iter().sum();
    h.iter().map(|v| (v / sum) as f32).collect()
}

/// `x` through the taps `h`, centred: the output keeps the input's timing and length.
fn filter(x: &[Complex32], h: &[f32]) -> Vec<Complex32> {
    let half = h.len() / 2;
    (0..x.len())
        .map(|i| {
            let mut acc = Complex32::default();
            for (j, &c) in h.iter().enumerate() {
                if let Some(v) = (i + j).checked_sub(half).and_then(|k| x.get(k)) {
                    acc += v * c;
                }
            }
            acc
        })
        .collect()
}

/// Catmull–Rom between samples.
fn cubic(y: &[Complex32], t: f64) -> Complex32 {
    let i = t.floor() as usize;
    let f = (t - i as f64) as f32;
    let at = |k: isize| y[(i as isize + k).clamp(0, y.len() as isize - 1) as usize];
    let (p0, p1, p2, p3) = (at(-1), at(0), at(1), at(2));
    let f2 = f * f;
    let f3 = f2 * f;
    (p1 * 2.0 + (p2 - p0) * f + (p0 * 2.0 - p1 * 5.0 + p2 * 4.0 - p3) * f2 + (p1 * 3.0 - p0 - p2 * 3.0 + p3) * f3) * 0.5
}

/// Symbols at their best instants, `sps` samples apart (any number): the clock's phase by Oerder and Meyr in each
/// block, between blocks linearly (as psk::symbols, for a rate known only as a number).
fn timed(y: &[Complex32], sps: f64) -> Vec<Complex32> {
    let count = (y.len() as f64 / sps) as usize;
    if count < 24 {
        return Vec::new();
    }
    let nb = (count / BLOCK).max(1);
    let per = count / nb;
    let mut angles: Vec<f64> = (0..nb)
        .map(|b| {
            let (a, z) = ((b * per) as f64 * sps, ((b + 1) * per) as f64 * sps);
            let mut e = Complex32::default();
            for n in a as usize..(z as usize).min(y.len()) {
                let ph = -2.0 * std::f64::consts::PI * n as f64 / sps;
                e += Complex32::from_polar(y[n].norm_sqr(), ph as f32);
            }
            e.arg() as f64
        })
        .collect();
    for i in 1..angles.len() {
        let d = (angles[i] - angles[i - 1] + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
        angles[i] = angles[i - 1] + d;
    }
    let tau: Vec<f64> = angles.iter().map(|a| -a * sps / std::f64::consts::TAU).collect();
    let tau_at = |k: usize| {
        let c = k as f64 / per as f64 - 0.5;
        if c <= 0.0 || nb == 1 {
            return tau[0];
        }
        let i = (c.floor() as usize).min(nb - 1);
        if i + 1 >= nb {
            return tau[nb - 1];
        }
        let fr = c - i as f64;
        tau[i] * (1.0 - fr) + tau[i + 1] * fr
    };
    (0..count).map(|k| k as f64 * sps + tau_at(k)).filter(|&t| t >= 1.0 && t < (y.len() - 2) as f64).map(|t| cubic(y, t)).collect()
}

/// How strong the line of the `m`-th power of the symbols is: 1 when the power wipes the data off entirely. The power
/// spectrum is averaged over pieces of each segment (a burst's carrier phase is its own). `weighted` keeps the
/// amplitude (for QAM, whose outer points carry the line), otherwise only the phase counts.
fn power_line(segs: &[Vec<Complex32>], m: i32, weighted: bool) -> f32 {
    const PIECE: usize = 256;
    const N: usize = 1024;
    let fft = FftPlanner::<f32>::new().plan_fft_forward(N);
    let mut psd = vec![0f32; N];
    let mut pieces = 0;
    for s in segs {
        for piece in s.chunks(PIECE).filter(|p| p.len() >= 64) {
            let u: Vec<Complex32> = piece
                .iter()
                .map(|v| {
                    let n = v.norm();
                    if weighted { v.powi(m) } else if n > 0.0 { (v / n).powi(m) } else { Complex32::default() }
                })
                .collect();
            let scale = if weighted { u.iter().map(|v| v.norm()).sum::<f32>() } else { u.len() as f32 };
            if scale <= 0.0 {
                continue;
            }
            let mut buf = u.clone();
            buf.resize(N, Complex32::default());
            fft.process(&mut buf);
            for (p, v) in psd.iter_mut().zip(&buf) {
                *p += v.norm_sqr() / (scale * scale);
            }
            pieces += 1;
        }
    }
    if pieces == 0 {
        return 0.0;
    }
    (psd.iter().cloned().fold(0.0, f32::max) / pieces as f32).sqrt()
}

/// π/4-DQPSK: from one symbol to the next the phase turns by an odd number of eighths, so the fourth power of the turn
/// is −1 (QPSK's whole quarters make it 1).
fn turned_by_odd_eighths(segs: &[Vec<Complex32>]) -> bool {
    let mut sum = Complex32::default();
    for s in segs {
        for w in s.windows(2) {
            let d = w[1] * w[0].conj();
            let n = d.norm();
            if n > 0.0 {
                sum += (d / n).powi(4);
            }
        }
    }
    sum.re < 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::analyze as features;
    use crate::psk::{Pass, place};
    use crate::voice::Lcg;

    const FS: f64 = 1_000_000.0;
    const OFFSET: f64 = 100e3;

    /// `n` symbols of a modulation, as they leave the transmitter.
    fn symbols(name: &str, n: usize, g: &mut Lcg) -> Vec<Complex32> {
        let pick = |g: &mut Lcg, m: usize| ((g.next() + 0.5) * m as f32) as usize % m;
        let mut phase = 0f32;
        (0..n)
            .map(|_| match name {
                "bpsk" => constellation::phases(2, 0.0)[pick(g, 2)],
                "qpsk" => constellation::phases(4, std::f32::consts::FRAC_PI_4)[pick(g, 4)],
                "psk8" => constellation::phases(8, 0.0)[pick(g, 8)],
                "qam16" => constellation::square(16)[pick(g, 16)],
                _ => {
                    phase += (2 * pick(g, 4) + 1) as f32 * std::f32::consts::FRAC_PI_4;
                    Complex32::from_polar(1.0, phase)
                }
            })
            .collect()
    }

    /// The symbols on air at `rate`, `snr_db` over the noise in a band of the symbol rate, the receiver tuned 700 Hz
    /// off and the transmitter's clock 40 ppm fast.
    fn on_air(name: &str, rate: f64, alpha: f64, snr_db: f64, seed: u64) -> Vec<Complex32> {
        let mut g = Lcg(seed);
        let s = symbols(name, (0.3 * rate) as usize, &mut g);
        let pass = Pass { seconds: 0.3, fs: FS, offset_hz: OFFSET + 700.0, doppler_hz_s: 0.0, drift_ppm: 40.0, noise: 0.0, start_s: 0.0 };
        let clean = place(&s, rate, alpha, false, &pass, seed);
        let p = clean.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / clean.len() as f64;
        let noise = crate::voice::noise_for(snr_db, p, rate, FS);
        clean.iter().map(|v| v + Complex32::new(noise * g.next(), noise * g.next())).collect()
    }

    fn read(x: &[Complex32], width: f64) -> Option<Symbols> {
        features(x, FS, OFFSET, width).symbols
    }

    #[test]
    fn each_phase_keyed_modulation_and_its_rate() {
        for (name, rate, alpha) in [("bpsk", 1200.0, 0.35), ("bpsk", 4800.0, 0.35), ("qpsk", 18_000.0, 0.35), ("pi4_dqpsk", 18_000.0, 0.35), ("psk8", 10_500.0, 0.3), ("qam16", 25_000.0, 0.25)] {
            let x = on_air(name, rate, alpha, 25.0, 3);
            let s = read(&x, rate * (1.0 + alpha)).unwrap_or_else(|| panic!("{name}: nothing"));
            let c = s.constellation.as_ref().unwrap_or_else(|| panic!("{name}: no picture"));
            assert_eq!(s.modulation, name, "{s:?}");
            assert!(((s.symbol_rate as f64 - rate) / rate).abs() < 0.003, "{name}: {}", s.symbol_rate);
            assert!(c.blind && c.mer_db > 15.0, "{name}: {}", c.mer_db);
        }
    }

    #[test]
    fn recognition_names_the_modulation_and_no_service() {
        let f = features(&on_air("pi4_dqpsk", 18_000.0, 0.35, 25.0, 7), FS, OFFSET, 24_300.0);
        let c = crate::classify::classify(&f);
        assert_eq!((c.class, c.family), ("psk_continuous", "data"));
        let said = |k: &str| c.evidence.iter().find(|e| e.key == k).unwrap_or_else(|| panic!("{k}: {:?}", c.evidence));
        assert_eq!(said("modulation").detail.as_deref(), Some("π/4-DQPSK"));
        assert!((said("symbol_rate").value - 18_000.0).abs() < 50.0);
        // levels that were only the steps of the phase are gone
        assert!(f.fsk.is_none());
    }

    #[test]
    fn through_noise_the_name_holds_and_mer_falls() {
        for (name, rate, snr) in [("qpsk", 18_000.0, 12.0), ("pi4_dqpsk", 18_000.0, 12.0), ("bpsk", 4800.0, 8.0), ("psk8", 10_500.0, 16.0)] {
            let clean = read(&on_air(name, rate, 0.35, 30.0, 5), rate * 1.35).and_then(|s| s.constellation).map(|c| c.mer_db);
            let s = read(&on_air(name, rate, 0.35, snr, 5), rate * 1.35).unwrap_or_else(|| panic!("{name} at {snr} dB: nothing"));
            let mer = s.constellation.as_ref().map(|c| c.mer_db);
            assert_eq!(s.modulation, name, "{snr} dB");
            assert!(mer.unwrap() < clean.unwrap() - 5.0, "{name}: {mer:?} {clean:?}");
        }
    }

    #[test]
    fn bursts_each_on_their_own_carrier_phase() {
        // TDMA: 300-symbol QPSK bursts with gaps, each starting at a phase of its own
        let rate = 25_000.0;
        let mut g = Lcg(9);
        let pass = Pass { seconds: 0.02, fs: FS, offset_hz: OFFSET - 400.0, doppler_hz_s: 0.0, drift_ppm: -30.0, noise: 0.0, start_s: 0.002 };
        let mut x = Vec::new();
        for b in 0..12 {
            let turn = Complex32::from_polar(1.0, b as f32 * 1.3);
            let s: Vec<Complex32> = symbols("qpsk", 300, &mut g).iter().map(|v| v * turn).collect();
            x.extend(place(&s, rate, 0.35, false, &pass, b));
        }
        let p = x.iter().map(|v| v.norm_sqr() as f64).sum::<f64>() / x.len() as f64;
        let noise = crate::voice::noise_for(30.0, p, rate, FS);
        let x: Vec<Complex32> = x.iter().map(|v| v + Complex32::new(noise * g.next(), noise * g.next())).collect();
        let f = features(&x, FS, OFFSET, rate * 1.35);
        assert!(f.envelope.duty < 0.9, "{:?}", f.envelope);
        let s = f.symbols.expect("symbols");
        assert_eq!(s.modulation, "qpsk");
        assert!(((s.symbol_rate as f64 - rate) / rate).abs() < 0.003, "{}", s.symbol_rate);
        assert!(s.constellation.unwrap().mer_db > 15.0);
    }

    #[test]
    fn frequency_keyed_levels_rate_and_index() {
        let fs = 240_000.0;
        // POCSAG ±4.5 kHz at 1200 bit/s; P25's C4FM, ±1.8 kHz at 4800; dPMR's 4FSK at 2400; D-STAR's GMSK at 4800
        let cases: [(&str, Vec<Complex32>, f64, &str, f64); 4] = [
            ("POCSAG", crate::pager::synth_capture("POCSAG", 2.0, fs, 30e3, 0.02, 4), 12.5e3, "fsk2", 1200.0),
            ("P25", crate::voice::synth_capture_of("P25", 2.0, fs, 30e3, 0.02, 4), 12.5e3, "fsk4", 4800.0),
            ("dPMR", crate::voice::synth_capture_of("dPMR", 2.0, fs, 30e3, 0.02, 4), 6.25e3, "fsk4", 2400.0),
            ("D-STAR", crate::voice::synth_capture_of("D-STAR", 2.0, fs, 30e3, 0.02, 4), 6.25e3, "gmsk", 4800.0),
        ];
        for (what, x, width, name, rate) in cases {
            let f = crate::features::analyze(&x, fs, 30e3, width);
            let s = f.symbols.unwrap_or_else(|| panic!("{what}: nothing, {:?}", f.fsk));
            assert_eq!(s.modulation, name, "{what}");
            assert!(((s.symbol_rate as f64 - rate) / rate).abs() < 0.01, "{what}: {}", s.symbol_rate);
            assert_eq!(s.constellation.is_some(), name != "gmsk", "{what}");
            assert!(s.constellation.is_none_or(|c| c.blind && c.mer_db > 12.0), "{what}");
        }
    }

    #[test]
    fn a_target_the_sweep_put_beside_the_signal() {
        // the sweep's bins are tens of kHz wide: a TETRA carrier's target can land 40 kHz off it, and as wide as 400 kHz
        let fs = 4_560_000.0;
        let x = crate::filter::cs8_to_complex(&crate::tetra::synth_capture(&crate::tetra::demo_cell(), 0.5, fs, 300e3, 1));
        for (err, width) in [(0.0, 24_500.0), (8e3, 24_500.0), (-42e3, 24_500.0), (-42e3, 392e3), (0.0, 392e3)] {
            let s = crate::features::analyze(&x, fs, 300e3 + err, width).symbols.unwrap_or_else(|| panic!("{err}: nothing"));
            let mer = s.constellation.as_ref().map(|c| c.mer_db);
            assert_eq!(s.modulation, "pi4_dqpsk", "{err}");
            assert!((s.symbol_rate - 18_000.0).abs() < 20.0, "{err}: {}", s.symbol_rate);
            assert!(mer.unwrap() > 20.0, "{err}: {mer:?}");
        }
    }

    #[test]
    fn no_name_for_what_has_no_symbols() {
        let fs = 240_000.0;
        let mut g = Lcg(2);
        let noise: Vec<Complex32> = (0..480_000).map(|_| Complex32::new(0.3 * g.next(), 0.3 * g.next())).collect();
        let am = crate::filter::cs8_to_complex(&crate::am::synth_capture(fs, 30e3, 2.0, 2.0, 0.0, 0.01, 3));
        let fm = crate::nfm::synth(fs, 30e3, 2.0, 2.0, 0.0, true, crate::nfm::Squelch::Tone(88.5), 0.01, 0.0, 3);
        let carrier: Vec<Complex32> = (0..480_000).map(|i| Complex32::from_polar(0.4, (i as f32 * 0.7854) % std::f32::consts::TAU) + Complex32::new(0.01 * g.next(), 0.01 * g.next())).collect();
        for (what, x, offset, width) in [("noise", noise, 0.0, 25e3), ("AM voice", am, 30e3, 8e3), ("FM voice", fm, 30e3, 11e3), ("carrier", carrier, 30e3, 2e3)] {
            let f = crate::features::analyze(&x, fs, offset, width);
            assert!(f.symbols.is_none(), "{what}: {:?}", f.symbols);
        }
    }
}
