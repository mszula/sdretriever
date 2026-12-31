//! Voice in single sideband (SSB), as radio amateurs, ships and aircraft over oceans use it on the short waves: the
//! speech alone, moved up by the frequency on the dial, without a carrier to tune to.
//!
//! It is known by the voice itself. The vocal cords make a comb of harmonics, so what is sent looks the same again one
//! period of the pitch later, whatever the radio is tuned to; data, music and power supplies either do not repeat, or
//! repeat with a period that never changes. The same comb says where the dial belongs: its lines lie on whole
//! multiples of the pitch from the carrier that is not sent, so over one period the signal turns by the carrier's
//! frequency times that period. Pitches differ from syllable to syllable, and only one carrier fits them all.

use rustfft::num_complex::Complex32;
use serde::Serialize;

use crate::filter::cut_out;

/// The rate the search for a voice works at, and what one channel of it is brought to.
const WIDE_FS: f64 = 192_000.0;
const FS: f64 = 8_000.0;
/// How far from the target a voice is looked for, beyond the target's own width.
const AROUND_HZ: f64 = 3_000.0;
/// How many channels are tried: a sweep in steps of 78 kHz makes one target of all that talk there.
const TRIED: usize = 5;
/// The width of speech on the air.
const VOICE_HZ: f64 = 2_400.0;
/// 40 ms, over which a voice holds its pitch, every 20 ms.
const FRAME: usize = 320;
const HOP: usize = 160;
/// The periods of the pitch in samples: 80 to 320 Hz.
const LAGS: std::ops::RangeInclusive<usize> = 25..=100;
/// How alike two periods of a voice are, at least.
const ALIKE: f32 = 0.55;
/// How far from the carrier that is not sent the voice may begin.
const LOW_HZ: f64 = 700.0;
/// Moments of voice that are enough: a quarter of a second.
const ENOUGH: usize = 13;
/// How well one carrier fits them, at least, and how much better on its side of the voice than any on the other. In
/// a real recording voices have 0.7 to 0.97 and 0.4 more than the other side; what is no voice fits both alike. Where
/// the fit is nearly perfect, less will do: a voice that hardly changes its pitch fits the other side well, too.
const FITS: f32 = 0.7;
const BETTER: f32 = 0.3;
const PERFECT: f32 = 0.93;
const SLIGHTLY: f32 = 0.08;
/// Where the voice usually begins, from the carrier. A carrier one pitch away fits nearly as well, so in doubt it is
/// the one nearer to this.
const BEGINS_HZ: f64 = 300.0;

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    /// Where the dial belongs, from the middle of the capture: the carrier that is not sent.
    pub dial_hz: f64,
    /// "usb" or "lsb".
    pub sideband: &'static str,
    /// The middle pitch of the voice.
    pub pitch_hz: f32,
    /// The share of the loud moments that are voiced, and how many those are, 20 ms apart.
    pub voiced: f32,
    pub frames: usize,
    /// How well one carrier fits all the pitches (1: exactly; chance gives some 2 / √frames).
    pub fit: f32,
    pub snr_db: f32,
}

/// A moment of voice: the period of its pitch in seconds, how much the signal turns over it, and how alike the periods.
struct Voiced {
    period: f64,
    turn: f64,
    alike: f32,
}

/// Looks for a voice near `offset_hz` in a capture, the target being `width_hz` wide.
pub fn report(iq: &[Complex32], fs: f64, offset_hz: f64, width_hz: f64, own: impl Fn(f64) -> bool) -> Option<Report> {
    if (iq.len() as f64) < 0.8 * fs {
        return None;
    }
    let half = (width_hz / 2.0 + AROUND_HZ).min(WIDE_FS * 0.4);
    let wide = cut_out(iq.len(), fs, offset_hz, (half, WIDE_FS / 2.0), WIDE_FS, |at, out| out.copy_from_slice(&iq[at..at + out.len()]));
    let voices = candidates(&wide, half).into_iter().filter_map(|at| voice(&wide, at));
    voices.map(|r| Report { dial_hz: r.dial_hz + offset_hz, ..r }).find(|r| own(r.dial_hz))
}

/// The middles of the channels as wide as speech where the power goes up and down the most, the most first.
fn candidates(wide: &[Complex32], half: f64) -> Vec<f64> {
    const N: usize = 4096;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let bin = WIDE_FS / N as f64;
    let rows: Vec<Vec<f32>> = wide
        .chunks_exact(N)
        .map(|b| {
            let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
            fft.process(&mut buf);
            (0..N).map(|k| buf[(k + N / 2) % N].norm_sqr()).collect()
        })
        .collect();
    let across = (VOICE_HZ / bin) as usize;
    let index = |f: f64| ((f / bin) as i64 + N as i64 / 2).clamp(0, (N - across) as i64) as usize;
    let places: Vec<usize> = (index(-half - VOICE_HZ / 2.0)..=index(half - VOICE_HZ / 2.0)).step_by(4).collect();
    // how much more there is in the loud tenth than in the quiet one: syllables over the pauses between them
    let more: Vec<(f32, f32)> = places
        .iter()
        .map(|&k| {
            let mut p: Vec<f32> = rows.iter().map(|r| r[k..k + across].iter().sum()).collect();
            p.sort_by(f32::total_cmp);
            let (quiet, loud) = (p[p.len() / 10], p[p.len() * 9 / 10]);
            (loud - quiet, loud / quiet.max(1e-20))
        })
        .collect();
    let mut free = vec![true; places.len()];
    let mut out: Vec<f64> = Vec::new();
    while out.len() < TRIED {
        let Some(top) = (0..places.len()).filter(|&i| free[i] && more[i].1 >= 4.0).max_by(|&a, &b| more[a].0.total_cmp(&more[b].0)) else { break };
        // the same voice fills every channel that holds its strongest part: the middle one of them
        let same = |i: &usize| free[*i] && more[*i].0 > 0.8 * more[top].0;
        let (first, last) = ((0..=top).rev().take_while(same).last().unwrap_or(top), (top..places.len()).take_while(same).last().unwrap_or(top));
        let k = (places[first] + places[last]) as f64 / 2.0;
        out.push((k + across as f64 / 2.0 - N as f64 / 2.0) * bin);
        for (i, f) in free.iter_mut().enumerate() {
            *f &= (places[i] as f64 - k).abs() > across as f64;
        }
    }
    out
}

/// The voice in the channel around `at`, if there is one.
fn voice(wide: &[Complex32], at: f64) -> Option<Report> {
    let half = VOICE_HZ / 2.0 + 300.0;
    let x = cut_out(wide.len(), WIDE_FS, at, (half, half + 300.0), FS, |from, out| out.copy_from_slice(&wide[from..from + out.len()]));
    let frames: Vec<&[Complex32]> = (0..x.len().saturating_sub(FRAME + *LAGS.end())).step_by(HOP).map(|k| &x[k..k + FRAME + LAGS.end()]).collect();
    let power: Vec<f32> = frames.iter().map(|f| f[..FRAME].iter().map(|v| v.norm_sqr()).sum::<f32>() / FRAME as f32).collect();
    let mut sorted = power.clone();
    sorted.sort_by(f32::total_cmp);
    let quiet = *sorted.get(sorted.len() / 10)?;
    let loud: Vec<usize> = (0..frames.len()).filter(|&i| power[i] > 3.0 * quiet).collect();
    let strength = loud.iter().map(|&i| power[i] - quiet).sum::<f32>() / loud.len().max(1) as f32;
    let voiced: Vec<(usize, Voiced)> = loud.iter().filter_map(|&i| pitch(frames[i]).map(|v| (i, v))).collect();
    if voiced.len() < ENOUGH {
        return None;
    }
    let mut periods: Vec<f64> = voiced.iter().map(|(_, v)| v.period).collect();
    periods.sort_by(f64::total_cmp);
    let middle = periods[periods.len() / 2];
    // a machine's pitch does not move
    let moves = (periods[periods.len() * 9 / 10] - periods[periods.len() / 10]) / middle;
    if moves < 0.1 {
        return None;
    }
    // where in the channel the power of the voiced moments lies: the carrier is just outside, on one side
    let (low, high) = edges(&voiced, &frames);
    let score = |c: f64| -> f32 {
        let (mut s, mut w) = (0.0, 0.0);
        for (_, v) in &voiced {
            s += v.alike as f64 * (v.turn - std::f64::consts::TAU * c * v.period).cos();
            w += v.alike as f64;
        }
        (s / w) as f32
    };
    let steps = |from: f64, to: f64| (0..=((to - from) / 4.0) as usize).map(move |k| from + 4.0 * k as f64);
    let best = |lo: f64, hi: f64, usual: f64| {
        let likely = |c: f64| score(c) * (1.0 - 0.1 * ((c - usual).abs() / BEGINS_HZ) as f32);
        steps(lo, hi).map(|c| (likely(c), c)).max_by(|a, b| a.0.total_cmp(&b.0)).map_or((0.0, 0.0), |(_, c)| (score(c), c))
    };
    let (usb, lsb) = (best(low - LOW_HZ, low + 100.0, low - BEGINS_HZ), best(high - 100.0, high + LOW_HZ, high + BEGINS_HZ));
    let ((fit, dial), other, sideband) = if usb.0 >= lsb.0 { (usb, lsb.0, "usb") } else { (lsb, usb.0, "lsb") };
    if fit < FITS || fit - other < if fit > PERFECT { SLIGHTLY } else { BETTER } || both_sides(wide, at + dial, &loud) || carrier(wide, at) > 2.0 * strength {
        return None;
    }
    let signal = sorted[sorted.len() * 9 / 10] / quiet.max(1e-20);
    Some(Report {
        dial_hz: at + dial,
        sideband,
        pitch_hz: (1.0 / middle) as f32,
        voiced: voiced.len() as f32 / loud.len() as f32,
        frames: voiced.len(),
        fit,
        snr_db: 10.0 * (signal - 1.0).max(1e-3).log10(),
    })
}

/// Whether the voice is on the other side of `hz` as well: then it is an AM station's.
fn both_sides(wide: &[Complex32], hz: f64, loud: &[usize]) -> bool {
    let half = VOICE_HZ / 2.0;
    let sides = [-1.0, 1.0].map(|side| {
        let x = cut_out(wide.len(), WIDE_FS, hz + side * (300.0 + half), (half, half + 200.0), FS, |from, out| out.copy_from_slice(&wide[from..from + out.len()]));
        let power: Vec<f32> = x.windows(FRAME).step_by(HOP).map(|f| f.iter().map(|v| v.norm_sqr()).sum()).collect();
        let mut sorted = power.clone();
        sorted.sort_by(f32::total_cmp);
        let quiet = sorted[sorted.len() / 10];
        loud.iter().filter_map(|&i| power.get(i)).map(|p| p - quiet).sum::<f32>()
    });
    sides[0].min(sides[1]) > 0.25 * sides[0].max(sides[1])
}

/// The power of the strongest line near the channel around `at` that stays: beside one side of an AM station, whatever
/// it plays, is its carrier, at least four times as strong.
fn carrier(wide: &[Complex32], at: f64) -> f32 {
    const N: usize = 4096;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let whole = N as f32 * win.iter().map(|w| w * w).sum::<f32>();
    let bin = |hz: f64| ((hz / WIDE_FS * N as f64) as i64 + N as i64 / 2).clamp(1, N as i64 - 2) as usize;
    let near = bin(at - VOICE_HZ - LOW_HZ)..=bin(at + VOICE_HZ + LOW_HZ);
    let rows: Vec<Vec<f32>> = wide
        .chunks_exact(N)
        .map(|b| {
            let mut buf: Vec<Complex32> = b.iter().zip(&win).map(|(v, w)| v * *w).collect();
            fft.process(&mut buf);
            near.clone().map(|k| [k - 1, k, k + 1].iter().map(|k| buf[(k + N / 2) % N].norm_sqr()).sum::<f32>() / whole).collect()
        })
        .collect();
    (0..near.count())
        .map(|k| {
            let mut p: Vec<f32> = rows.iter().map(|r| r[k]).collect();
            p.sort_by(f32::total_cmp);
            p[p.len() / 4]
        })
        .fold(0.0, f32::max)
}

/// The pitch of one moment, if it is voiced: the shortest shift after which the signal looks the same again, having
/// looked different in between (one tone alone looks the same after any).
fn pitch(x: &[Complex32]) -> Option<Voiced> {
    let e0: f32 = x[..FRAME].iter().map(|v| v.norm_sqr()).sum();
    let r = |lag: usize| -> Complex32 {
        let shifted = &x[lag..lag + FRAME];
        let e: f32 = shifted.iter().map(|v| v.norm_sqr()).sum();
        shifted.iter().zip(x).map(|(a, b)| a * b.conj()).sum::<Complex32>() / (e0 * e).sqrt().max(1e-20)
    };
    let all: Vec<f32> = (0..=*LAGS.end()).map(|l| if l < 6 { 1.0 } else { r(l).norm() }).collect();
    let top = LAGS.map(|l| all[l]).fold(0.0, f32::max);
    if top < ALIKE {
        return None;
    }
    // the best of all, not merely a good one: two formants ripple the likeness, and the tops of the ripples beside the
    // period are nearly as high. Two and three periods are as good as one, so a half or a third of it comes first
    let inner = *LAGS.start() + 1..*LAGS.end();
    let highest = |r: std::ops::Range<usize>| r.filter(|&l| all[l] >= all[l - 1] && all[l] >= all[l + 1]).max_by(|&a, &b| all[a].total_cmp(&all[b]));
    let best = highest(inner.clone())?;
    let part_of = |n: usize| highest((best / n).saturating_sub(2).max(inner.start)..(best / n + 3).min(inner.end)).filter(|&l| all[l] > 0.85 * all[best]);
    let lag = part_of(3).or_else(|| part_of(2)).unwrap_or(best);
    if all[6..lag].iter().cloned().fold(1.0, f32::min) > 0.6 * all[lag] {
        return None;
    }
    // between the samples, by the parabola through the three around the top
    let (a, b, c) = (all[lag - 1], all[lag], all[lag + 1]);
    let part = (0.5 * (a - c) / (a - 2.0 * b + c).min(-1e-9)).clamp(-0.5, 0.5) as f64;
    // the turn at that lag, from the two samples beside it
    let (here, next) = (r(lag), r(if part >= 0.0 { lag + 1 } else { lag - 1 }));
    let step = (next * here.conj()).arg() as f64;
    Some(Voiced { period: (lag as f64 + part) / FS, turn: here.arg() as f64 + part.abs() * step, alike: b })
}

/// The band that holds nearly all the power of the voiced moments, from the middle of the channel.
fn edges(voiced: &[(usize, Voiced)], frames: &[&[Complex32]]) -> (f64, f64) {
    const N: usize = 256;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(N);
    let win = crate::sweep::hann(N);
    let mut p = vec![0f32; N];
    for (i, _) in voiced {
        let mut buf: Vec<Complex32> = frames[*i][..N].iter().zip(&win).map(|(v, w)| v * *w).collect();
        fft.process(&mut buf);
        let total = buf.iter().map(|v| v.norm_sqr()).sum::<f32>().max(1e-20);
        (0..N).for_each(|k| p[k] += buf[(k + N / 2) % N].norm_sqr() / total);
    }
    let total: f32 = p.iter().sum();
    let edge = |mut it: Box<dyn Iterator<Item = usize>>| {
        let mut sum = 0.0;
        it.find(|&k| {
            sum += p[k];
            sum > 0.03 * total
        })
    };
    let hz = |k: Option<usize>| (k.unwrap_or(N / 2) as f64 - N as f64 / 2.0) * FS / N as f64;
    (hz(edge(Box::new(0..N))), hz(edge(Box::new((0..N).rev()))))
}

/// Something like speech (`am::synth_voice`) in single sideband, as a cs8 capture at `fs`: the dial `dial_hz` from the
/// middle, over noise of `noise` (int8 levels).
pub fn synth(fs: f64, dial_hz: f64, lower: bool, seconds: f64, noise: f32, seed: u64) -> Vec<u8> {
    let rate = crate::am::AUDIO_RATE_TARGET;
    let mut x: Vec<Complex32> = crate::am::synth_voice(rate, seconds + 0.1, seed).into_iter().map(|v| Complex32::new(v, 0.0)).collect();
    // one side of its spectrum, as wide as a telephone's
    let n = x.len();
    let mut planner = rustfft::FftPlanner::new();
    planner.plan_fft_forward(n).process(&mut x);
    for (k, v) in x.iter_mut().enumerate() {
        let hz = if k < n / 2 { k as f64 } else { k as f64 - n as f64 } * rate / n as f64;
        *v *= if (300.0..2700.0).contains(&if lower { -hz } else { hz }) { 2.0 / n as f32 } else { 0.0 };
    }
    planner.plan_fft_inverse(n).process(&mut x);
    let mut rng = seed ^ 0x55B;
    let mut random = || {
        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rng >> 40) as f32 / (1u64 << 24) as f32
    };
    (0..(fs * seconds) as usize)
        .flat_map(|i| {
            let at = i as f64 / fs * rate;
            let part = at.fract() as f32;
            let voice = x[at as usize] * (1.0 - part) + x[(at as usize + 1).min(n - 1)] * part;
            let turn = (std::f64::consts::TAU * dial_hz / fs * i as f64) % std::f64::consts::TAU;
            let gauss = Complex32::from_polar(noise * (-2.0 * random().max(1e-7).ln()).sqrt(), std::f32::consts::TAU * random());
            let v = voice * 60.0 * Complex32::from_polar(1.0, turn as f32) + gauss;
            [v.re, v.im].map(|v| v.round().clamp(-127.0, 127.0) as i8 as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::cs8_to_complex;

    const RF: f64 = 2.28e6;

    fn heard(cs8: &[u8], offset: f64) -> Option<Report> {
        report(&cs8_to_complex(cs8), RF, offset, 12e3, |_| true)
    }

    #[test]
    fn a_voice_tells_where_the_dial_belongs() {
        for (seed, lower, dial) in [(1, false, 251_340.0), (2, true, 251_340.0), (3, false, -300_000.0), (4, true, 97_777.0)] {
            // the sweep knows a signal to a few kilohertz only
            let cs8 = synth(RF, dial, lower, 3.0, 6.0, seed);
            let r = heard(&cs8, dial + 4e3).unwrap_or_else(|| panic!("{seed}: no voice"));
            assert_eq!(r.sideband, if lower { "lsb" } else { "usb" }, "{r:?}");
            assert!((r.dial_hz - dial).abs() < 15.0, "{seed}: {r:?}");
            assert!((90.0..160.0).contains(&r.pitch_hz), "{r:?}");
        }
    }

    #[test]
    fn a_capture_of_a_second_and_a_half_is_enough() {
        let found = (0..10).filter(|&seed| heard(&synth(RF, 250e3, false, 1.5, 6.0, seed), 251e3).is_some_and(|r| (r.dial_hz - 250e3).abs() < 15.0)).count();
        assert!(found >= 8, "{found}");
    }

    /// `at(t)`: what is sent, besides noise.
    fn sent(at: impl Fn(f64) -> Complex32) -> Vec<u8> {
        let noise = synth(RF, 0.0, false, 3.0, 6.0, 9);
        let voice = synth(RF, 0.0, false, 3.0, 0.0, 9);
        let mut out = Vec::with_capacity(noise.len());
        for (i, (n, v)) in noise.chunks_exact(2).zip(voice.chunks_exact(2)).enumerate() {
            let s = at(i as f64 / RF) * Complex32::from_polar(40.0, (std::f64::consts::TAU * (250e3 * i as f64 / RF % 1.0)) as f32);
            out.push((n[0] as i8 as f32 - v[0] as i8 as f32 + s.re).round().clamp(-127.0, 127.0) as i8 as u8);
            out.push((n[1] as i8 as f32 - v[1] as i8 as f32 + s.im).round().clamp(-127.0, 127.0) as i8 as u8);
        }
        out
    }

    fn tone(hz: f64, t: f64) -> Complex32 {
        Complex32::from_polar(1.0, (std::f64::consts::TAU * (hz * t).fract()) as f32)
    }

    #[test]
    fn what_is_no_voice_is_not_one() {
        let nothing = |name: &str, cs8: &[u8]| {
            let r = heard(cs8, 250e3);
            assert!(r.is_none(), "{name}: {r:?}");
        };
        let keyed = |t: f64, bits: u64, baud: f64| bits >> ((t * baud) as u64 * 7 % 61) & 1 == 1;
        nothing("noise", &sent(|_| Complex32::default()));
        nothing("Morse", &sent(|t| if keyed(t, 0xA5C3_9B17_66D2_4F0E, 18.0) { tone(700.0, t) } else { Complex32::default() }));
        nothing("radioteletype", &sent(|t| tone(if keyed(t, 0xA5C3_9B17_66D2_4F0E, 45.45) { 85.0 } else { -85.0 }, t)));
        nothing("eight tones", &sent(|t| tone(((t * 6.25) as u64 * 5 % 8) as f64 * 125.0, t) * if t % 1.0 < 0.7 { 1.0 } else { 0.1 }));
        // a power supply's hum, with pauses
        let hum = |t: f64| (3..25).map(|k| tone(100.0 * k as f64, t)).sum::<Complex32>() / 5.0;
        nothing("hum", &sent(|t| if t % 0.7 < 0.4 { hum(t) } else { Complex32::default() }));
        // both sides of an AM station's speech and music
        for music in [false, true] {
            nothing("AM", &crate::am::synth_station(RF, 250e3, 3.0, music, 3.0, 4));
            nothing("AM", &crate::am::synth_station(RF, 254e3, 3.0, music, 3.0, 5));
        }
    }
}
