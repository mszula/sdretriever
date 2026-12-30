//! What a signal looks like where its receiver decides: the points of its constellation, or for frequency shift keying
//! the frequency at each symbol, and how far they lie from where they belong. The signal's card draws them. A decoder
//! that confirmed a signal hands over the symbols it decided on, on its carrier and its clock, and this file measures
//! them.
//!
//! The measure is the modulation error ratio (ETSI TR 101 290, clause 9.11): MER = 10·log10(Σ|ideal|² / Σ|error|²),
//! each point taken for the nearest ideal one after the gain that fits them best. With a good receiver it is the
//! signal-to-noise ratio at the decisions. A filter, clock or carrier that is off pulls it down, and the picture shows
//! smeared, stretched or turning clouds. A point decided wrongly lies nearer another ideal one, so on a weak signal
//! (below about 6 dB for QPSK) the number reads a little high.
//!
//! Gaussian frequency shift keying (GMSK, GFSK) has no such points: its filter runs each symbol into the next on
//! purpose, so a clean signal's frequency at a decision depends on its neighbours. For it the card draws an eye
//! diagram, the frequency from a symbol before each decision to a symbol after it, all laid over each other, and the
//! measure is the FSK error: how far the frequency lies from the course its symbols give it, as a share of the
//! deviation (the RMS over every sample, as instruments measure it).

use rustfft::num_complex::Complex32;
use serde::Serialize;

/// Fewer symbols than this say too little.
const LEAST: usize = 48;
/// At most this many points go to the card; MER counts all of them.
const SHOWN: usize = 640;
/// The points as integers: one unit of an ideal constellation with a mean power of one.
pub const UNIT: f32 = 40.0;
/// MER is not given above this: the rest is the 8-bit converter and rounding.
const MOST_DB: f32 = 45.0;
/// Symbols over which the carrier's phase is followed (an odd number, the symbol in the middle).
const WINDOW: usize = 33;
/// An OFDM channel's MER goes in at most this many groups of neighbouring carriers, each of this many cells or more.
const GROUPS: usize = 96;
const GROUP_LEAST: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Constellation {
    /// bpsk, qpsk, oqpsk, pi4_dqpsk, dqpsk, d8psk, sdpsk, qam16, qam64, fsk4
    pub modulation: &'static str,
    /// Two numbers a point (I and Q), or one: the frequency, for frequency shift keying.
    pub dims: u8,
    /// Points from the whole capture, `dims` numbers each, UNIT to a unit.
    pub points: Vec<i8>,
    /// Where they belong, the same way.
    pub ideal: Vec<i8>,
    pub mer_db: f32,
    /// Symbols measured.
    pub symbols: u32,
    /// The carrier it was read on, where one capture holds several (LTE, 5G).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freq_hz: Option<f64>,
    /// Measured on a modulation the signal alone suggested (blind.rs), not on a decoder's word.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blind: bool,
    /// For OFDM, the MER across the channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub carriers: Option<Carriers>,
}

/// An OFDM channel's MER carrier by carrier, in groups of neighbours: multipath fades some stretches of it, a narrow
/// interferer hits a few carriers, and a receiver's clock error the ones far from the middle.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Carriers {
    /// From the lowest carrier up, dB; none where too few cells fell in a group (pilots, the middle carrier).
    pub mer_db: Vec<Option<f32>>,
    /// Carriers a group.
    pub per_group: u32,
    /// Between neighbouring carriers.
    pub spacing_hz: f32,
}

/// `m` phases a turn, the first at `first` radians.
pub fn phases(m: usize, first: f32) -> Vec<Complex32> {
    (0..m).map(|k| Complex32::from_polar(1.0, first + k as f32 * std::f32::consts::TAU / m as f32)).collect()
}

/// Square QAM of `m` points (16, 64), with a mean power of one.
pub fn square(m: usize) -> Vec<Complex32> {
    let side = (m as f32).sqrt().round() as i32;
    let axis: Vec<f32> = (0..side).map(|i| (2 * i - side + 1) as f32).collect();
    let pts: Vec<Complex32> = axis.iter().flat_map(|&q| axis.iter().map(move |&i| Complex32::new(i, q))).collect();
    let p = pts.iter().map(|v| v.norm_sqr()).sum::<f32>() / pts.len() as f32;
    pts.iter().map(|v| v / p.sqrt()).collect()
}

/// `m` equally spaced levels on the real axis (four: ±1 and ±3), with a mean power of one.
pub fn levels(m: usize) -> Vec<Complex32> {
    let pts: Vec<f32> = (0..m).map(|i| (2 * i as i32 - m as i32 + 1) as f32).collect();
    let p = pts.iter().map(|v| v * v).sum::<f32>() / m as f32;
    pts.iter().map(|v| Complex32::new(v / p.sqrt(), 0.0)).collect()
}

fn nearest(v: Complex32, ideal: &[Complex32]) -> Complex32 {
    *ideal.iter().min_by(|a, b| (v - **a).norm_sqr().total_cmp(&(v - **b).norm_sqr())).unwrap()
}

fn to_i8(v: f32) -> i8 {
    (v * UNIT).round().clamp(-127.0, 127.0) as i8
}

/// Symbols measured against the ideal points: scaled to them, the MER over all of them, and a share spread over the
/// capture for the card. For FSK the levels go in as real numbers, with what a tuning error adds taken off.
pub fn measure(modulation: &'static str, dims: u8, points: &[Complex32], ideal: &[Complex32]) -> Option<Constellation> {
    let pts: Vec<Complex32> = points.iter().copied().filter(|v| v.re.is_finite() && v.im.is_finite()).collect();
    let g = gain(&pts, ideal)?;
    let (mut sig, mut err) = (0f32, 0f32);
    for v in &pts {
        let d = nearest(v * g, ideal);
        sig += d.norm_sqr();
        err += (v * g - d).norm_sqr();
    }
    let mer_db = mer(sig, err);
    let shown = pts.len().min(SHOWN);
    let mut out = Vec::with_capacity(dims as usize * shown);
    for v in (0..shown).map(|i| pts[i * pts.len() / shown]) {
        out.push(to_i8(v.re * g));
        if dims == 2 {
            out.push(to_i8(v.im * g));
        }
    }
    let ideal = ideal.iter().flat_map(|v| if dims == 2 { vec![to_i8(v.re), to_i8(v.im)] } else { vec![to_i8(v.re)] }).collect();
    Some(Constellation { modulation, dims, points: out, ideal, mer_db, symbols: pts.len() as u32, freq_hz: None, blind: false, carriers: None })
}

/// The gain that fits the points to the ideal ones best, the decisions taken again with it a few times.
fn gain(pts: &[Complex32], ideal: &[Complex32]) -> Option<f32> {
    if pts.len() < LEAST || ideal.is_empty() {
        return None;
    }
    let energy: f32 = pts.iter().map(|v| v.norm_sqr()).sum();
    if energy <= 0.0 {
        return None;
    }
    let mut g = (pts.len() as f32 / energy).sqrt();
    for _ in 0..4 {
        let fit: f32 = pts.iter().map(|v| (v.conj() * nearest(v * g, ideal)).re).sum();
        if fit <= 0.0 {
            return None;
        }
        g = fit / energy;
    }
    Some(g)
}

fn mer(sig: f32, err: f32) -> f32 {
    (10.0 * (sig / err.max(sig * 1e-9)).log10()).min(MOST_DB)
}

/// `measure` for the cells of OFDM, each with its carrier (0 the lowest of `count`, `spacing_hz` apart): the MER is
/// given across the channel too.
pub fn measure_carriers(modulation: &'static str, cells: &[(Complex32, u32)], count: u32, spacing_hz: f64, ideal: &[Complex32]) -> Option<Constellation> {
    let cells: Vec<(Complex32, u32)> = cells.iter().copied().filter(|(v, k)| v.re.is_finite() && v.im.is_finite() && *k < count).collect();
    let pts: Vec<Complex32> = cells.iter().map(|c| c.0).collect();
    let mut c = measure(modulation, 2, &pts, ideal)?;
    let g = gain(&pts, ideal)?;
    let per_group = (count as usize).div_ceil(GROUPS).max(1);
    let groups = (count as usize).div_ceil(per_group);
    let mut sums = vec![(0f32, 0f32, 0usize); groups];
    for (v, k) in &cells {
        let d = nearest(v * g, ideal);
        let s = &mut sums[*k as usize / per_group];
        *s = (s.0 + d.norm_sqr(), s.1 + (v * g - d).norm_sqr(), s.2 + 1);
    }
    let mer_db = sums.iter().map(|&(sig, err, n)| (n >= GROUP_LEAST).then(|| (mer(sig, err) * 10.0).round() / 10.0)).collect();
    c.carriers = Some(Carriers { mer_db, per_group: per_group as u32, spacing_hz: spacing_hz as f32 });
    Some(c)
}

/// Levels of frequency shift keying, in any unit, measured against `m` levels. What a tuning error adds, and the
/// scale, are fitted to the nearest levels a few times: data that is not spread evenly over the levels (idle words,
/// a preamble) would move a plain mean.
pub fn fsk(modulation: &'static str, values: &[f32], m: usize) -> Option<Constellation> {
    let v: Vec<f32> = values.iter().copied().filter(|v| v.is_finite()).collect();
    let n = v.len() as f32;
    if v.len() < LEAST {
        return None;
    }
    let ideal: Vec<f32> = levels(m).iter().map(|l| l.re).collect();
    let nearest = |x: f32| *ideal.iter().min_by(|a, b| (x - **a).abs().total_cmp(&(x - **b).abs())).unwrap();
    // to begin with, the levels spread evenly: the mean is the offset, and the spread the scale of unit power
    let mut b = v.iter().sum::<f32>() / n;
    let mut a = (v.iter().map(|x| (x - b) * (x - b)).sum::<f32>() / n).sqrt();
    for _ in 0..4 {
        if a <= 0.0 {
            return None;
        }
        // least squares of v = a·d + b, d the nearest level of each
        let d: Vec<f32> = v.iter().map(|x| nearest((x - b) / a)).collect();
        let (sd, sdd) = (d.iter().sum::<f32>(), d.iter().map(|x| x * x).sum::<f32>());
        let (sv, sdv) = (v.iter().sum::<f32>(), d.iter().zip(&v).map(|(d, x)| d * x).sum::<f32>());
        let det = n * sdd - sd * sd;
        if det.abs() > 1e-9 * n * n {
            a = (n * sdv - sd * sv) / det;
        }
        b = (sv - a * sd) / n;
    }
    let pts: Vec<Complex32> = v.iter().map(|x| Complex32::new(x - b, 0.0)).collect();
    measure(modulation, 1, &pts, &levels(m))
}

/// Symbols of phase shift keying (`m` phases, the first at `first`), turned onto those phases. What is left of the
/// carrier's frequency and phase comes from the m-th power, which is the same for every symbol: the frequency over
/// the whole stretch, the phase over WINDOW symbols around each one. Only where the signal stands well over the noise
/// (bursts, and not the gaps between them), each stretch on its own. The phase is known only to a step of the
/// constellation, which looks the same either way.
pub fn onto_phases(s: &[Complex32], m: usize, first: f32) -> Vec<Complex32> {
    let mut out = Vec::new();
    for (a, b) in stretches(s) {
        let r = &s[a..b];
        let power = |v: &Complex32| {
            let n = v.norm();
            if n > 0.0 { (v / n).powi(m as i32) } else { Complex32::default() }
        };
        let u: Vec<Complex32> = r.iter().map(power).collect();
        let w = u.windows(2).map(|p| p[1] * p[0].conj()).sum::<Complex32>().arg() / m as f32;
        let r: Vec<Complex32> = r.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(1.0, -w * k as f32)).collect();
        let mut sum = vec![Complex32::default()];
        for v in r.iter().map(power) {
            let last = *sum.last().unwrap();
            sum.push(last + v);
        }
        let step = std::f32::consts::TAU / m as f32;
        let mut prev: Option<f32> = None;
        for (k, v) in r.iter().enumerate() {
            let (lo, hi) = (k.saturating_sub(WINDOW / 2), (k + WINDOW / 2 + 1).min(r.len()));
            let mut phi = ((sum[hi] - sum[lo]).arg() - m as f32 * first) / m as f32;
            // the m-th power knows the phase to a step: the one nearest the last
            if let Some(p) = prev {
                phi += ((p - phi) / step).round() * step;
            }
            prev = Some(phi);
            out.push(v * Complex32::from_polar(1.0, -phi));
        }
    }
    out
}

/// Stretches of at least 24 symbols where the power (over 8 symbols) is more than a quarter of what the strongest
/// tenth of them have: a continuous signal is one stretch, a burst is one each.
fn stretches(s: &[Complex32]) -> Vec<(usize, usize)> {
    const AVG: usize = 8;
    if s.len() < 24 {
        return Vec::new();
    }
    let mut acc = vec![0f32];
    for v in s {
        let last = *acc.last().unwrap();
        acc.push(last + v.norm_sqr());
    }
    let smooth: Vec<f32> = (0..s.len())
        .map(|k| {
            let (lo, hi) = (k.saturating_sub(AVG / 2), (k + AVG / 2).min(s.len()));
            (acc[hi] - acc[lo]) / (hi - lo) as f32
        })
        .collect();
    let mut sorted = smooth.clone();
    sorted.sort_by(f32::total_cmp);
    let top = sorted[sorted.len() * 9 / 10];
    let mut out = Vec::new();
    let mut k = 0;
    while k < s.len() {
        if smooth[k] <= 0.25 * top {
            k += 1;
            continue;
        }
        let a = k;
        while k < s.len() && smooth[k] > 0.25 * top {
            k += 1;
        }
        // the edges of a burst are half on, half off
        let (a, b) = (a + AVG / 2, k.saturating_sub(AVG / 2));
        if b >= a + 24 {
            out.push((a, b));
        }
    }
    out
}

/// Several captures' (or bursts') symbols together, at most `most` of them, spread over all.
pub(crate) fn keep<T: Copy>(into: &mut Vec<T>, more: &[T], most: usize) {
    into.extend_from_slice(more);
    if into.len() > most {
        let step = into.len().div_ceil(most);
        *into = into.iter().step_by(step).copied().collect();
    }
}

/// The same for the points of one burst or frame, brought to unit power first: transmitters near and far, each at
/// its own level, would otherwise stretch every point of the constellation along its own direction.
pub(crate) fn keep_burst(into: &mut Vec<Complex32>, burst: &[Complex32], most: usize) {
    let power = burst.iter().map(|p| p.norm_sqr()).sum::<f32>() / burst.len().max(1) as f32;
    if power > 0.0 && power.is_finite() {
        let g = power.sqrt().recip();
        keep(into, &burst.iter().map(|p| p * g).collect::<Vec<_>>(), most);
    }
}

// ---------- Gaussian frequency shift keying ----------

/// What a decoder of Gaussian FSK read, drawn as an eye diagram.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Eye {
    /// gmsk or gfsk
    pub modulation: &'static str,
    /// Values a symbol in the traces.
    pub per_symbol: u8,
    /// The frequency from a symbol before a decision to a symbol after it, 2·per_symbol + 1 values a trace, UNIT to
    /// the deviation (where a long run of one symbol goes).
    pub traces: Vec<i8>,
    /// How far the frequency lies from the course its symbols give it, RMS over every sample, a share of the deviation.
    pub error: f32,
    /// The deviation, where the decoder knows the scale of its frequency.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deviation_hz: Option<f32>,
    pub symbols: u32,
}

/// Values a symbol in the traces, and at most this many traces.
const EYE_STEPS: usize = 8;
const EYE_TRACES: usize = 96;
/// A stretch is measured in blocks of about this many symbols, each with its own carrier error, deviation and clock.
const EYE_BLOCK: usize = 200;

/// The frequency of one symbol of Gaussian FSK (bandwidth-time `bt`) `tau` symbols from its centre: a rectangle a
/// symbol long through the Gaussian filter, so that a long run of one symbol comes to 1.
pub(crate) fn gaussian_pulse(bt: f64, tau: f64) -> f64 {
    let k = 2.0 * std::f64::consts::PI * bt / 2f64.ln().sqrt();
    let q = |x: f64| 0.5 * (1.0 - crate::gsm::erf(x / std::f64::consts::SQRT_2));
    q(k * (tau - 0.5)) - q(k * (tau + 0.5))
}

/// The mean of `w` values around each one (fewer at the ends).
fn smooth(v: &[f32], w: usize) -> Vec<f32> {
    let mut acc = vec![0f64; v.len() + 1];
    for (i, x) in v.iter().enumerate() {
        acc[i + 1] = acc[i] + *x as f64;
    }
    (0..v.len())
        .map(|i| {
            let (lo, hi) = (i.saturating_sub(w / 2), (i + w - w / 2).min(v.len()));
            ((acc[hi] - acc[lo]) / (hi - lo) as f64) as f32
        })
        .collect()
}

/// The frequency a sample (the phase turned from each to the next) of complex samples.
pub fn frequency(x: &[Complex32]) -> Vec<f32> {
    x.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect()
}

/// `v` between its samples, `t` within it.
fn between(v: &[f32], t: f64) -> f32 {
    let k = (t.max(0.0) as usize).min(v.len() - 2);
    let f = (t - k as f64) as f32;
    v[k] * (1.0 - f) + v[k + 1] * f
}

/// The eye of Gaussian FSK from the frequency over the stretches a decoder read (packets whose check held), in any
/// unit, `sps` samples a symbol; `hz` is that unit in Hz where the decoder knows it. The symbols are decided again on
/// the frequency averaged over a symbol. The course they give (pulses of `bt`) and the frequency, both averaged over
/// half a symbol, are fitted to each other block by block, for the deviation and what is left of the carrier's error.
pub fn eye(modulation: &'static str, stretches: &[&[f32]], sps: f64, bt: f64, hz: Option<f64>) -> Option<Eye> {
    if !(sps >= 2.0) {
        return None;
    }
    let (wide, narrow) = ((sps.round() as usize).max(1), ((sps / 2.0).round() as usize).max(1));
    let block = (EYE_BLOCK as f64 * sps) as usize;
    let mut traces: Vec<Vec<f32>> = Vec::new();
    let (mut err, mut samples, mut symbols, mut dev) = (0f64, 0usize, 0usize, 0f64);
    for s in stretches {
        let mut from = 0;
        while from < s.len() {
            // the last block takes in a short rest
            let to = if s.len() - from < block + block / 2 { s.len() } else { from + block };
            let part = &s[from..to];
            from = to;
            let Some(b) = eye_block(part, sps, bt, wide, narrow) else { continue };
            err += b.error;
            samples += b.samples;
            symbols += b.symbols;
            dev += b.deviation * b.symbols as f64;
            traces.extend(b.traces);
        }
    }
    if symbols < LEAST || traces.is_empty() {
        return None;
    }
    let shown = traces.len().min(EYE_TRACES);
    let traces = (0..shown).flat_map(|i| traces[i * traces.len() / shown].iter().map(|&v| to_i8(v)).collect::<Vec<_>>()).collect();
    let deviation_hz = hz.map(|h| (dev / symbols as f64 * h) as f32);
    Some(Eye { modulation, per_symbol: EYE_STEPS as u8, traces, error: (err / samples as f64).sqrt() as f32, deviation_hz, symbols: symbols as u32 })
}

struct EyeBlock {
    /// Squared errors summed, in deviations, over `samples` samples.
    error: f64,
    samples: usize,
    symbols: usize,
    deviation: f64,
    traces: Vec<Vec<f32>>,
}

fn eye_block(v: &[f32], sps: f64, bt: f64, wide: usize, narrow: usize) -> Option<EyeBlock> {
    if (v.len() as f64) < 16.0 * sps {
        return None;
    }
    let d = smooth(v, wide);
    // the middle between the two frequencies, where the carrier's error puts it
    let mut mid = d.iter().map(|&x| x as f64).sum::<f64>() / d.len() as f64;
    for _ in 0..4 {
        let (mut hi, mut nh, mut lo, mut nl) = (0f64, 0usize, 0f64, 0usize);
        for &x in &d {
            if x as f64 > mid {
                (hi, nh) = (hi + x as f64, nh + 1);
            } else {
                (lo, nl) = (lo + x as f64, nl + 1);
            }
        }
        if nh == 0 || nl == 0 {
            return None;
        }
        mid = 0.5 * (hi / nh as f64 + lo / nl as f64);
    }
    // the clock's phase where the symbols stand furthest from the middle
    let last = (v.len() - 1) as f64;
    let count = |t0: f64| ((last - t0) / sps).floor() as usize + 1;
    let open = |t0: f64| (0..count(t0)).map(|k| (between(&d, t0 + k as f64 * sps) as f64 - mid).abs()).sum::<f64>() / count(t0) as f64;
    let t0 = (0..16).map(|i| i as f64 * sps / 16.0).max_by(|a, b| open(*a).total_cmp(&open(*b)))?;
    let m = count(t0);
    let decide = |t0: f64, mid: f64| -> Vec<f64> { (0..m).map(|k| if between(&d, t0 + k as f64 * sps) as f64 > mid { 1.0 } else { -1.0 }).collect() };
    let f = smooth(v, narrow);
    // With a low `bt` symbols that alternate stay close to the middle, and a few of them may have fallen on the wrong
    // side of it. The fit knows it better than the means do, and so do the longest runs, halfway between which it lies
    let mut runs = d.clone();
    runs.sort_unstable_by(f32::total_cmp);
    let halfway = (runs[runs.len() / 50] + runs[runs.len() - 1 - runs.len() / 50]) as f64 / 2.0;
    let settle = |mid: f64| {
        let mut sym = decide(t0, mid);
        let mut error = f64::INFINITY;
        for _ in 0..4 {
            let Some((e, _, off, _)) = fit_course(&f, &sym, t0, sps, bt, narrow) else { break };
            error = e;
            let again = decide(t0, off);
            if again == sym || fit_course(&f, &again, t0, sps, bt, narrow).is_none_or(|b| b.0 >= e) {
                break;
            }
            sym = again;
        }
        (error, sym)
    };
    let (by_means, by_runs) = (settle(mid), settle(halfway));
    let sym = if by_runs.0 < by_means.0 { by_runs.1 } else { by_means.1 };
    // the moment of the decisions to a fraction of a sample: where the course fits best. The eye is open widest over
    // a broad stretch, so the noise moves that estimate by more than the course would bear.
    let fit = |t: f64| fit_course(&f, &sym, t, sps, bt, narrow);
    let step = sps / 32.0;
    let tries: Vec<(f64, f64)> = (-8..=8).map(|i| t0 + i as f64 * step).filter_map(|t| Some((t, fit(t)?.0))).collect();
    let best = tries.iter().enumerate().min_by(|a, b| a.1 .1.total_cmp(&b.1 .1))?.0;
    let mut t0 = tries[best].0;
    if best > 0 && best + 1 < tries.len() {
        let (l, c, r) = (tries[best - 1].1, tries[best].1, tries[best + 1].1);
        let bend = l - 2.0 * c + r;
        if bend > 0.0 {
            t0 += 0.5 * step * (l - r) / bend;
        }
    }
    let (error, c, off, samples) = fit(t0)?;
    // a symbol either side of each decision
    let traces = (1..m - 1)
        .filter_map(|k| {
            let centre = t0 + k as f64 * sps;
            (-(EYE_STEPS as i64)..=EYE_STEPS as i64)
                .map(|j| {
                    let t = centre + j as f64 * sps / EYE_STEPS as f64;
                    (0.0..=last).contains(&t).then(|| ((between(&f, t) as f64 - off) / c) as f32)
                })
                .collect::<Option<Vec<f32>>>()
        })
        .collect();
    Some(EyeBlock { error: error * samples as f64, samples, symbols: m - 2, deviation: c, traces })
}

/// The course of symbols `sym`, the first at `t0`, fitted to the frequency `f` (averaged over `narrow` samples as
/// the course is): the mean squared error in deviations, the deviation, the carrier's error and the samples counted.
fn fit_course(f: &[f32], sym: &[f64], t0: f64, sps: f64, bt: f64, narrow: usize) -> Option<(f64, f64, f64, usize)> {
    let (len, m) = (f.len(), sym.len());
    let reach = (3.0 * sps).ceil() as i64;
    let mut course = vec![0f32; len];
    for (k, a) in sym.iter().enumerate() {
        let c = t0 + k as f64 * sps;
        for i in (c as i64 - reach).max(0)..=(c as i64 + reach).min(len as i64 - 1) {
            course[i as usize] += (a * gaussian_pulse(bt, (i as f64 - c) / sps)) as f32;
        }
    }
    let u = smooth(&course, narrow);
    // without the first symbol and the last, whose neighbours outside were not decided
    let (lo, hi) = ((t0 + sps).ceil().max(0.0) as usize, ((t0 + (m as f64 - 2.0) * sps).floor().max(0.0) as usize).min(len - 1));
    if hi < lo + 8 {
        return None;
    }
    let n = (hi - lo + 1) as f64;
    let (mut su, mut sf, mut suu, mut suf) = (0f64, 0f64, 0f64, 0f64);
    for i in lo..=hi {
        let (a, b) = (u[i] as f64, f[i] as f64);
        (su, sf, suu, suf) = (su + a, sf + b, suu + a * a, suf + a * b);
    }
    let det = n * suu - su * su;
    if det <= 1e-12 * n * n {
        return None;
    }
    let c = (n * suf - su * sf) / det;
    let off = (sf - c * su) / n;
    if c <= 0.0 {
        return None;
    }
    let error = (lo..=hi).map(|i| ((f[i] as f64 - off - c * u[i] as f64) / c).powi(2)).sum::<f64>() / n;
    Some((error, c, off, hi - lo + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gaussian noise of unit variance in each part, near enough: four uniform numbers.
    fn noise(g: &mut crate::voice::Lcg) -> Complex32 {
        let n = |g: &mut crate::voice::Lcg| (0..4).map(|_| g.next()).sum::<f32>() * 3f32.sqrt();
        Complex32::new(n(g), n(g))
    }

    /// `n` random symbols of `ideal` with noise for a signal-to-noise ratio of `snr_db`.
    fn noisy(ideal: &[Complex32], n: usize, snr_db: f32, seed: u64) -> (Vec<Complex32>, Vec<usize>) {
        let mut g = crate::voice::Lcg(seed);
        let sigma = (10f32.powf(-snr_db / 10.0) / 2.0).sqrt();
        let picks: Vec<usize> = (0..n).map(|_| ((g.next() + 0.5) * ideal.len() as f32) as usize % ideal.len()).collect();
        (picks.iter().map(|&i| ideal[i] + noise(&mut g) * sigma).collect(), picks)
    }

    /// The discriminator's output (radians a sample) of Gaussian FSK: random symbols, `sps` samples a symbol, its
    /// clock `ppm` fast, `h` the modulation index, `cfo` radians a sample of carrier error, complex noise `sigma`.
    fn gaussian_fsk(n: usize, sps: f64, bt: f64, h: f64, ppm: f64, cfo: f64, sigma: f32, seed: u64) -> Vec<f32> {
        let mut g = crate::voice::Lcg(seed);
        let a: Vec<f64> = (0..n).map(|_| if g.next() > 0.0 { 1.0 } else { -1.0 }).collect();
        let sps_tx = sps / (1.0 + ppm * 1e-6);
        let mut phase = 0f64;
        let x: Vec<Complex32> = (0..(n as f64 * sps_tx) as usize)
            .map(|i| {
                let t = i as f64 / sps_tx;
                let k = t.round() as i64;
                let f: f64 = (k - 4..=k + 4).filter(|&j| j >= 0 && (j as usize) < n).map(|j| a[j as usize] * gaussian_pulse(bt, t - j as f64)).sum();
                phase += std::f64::consts::PI * h * f / sps_tx + cfo;
                Complex32::from_polar(1.0, phase as f32) + noise(&mut g) * sigma
            })
            .collect();
        x.windows(2).map(|w| (w[1] * w[0].conj()).arg()).collect()
    }

    #[test]
    fn the_eye_of_gaussian_fsk_measures_the_noise_on_it() {
        // GSM's GMSK at 4 samples a symbol, a sonde's GFSK (h = 1) at 10, Bluetooth's at 4
        for (sps, bt, h) in [(4.0, 0.3, 0.5), (10.0, 0.5, 1.0), (4.0, 0.5, 0.5)] {
            let deviation = std::f64::consts::PI * h / sps;
            let clean = gaussian_fsk(2000, sps, bt, h, 40.0, 0.03, 0.0, 1);
            // in Hz at a made-up rate: one radian a sample is 1 / 2π of it
            let e = eye("gfsk", &[&clean[..]], sps, bt, Some(1e6 / std::f64::consts::TAU)).expect("eye");
            assert!(e.error < 0.01, "sps {sps}: clean error {}", e.error);
            let want = deviation * 1e6 / std::f64::consts::TAU;
            assert!((e.deviation_hz.unwrap() as f64 / want - 1.0).abs() < 0.01, "sps {sps}: {:?} for {want}", e.deviation_hz);
            assert!(e.symbols > 1900, "{}", e.symbols);
            assert_eq!(e.traces.len() % (2 * EYE_STEPS + 1), 0);
            assert_eq!(e.traces.len() / (2 * EYE_STEPS + 1), EYE_TRACES);
            // white noise of σ in each part is σ of phase a sample, √2·σ of frequency over the half symbol's w samples
            for sigma in [0.025f32, 0.1] {
                let x = gaussian_fsk(2000, sps, bt, h, 40.0, 0.03, sigma, 2);
                let e = eye("gfsk", &[&x[..]], sps, bt, None).expect("noisy eye");
                let w = (sps / 2.0).round();
                let want = std::f64::consts::SQRT_2 * sigma as f64 / (w * deviation);
                assert!((e.error as f64 / want - 1.0).abs() < 0.1, "sps {sps}, σ {sigma}: {} for {want}", e.error);
            }
        }
        // too little to say anything
        assert!(eye("gmsk", &[&gaussian_fsk(30, 4.0, 0.3, 0.5, 0.0, 0.0, 0.0, 3)[..]], 4.0, 0.3, None).is_none());
    }

    #[test]
    fn ofdm_mer_dips_where_a_stretch_of_carriers_fades() {
        // 600 carriers of 16-QAM at 25 dB, those from 300 to 329 faded 15 dB into the same noise
        let q = square(16);
        let mut g = crate::voice::Lcg(9);
        let sigma = 10f32.powf(-25.0 / 20.0) / std::f32::consts::SQRT_2;
        let mut cells = Vec::new();
        for s in 0..40 {
            for k in 0..600u32 {
                let a = q[(s * 7 + k as usize * 3) % 16];
                let fade = if (300..330).contains(&k) { 10f32.powf(-15.0 / 20.0) } else { 1.0 };
                // the equaliser divides by the channel, and the noise grows with it
                let n = Complex32::new(g.next(), g.next()) * (sigma * 12f32.sqrt());
                cells.push((a + n / fade, k));
            }
        }
        let c = measure_carriers("qam16", &cells, 600, 1116.0, &q).expect("constellation");
        let m = c.carriers.as_ref().expect("carriers");
        assert_eq!((m.per_group, m.mer_db.len(), m.spacing_hz), (7, 86, 1116.0));
        let at = |k: usize| m.mer_db[k / 7].unwrap();
        assert!((at(100) - 25.0).abs() < 1.5 && (at(500) - 25.0).abs() < 1.5, "{:?}", m.mer_db);
        assert!((at(315) - 10.0).abs() < 1.5, "{}", at(315));
        assert!(c.mer_db < 22.0, "{}", c.mer_db);
    }

    #[test]
    fn alphabets_have_unit_power() {
        for a in [phases(4, 0.7), square(16), square(64), levels(4), levels(2)] {
            let p = a.iter().map(|v| v.norm_sqr()).sum::<f32>() / a.len() as f32;
            assert!((p - 1.0).abs() < 1e-5, "{p}");
        }
        assert_eq!(levels(4).iter().map(|v| (v.re * 5f32.sqrt()).round() as i32).collect::<Vec<_>>(), [-3, -1, 1, 3]);
    }

    #[test]
    fn mer_is_the_signal_to_noise_ratio() {
        for (ideal, snr) in [(phases(4, std::f32::consts::FRAC_PI_4), 20.0), (square(16), 25.0), (square(64), 30.0), (phases(8, 0.0), 22.0)] {
            let (pts, _) = noisy(&ideal, 4000, snr, 3);
            // in any scale
            let pts: Vec<Complex32> = pts.iter().map(|v| v * 7.5).collect();
            let c = measure("x", 2, &pts, &ideal).unwrap();
            assert!((c.mer_db - snr).abs() < 1.0, "{} at {snr}", c.mer_db);
            assert_eq!(c.symbols, 4000);
            assert_eq!(c.points.len(), 2 * SHOWN);
            assert_eq!(c.ideal.len(), 2 * ideal.len());
        }
    }

    #[test]
    fn less_noise_more_mer() {
        let q = phases(4, std::f32::consts::FRAC_PI_4);
        let mer = |snr| measure("qpsk", 2, &noisy(&q, 2000, snr, 5).0, &q).unwrap().mer_db;
        assert!(mer(10.0) < mer(15.0) && mer(15.0) < mer(25.0));
    }

    #[test]
    fn four_level_fsk_with_an_offset() {
        let (pts, _) = noisy(&levels(4), 3000, 24.0, 9);
        // a tuning error and some gain, as an FM discriminator gives them
        let values: Vec<f32> = pts.iter().map(|v| 640.0 * v.re + 210.0).collect();
        let c = fsk("fsk4", &values, 4).unwrap();
        // the noise is half in the real part, which is all there is of it here
        assert!((c.mer_db - 27.0).abs() < 1.0, "{}", c.mer_db);
        assert_eq!(c.dims, 1);
        assert_eq!(c.ideal, [-54, -18, 18, 54]);
    }

    #[test]
    fn fsk_whose_data_favours_one_level() {
        // three of every four symbols on the upper level of two, as idle words and preambles leave them
        let ideal = levels(2);
        let (pts, picks) = noisy(&ideal, 4000, 24.0, 13);
        let kept = pts.iter().zip(&picks).enumerate().filter(|(k, (_, p))| **p == 1 || k % 3 == 0);
        let values: Vec<f32> = kept.map(|(_, (v, _))| 3.0 * v.re - 0.4).collect();
        let c = fsk("fsk2", &values, 2).unwrap();
        assert!((c.mer_db - 27.0).abs() < 1.0, "{}", c.mer_db);
        // a plain mean would have taken a third of the way between the levels for the offset
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!(mean > 1.0, "{mean}");
    }

    #[test]
    fn a_turning_carrier_is_taken_out() {
        for (m, first) in [(4, std::f32::consts::FRAC_PI_4), (8, 0.0), (2, 0.0)] {
            let ideal = phases(m, first);
            let (pts, _) = noisy(&ideal, 3000, 22.0, 11);
            // 0.3 % of the symbol rate off, and a phase that wanders
            let turned: Vec<Complex32> = pts.iter().enumerate().map(|(k, v)| v * Complex32::from_polar(0.4, 1.1 + 0.019 * k as f32 + 0.2 * (k as f32 / 400.0).sin())).collect();
            let c = measure("x", 2, &onto_phases(&turned, m, first), &ideal).unwrap();
            assert!(c.mer_db > 19.5, "{m} phases: {}", c.mer_db);
            // without it the points lie on a ring (for eight phases a ring is 13 dB off them)
            let raw = measure("x", 2, &turned, &ideal).map_or(0.0, |c| c.mer_db);
            assert!(raw < c.mer_db - 6.0, "{raw}");
        }
    }

    #[test]
    fn only_the_bursts() {
        let q = phases(4, std::f32::consts::FRAC_PI_4);
        let mut g = crate::voice::Lcg(2);
        let mut s = Vec::new();
        for b in 0..5 {
            s.extend((0..200).map(|_| noise(&mut g) * 0.03));
            let (burst, _) = noisy(&q, 300, 20.0, 40 + b);
            let turn = Complex32::from_polar(1.0, b as f32);
            s.extend(burst.iter().map(|v| v * turn));
        }
        let on = onto_phases(&s, 4, std::f32::consts::FRAC_PI_4);
        assert!((5 * 280..=5 * 300).contains(&on.len()), "{}", on.len());
        assert!(measure("qpsk", 2, &on, &q).unwrap().mer_db > 18.5);
        // noise alone holds no stretch worth a picture, or a poor one
        let n: Vec<Complex32> = (0..2000).map(|_| noise(&mut g)).collect();
        assert!(measure("qpsk", 2, &onto_phases(&n, 4, std::f32::consts::FRAC_PI_4), &q).is_none_or(|c| c.mer_db < 6.0));
    }

    #[test]
    fn too_few_or_nothing() {
        let q = phases(4, 0.0);
        assert!(measure("x", 2, &q[..2], &q).is_none());
        assert!(measure("x", 2, &vec![Complex32::default(); 100], &q).is_none());
        assert!(fsk("fsk4", &[], 4).is_none());
    }

    #[test]
    fn kept_symbols_spread_over_all() {
        let mut v = Vec::new();
        for k in 0..10 {
            keep(&mut v, &vec![Complex32::new(k as f32, 0.0); 300], 1000);
        }
        assert!(v.len() <= 1000);
        assert!(v.iter().any(|c| c.re == 0.0) && v.iter().any(|c| c.re == 9.0));
    }
}
